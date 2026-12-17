/**
 * What the Web UI remembers of what the reader did, in the browser's
 * `localStorage`: the nodes expanded on the graph surface and the canvas's
 * viewport, the sidebar's search, what was chosen for the review queue, and
 * the draft comment of a decision.
 *
 * It is view state only. Nothing here is sent to the server, and nothing the
 * server answers depends on it. Every key is scoped by the identifier of the
 * project the page names (`Snapshot.project`), so the state of one project is
 * never restored on another served at the same address. A page that names no
 * project remembers nothing.
 *
 * What is read back is checked against what the page now has: an id the page
 * no longer has is dropped, and a draft is kept only under the view hash it
 * was written for. Storage that cannot be read or written — a private window,
 * a full quota — remembers nothing, and nothing fails.
 */

import type { NodeData } from '../generated/NodeData'
import { DEFAULT_CHOICE, ORDERS, type QueueChoice, STATES } from './queueChoice'

const PREFIX = 'inka'

/** The key `name` has in the project `project`. */
export function rememberedKey(project: string, name: string): string {
  return `${PREFIX}:${project}:${name}`
}

function load(project: string | undefined, name: string): unknown {
  if (project === undefined) return undefined
  try {
    const raw = window.localStorage.getItem(rememberedKey(project, name))
    return raw === null ? undefined : (JSON.parse(raw) as unknown)
  } catch {
    return undefined
  }
}

function store(project: string | undefined, name: string, value: unknown) {
  if (project === undefined) return
  try {
    if (value === undefined) window.localStorage.removeItem(rememberedKey(project, name))
    else window.localStorage.setItem(rememberedKey(project, name), JSON.stringify(value))
  } catch {
    // Remembering is a convenience: storage that refuses is left alone.
  }
}

const EXPANDED = 'graph.expanded'
const VIEWPORT = 'graph.viewport'
const SEARCH = 'search'
const DRAFTS = 'drafts'
const CHOICE = 'queue.choice'

/**
 * The nodes expanded on the graph surface when it was last left, without the
 * ids the page no longer has; `undefined` when nothing is remembered.
 */
export function rememberedExpanded(
  project: string | undefined,
  nodes: ReadonlyMap<string, NodeData>,
): ReadonlySet<string> | undefined {
  const value = load(project, EXPANDED)
  if (!Array.isArray(value)) return undefined
  return new Set(value.filter((id): id is string => typeof id === 'string' && nodes.has(id)))
}

export function rememberExpanded(project: string | undefined, expanded: ReadonlySet<string>) {
  store(project, EXPANDED, [...expanded].sort())
}

/** The pan and zoom of the graph's canvas. */
export interface Viewport {
  readonly x: number
  readonly y: number
  readonly zoom: number
}

export function rememberedViewport(project: string | undefined): Viewport | undefined {
  const value = load(project, VIEWPORT)
  if (typeof value !== 'object' || value === null) return undefined
  const { x, y, zoom } = value as Record<string, unknown>
  const finite = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n)
  return finite(x) && finite(y) && finite(zoom) && zoom > 0 ? { x, y, zoom } : undefined
}

export function rememberViewport(project: string | undefined, viewport: Viewport) {
  store(project, VIEWPORT, { x: viewport.x, y: viewport.y, zoom: viewport.zoom })
}

/** The sidebar's search text, one for both surfaces. */
export function rememberedSearch(project: string | undefined): string {
  const value = load(project, SEARCH)
  return typeof value === 'string' ? value : ''
}

export function rememberSearch(project: string | undefined, search: string) {
  store(project, SEARCH, search === '' ? undefined : search)
}

/**
 * What was chosen for the review queue when it was last changed, with what
 * the page no longer offers dropped: a state or an order of another
 * version, a tag or a namespace no node carries any more.
 */
export function rememberedChoice(
  project: string | undefined,
  offered: { readonly tags: readonly string[]; readonly namespaces: readonly string[] },
): QueueChoice | undefined {
  const value = load(project, CHOICE)
  if (typeof value !== 'object' || value === null) return undefined
  const { states, tags, namespaces, order } = value as Record<string, unknown>
  const strings = (list: unknown, known: readonly string[]) =>
    Array.isArray(list) ? list.filter((item): item is string => typeof item === 'string' && known.includes(item)) : []
  return {
    states: strings(
      states,
      STATES.map((state) => state.name),
    ),
    tags: strings(tags, offered.tags),
    namespaces: strings(namespaces, offered.namespaces),
    order: typeof order === 'string' && ORDERS.some((known) => known.name === order) ? order : DEFAULT_CHOICE.order,
  }
}

export function rememberChoice(project: string | undefined, choice: QueueChoice) {
  store(project, CHOICE, choice)
}

/** A comment being written for a decision on a target, under the view hash it was written for. */
interface Draft {
  readonly hash: string
  readonly comment: string
}

/** A dictionary with no prototype, so that any target id, `__proto__` included, is a key of its own. */
function dictionary(): Record<string, Draft> {
  return Object.create(null) as Record<string, Draft>
}

function drafts(project: string | undefined): Record<string, Draft> {
  const value = load(project, DRAFTS)
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return dictionary()
  const out = dictionary()
  for (const [target, draft] of Object.entries(value as Record<string, unknown>)) {
    if (typeof draft !== 'object' || draft === null) continue
    const { hash, comment } = draft as Record<string, unknown>
    if (typeof hash === 'string' && typeof comment === 'string') out[target] = { hash, comment }
  }
  return out
}

function storeDrafts(project: string | undefined, all: Record<string, Draft>) {
  store(project, DRAFTS, Object.keys(all).length === 0 ? undefined : all)
}

/** The draft comment for a decision on `target` under the view hash `hash`: one written under another is not offered. */
export function rememberedDraft(project: string | undefined, target: string, hash: string): string {
  const draft = drafts(project)[target]
  return draft !== undefined && draft.hash === hash ? draft.comment : ''
}

/** Keeps `comment` as the draft for `target` under `hash`; an empty one is forgotten. */
export function rememberDraft(project: string | undefined, target: string, hash: string, comment: string) {
  const all = drafts(project)
  if (comment === '') {
    if (all[target]?.hash !== hash) return
    delete all[target]
  } else all[target] = { hash, comment }
  storeDrafts(project, all)
}

/** Forgets the draft for `target` under `hash`: a decision on it was recorded. */
export function forgetDraft(project: string | undefined, target: string, hash: string) {
  rememberDraft(project, target, hash, '')
}

/**
 * Forgets every draft whose hash is not the current hash of its target, and
 * those of targets the page no longer has: their content is not what is on
 * screen any more.
 */
export function pruneDrafts(project: string | undefined, nodes: ReadonlyMap<string, NodeData>) {
  const all = drafts(project)
  let changed = false
  for (const [target, draft] of Object.entries(all)) {
    if (nodes.get(target)?.view_hash !== draft.hash) {
      delete all[target]
      changed = true
    }
  }
  if (changed) storeDrafts(project, all)
}
