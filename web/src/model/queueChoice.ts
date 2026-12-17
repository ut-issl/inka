/**
 * What the viewer chose for the review queue: filters by review state, tag
 * and namespace, and an order. The choice is all the front end holds: it is
 * sent with the request for the page, and the core narrows and orders the
 * queue (`queue::QueueChoice` in Rust). Nothing here filters or orders a
 * target.
 */

import type { ReviewGroup } from '../generated/ReviewGroup'
import type { Snapshot } from '../generated/Snapshot'
import { groupHeading } from './wording'

export interface QueueChoice {
  /** The states chosen, as a request spells them; none admits every state. */
  readonly states: readonly string[]
  /** The tags chosen, without `#`. */
  readonly tags: readonly string[]
  /** The namespaces chosen; `::` is the root. */
  readonly namespaces: readonly string[]
  /** The order chosen. */
  readonly order: string
}

export const DEFAULT_CHOICE: QueueChoice = { states: [], tags: [], namespaces: [], order: 'leaves-up' }

/** The states a choice can name, with the heading the queue lists them under. */
export const STATES: ReadonlyArray<{ readonly name: string; readonly label: string }> = (
  [
    ['not-accepted', 'not_accepted'],
    ['changed', 'changed_since_accepted'],
    ['accepted-by-others', 'accepted_by_others'],
    ['on-hold', 'on_hold'],
    ['blocked', 'blocked'],
  ] as const satisfies ReadonlyArray<readonly [string, ReviewGroup]>
).map(([name, group]) => ({ name, label: groupHeading(group) }))

/** The orders a choice can name, the default first. */
export const ORDERS: ReadonlyArray<{ readonly name: string; readonly label: string }> = [
  { name: 'leaves-up', label: 'From the leaves up' },
  { name: 'roots-down', label: 'From the roots down' },
  { name: 'file', label: 'By file' },
  { name: 'id', label: 'By id' },
]

/** Whether two choices choose the same. */
export function sameChoice(a: QueueChoice, b: QueueChoice): boolean {
  const same = (x: readonly string[], y: readonly string[]) => x.length === y.length && x.every((v, i) => v === y[i])
  return same(a.states, b.states) && same(a.tags, b.tags) && same(a.namespaces, b.namespaces) && a.order === b.order
}

/** Whether a choice filters anything; the order alone does not. */
export function filters(choice: QueueChoice): boolean {
  return choice.states.length > 0 || choice.tags.length > 0 || choice.namespaces.length > 0
}

/** The address of the page for `choice`: `base` itself for the default one. */
export function pageUrl(base: string, choice: QueueChoice): string {
  const query = new URLSearchParams()
  if (choice.states.length > 0) query.set('state', choice.states.join(','))
  if (choice.tags.length > 0) query.set('tag', choice.tags.join(','))
  if (choice.namespaces.length > 0) query.set('namespace', choice.namespaces.join(','))
  if (choice.order !== DEFAULT_CHOICE.order) query.set('order', choice.order)
  const text = query.toString()
  return text === '' ? base : `${base}?${text}`
}

/**
 * The tags and the namespaces the page's nodes carry, each once, as the
 * values a control offers to choose from. Which targets a value admits is
 * the core's to say; this only names what can be chosen.
 */
export function offered(snapshot: Snapshot): { readonly tags: readonly string[]; readonly namespaces: readonly string[] } {
  const tags = new Set<string>()
  const namespaces = new Set<string>()
  for (const node of snapshot.nodes) {
    for (const tag of node.tags) tags.add(tag)
    namespaces.add(node.namespace === '' ? '::' : node.namespace)
  }
  const names = (values: Set<string>) => [...values].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))
  return { tags: names(tags), namespaces: names(namespaces) }
}
