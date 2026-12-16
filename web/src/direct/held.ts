/**
 * The work the application opened directly holds in the browser until it is
 * sent: what each decision and each start of a session wrote, signed with the
 * browser's key, kept in the browser's storage per project and approver.
 *
 * - A record file is held as the lines a decision appended to it, signed: the
 *   core drafts them with the certificate and no signature, and the key fills
 *   the signature in ({@link Core.recordToSign}, {@link Core.recordWithSignature}).
 * - Every other file a decision wrote — a stored local view, the argument
 *   file a raise wrote a defeater into — is held whole, with the digest of
 *   what the file held when it was decided on.
 * - The page is computed on the branch with the held work put in
 *   ({@link withHeld}): a target judged leaves the queue, and the records
 *   are in the browser, not on the branch.
 * - An item can be undone before it is sent. The items held after it may
 *   rest on it — a judgement of a defeater a raise wrote — so they are
 *   undone with it.
 *
 * Sending makes one commit of all of it (#450, `send.ts`).
 */

import type { DecisionRequest } from '../generated/DecisionRequest'
import type { NodeData } from '../generated/NodeData'
import type { Page } from '../generated/Page'
import type { Side } from '../generated/Side'
import type { Core } from '../model/core'
import type { BrowserKey } from './key'
import type { Publication } from './send'
import { HELD_PREFIX, IDENTITY_LOCK, type Store, stillLoggedIn } from './store'
import { type Locking, webLocks } from './tokens'

/** One decision, or one start of a session, as it is held. */
export interface HeldItem {
  /** Names the item, to undo it by. */
  readonly id: string
  /** When it was held, as a record spells an instant. */
  readonly made: string
  /** A decision on the page, or the holds a session placed as it started. */
  readonly what: 'decision' | 'start'
  /** The node the decision was on, when it was on one. */
  readonly target: string | null
  /** The view hash of `target` that was on screen. */
  readonly viewHash: string | null
  /**
   * The side `target` was on when it was decided on: the view hash does not
   * cover it, and a node moved from one side to the other is judged anew.
   */
  readonly side: Side | null
  /** The decision's label, as the page names it: `accept`, `hold`, `raise`, … */
  readonly label: string
  /** By record file, the signed lines appended to it. */
  readonly appends: Record<string, string[]>
  /** By path, every other file written, whole, in base64. */
  readonly files: Record<string, string>
  /** By path of `files`, the digest of what the file held when decided on; `null` when it was not there. */
  readonly basis: Record<string, string | null>
}

/** The work held for one project and one approver. */
export interface HeldWork {
  /** The commit the first item was decided on. */
  readonly base: string
  readonly items: readonly HeldItem[]
  /**
   * The items a sending in some tab is sending, and until when (milliseconds
   * since the epoch) that holds: they cannot be undone meanwhile. A mark past
   * its time is of a sending that never finished, and no longer holds.
   */
  readonly sending?: { readonly ids: readonly string[]; readonly until: number; readonly by: string }
  /**
   * The items a sending of `by` may have put on GitHub: kept before its
   * update of a branch, and dropped once that is known not to have been
   * made, or with the items once they are forgotten. Until then they are
   * neither sent again nor undone, also after a reload: whether they are on
   * GitHub is asked of GitHub first ({@link settle}).
   */
  readonly published?: Publication & { readonly ids: readonly string[]; readonly by: string }
}

/** How long a sending holds its items against undoing, in milliseconds. */
export const SENDING_FOR = 120_000

/** The ids a sending holds against undoing at `now`, but one of `except`'s own. */
function sendingAt(work: HeldWork, now: number, except?: string): Set<string> {
  const mark = work.sending
  return new Set(mark !== undefined && mark.until > now && mark.by !== except ? mark.ids : [])
}

/** Why an item cannot be undone: it, or an item held after it, is being sent. */
export const BEING_SENT = 'it is being sent; wait for the sending to finish'

/**
 * Why a sending published nothing: its claim on the work ran out before the
 * branch was to be moved, so another tab may be sending it, or may send it.
 */
export const CLAIM_LOST =
  "the sending's claim on the work ran out before it was published, so nothing was published; send again"

/** Why a sending published nothing: what another sending may have published is not yet settled. */
export const OTHERS_PUBLICATION =
  'another sending may have put this work on GitHub, and that is not settled yet; nothing was published'

/** Why held work is not sent, nor an item undone: an earlier sending may have put it on GitHub. */
export const MAY_BE_SENT =
  'an earlier sending may have put it on GitHub, and that could not be checked yet; read the branch again'

/** The name held work is kept under: per project — a branch and directory — and approver. */
export function heldName(project: string, approver: string): string {
  return `${HELD_PREFIX}${project}:${approver}`
}

/** A record file of the store, not a stored view. */
export function isRecordFile(path: string): boolean {
  return path.startsWith('records/') && !path.startsWith('records/views/') && path.endsWith('.jsonl')
}

const encoder = new TextEncoder()
const decoder = new TextDecoder()

/** `files` with the held `items` put in, in the order they were held. */
export function withHeld(files: Map<string, Uint8Array>, items: readonly HeldItem[]): Map<string, Uint8Array> {
  const merged = new Map(files)
  for (const item of items) {
    for (const [path, lines] of Object.entries(item.appends)) {
      const before = decoder.decode(merged.get(path) ?? new Uint8Array())
      const separated = before === '' || before.endsWith('\n') ? before : `${before}\n`
      // A Uint8Array of this realm, which the core checks the files against.
      merged.set(path, new Uint8Array(encoder.encode(separated + lines.map((line) => `${line}\n`).join(''))))
    }
    for (const [path, content] of Object.entries(item.files)) merged.set(path, fromBase64(content))
  }
  return merged
}

/** What a decision named and on what, for the list of what is held. */
export function labelOf(request: DecisionRequest | undefined): string {
  if (request === undefined) return 'start of the session'
  return request.decision.label
}

/**
 * The item that keeps `writes`, the files the core wrote on `read` (the
 * branch with the work held before put in): the lines appended to record
 * files, signed by `key`, and every other file whole.
 *
 * @throws An `Error` when a record file was not only appended to.
 */
export async function itemOf(
  core: Core,
  key: BrowserKey,
  read: Map<string, Uint8Array>,
  writes: Map<string, Uint8Array>,
  request: DecisionRequest | undefined,
  made: string,
  side: Side | null = null,
): Promise<HeldItem> {
  const appends: Record<string, string[]> = {}
  const files: Record<string, string> = {}
  const basis: Record<string, string | null> = {}
  for (const [path, content] of writes) {
    if (isRecordFile(path)) {
      const before = decoder.decode(read.get(path) ?? new Uint8Array())
      const after = decoder.decode(content)
      if (!after.startsWith(before)) throw new Error(`the decision rewrote \`${path}\``)
      const drafted = after.slice(before.length).split('\n').filter((line) => line !== '')
      const signed: string[] = []
      for (const line of drafted) {
        signed.push(core.recordWithSignature(line, await key.sign(core.recordToSign(line))))
      }
      appends[path] = signed
    } else {
      files[path] = toBase64(content)
      const was = read.get(path)
      basis[path] = was === undefined ? null : await digest(was)
    }
  }
  return {
    id: randomId(),
    made,
    what: request === undefined ? 'start' : 'decision',
    target: request?.target ?? null,
    viewHash: request?.view_hash ?? null,
    side,
    label: labelOf(request),
    appends,
    files,
    basis,
  }
}

/**
 * The held judgements whose target's content, or side, changed on `tip`, the files of
 * a commit the branch moved to: each item is checked on the tip with the
 * items before it put in, as it was decided on the branch with them. A
 * judgement whose target is gone is among them.
 */
export function affectedOn(
  core: Core,
  tip: Map<string, Uint8Array>,
  items: readonly HeldItem[],
  certificate: string,
): HeldItem[] {
  const affected: HeldItem[] = []
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index] as HeldItem
    if (item.target === null || item.viewHash === null) continue
    const node = nodeOn(core, withHeld(tip, items.slice(0, index)), item.target, certificate)
    if (node === undefined || node.view_hash !== item.viewHash || node.side !== item.side) affected.push(item)
  }
  return affected
}

/** The node `target` of the page computed on `files`, when it is there. */
function nodeOn(
  core: Core,
  files: Map<string, Uint8Array>,
  target: string,
  certificate: string,
): NodeData | undefined {
  const page = JSON.parse(core.page(files, undefined, certificate)) as Page
  return page.kind === 'argument' ? page.nodes.find((candidate) => candidate.id === target) : undefined
}

/** The side `target` is on in the page computed on `files`; `null` when it is on neither or not there. */
export function sideOn(core: Core, files: Map<string, Uint8Array>, target: string, certificate: string): Side | null {
  return nodeOn(core, files, target, certificate)?.side ?? null
}

/**
 * Of `items`, those whose whole files were changed on the branch since they
 * were decided: a stored view or an argument file the tip holds otherwise
 * than the item's basis. Sending them would overwrite what someone else
 * committed, so they are among the affected.
 */
export async function overwriting(tip: Map<string, Uint8Array>, items: readonly HeldItem[]): Promise<HeldItem[]> {
  const found: HeldItem[] = []
  let merged = new Map(tip)
  for (const item of items) {
    for (const [path, was] of Object.entries(item.basis)) {
      const now = merged.get(path)
      const nowDigest = now === undefined ? null : await digest(now)
      // A stored view is named by its content: the same name holds the same view.
      if (nowDigest !== was && !path.startsWith('records/views/')) {
        found.push(item)
        break
      }
    }
    merged = withHeld(merged, [item])
  }
  return found
}

/** The work held in `store` for `name`, if any. */
export async function heldIn(store: Store, name: string): Promise<HeldWork | undefined> {
  const work = await store.get<HeldWork>(name)
  return work === undefined || work.items.length === 0 ? undefined : work
}

/**
 * The login a write of held work belongs to: the generation it started under,
 * and how to hold the lock of the login. A write runs under that lock and
 * writes nothing when a logout came since: it throws `LoggedOut`, and the
 * logout, which clears held work under the same lock, is not undone.
 */
export interface HeldGuard {
  readonly generation: number
  readonly locking?: Locking | undefined
}

/** Runs `write` under the lock of the login, if the login is still `guard`'s. */
function guarded<T>(store: Store, guard: HeldGuard, write: () => Promise<T>): Promise<T> {
  return (guard.locking ?? webLocks)(IDENTITY_LOCK, async () => {
    await stillLoggedIn(store, guard.generation)
    return write()
  })
}

/**
 * Keeps `item` after what is held, on `base` when nothing was held yet, if
 * what is held is still `expected`, the items `item` was computed with.
 * Returns `null`, holding nothing, when another tab held or undid work
 * meanwhile: the check and the write are one step under the lock, so two
 * tabs cannot both hold on what they read.
 */
export function hold(
  store: Store,
  guard: HeldGuard,
  name: string,
  base: string,
  item: HeldItem,
  expected: readonly string[],
): Promise<HeldWork | null> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    const now = (work?.items ?? []).map((held) => held.id)
    if (now.length !== expected.length || now.some((id, at) => id !== expected[at])) return null
    // A sending's mark stays on what it is sending.
    const next: HeldWork = { ...work, base: work?.base ?? base, items: [...(work?.items ?? []), item] }
    await store.put(name, next)
    return next
  })
}

/**
 * Undoes the item `id` and every item held after it, which may rest on it.
 * Returns what is held then.
 */
export function undo(
  store: Store,
  guard: HeldGuard,
  name: string,
  id: string,
  now: number = Date.now(),
): Promise<HeldWork | undefined> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work === undefined) return undefined
    const at = work.items.findIndex((item) => item.id === id)
    if (at < 0) return work
    // What a sending is sending stays: undoing it would not take it back from GitHub.
    const sending = sendingAt(work, now)
    if (work.items.slice(at).some((item) => sending.has(item.id))) throw new Error(BEING_SENT)
    const published = new Set(work.published?.ids ?? [])
    if (work.items.slice(at).some((item) => published.has(item.id))) throw new Error(MAY_BE_SENT)
    const items = work.items.slice(0, at)
    if (items.length === 0) {
      await store.delete(name)
      return undefined
    }
    const next: HeldWork = { ...work, items }
    await store.put(name, next)
    return next
  })
}

/**
 * Marks what is held for `name` as being sent by `by`, until `now` +
 * {@link SENDING_FOR}, and returns it: the work the sending sends, read in
 * the same step. `null` when a sending of another source holds it already;
 * `by`'s own earlier mark does not stop it.
 *
 * @throws An `Error` when an earlier sending may have put the work on GitHub
 *   ({@link HeldWork.published}), or when the storage refuses the mark: a
 *   sending starts only once its mark is kept, so that no undo can take what
 *   it may publish.
 */
export function markSending(
  store: Store,
  guard: HeldGuard,
  name: string,
  by: string,
  now: number = Date.now(),
): Promise<HeldWork | undefined | null> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work === undefined) return undefined
    if (sendingAt(work, now, by).size > 0) return null
    if (work.published !== undefined) throw new Error(MAY_BE_SENT)
    const next: HeldWork = {
      ...work,
      sending: { ids: work.items.map((item) => item.id), until: now + SENDING_FOR, by },
    }
    await store.put(name, next)
    return next
  })
}

/**
 * Extends `by`'s mark on what is held for `name` to `now` + {@link SENDING_FOR}:
 * a sending renews it while it runs, so a slow sending keeps its items for
 * its whole life, and an abandoned one, which renews nothing, lets them go.
 * Does nothing when the mark is no longer `by`'s, or has run out: a mark that
 * ran out is not taken back, since another tab may have acted on its end.
 */
export function renewSending(
  store: Store,
  guard: HeldGuard,
  name: string,
  by: string,
  now: number = Date.now(),
): Promise<void> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work?.sending === undefined || work.sending.by !== by || work.sending.until <= now) return
    await store.put(name, { ...work, sending: { ...work.sending, until: now + SENDING_FOR } })
  })
}

/**
 * Runs `update`, the update of a branch that publishes the items `ids` as
 * `what`, under the lock of the login, if every one of them is still held:
 * `null`, running nothing, when one was undone meanwhile. An undo takes the
 * same lock, so none can come between the check and the update. The update
 * runs only while `by`'s mark of a sending is on the work at `now`: a sending
 * whose mark ran out — another tab may have taken the work since — publishes
 * nothing, and neither does one that finds what another sending may have
 * published. What the update may publish is kept first
 * ({@link HeldWork.published}): `by`'s own record of an earlier attempt of
 * the same sending, refused, is replaced.
 *
 * @throws An `Error`, running nothing, when the mark is no longer `by`'s
 *   ({@link CLAIM_LOST}), when another sending's publication is kept
 *   ({@link OTHERS_PUBLICATION}), or when the storage refuses to keep it.
 */
export function publishingHeld<T>(
  store: Store,
  guard: HeldGuard,
  name: string,
  ids: readonly string[],
  by: string,
  update: () => Promise<T>,
  what: Publication,
  now: () => number = Date.now,
): Promise<{ readonly done: T } | null> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    const held = new Set((work?.items ?? []).map((item) => item.id))
    if (work === undefined || ids.some((id) => !held.has(id))) return null
    if (work.sending === undefined || work.sending.by !== by || work.sending.until <= now()) {
      throw new Error(CLAIM_LOST)
    }
    if (work.published !== undefined && work.published.by !== by) throw new Error(OTHERS_PUBLICATION)
    try {
      await store.put(name, { ...work, published: { ...what, ids, by } })
    } catch (error) {
      throw new Error(
        `the browser could not keep what it was about to publish, so nothing was published (${
          error instanceof Error ? error.message : String(error)
        })`,
      )
    }
    return { done: await update() }
  })
}

/**
 * Ends `by`'s mark of a sending on what is held for `name`, and what it kept
 * it might publish, once nothing was published: the items can be undone and
 * sent again. A mark another sending took since `by`'s ran out stays: its
 * items are still being sent.
 */
export function unmarkSending(store: Store, guard: HeldGuard, name: string, by: string): Promise<void> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work === undefined) return
    const { sending, published, ...rest } = work
    const own = (mark: { by: string } | undefined) => mark !== undefined && mark.by === by
    if (!own(sending) && !own(published)) return
    await store.put(name, {
      ...rest,
      ...(sending === undefined || own(sending) ? {} : { sending }),
      ...(published === undefined || own(published) ? {} : { published }),
    })
  })
}

/**
 * Settles what an earlier sending kept it might publish, `published`, by
 * asking GitHub whether its commit landed — `landed`, run under the lock of
 * the login, so no update of a branch, which runs under it too, is pending
 * while GitHub is asked: the items it published are forgotten, and otherwise
 * they can be undone and sent again. `landed` gives `undefined` to leave it
 * for a later reading. Does nothing, asking nothing, when what is kept is no
 * longer `published`, or while a sending of a source other than `by`, the
 * one settling, holds its mark on the work at `now()`, read under the lock:
 * that sending may still publish, and settles its own.
 *
 * @throws What `landed` throws, settling nothing: GitHub could not say.
 */
export function settle(
  store: Store,
  guard: HeldGuard,
  name: string,
  published: NonNullable<HeldWork['published']>,
  landed: () => Promise<boolean | undefined>,
  by: string,
  now: () => number = Date.now,
): Promise<HeldWork | undefined> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work === undefined) return undefined
    if (sendingAt(work, now(), by).size > 0) return work
    const kept = work.published
    if (kept === undefined || kept.commit !== published.commit || kept.by !== published.by) return work
    const there = await landed()
    if (there === undefined) return work
    const { published: _settled, ...rest } = work
    const sent = new Set(there ? kept.ids : [])
    const items = rest.items.filter((item) => !sent.has(item.id))
    if (items.length === 0) {
      await store.delete(name)
      return undefined
    }
    const next: HeldWork = { ...rest, items }
    await store.put(name, next)
    return next
  })
}

/**
 * Runs `act` under the lock of the login, if the login is still `guard`'s:
 * `LoggedOut`, running nothing, when it has ended.
 */
export function asLoginOf<T>(store: Store, guard: HeldGuard, act: () => Promise<T>): Promise<T> {
  return guarded(store, guard, act)
}

/**
 * The number of items held in `store`, for every branch and user: what a
 * logout deletes, wherever the page that held it is.
 */
export async function heldEverywhere(store: Store): Promise<number> {
  let count = 0
  for (const name of await store.names()) {
    if (!name.startsWith(HELD_PREFIX)) continue
    count += (await store.get<HeldWork>(name))?.items.length ?? 0
  }
  return count
}

/** Forgets what is held for `name`: once it is given up. */
export function forget(store: Store, guard: HeldGuard, name: string): Promise<void> {
  return guarded(store, guard, () => store.delete(name))
}

/**
 * Forgets the items `ids` held for `name`, once `by`'s sending sent them:
 * what another tab held while they were being sent stays held, and so does
 * the mark of another sending that took the rest since `by`'s ran out.
 */
export function forgetSent(
  store: Store,
  guard: HeldGuard,
  name: string,
  ids: readonly string[],
  by: string,
): Promise<void> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work === undefined) return
    const sent = new Set(ids)
    const items = work.items.filter((item) => !sent.has(item.id))
    if (items.length === 0) {
      await store.delete(name)
      return
    }
    // Forgetting ends `by`'s own marks, not another sending's.
    const { sending, published, ...rest } = work
    await store.put(name, {
      ...rest,
      items,
      ...(sending === undefined || sending.by === by ? {} : { sending }),
      ...(published === undefined || published.by === by ? {} : { published }),
    })
  })
}

/** Keeps held work on `base` as it is: after the branch moved and the page read it again. */
export function rebase(store: Store, guard: HeldGuard, name: string, base: string): Promise<void> {
  return guarded(store, guard, async () => {
    const work = await heldIn(store, name)
    if (work !== undefined && work.base !== base) await store.put(name, { ...work, base })
  })
}

/** The SHA-256 of `bytes`, in hexadecimal. */
export async function digest(bytes: Uint8Array): Promise<string> {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', new Uint8Array(bytes)))
  return [...hash].map((byte) => byte.toString(16).padStart(2, '0')).join('')
}

function randomId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(12))
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('')
}

export function fromBase64(text: string): Uint8Array {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

export function toBase64(bytes: Uint8Array): string {
  let binary = ''
  for (let start = 0; start < bytes.length; start += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000))
  }
  return btoa(binary)
}
