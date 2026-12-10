/**
 * Which nodes the graph shows, given what the viewer has expanded.
 *
 * This is view state, not meaning: the nodes, their children and the roots
 * arrive from the server, and the only thing decided here is which of them
 * are on screen. One rule decides it — a node is visible exactly when it is a
 * root or a child of an expanded, visible node — so the answer depends on the
 * set of expanded nodes alone, never on the order they were expanded in.
 */

import type { NodeData } from '../generated/NodeData'
import type { Snapshot } from '../generated/Snapshot'

type Nodes = ReadonlyMap<string, NodeData>

/**
 * Where the drawing starts: the objectives the argument rests on, then the
 * topmost of the nodes no objective reaches. Every node lies below one.
 */
export function graphRoots(snapshot: Pick<Snapshot, 'roots' | 'unreachable_roots'>): string[] {
  return [...snapshot.roots, ...snapshot.unreachable_roots]
}

/** The visible nodes, parents before children, each once. */
export function visibleNodes(nodes: Nodes, roots: readonly string[], expanded: ReadonlySet<string>): string[] {
  const visible = new Set<string>()
  const pending = [...roots]
  for (let next = pending.shift(); next !== undefined; next = pending.shift()) {
    const node = nodes.get(next)
    if (!node || visible.has(next)) continue
    visible.add(next)
    if (expanded.has(next)) pending.push(...node.children)
  }
  return [...visible]
}

/** One edge of the drawing: from a visible, expanded node to a visible node it lists. */
export interface VisibleEdge {
  readonly source: string
  readonly target: string
  /** Whether the entry that lists the target carries a comment. */
  readonly commented: boolean
  /** Whether the target is listed under the source's `defeaters:`: it argues against the source. */
  readonly defeater: boolean
}

/**
 * The edges between the visible nodes: one from each expanded node to each
 * visible node it lists, in the order it lists them.
 *
 * What a node lists is its `children`, the same list {@link visibleNodes}
 * walks, so a card that is shown because a node lists it always has the edge
 * that says so. A node's local view is read here for one thing: whether the
 * entry for a child, in its supporters or in its defeaters, carries a comment.
 */
export function visibleEdges(nodes: Nodes, visible: readonly string[], expanded: ReadonlySet<string>): VisibleEdge[] {
  const shown = new Set(visible)
  return visible.flatMap((id) => {
    const node = nodes.get(id)
    if (!node || !expanded.has(id)) return []
    const entries = [...(node.local.children?.entries ?? []), ...(node.local.defeaters?.entries ?? [])]
    const commented = new Set(entries.filter((entry) => entry.comment !== null).map((entry) => entry.id))
    const defeaters = new Set((node.local.defeaters?.entries ?? []).map((entry) => entry.id))
    return node.children
      .filter((child) => shown.has(child))
      .map((child) => ({ source: id, target: child, commented: commented.has(child), defeater: defeaters.has(child) }))
  })
}

/**
 * The nodes hung as defeaters: those some node lists under its `defeaters:`.
 * A node hung as a defeater is drawn apart from a supporting one.
 */
export function hungAsDefeaters(nodes: Nodes): Set<string> {
  return new Set([...nodes.values()].flatMap((node) => (node.local.defeaters?.entries ?? []).map((entry) => entry.id)))
}

/** Every node that has children: the set that shows the whole graph. */
export function allExpanded(nodes: Nodes): Set<string> {
  return new Set([...nodes.values()].filter((node) => node.children.length > 0).map((node) => node.id))
}

/**
 * The expanded set that also shows `id`: every node on one path from a root
 * down to its parent is expanded, and nothing already open is closed. The
 * path climbs through each node's first parent, so the same node is always
 * revealed the same way.
 */
export function revealing(nodes: Nodes, expanded: ReadonlySet<string>, id: string): Set<string> {
  const opened = new Set(expanded)
  const seen = new Set<string>()
  let current = nodes.get(id)
  while (current && !seen.has(current.id)) {
    seen.add(current.id)
    const parent = current.parents[0]
    if (parent === undefined) break
    opened.add(parent)
    current = nodes.get(parent)
  }
  return opened
}

/** `expanded` with `id` flipped. */
export function toggled(expanded: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(expanded)
  if (!next.delete(id)) next.add(id)
  return next
}
