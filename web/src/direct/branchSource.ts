/**
 * The source the page reads the project from when it is opened directly:
 * a branch on GitHub ({@link readBranch}), read again each time the page is.
 *
 * A reading of a tip already read is not fetched again: a commit does not
 * change, so the files of the last tip read are handed back while the
 * branch is still there. Only the branch is asked for each time, which
 * keeps a visitor, whose requests GitHub limits to a few an hour, able to
 * read a project more than once.
 *
 * Each new tip is checked as `inka eval` checks a checkout: the record
 * lines and stored views its parent commits hold must still be there
 * ({@link checkHistory}). What the check finds is told to the listener the
 * page gives; the page is shown all the same, as `inka serve` shows it.
 *
 * The page is computed with the core of the version of inka the project
 * names, as that inka computes it ({@link BranchSource.coreOf}).
 *
 * A user who logged in records ({@link Recording}): the session is the
 * one of the browser's certificate, and what a decision or the start of a
 * session writes is signed with the browser's key and held in the browser
 * ({@link HeldItem}), not written anywhere. Each reading is the branch with
 * the held work put in, so a target judged leaves the queue. When the
 * branch moved since the work was held, the judgements on targets whose
 * content changed are told to the page ({@link HeldState}). Sending it all
 * as one commit is {@link BranchSource.send}.
 */

import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'
import { type Core, coreOfVersion } from '../model/core'
import type { ProjectRead, ProjectSource } from '../model/project'
import { type BranchRead, branchId, checkHistory, type Opened, readBranch, type Requesting } from './github'
import { LOCKED_WITHIN_MS, landed, Refused, send, type Sent } from './send'
import {
  affectedOn,
  asLoginOf,
  type HeldItem,
  forgetSent,
  heldIn,
  heldName,
  type HeldWork,
  hold,
  itemOf,
  markSending,
  MAY_BE_SENT,
  overwriting,
  publishingHeld,
  renewSending,
  SENDING_FOR,
  settle,
  sideOn,
  undo,
  unmarkSending,
  withHeld,
} from './held'
import type { Held } from './identity'
import type { BrowserKey } from './key'
import { generationOf, LoggedOut, type Store } from './store'
import type { Locking } from './tokens'

/** What the check of one step found on a tip: the things missing, or why it could not be made. */
export type Checked = { missing: string[] } | { unchecked: string }

/** What records, when a user logged in: who, and where the work is held. */
export interface Recording {
  /** The browser's certificate. */
  readonly held: Held
  /** The browser's store, which holds the work. */
  readonly store: Store
  /** The browser's key. */
  readonly key: () => Promise<BrowserKey | undefined>
  /** How to hold the lock of the login; Web Locks when not given. */
  readonly locking?: Locking | undefined
  /**
   * The generation of the login this source records for, the one the page
   * shows: every write of held work, and every sending, is refused once
   * another login or a logout came since. The generation at each write when
   * not given.
   */
  readonly generation?: number | undefined
}

/** What is held for the page, as the page shows it. */
export interface HeldState {
  /** The work held, when there is some. */
  readonly work: HeldWork | undefined
  /**
   * The held judgements on targets whose content changed on the branch since
   * they were made, or whose files the branch changed meanwhile.
   */
  readonly affected: readonly HeldItem[]
}

/** A reading of the branch with the held work put in. */
export interface HeldRead extends BranchRead {
  /** The reading of the branch alone. */
  readonly branchRead: BranchRead
  /** The work put in. */
  readonly items: readonly HeldItem[]
}

export class BranchSource implements ProjectSource {
  /** What is recorded here is recorded in the browser, and its records say so. */
  readonly frontend = 'browser'
  private last: BranchRead | null = null
  /** How many readings were started; the last one started decides. */
  private turns = 0
  /** The held judgements the last reading found affected. */
  private affected: HeldItem[] = []

  constructor(
    private readonly opened: Opened,
    private readonly core: () => Promise<Core>,
    private readonly request: Requesting,
    /** Told what the check of the tip last read found; `null` while it is being made. */
    private readonly checked: (checked: Checked | null) => void = () => {},
    private readonly ofVersion: (version: string | undefined) => Promise<Core> = coreOfVersion,
    private readonly recording: Recording | null = null,
    private readonly told: (state: HeldState) => void = () => {},
  ) {}

  /** The time now, in milliseconds since the epoch: replaced in tests. */
  clock: () => number = () => Date.now()

  /** How often a sending renews its mark while it runs, in milliseconds: replaced in tests. */
  renewEvery: number = SENDING_FOR / 4

  /** How long a request to GitHub under the lock of the login may take, in milliseconds: replaced in tests. */
  lockedWithin: number = LOCKED_WITHIN_MS

  /** This source's name on the sendings it marks: another tab's sending is another source's. */
  private readonly identity = crypto.randomUUID()

  /** The names of the work this source is sending now: what they may publish is not settled meanwhile. */
  private readonly inFlight = new Set<string>()

  /** The login a write of held work is made under: the one this source records for. */
  private async guard(recording: Recording): Promise<{ generation: number; locking?: Locking | undefined }> {
    return {
      generation: recording.generation ?? (await generationOf(recording.store)),
      locking: recording.locking,
    }
  }

  /**
   * The branch as of its tip now, with the work held in the browser put in
   * when someone records.
   */
  async read(signal?: AbortSignal): Promise<BranchRead> {
    const branchRead = await this.readBranch(signal)
    if (this.recording === null) return branchRead
    // Work an earlier sending may have put on GitHub: forgotten if it is there.
    await this.settled(branchRead).catch(() => undefined)
    const work = await heldIn(this.recording.store, this.name(branchRead))
    const items = work?.items ?? []
    let affected: HeldItem[] = []
    if (work !== undefined && work.base !== branchRead.tip.commit) {
      const core = await this.coreOf(branchRead)
      const changed = affectedOn(core, branchRead.files, items, this.recording.held.certificate)
      const overwritten = await overwriting(branchRead.files, items)
      affected = items.filter((item) => changed.includes(item) || overwritten.includes(item))
    }
    // A reading that was cancelled, or that another started after it
    // replaced, says nothing of what is held: the reading that counts does.
    if (signal?.aborted === true || branchRead !== this.last) return branchRead
    this.affected = affected
    this.told({ work, affected })
    if (items.length === 0) return branchRead
    const read: HeldRead = {
      ...branchRead,
      files: withHeld(branchRead.files, items),
      state: stateOf(branchRead.tip.commit, items),
      branchRead,
      items,
    }
    return read
  }

  /** The branch alone, as of its tip now. */
  async readBranch(signal?: AbortSignal): Promise<BranchRead> {
    const turn = ++this.turns
    const core = await this.core()
    const read = await readBranch(this.opened, core, this.request, this.last, signal)
    // A reading started after this one decides what was read last: this
    // one's tip is not the one shown, and its check is not told.
    if (turn !== this.turns) return read
    if (read !== this.last) {
      this.last = read
      // What was found on the tip before is not said of this one.
      this.checked(null)
      // The page does not wait for the check: it is told when it is made,
      // unless another tip has been read since, whose check is the one
      // that counts.
      const current = () => this.last === read
      void checkHistory(read, core, this.request).then(
        (missing) => {
          if (current()) this.checked({ missing })
        },
        (error: unknown) => {
          if (current()) this.checked({ unchecked: error instanceof Error ? error.message : String(error) })
        },
      )
    }
    return read
  }

  /**
   * The core of the version of inka the project names in `[project]
   * inka-version`, served by version on the application's origin
   * ({@link coreOfVersion}).
   */
  async coreOf(read: ProjectRead): Promise<Core> {
    const bundled = await this.core()
    const manifest = read.files.get('inka.toml')
    const version = manifest === undefined ? undefined : bundled.projectVersion(manifest)
    return this.ofVersion(version)
  }

  /**
   * The session of the browser's certificate when a user logged in; none,
   * and a read-only page, for a visitor.
   */
  session(): Promise<Session> {
    if (this.recording === null) return Promise.resolve({ reviewer: null })
    const { summary, certificate } = this.recording.held
    return Promise.resolve({
      reviewer: { approver: summary.reviewer, display_name: summary.display_name, token: '', certificate },
    })
  }

  /**
   * Holds what `writes` wrote on `read`, signed with the browser's key, in
   * place of writing it: `changed` when the work held is no longer what
   * `read` was computed with — another tab held or sent work meanwhile.
   */
  async record(
    _reviewer: ReviewerSession,
    read: ProjectRead,
    writes: Map<string, Uint8Array>,
    request?: DecisionRequest,
  ): Promise<DecisionResponse | null> {
    if (this.recording === null) return { outcome: 'failed', message: 'log in to record' }
    const recording = this.recording
    const branchRead = 'branchRead' in read ? (read as HeldRead).branchRead : (read as BranchRead)
    const name = this.name(branchRead)
    const expected = itemsOf(read).map((item) => item.id)
    // Never throws: what the browser's storage refused is a failed outcome,
    // so a page, or a session start, can try again once the storage
    // answers.
    try {
      // The login this judgement is made under: a logout in another tab
      // before it is held leaves nothing held.
      const guard = await this.guard(recording)
      const work = await heldIn(recording.store, name)
      if (!sameIds(work?.items ?? [], expected)) return { outcome: 'changed' }
      const key = await recording.key()
      if (key === undefined) return { outcome: 'failed', message: 'the browser holds no key; log in again' }
      const core = await this.coreOf(branchRead)
      const target = request?.target ?? null
      const side = target === null ? null : sideOn(core, read.files, target, recording.held.certificate)
      const item = await itemOf(core, key, read.files, writes, request, now(), side)
      // Signed outside the lock; held under it only if what is held is
      // still what the judgement was made on.
      const next = await hold(recording.store, guard, name, branchRead.tip.commit, item, expected)
      if (next === null) return { outcome: 'changed' }
      // The judgements already affected stay so: the new one was made on
      // the branch as read now.
      const kept = new Set(next.items.map((held) => held.id))
      this.affected = this.affected.filter((held) => kept.has(held.id))
      this.told({ work: next, affected: this.affected })
      return null
    } catch (error) {
      if (error instanceof LoggedOut) return { outcome: 'failed', message: LOGGED_OUT }
      return { outcome: 'failed', message: error instanceof Error ? error.message : String(error) }
    }
  }

  /**
   * Sends the work held as one commit, on the branch as last read: the
   * items sent are forgotten once they are on GitHub, and what another tab
   * held meanwhile stays held. `moved` when the branch advanced past what
   * was read: nothing was committed, and reading again names the judgements
   * whose target changed.
   */
  async send(): Promise<Sent> {
    // The branch as read when Send was pressed: a reading made meanwhile
    // does not change what is sent, nor onto which tip.
    const read = this.last
    if (this.recording === null || read === null) return { outcome: 'failed', message: 'log in to send' }
    const recording = this.recording
    const name = this.name(read)
    if (this.inFlight.has(name)) return { outcome: 'failed', message: 'this work is being sent already' }
    this.inFlight.add(name)
    try {
      return await this.sending(recording, read, name)
    } finally {
      this.inFlight.delete(name)
    }
  }

  private async sending(recording: Recording, read: BranchRead, name: string): Promise<Sent> {
    let guard: { generation: number; locking?: Locking | undefined }
    let work: HeldWork | undefined
    let marked: HeldWork | undefined | null
    try {
      // Work an earlier sending may have put on GitHub is not sent again.
      const unsettled = await this.settled(read, true)
      if (unsettled !== null) return { outcome: 'failed', message: unsettled }
      guard = await this.guard(recording)
      // What is sent is marked in the same step it is read: no tab can undo
      // it meanwhile; a mark the storage refuses stops the sending.
      marked = await markSending(recording.store, guard, name, this.identity, this.clock())
    } catch (error) {
      if (error instanceof LoggedOut) return { outcome: 'failed', message: LOGGED_OUT_UNDO }
      return { outcome: 'failed', message: error instanceof Error ? error.message : String(error) }
    }
    if (marked === undefined) return { outcome: 'failed', message: 'nothing is held' }
    if (marked === null) return { outcome: 'failed', message: 'this work is being sent from another tab already' }
    work = marked
    const sentIds = work.items.map((item) => item.id)
    // The mark is renewed while the sending runs, so a slow one keeps its
    // items; and the branch is updated only if every item is still held.
    const renewing = setInterval(() => {
      renewSending(recording.store, guard, name, this.identity, this.clock()).catch(() => undefined)
    }, this.renewEvery)
    let sent: Sent
    try {
      const login = guard
      sent = await send(read, work, recording.held.summary.reviewer, this.request, {
        publishing: (update, what) =>
          publishingHeld(recording.store, login, name, sentIds, this.identity, update, what, this.clock),
        // The pull request is opened as the login the sending began under.
        asLogin: (act) => asLoginOf(recording.store, login, act),
        within: this.lockedWithin,
      })
    } finally {
      clearInterval(renewing)
    }
    if (sent.outcome === 'failed' && sent.uncertain === true) {
      // The work may be on GitHub: the mark is left to run out, not ended now.
      return sent
    }
    if (sent.outcome !== 'sent' && sent.outcome !== 'unopened') {
      // Nothing was committed: the work can be undone again.
      await unmarkSending(recording.store, guard, name, this.identity).catch(() => undefined)
      return sent
    }
    // On GitHub now: forgotten, or, when the browser cannot forget them,
    // kept as possibly published, so not sent again, and forgotten at the
    // next reading once GitHub says they are there.
    const ids = work.items.map((item) => item.id)
    const why = (error: unknown) => (error instanceof Error ? error.message : String(error))
    let warning: string | undefined
    try {
      await forgetSent(recording.store, guard, name, ids, this.identity)
    } catch (error) {
      if (error instanceof LoggedOut) return sent
      warning =
        'the browser could not forget the work sent, so it is still listed here; ' +
        `it is on GitHub and is not sent again (${why(error)})`
    }
    if (warning === undefined) {
      try {
        const remaining = await heldIn(recording.store, name)
        // What another tab held meanwhile keeps its known changes.
        const kept = new Set((remaining?.items ?? []).map((held) => held.id))
        this.affected = this.affected.filter((held) => kept.has(held.id))
        this.told({ work: remaining, affected: this.affected })
      } catch (error) {
        warning = `the work sent was forgotten, but what is still held could not be read again (${why(error)})`
      }
    }
    if (warning === undefined) return sent
    return sent.outcome === 'sent' ? { ...sent, warning } : { ...sent, message: `${sent.message}; ${warning}` }
  }

  /**
   * Settles work an earlier sending may have put on GitHub, on the branch
   * `read` is of: forgotten when its commit is there, sendable again when
   * not. `null` when there is none, or it is settled, or a sending is still
   * running — in another tab, or in this one, unless `beforeSending`, asked
   * by the sending about to start; otherwise why it is not settled: GitHub
   * could not say. GitHub is asked under the lock of the login, where every
   * update of a branch is made: no update is pending while it is asked, so a
   * commit it says is not there is not put there after.
   */
  private async settled(read: BranchRead, beforeSending = false): Promise<string | null> {
    if (this.recording === null) return null
    const recording = this.recording
    const name = this.name(read)
    if (!beforeSending && this.inFlight.has(name)) return null
    const work = await heldIn(recording.store, name)
    const published = work?.published
    if (work === undefined || published === undefined) return null
    const why = (error: unknown) => `${MAY_BE_SENT} (${error instanceof Error ? error.message : String(error)})`
    for (let attempt = 1; ; attempt += 1) {
      let token: string | undefined
      try {
        // The token is taken, and renewed, before the lock: renewing takes it too.
        const bound = await this.request.bind?.()
        token = bound?.token
        const asking = bound?.request ?? this.request
        await settle(
          recording.store,
          await this.guard(recording),
          name,
          published,
          // A sending of this source that started meanwhile settles its own.
          async () => (!beforeSending && this.inFlight.has(name) ? undefined : landed(read, published, asking)),
          this.identity,
          this.clock,
        )
        return null
      } catch (error) {
        if (error instanceof LoggedOut) return null
        if (error instanceof Refused && error.status === 401 && attempt === 1 && token !== undefined) {
          await this.request.bind?.(token).catch(() => undefined)
          continue
        }
        return why(error)
      }
    }
  }

  /**
   * Undoes the held item `id`, and every item held after it, and tells the
   * page what is held then at once, whether or not the branch can be read
   * again. Never throws: `null` when it was undone, and otherwise why not,
   * with what is held left as it was.
   */
  async undo(id: string): Promise<string | null> {
    if (this.recording === null || this.last === null) return null
    try {
      const guard = await this.guard(this.recording)
      const next = await undo(this.recording.store, guard, this.name(this.last), id, this.clock())
      const kept = new Set((next?.items ?? []).map((held) => held.id))
      this.affected = this.affected.filter((held) => kept.has(held.id))
      this.told({ work: next, affected: this.affected })
      return null
    } catch (error) {
      if (error instanceof LoggedOut) return LOGGED_OUT_UNDO
      return `nothing was undone: ${error instanceof Error ? error.message : String(error)}`
    }
  }

  /**
   * The name the work for this branch and this user is held under: by the
   * branch, so that a pull request and its branch share it.
   */
  name(read: BranchRead): string {
    return heldName(branchId(read.branch), this.recording?.held.summary.reviewer ?? '')
  }

  /** The last reading, when there was one. */
  lastRead(): BranchRead | null {
    return this.last
  }
}

/** Why nothing was undone: the user logged out, here or in another tab, meanwhile. */
export const LOGGED_OUT_UNDO = 'logged out meanwhile: what was held is gone already'

/** Why nothing was held: the user logged out, here or in another tab, meanwhile. */
export const LOGGED_OUT = 'logged out meanwhile: nothing was held; log in again to record'

/** The items put in a reading, none for the branch alone. */
function itemsOf(read: ProjectRead): readonly HeldItem[] {
  return 'items' in read ? (read as HeldRead).items : []
}

/** Whether `items` are the items `ids` names, in order. */
function sameIds(items: readonly HeldItem[], ids: readonly string[]): boolean {
  return items.length === ids.length && items.every((item, at) => item.id === ids[at])
}

/** The state of a reading: the commit, and the work held on it. */
function stateOf(commit: string, items: readonly HeldItem[]): string {
  return items.length === 0 ? commit : `${commit}+${items.map((item) => item.id).join(',')}`
}

/** The instant of a decision, in whole seconds, as a record spells it. */
function now(): string {
  return new Date().toISOString().replace(/\.\d+Z$/, 'Z')
}
