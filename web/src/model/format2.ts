/**
 * The words of a review of format 2, as `inka review` words them.
 *
 * What a node takes as a judgement, whether a hold is in force on it and
 * every other thing that carries meaning arrive from the server; this only
 * names them. The names of the operations and of the states are those of
 * `web-ui.md` (Words, Node status), so that a reviewer who knows the terminal
 * recognises them here.
 *
 * A project of format 1 has none of this: its page carries no side, and its
 * screens keep the words they always had.
 */

import type { BlameReason } from '../generated/BlameReason'
import type { FailingHold } from '../generated/FailingHold'
import type { HoldData } from '../generated/HoldData'
import type { NodeData } from '../generated/NodeData'
import type { Situation } from '../generated/Situation'
import type { Snapshot } from '../generated/Snapshot'
import type { Status } from '../generated/Status'

/** Whether `node` is of a project of format 2: only such a page gives a node its side. */
export function isFormat2(node: NodeData): boolean {
  return node.side !== undefined
}

/** Whether the page is of a project of format 2. */
export function isFormat2Page(snapshot: Snapshot): boolean {
  return snapshot.nodes.some(isFormat2)
}

/** A judgement a node takes, by what it is recorded as. */
export type Judgement = 'accept' | 'resolved' | 'hold' | 'not_resolved' | 'abstain' | 'dismiss'

/** The judgements of each situation, in the order they are offered (`web-ui.md`, Words). */
export const JUDGEMENTS: Readonly<Record<Situation, readonly Judgement[]>> = {
  pro: ['accept', 'hold', 'abstain'],
  con_without_shape: ['hold', 'abstain'],
  con_with_shape: ['resolved', 'not_resolved', 'abstain'],
  // A bind whose evidence is not there takes nothing that agrees to it; a
  // counterclaim of that kind can be dismissed.
  pro_without_evidence: ['hold', 'abstain'],
  con_without_evidence: ['hold', 'abstain', 'dismiss'],
}

/** The name of a judgement, as it is offered. */
export function judgementName(judgement: Judgement): string {
  switch (judgement) {
    case 'accept':
      return 'Accept'
    case 'resolved':
      return 'Mark resolved'
    case 'hold':
      return 'Place hold'
    case 'not_resolved':
      return 'Not resolved'
    case 'abstain':
      return 'Abstain'
    case 'dismiss':
      return 'Dismiss'
  }
}

/** Whether a judgement must say why: a hold and a dismissal always do. */
export function needsReason(judgement: Judgement): boolean {
  return judgement === 'hold' || judgement === 'not_resolved' || judgement === 'dismiss'
}

/**
 * The state of a bind whose evidence is not there, said beside its status
 * in its heading: it takes a hold, an abstain and, on the con side, a
 * dismissal, and no accept or resolved.
 */
export const EVIDENCE_NOT_THERE = 'Evidence not there'

/** Whether a judgement is an approval, which waits for every hold on the node to be released. */
export function isApproval(judgement: Judgement): boolean {
  return judgement === 'accept' || judgement === 'resolved'
}

/**
 * The status of a node by the names of `web-ui.md`, every one that applies:
 * a node on hold, one whose approvals are of an earlier text, and one that
 * fails through any other cause of its own, in that order. A defeater that
 * stands is named so first, then the causes of its own it stands for.
 */
export function statusName(status: Status): string {
  switch (status.state) {
    case 'established':
      return 'Established'
    case 'unestablished':
      return 'Not established'
    case 'defeater_resolved':
      return 'Defeater resolved'
    case 'defeater_standing':
      return ['Defeater standing', ...causeNames(status.reasons, false)].join(' · ')
    case 'blamed':
      return causeNames(status.reasons, true).join(' · ')
  }
}

/** The states the causes of a node's own name, each once, in the order of `web-ui.md`. */
function causeNames(reasons: readonly BlameReason[], others: boolean): string[] {
  const names: string[] = []
  if (reasons.some((reason) => reason.cause === 'on_hold')) names.push('On hold')
  if (reasons.some((reason) => reason.cause === 'stale_approval')) names.push('Changed since accepted')
  if (others && reasons.some((reason) => reason.cause !== 'on_hold' && reason.cause !== 'stale_approval')) {
    names.push('Not established')
  }
  return names
}

/** `<kind>:<id>` of a node, as a record names it. */
export function targetOf(node: NodeData): string {
  return `${node.mode}:${node.id}`
}

/**
 * What a hold that fails the overall result is called: one whose own node is
 * gone has no target; one still in force somewhere fails for a branch it lost.
 */
export function failingHoldName(hold: FailingHold): string {
  return hold.without_target ? 'Hold without a target' : 'Hold that fails the overall result'
}

/** Who placed a hold, on what, and why. */
export function holdLine(hold: HoldData | FailingHold): string {
  return `by ${hold.approver} on ${hold.target}: ${hold.comment}`
}

/** Who holds what is left on a node, each once, in the order the holds were recorded. */
function holders(holds: readonly HoldData[]): string {
  const by: string[] = []
  for (const hold of holds) if (!by.includes(hold.approver)) by.push(hold.approver)
  return by.join(', ')
}

/**
 * What a release of a hold on a defeater that stands leaves on it, as
 * `inka review` says it after the release: how many holds remain and whose,
 * or that none does and the defeater can be removed. `null` for a node that
 * is no defeater standing.
 */
export function remainingHolds(node: NodeData): string | null {
  if (node.status.state !== 'defeater_standing') return null
  const holds = node.holds ?? []
  const target = targetOf(node)
  switch (holds.length) {
    case 0:
      return `no hold remains on ${target}: it can be removed`
    case 1:
      return `1 hold remains on ${target}: by ${holders(holds)}`
    default:
      return `${holds.length} holds remain on ${target}: by ${holders(holds)}`
  }
}

/**
 * The same, said before the release of `hold`: what it would leave.
 */
export function remainingAfter(node: NodeData, hold: HoldData): string | null {
  if (node.status.state !== 'defeater_standing') return null
  const others = (node.holds ?? []).filter((other) => other.id !== hold.id)
  const target = targetOf(node)
  switch (others.length) {
    case 0:
      return `released, no hold would remain on ${target}: it could be removed`
    case 1:
      return `released, 1 hold would remain on ${target}: by ${holders(others)}`
    default:
      return `released, ${others.length} holds would remain on ${target}: by ${holders(others)}`
  }
}
