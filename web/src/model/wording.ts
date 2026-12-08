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
import type { EndedBy } from '../generated/EndedBy'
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
  }
}

/**
 * What a child's status says beyond its name where its parent's local view
 * names it, as `inka review` words it: each reason it is blamed, or how many
 * of the nodes below it are. Which nodes those are is read in the child's own
 * local view.
 *
 * A declined structure says who declined it and not why: the comment argues
 * about how the structure is built from its own children, which the parent's
 * local view does not show. It is read in the structure's own local view.
 */
export function childStatusDetail(child: NodeData): string[] {
  switch (child.status.state) {
    case 'established':
      return []
    case 'blamed':
      return child.status.reasons.map((reason) =>
        reason.cause === 'declined' && child.mode === 'structure' ? `declined by ${reason.by}` : blameReason(reason),
      )
    case 'unestablished':
      return [
        child.blamed_below === 1
          ? '1 node below it is blamed'
          : `${child.blamed_below} nodes below it are blamed`,
      ]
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
    case 'until_expired':
      return `approvals no longer count: the current phase is past until:${reason.until}`
    case 'missing_evidence':
      return `no imported test evidence provides \`${reason.target}\``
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

/** A review state as a target's header spells it. */
export function reviewLabel(state: ReviewState): string {
  return state.state === 'approved_by_others' ? 'approved by others' : state.state
}

/** A queue section's heading. */
export function groupHeading(group: ReviewGroup): string {
  switch (group) {
    case 'unapproved':
      return 'Unapproved'
    case 'stale':
      return 'Stale'
    case 'approved_by_others':
      return 'Approved by others'
    case 'declined':
      return 'Declined'
    case 'blocked':
      return 'Blocked'
  }
}

/** What a review state says beyond its name, as `inka review` words it. */
export function reviewDetail(state: ReviewState): string | null {
  switch (state.state) {
    case 'unapproved':
      return null
    case 'stale':
      return `${state.approvers.join(', ')} approved an earlier version`
    case 'approved_by_others':
      return `by ${state.approvers.join(', ')}`
    case 'declined':
      return `by ${state.by.join(', ')} (${ending(state.ended_by)})`
    case 'blocked':
      // A hold is in force on a target whether or not a record can be made
      // on it, so it is said beside what blocks the target.
      return state.held_by.length === 0
        ? blockedReason(state.reason)
        : `${blockedReason(state.reason)}; on hold by ${state.held_by.join(', ')} until a release of the hold`
  }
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

/** What ends a judgement against a target. Nothing writes a release yet, so no command is named. */
function ending(endedBy: EndedBy): string {
  switch (endedBy) {
    case 'edit_or_retraction':
      return 'edit or retract to resolve'
    case 'release':
      return 'on hold until a release of the hold; neither an approval nor an edit ends it'
  }
}

function blockedReason(reason: BlockedReason): string {
  switch (reason.cause) {
    case 'missing_evidence':
      return `no imported test evidence provides \`${reason.target}\``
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
  return !(state !== null && state.state === 'declined' && state.ended_by === 'release')
}

export function takesDecision(state: ReviewState | null): boolean {
  if (state === null) return false
  switch (state.state) {
    case 'unapproved':
    case 'stale':
    case 'approved_by_others':
      return true
    case 'declined':
      return state.undecided
    case 'blocked':
      return false
  }
}
