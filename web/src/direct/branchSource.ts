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
 * content changed are told to the page ({@link HeldState}).
 */

import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'
import { type Core, coreOfVersion } from '../model/core'
import { type ProjectRead, type ProjectSource, restartSession } from '../model/project'
import { type BranchRead, branchId, checkHistory, type Opened, readBranch, type Requesting } from './github'
import {
  affectedOn,
  type HeldItem,
  heldIn,
  heldName,
  type HeldWork,
  hold,
  itemOf,
  overwriting,
  sideOn,
  undo,
  withHeld,
} from './held'
import { accountOfSummary, type Held } from './identity'
import { browserKey } from './key'
import { LoginChanged, type SessionAt } from './store'

/** What the check of one step found on a tip: the things missing, or why it could not be made. */
export type Checked = { missing: string[] } | { unchecked: string }

/** What records, when a user logged in: who, and where the work is held. */
export interface Recording {
  /** The browser's certificate. */
  readonly held: Held
  /**
   * The login the page shows, in the browser's store: its key signs, and the
   * work is held only while it is still the browser's login.
   */
  readonly session: SessionAt
  /** Told when the login is no longer the one the page shows: the page asks for a reload. */
  readonly changed?: () => void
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

  /**
   * The branch as of its tip now, with the work held in the browser put in
   * when someone records.
   */
  async read(signal?: AbortSignal): Promise<BranchRead> {
    const branchRead = await this.readBranch(signal)
    if (this.recording === null) return branchRead
    // A branch nothing names holds no work: the page is the branch alone.
    if (branchRead.branch.headUnknown === true) {
      if (signal?.aborted !== true && branchRead === this.last) this.told({ work: undefined, affected: [] })
      return branchRead
    }
    const work = await heldIn(this.recording.session.store, this.name(branchRead))
    const items = work?.items ?? []
    let affected: HeldItem[] = []
    // Checked whenever an item was decided on another commit than the tip,
    // each by its own: the branch may be back where the first was decided.
    if (items.some((item) => item.base !== branchRead.tip.commit)) {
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
    if (branchRead.branch.headUnknown === true) return { outcome: 'failed', message: HEAD_UNKNOWN }
    const name = this.name(branchRead)
    const expected = itemsOf(read).map((item) => item.id)
    // Never throws: what the browser's storage refused is a failed outcome,
    // so a page, or a session start, can try again once the storage
    // answers.
    try {
      // The login this judgement is made under is the one the page shows: a
      // login or a logout in another tab before it is held leaves nothing held.
      const login = await recording.session.login()
      if (login === null) return { outcome: 'failed', message: 'the browser holds no key; log in again' }
      const key = browserKey(login.key)
      const work = await heldIn(recording.session.store, name)
      if (!sameIds(work?.items ?? [], expected)) return { outcome: 'changed' }
      const core = await this.coreOf(branchRead)
      const target = request?.target ?? null
      const side = target === null ? null : sideOn(core, read.files, target, recording.held.certificate)
      const item = { ...(await itemOf(core, key, read.files, writes, request, now(), side)), base: branchRead.tip.commit }
      // Held, in one write, only if the login is still the one shown and
      // what is held is still what the judgement was made on.
      const next = await hold(recording.session, name, branchRead.tip.commit, item, expected)
      if (next === null) return { outcome: 'changed' }
      // The judgements already affected stay so: the new one was made on
      // the branch as read now.
      const kept = new Set(next.items.map((held) => held.id))
      this.affected = this.affected.filter((held) => kept.has(held.id))
      this.told({ work: next, affected: this.affected })
      return null
    } catch (error) {
      if (error instanceof LoginChanged) {
        recording.changed?.()
        return { outcome: 'failed', message: LOGIN_CHANGED }
      }
      return { outcome: 'failed', message: error instanceof Error ? error.message : String(error) }
    }
  }

  /**
   * Undoes the held item `id`, and every item held after it, and tells the
   * page what is held then at once, whether or not the branch can be read
   * again. Never throws: `null` when it was undone, and otherwise why not,
   * with what is held left as it was.
   */
  async undo(id: string): Promise<string | null> {
    if (this.recording === null) return 'nothing was undone: log in to record'
    if (this.last === null) return 'nothing was undone: the branch has not been read yet'
    if (this.last.branch.headUnknown === true) return `nothing was undone: ${HEAD_UNKNOWN}`
    try {
      const next = await undo(this.recording.session, this.name(this.last), id)
      // What the start of the session placed may be among what was undone:
      // the session starts again at the next reading, and places what is missing.
      restartSession()
      const kept = new Set((next?.items ?? []).map((held) => held.id))
      this.affected = this.affected.filter((held) => kept.has(held.id))
      this.told({ work: next, affected: this.affected })
      return null
    } catch (error) {
      if (error instanceof LoginChanged) {
        this.recording.changed?.()
        return LOGIN_CHANGED_UNDO
      }
      return `nothing was undone: ${error instanceof Error ? error.message : String(error)}`
    }
  }

  /**
   * The name the work for this branch and this account is held under: by the
   * branch, so that a pull request and its branch share it, and by the
   * account of the certificate, not the name it records under.
   */
  name(read: BranchRead): string {
    return heldName(branchId(read.branch), this.recording === null ? '' : accountOfSummary(this.recording.held.summary))
  }

  /** The last reading, when there was one. */
  lastRead(): BranchRead | null {
    return this.last
  }
}

/**
 * Why nothing is recorded on a pull request whose branch GitHub names no
 * repository for: there is no branch to hold the work under, or to send it to.
 */
export const HEAD_UNKNOWN =
  'the repository this pull request is from is not there any more: it can be read here, and nothing can be recorded on it'

/** Why nothing was undone: the login changed in another tab meanwhile. */
export const LOGIN_CHANGED_UNDO = 'the login changed in another tab: nothing was undone; reload the page'

/** Why nothing was held: the login changed in another tab meanwhile. */
export const LOGIN_CHANGED = 'the login changed in another tab: nothing was held; reload the page'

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
