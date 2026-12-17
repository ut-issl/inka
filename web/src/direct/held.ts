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
 * Sending makes one commit of all of it (#450, `send.ts`). While the work
 * kept under one name is being sent, nothing else in this browser changes
 * it: a sending, an undo and a judgement each run holding the one Web Lock
 * of that name ({@link alone}), and one that finds it held does nothing.
 */

import type { DecisionRequest } from '../generated/DecisionRequest'
import type { NodeData } from '../generated/NodeData'
import type { Page } from '../generated/Page'
import type { Side } from '../generated/Side'
import type { Core } from '../model/core'
import type { BrowserKey } from './key'
import type { SessionAt, Store } from './store'
import { hasWebLocks, NoWebLocks } from './tokens'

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
  /** The commit the branch was at when the item was decided on. */
  readonly base?: string
}

/** The work held for one project and one approver. */
export interface HeldWork {
  /** The commit the first item was decided on. */
  readonly base: string
  readonly items: readonly HeldItem[]
}

/** What the names held work is kept under begin with. */
export const HELD_PREFIX = 'held:'

/**
 * The name held work is kept under: per project — a branch and directory —
 * and account, `<provider>:<account>` as a certificate names it, such as
 * `github:1001`. Not the reviewer's name, which an account can change and
 * another can take.
 */
export function heldName(project: string, account: string): string {
  return `${HELD_PREFIX}${project}:${account}`
}

/**
 * Runs `act` holding the lock `name` when no one holds it, and answers what
 * it did; `null`, running nothing, when someone does.
 */
export type Trying = <T>(name: string, act: () => Promise<T>) => Promise<{ done: T } | null>

/** The browser's Web Locks, asked without waiting; refused with `NoWebLocks` where there are none. */
export const tryWebLock: Trying = <T>(name: string, act: () => Promise<T>) =>
  hasWebLocks()
    ? (navigator.locks.request(name, { ifAvailable: true }, async (lock) =>
        lock === null ? null : { done: await act() },
      ) as Promise<{ done: T } | null>)
    : Promise.reject(new NoWebLocks())

/**
 * Runs `act` as the only thing in this browser that changes the work kept
 * under `name` (S5): holding the Web Lock of that name, which a sending holds
 * from its start to its end, and which the browser releases when the tab that
 * holds it is closed. `null`, running nothing, while another holds it.
 */
export function alone<T>(trying: Trying, name: string, act: () => Promise<T>): Promise<{ done: T } | null> {
  return trying(`inka-${name}`, act)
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
  for (const item of items) putIn(merged, item)
  return merged
}

/** Puts the held `item` into `merged`, which is changed. */
function putIn(merged: Map<string, Uint8Array>, item: HeldItem): void {
  for (const [path, lines] of Object.entries(item.appends)) {
    const before = decoder.decode(merged.get(path) ?? new Uint8Array())
    const separated = before === '' || before.endsWith('\n') ? before : `${before}\n`
    // A Uint8Array of this realm, which the core checks the files against.
    merged.set(path, new Uint8Array(encoder.encode(separated + lines.map((line) => `${line}\n`).join(''))))
  }
  for (const [path, content] of Object.entries(item.files)) merged.set(path, fromBase64(content))
}

/** What the browser names itself in the records made in it. */
export const BROWSER = 'browser'

/**
 * Why nothing is held: the core the project names drafted a record that
 * does not name the browser as where it was made. A core older than
 * recording from the browser ignores that it is told so, and its records
 * would say they were made under `inka serve`.
 */
export const CORE_CANNOT_RECORD =
  "this project's version of inka cannot record from the browser: its records would not say they were made in it"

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
      // Checked before anything is signed: a record is signed as it says it was made.
      for (const line of drafted) {
        if ((JSON.parse(line) as { frontend?: unknown }).frontend !== BROWSER) throw new Error(CORE_CANNOT_RECORD)
      }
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
  // One copy of the tip, which is left as it is, with each item put in once
  // it has been checked: the next is checked on what it was decided on.
  const merged = new Map(tip)
  for (const item of items) {
    if (item.target !== null && item.viewHash !== null) {
      const node = nodeOn(core, merged, item.target, certificate)
      if (node === undefined || node.view_hash !== item.viewHash || node.side !== item.side) affected.push(item)
    }
    putIn(merged, item)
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
  const merged = new Map(tip)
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
    putIn(merged, item)
  }
  return found
}

/** The work held in `store` for `name`, if any. */
export async function heldIn(store: Store, name: string): Promise<HeldWork | undefined> {
  return workOf((await store.kept()).get(name))
}

/** `value` as held work; none when it holds no item. */
function workOf(value: unknown): HeldWork | undefined {
  const work = value as HeldWork | undefined
  return work === undefined || !Array.isArray(work.items) || work.items.length === 0 ? undefined : work
}

/**
 * Keeps `item` after what is held, on `base` when nothing was held yet, if
 * what is held is still `expected`, the items `item` was computed with.
 * Returns `null`, holding nothing, when another tab held or undid work
 * meanwhile: the check and the write are one transaction, so two tabs
 * cannot both hold on what they read.
 *
 * @throws `LoginChanged` when the login is no longer the one `session` shows: nothing is held.
 */
export async function hold(
  session: SessionAt,
  name: string,
  base: string,
  item: HeldItem,
  expected: readonly string[],
): Promise<HeldWork | null> {
  let held: HeldWork | null = null
  await session.keep<HeldWork>(name, (kept) => {
    const work = workOf(kept)
    const now = (work?.items ?? []).map((one) => one.id)
    if (now.length !== expected.length || now.some((id, at) => id !== expected[at])) return kept
    held = { base: work?.base ?? base, items: [...(work?.items ?? []), item] }
    return held
  })
  return held
}

/**
 * Undoes the item `id` and every item held after it, which may rest on it.
 * Returns what is held then.
 *
 * @throws `LoginChanged` when the login is no longer the one `session` shows: nothing is undone.
 */
export async function undo(session: SessionAt, name: string, id: string): Promise<HeldWork | undefined> {
  return workOf(
    await session.keep<HeldWork>(name, (kept) => {
      const work = workOf(kept)
      if (work === undefined) return undefined
      const at = work.items.findIndex((item) => item.id === id)
      if (at < 0) return kept
      return at === 0 ? undefined : { base: work.base, items: work.items.slice(0, at) }
    }),
  )
}

/**
 * Forgets the items `ids`, sent and on the branch, and returns what is held
 * then: the items held since stay held.
 *
 * @throws `LoginChanged` when the login is no longer the one `session` shows: nothing is forgotten.
 */
export async function forget(session: SessionAt, name: string, ids: readonly string[]): Promise<HeldWork | undefined> {
  const sent = new Set(ids)
  return workOf(
    await session.keep<HeldWork>(name, (kept) => {
      const work = workOf(kept)
      if (work === undefined) return kept
      const items = work.items.filter((item) => !sent.has(item.id))
      if (items.length === work.items.length) return kept
      return items.length === 0 ? undefined : { base: work.base, items }
    }),
  )
}

/**
 * The number of items held among `kept`, what a store holds beside the
 * session, for every branch and user: what a logout deletes, wherever the
 * page that held it is.
 */
export function countHeld(kept: ReadonlyMap<string, unknown>): number {
  let count = 0
  for (const [name, value] of kept) {
    if (name.startsWith(HELD_PREFIX)) count += workOf(value)?.items.length ?? 0
  }
  return count
}

/** The number of items held in `store`, for every branch and user. */
export async function heldEverywhere(store: Store): Promise<number> {
  return countHeld(await store.kept())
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
