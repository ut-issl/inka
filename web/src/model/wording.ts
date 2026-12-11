/**
 * How a node's status and review state are spelled out.
 *
 * What the status *is* arrives from the server; this only words it, the way
 * `inka eval` and `inka review` word the same things, so a reader who knows
 * one recognises the other. Every state is named in text — colour repeats it
 * and never carries it alone.
 */

import type { BlameReason } from '../generated/BlameReason'
import type { BlockedReason } from '../generated/BlockedReason'
import type { FailingHold } from '../generated/FailingHold'
import type { NodeData } from '../generated/NodeData'
import type { ReviewGroup } from '../generated/ReviewGroup'
import type { ReviewState } from '../generated/ReviewState'
import type { Status } from '../generated/Status'

/** The status in a word or two, for a badge. */
export function statusLabel(status: Status): string {
  switch (status.state) {
    case 'established':
      return 'established'
    case 'blamed':
      return 'blamed'
    case 'unestablished':
      return 'not established'
    case 'defeater_resolved':
      return 'defeater resolved'
    case 'defeater_standing':
      return 'defeater standing'
  }
}

/** Why the status is what it is; nothing to add for an established node. */
export function statusDetail(status: Status): string[] {
  switch (status.state) {
    case 'established':
      return []
    case 'blamed':
      return status.reasons.map(blameReason)
    case 'unestablished':
      return ['something below it is not established']
    case 'defeater_resolved':
      return []
    case 'defeater_standing':
      return status.reasons.length === 0 ? [NOTHING_DEFEATS_IT] : status.reasons.map(blameReason)
  }
}

/** Why a node of the con side stands when it has no cause of its own. */
const NOTHING_DEFEATS_IT = 'nothing it lists defeats it yet'

/**
 * What a child's status says beyond its name where its parent's local view
 * names it, as `inka review` words it: each reason it is blamed, or how many
 * of the nodes below it are. Which nodes those are is read in the child's own
 * local view.
 *
 * A declined structure says who declined it and not why, and one on hold who
 * holds it and not why: the comment argues about how the structure is built
 * from its own children, which the parent's local view does not show. It is
 * read in the structure's own local view.
 */
export function childStatusDetail(child: NodeData): string[] {
  const own = (reasons: BlameReason[]): string[] =>
    reasons.map((reason) => {
      if (child.mode === 'structure' && reason.cause === 'declined') return `declined by ${reason.by}`
      if (child.mode === 'structure' && reason.cause === 'on_hold') return `on hold by ${reason.by}`
      return blameReason(reason)
    })
  switch (child.status.state) {
    case 'established':
    case 'defeater_resolved':
      return []
    case 'blamed':
      return own(child.status.reasons)
    case 'unestablished':
      return [
        child.blamed_below === 1
          ? '1 node below it is blamed'
          : `${child.blamed_below} nodes below it are blamed`,
      ]
    case 'defeater_standing':
      return child.status.reasons.length === 0 ? [NOTHING_DEFEATS_IT] : own(child.status.reasons)
  }
}

/** One cause a node fails on its own, as `inka eval` reports it. */
export function blameReason(reason: BlameReason): string {
  switch (reason.cause) {
    case 'missing_approval':
      return 'no approval covers the current content'
    case 'stale_approval':
      return `approvals are stale: ${reason.approvers.join(', ')} approved an earlier version`
    case 'declined':
      return `declined by ${reason.by}: ${reason.comment}`
    case 'on_hold':
      return `on hold by ${reason.by}, placed on ${reason.target}: ${reason.comment}`
    case 'until_expired':
      return `approvals no longer count: the current phase is past until:${reason.until}`
    case 'missing_evidence':
      return `no imported test evidence provides \`${reason.target}\``
    case 'no_evidence_configured':
      return `the project imports no test evidence: nothing provides \`${reason.target}\``
    case 'evidence_failed':
      return `required executions failed: ${reason.cases.join(', ')}`
    case 'evidence_incomplete':
      return `required executions were skipped, cancelled or missing: ${reason.cases.join(', ')}`
    case 'veriq_not_evaluated':
      return 'veriq evidence is not evaluated yet'
    case 'defeater_standing':
      return 'the counterclaim stands: it lists nothing that could defeat it, so it stops the node it hangs from'
  }
}

/**
 * A review state as a target's header spells it. In a project of format 2
 * an approval of an earlier text is named as `web-ui.md` names it.
 */
export function reviewLabel(state: ReviewState, format2 = false): string {
  switch (state.state) {
    case 'approved_by_others':
      return 'approved by others'
    case 'on_hold':
      return 'on hold'
    case 'stale':
      return format2 ? 'changed since accepted' : 'stale'
    default:
      return state.state
  }
}

/** A queue section's heading; in a project of format 2, by the names of `web-ui.md`. */
export function groupHeading(group: ReviewGroup, format2 = false): string {
  switch (group) {
    case 'unapproved':
      return 'Unapproved'
    case 'stale':
      return format2 ? 'Changed since accepted' : 'Stale'
    case 'approved_by_others':
      return 'Approved by others'
    case 'declined':
      return 'Declined'
    case 'on_hold':
      return 'On hold'
    case 'blocked':
      return 'Blocked'
  }
}

/**
 * What a review state says beyond its name, as `inka review` words it, one
 * line to an item: a blocked target has a line for each reason it is blocked
 * for, in the order the page gives them, and who holds it after the last.
 */
export function reviewDetailLines(state: ReviewState): string[] {
  switch (state.state) {
    case 'unapproved':
      return []
    case 'stale':
      return [`${state.approvers.join(', ')} approved an earlier version`]
    case 'approved_by_others':
      return [`by ${state.approvers.join(', ')}`]
    case 'declined':
      return [`by ${state.by.join(', ')} (edit or retract to resolve)`]
    case 'on_hold':
      // Nothing in the page writes a release yet, so no control is named.
      return [`by ${state.by.join(', ')} (until a release of the hold; neither an approval nor an edit ends it)`]
    case 'blocked': {
      // A hold is in force on a target whether or not a record can be made
      // on it, so it is said beside what blocks the target.
      const lines = state.reasons.map(blockedReason)
      const last = lines.length - 1
      if (state.held_by.length > 0 && last >= 0) {
        lines[last] = `${lines[last]}; on hold by ${state.held_by.join(', ')} until a release of the hold`
      }
      return lines
    }
  }
}

/** The same, as one text: its lines joined by line breaks; `null` when it says nothing. */
export function reviewDetail(state: ReviewState): string | null {
  const lines = reviewDetailLines(state)
  return lines.length === 0 ? null : lines.join('\n')
}

/**
 * A hold that fails the overall result, as `inka review` words it: the
 * identifier a release names it by, who placed it, on what and why, and where
 * it is in force.
 */
export function failingHold(hold: FailingHold): string {
  const place = hold.in_force_on.length === 0 ? 'in force on no node' : `in force on ${hold.in_force_on.join(', ')}`
  return `${hold.id} by ${hold.approver} on ${hold.target}: ${hold.comment} (${place})`
}

/** Why a hold that fails the overall result does, as `inka eval` and `inka review` word it. */
export function whyAHoldFails(hold: FailingHold): string {
  return hold.lost_at.length === 0
    ? 'no node is left for it to be in force on'
    : `what listed its node is gone, and the climb from it is lost at ${hold.lost_at.join(', ')}`
}

/** Why a target is blocked, or why the evidence of a bind is not there, as `inka review` words it. */
export function blockedReason(reason: BlockedReason): string {
  switch (reason.cause) {
    case 'missing_evidence':
      return `no imported test evidence provides \`${reason.target}\``
    case 'no_evidence_configured':
      return `the project imports no test evidence: nothing provides \`${reason.target}\``
    case 'veriq_not_evaluated':
      return 'veriq evidence is not evaluated yet'
    case 'until_expired':
      return `approvals no longer count: the current phase is past until:${reason.until}`
    case 'on_neither_side':
      return 'no objective reaches it, so it is on neither side and takes no record'
  }
}

/**
 * Whether a decision can be taken on a node in this review state. What others
 * have said of a node does not settle it for the reviewer: one the approvals
 * of others establish, or one others declined, is still theirs to judge.
 */
/**
 * Whether an approval is offered on a node that takes a decision. It is not
 * while a hold is in force on the node: the server refuses an approval there
 * until every hold on it is released, and what it refuses is not offered. A
 * decline — a hold of the reviewer's own — is still taken. This is
 * `QueueState::offers_approval` of the core, read off the same state.
 */
export function offersApproval(state: ReviewState | null): boolean {
  return state?.state !== 'on_hold'
}

export function takesDecision(state: ReviewState | null): boolean {
  if (state === null) return false
  switch (state.state) {
    case 'unapproved':
    case 'stale':
    case 'approved_by_others':
      return true
    case 'declined':
    case 'on_hold':
      return state.undecided
    case 'blocked':
      return false
  }
}
