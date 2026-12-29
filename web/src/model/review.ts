/**
 * The words of a review, as `inka review` words them.
 *
 * What a node takes as a judgement, whether a hold is in force on it and
 * every other thing that carries meaning arrive from the server; this only
 * names them. The names of the operations and of the states are those of
 * `web-ui.md` (Words, Node status), so that a reviewer who knows the terminal
 * recognises them here.
 */

import type { BlameReason } from '../generated/BlameReason'
import type { FailingHold } from '../generated/FailingHold'
import type { HoldData } from '../generated/HoldData'
import type { NodeData } from '../generated/NodeData'
import type { Situation } from '../generated/Situation'
import type { Status } from '../generated/Status'
import { judge, judges, leftOutBy, releaseNotMet } from './wording'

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

/** Whether a judgement is an acceptance, which waits for every hold on the node to be released. */
export function isAcceptance(judgement: Judgement): boolean {
  return judgement === 'accept' || judgement === 'resolved'
}

/**
 * Whether a judgement takes the `until` of its reviewer, the phase past which
 * the record no longer counts: what agrees to the node does, an accept, a
 * resolved and a dismissal.
 */
export function takesUntil(judgement: Judgement): boolean {
  return judgement === 'accept' || judgement === 'resolved' || judgement === 'dismiss'
}

/**
 * The phases the `until` of a record may name on a page: those from the
 * current one on. None in a project without phases. A page computed by an
 * earlier core, which a project can name as the version it is computed with,
 * has no such field: none is offered, since that core would record the
 * judgement without its `until`.
 */
export function phasesAhead(deadlines: { readonly ahead?: readonly string[] }): readonly string[] {
  return deadlines.ahead ?? []
}

/** A judgement of the reviewer's own as it is said: its label, and the phase of its `until` when it has one. */
export function ownJudgement(own: { readonly label: string; readonly until?: string }): string {
  return own.until === undefined ? own.label : `${own.label} until ${own.until}`
}

/**
 * The status of a node by the names of `web-ui.md`, every one that applies:
 * a node on hold, one whose acceptances are of an earlier text, and one that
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
  if (reasons.some((reason) => reason.cause === 'changed_since_accepted')) names.push('Changed since accepted')
  if (others && reasons.some((reason) => reason.cause !== 'on_hold' && reason.cause !== 'changed_since_accepted')) {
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
  return `by ${judge(hold.by)} on ${hold.target}: ${hold.comment}`
}

/**
 * What is said under a hold beyond its line, as `inka review` says it: each
 * `release` rule its releases do not meet, and, for a hold listed under a
 * node, each `hold` rule of that node that leaves it out.
 */
export function holdNotes(hold: HoldData | FailingHold): string[] {
  const leftOut = 'left_out_by' in hold ? (hold.left_out_by ?? []) : []
  return [...(hold.unmet ?? []).map(releaseNotMet), ...leftOut.map(leftOutBy)]
}

/** The holds of `node` that stop it: those no `hold` rule of the node leaves out. */
export function stoppingHolds(node: NodeData): HoldData[] {
  return node.holds.filter((hold) => (hold.left_out_by ?? []).length === 0)
}


/**
 * What a release of a hold on a defeater that stands leaves on it, as
 * `inka review` says it after the release: how many holds remain and whose,
 * or that none does and the defeater can be removed. `null` for a node that
 * is no defeater standing.
 */
export function remainingHolds(node: NodeData): string | null {
  if (node.status.state !== 'defeater_standing') return null
  const holds = stoppingHolds(node)
  const target = targetOf(node)
  switch (holds.length) {
    case 0:
      return `no hold remains on ${target}: it can be removed`
    case 1:
      return `1 hold remains on ${target}: by ${judges(node.holders)}`
    default:
      return `${holds.length} holds remain on ${target}: by ${judges(node.holders)}`
  }
}

/**
 * The same, said before the release of `hold`: what it would leave, without
 * the holds `releasedHere` names, which the page in hand may still list. One
 * of those that the page says the reviewer released (`released`) is on a
 * page read after the release, and the release did not end it: it remains.
 *
 * Whose they are is the core's to say (`remaining_holders`), which tells
 * people apart as records are; the page does not group them itself. While
 * the page in hand still lists a hold released here, what the core said
 * counts that hold too, and only how many remain is said until the page is
 * read again.
 */
export function remainingAfter(
  node: NodeData,
  hold: HoldData,
  releasedHere: ReadonlySet<string> = new Set(),
): string | null {
  if (node.status.state !== 'defeater_standing') return null
  const others = stoppingHolds(node).filter((other) => other.id !== hold.id)
  const left = others.filter((other) => other.released || !releasedHere.has(other.id))
  const target = targetOf(node)
  const whose = left.length === others.length ? `: by ${judges(hold.remaining_holders)}` : ''
  switch (left.length) {
    case 0:
      return `released, no hold would remain on ${target}: it could be removed`
    case 1:
      return `released, 1 hold would remain on ${target}${whose}`
    default:
      return `released, ${left.length} holds would remain on ${target}${whose}`
  }
}
