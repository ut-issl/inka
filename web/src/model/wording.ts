/**
 * How a node's status and review state are spelled out.
 *
 * What the status *is* arrives from the server; this only words it, the way
 * `inka eval` and `inka review` word the same things, so a reader who knows
 * one recognises the other. Every state is named in text — colour repeats it
 * and never carries it alone.
 */

import type { AccountMember } from '../generated/AccountMember'
import type { Asked } from '../generated/Asked'
import type { BlameReason } from '../generated/BlameReason'
import type { BlockedReason } from '../generated/BlockedReason'
import type { Choice } from '../generated/Choice'
import type { ConsideredMember } from '../generated/ConsideredMember'
import type { ConversionReport } from '../generated/ConversionReport'
import type { FailingHold } from '../generated/FailingHold'
import type { Frontend } from '../generated/Frontend'
import type { Judge } from '../generated/Judge'
import type { LeftOutRecord } from '../generated/LeftOutRecord'
import type { MissingPart } from '../generated/MissingPart'
import type { NodeData } from '../generated/NodeData'
import type { NodeEffect } from '../generated/NodeEffect'
import type { NotFormal } from '../generated/NotFormal'
import type { PartHold } from '../generated/PartHold'
import type { PastUntil } from '../generated/PastUntil'
import type { PartReview } from '../generated/PartReview'
import type { PolicyReview } from '../generated/PolicyReview'
import type { Proposal } from '../generated/Proposal'
import type { RuleEffect } from '../generated/RuleEffect'
import type { ReviewGroup } from '../generated/ReviewGroup'
import type { ReviewState } from '../generated/ReviewState'
import type { Status } from '../generated/Status'

/**
 * A person as every front end shows one, in the words of `inka_core::judge`:
 * `✓ <display name> <<reviewer>>` when the record is signed and its signature
 * was verified, `? <reviewer>` when it is not. The display name identifies no
 * one; the reviewer name beside it tells apart two who share one.
 */
export function person(reviewer: string, displayName: string | null): string {
  return displayName === null ? `? ${reviewer}` : `✓ ${displayName} <${reviewer}>`
}

/** Where a judgement was made, as it follows the person. */
export function madeIn(frontend: Frontend): string {
  switch (frontend) {
    case 'browser':
      return 'in the browser'
    case 'serve':
      return 'in inka serve'
    case 'review':
      return 'in inka review'
    case 'review-args':
      return 'on the command line'
  }
}

/** Who made a judgement, and where: `✓ Iwata Taro <iwata> in inka serve`, `? sato on the command line`. */
export function judge(by: Judge): string {
  return `${person(by.reviewer, by.display_name)} ${madeIn(by.frontend)}`
}

/** Several judges in one line, as they are listed: separated by `, `. */
export function judges(by: readonly Judge[]): string {
  return by.map(judge).join(', ')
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
 * A structure on hold says who holds it and not why: the comment argues about how the structure is built
 * from its own children, which the parent's local view does not show. It is
 * read in the structure's own local view.
 */
export function childStatusDetail(child: NodeData): string[] {
  const own = (reasons: BlameReason[]): string[] =>
    reasons.map((reason) => {
      if (child.mode === 'structure' && reason.cause === 'on_hold') return `on hold by ${judge(reason.by)}`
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
    case 'missing_acceptance':
      return 'no acceptance covers the current content'
    case 'changed_since_accepted':
      return `changed since accepted: ${judges(reason.by)} accepted an earlier version`
    case 'on_hold':
      return [
        `on hold by ${judge(reason.by)}, placed on ${reason.target}: ${reason.comment}`,
        ...(reason.unmet ?? []).map(releaseNotMet),
      ].join('; ')
    case 'until_expired':
      return `acceptances no longer count: the current phase is past until:${reason.until}`
    case 'rule_not_met':
      return `the acceptances do not meet the rule \`${reason.rule}\` of the policy`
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

/** What is said of a `release` rule the releases of a hold do not meet, as `inka eval` words it. */
export function releaseNotMet(rule: string): string {
  return `the releases do not meet the rule \`${rule}\` of the policy`
}

/** How many records the filters of the policy leave out, as `inka eval` counts them. */
export function leftOutCount(count: number): string {
  return `records left out by the policy: ${count}`
}

/**
 * What is said of a record its own `until` leaves out, as `inka eval
 * --verbose` words it: the phase it names, and the current phase it is read
 * against.
 */
export function pastOwnUntil(until: PastUntil): string {
  const start = `left out by its own until:${until.phase}: `
  if (until.current === null) return `${start}the project has no phases`
  return until.listed
    ? `${start}the current phase \`${until.current}\` is past it`
    : `${start}the \`phases\` of the policy does not list it, and the current phase is \`${until.current}\``
}

/**
 * One record left out, as `inka eval --verbose` words it: what it is, who
 * made it and where, the node it is left out on or the hold it refers to,
 * and each rule there that leaves it out with the filters it does not pass.
 * An acceptance past its own `until` says that instead.
 */
export function leftOutEntry(record: LeftOutRecord): string {
  const place = record.hold !== undefined ? `of hold ${record.hold}` : `on ${record.node ?? record.target}`
  const rules = [
    ...(record.until === undefined ? [] : [pastOwnUntil(record.until)]),
    ...record.rules.map(
      (rule) => `left out by the rule \`${rule.rule}\` of the policy: not ${rule.filters.join(', ')}`,
    ),
  ].join('; ')
  return `${record.label} by ${judge(record.by)} ${place}: ${rules}`
}

/**
 * What the page `snapshot` says of a policy that is not formal; `null` when it
 * says nothing. A page computed by an earlier core, which a project can name
 * as the version it is computed with, has no such field: it says nothing of
 * the policy, and that is read as nothing to say.
 */
export function policyNotFormal(snapshot: { policy_not_formal?: NotFormal | null }): NotFormal | null {
  return snapshot.policy_not_formal ?? null
}

/**
 * A policy that is not formal, as `inka eval` reports it, one line each: that
 * the policy is not accepted, then, for each version an acceptance of its
 * parts names as the one it replaces, the parts whose acceptances are missing,
 * or that the version named is not formal with the holds that keep it out,
 * those on its own parts and then, under each version it rests on that holds
 * keep out, those on the parts of that one; that none is named yet when none
 * is; then the holds in force on its parts.
 */
export function notFormalLines(notFormal: NotFormal): string[] {
  const lines = [`the policy is not accepted: its version ${notFormal.version} is not formal`]
  if (notFormal.replacing.length === 0) lines.push('  no acceptance of a part names a version to replace yet')
  for (const replacing of notFormal.replacing) {
    const replaced = replacing.replaces === null ? 'under no policy' : `to replace ${replacing.replaces}`
    if (!replacing.formal) {
      if (replacing.kept_out_by.length === 0 && replacing.kept_out_through.length === 0) {
        lines.push(`  ${replaced}: that version is not formal`)
        continue
      }
      lines.push(`  ${replaced}: that version is not formal, kept out by:`)
      for (const hold of replacing.kept_out_by) lines.push(`    ${partHold(hold)}`)
      for (const through of replacing.kept_out_through) {
        lines.push(`    through ${through.version}, a version it rests on:`)
        for (const hold of through.holds) lines.push(`      ${partHold(hold)}`)
      }
      continue
    }
    if (replacing.missing.length === 0) {
      lines.push(`  ${replaced}: no acceptance is missing`)
      continue
    }
    lines.push(`  ${replaced}, acceptances are missing of:`)
    for (const part of replacing.missing) lines.push(`    ${missingPart(part)}`)
  }
  for (const hold of notFormal.holds) lines.push(`  ${partHold(hold)}`)
  return lines
}

/** What is said of a part when `eval-clean` is among what its acceptances lack, as `inka eval` words it. */
const EVAL_CLEAN_MISSING =
  '`eval-clean` is not met: no acceptance of it is recorded yet, and one is recorded only while the evaluation passes'

/**
 * One part of the policy whose acceptances are missing, as `inka eval` words
 * it: each rule of the replaced version they do not meet, and that
 * `eval-clean` is not met where one of those rules asks it and no acceptance
 * it counts is recorded.
 */
export function missingPart(part: MissingPart): string {
  if (part.rules.length === 0) return `${part.part}: no acceptance`
  const rules = part.rules.map((rule) => `the acceptances do not meet the rule \`${rule}\` of that version`)
  if (part.eval_clean === true) rules.push(EVAL_CLEAN_MISSING)
  return `${part.part}: ${rules.join('; ')}`
}

/** One hold in force on a part of the policy, as `inka eval` words it. */
export function partHold(hold: PartHold): string {
  return `${hold.part}: on hold by ${judge(hold.by)}: ${hold.comment}`
}

/** What replacing no version is, by whether a version is formal, as `inka review --policy` words it. */
export function noVersion(proposal: Proposal): string {
  return proposal.any_formal ? 'a restart' : 'a first version'
}

/** A version a change can be said to replace, as it follows `replaces`. */
export function replacedWords(choice: Choice, proposal: Proposal): string {
  return choice.kind === 'version' ? `version ${choice.version}` : `no version: ${noVersion(proposal)}`
}

/** That the version in the file is formal, as `inka review --policy` says it. */
export function policyAccepted(version: string): string {
  return `the policy is accepted: version ${version} is formal`
}

/** The first line of the review of the parts: what the policy in the file replaces, or that it is formal. */
export function replacesLine(review: PolicyReview, proposal: Proposal): string {
  return review.replaced === null
    ? policyAccepted(review.version)
    : `the policy in the file, version ${review.version}, replaces ${replacedWords(review.replaced, proposal)}`
}

/** What became of a part and whether acceptances are missing, as the header of a part says it. */
export function partHeader(part: PartReview): string {
  return `${part.change} · ${part.missing === null ? 'no acceptance missing' : 'acceptances missing'}`
}

/** The account of a member of a role, as the policy writes it. */
export function memberAccount(member: AccountMember): string {
  return `id(${member.provider}:${member.number})`
}

/** The word that marks a member whose comment names someone other than its account: said in text, not by colour. */
export const MISMATCH = 'MISMATCH'

function listed(names: readonly string[]): string {
  const quoted = names.map((name) => `\`${name}\``)
  return quoted.length <= 1 ? quoted.join('') : `${quoted.slice(0, -1).join(', ')} and ${quoted[quoted.length - 1]!}`
}

/**
 * Who the account of a member of a role written as `id(...)` is, as `inka
 * review --policy` words it after the account and, for a mismatch, after
 * `MISMATCH`: the names the signed records carry for it and the one its
 * provider gave, or that nothing is known of it. The page reads the records
 * and does not ask the provider: where the terminal says `--online` asks
 * GitHub, the page names the command.
 */
export function memberSaid(member: AccountMember): string {
  const { recorded, answer } = member
  if (member.verdict === 'unknown') {
    const provider =
      answer.kind === 'no_such_account'
        ? ', and GitHub knows no such account'
        : member.provider === 'github'
          ? '; `inka review --policy --online` asks GitHub'
          : ', and its provider is not asked'
    return `nothing is known of this account: no record is signed by it${provider}`
  }
  const mismatch = member.verdict === 'mismatch'
  const found: string[] = []
  if (recorded.length > 0) {
    found.push(
      mismatch
        ? `the signed records name ${listed(recorded)}`
        : `${listed(recorded)}, from ${recorded.length === 1 ? 'a signed record' : 'signed records'}`,
    )
  }
  if (answer.kind === 'named') found.push(mismatch ? `GitHub names \`${answer.name}\`` : `\`${answer.name}\`, from GitHub`)
  if (answer.kind === 'no_such_account') found.push('GitHub knows no such account')
  return mismatch ? `the comment says \`${member.comment ?? ''}\`, ${found.join(', and ')}` : found.join('; ')
}

/** The whole line of a member of a role written as `id(...)`: its account, `MISMATCH` when it is one, and who it is. */
export function memberLine(member: AccountMember): string {
  const marked = member.verdict === 'mismatch' ? `${MISMATCH}: ` : ''
  return `${memberAccount(member)}: ${marked}${memberSaid(member)}`
}

/**
 * The words that mark a member left because its numbers disagree: the name
 * has passed to another account. Said in text, which the page sets in bold,
 * and not by colour.
 */
export const NUMBERS_DISAGREE = 'the numbers disagree'

/**
 * What became of a member named by name in a conversion to accounts, as
 * `inka policy accounts` words its line: `before`, then `marked` — the words
 * {@link NUMBERS_DISAGREE}, for a member left because its numbers disagree —
 * then `after`. The three joined are the line of the terminal, but for one
 * reason: where the terminal says `--online` asks GitHub, the page names the
 * box that does.
 */
export function consideredParts(member: ConsideredMember): { before: string; marked: string | null; after: string } {
  const place = `role \`${member.role}\`: \`${member.name}\``
  const outcome = member.outcome
  const plain = (said: string) => ({ before: `${place} ${said}`, marked: null, after: '' })
  switch (outcome.kind) {
    case 'converted':
      return plain(
        `becomes \`${outcome.account}\`, from ${outcome.source === 'records' ? 'a signed record' : 'GitHub'}`,
      )
    case 'no_record':
      return plain('is left: no record is signed under it; ticking the box asks GitHub')
    case 'no_record_and_not_asked':
      return plain('is left: no record is signed under it, and Google gives no number for an address')
    case 'unknown':
      return plain('is left: no record is signed under it, and GitHub knows no such login')
    case 'disagree': {
      const records = outcome.records.map((account) => `\`${account}\``).join(' and ')
      const provider = outcome.provider === null ? '' : `, and GitHub names \`${outcome.provider}\``
      return {
        before: `${place} is left: `,
        marked: NUMBERS_DISAGREE,
        after: `: the signed records name ${records}${provider}`,
      }
    }
  }
}

/** The whole line of a member in a conversion to accounts ({@link consideredParts}). */
export function consideredLine(member: ConsideredMember): string {
  const { before, marked, after } = consideredParts(member)
  return `${before}${marked ?? ''}${after}`
}

/**
 * The last lines of a conversion to accounts, as `inka policy accounts`
 * words them: that the policy file was written, with how many members were
 * converted and how many left, and that the version in the file is not
 * formal until the roles changed are accepted again; or that nothing was
 * converted. Where the terminal names `inka review --policy`, the page names
 * itself too.
 */
export function conversionSummary(report: ConversionReport): string[] {
  if (!report.written) return [`nothing was converted: \`${report.file}\` is not written`]
  const converted = report.members.filter((member) => member.outcome.kind === 'converted').length
  const parts = report.changed_roles.map((role) => `\`role:${role}\``)
  return [
    `wrote \`${report.file}\`: ${converted} converted, ${report.members.length - converted} left`,
    `the version in the file is not formal until ${parts.join(', ')} ${parts.length === 1 ? 'is' : 'are'} accepted again: on this page, or with \`inka review --policy\``,
  ]
}

/**
 * The names a conversion left because their numbers disagree, as the `error:`
 * line of `inka policy accounts` says it; `null` when there is none.
 */
export function conversionDisagrees(report: ConversionReport): string | null {
  const names = report.members
    .filter((member) => member.outcome.kind === 'disagree')
    .map((member) => `\`${member.name}\``)
  return names.length === 0
    ? null
    : `the numbers disagree for ${names.join(', ')}: a name that passed to another account is not converted`
}

function nodeCount(count: number): string {
  return count === 1 ? '1 node' : `${count} nodes`
}

/**
 * What a rule shown with a part changes, in one line, as `inka review
 * --policy` words it: how many nodes it selects and of how many the
 * requirement changes, or, for a rule on the parts of the policy, the parts
 * of its own version it selects. A rule shown with another part is named.
 */
export function effectLine(effect: RuleEffect): string {
  const rule =
    effect.change === 'removed'
      ? `removed rule \`${effect.heading}\`: `
      : effect.change === 'same'
        ? `rule \`${effect.heading}\`, whose text is the same: `
        : ''
  return effect.selects_parts.length === 0
    ? `${rule}selects ${nodeCount(effect.selects.length)}; the requirement of ${effect.changed.length} changes`
    : `${rule}selects these parts of its own version: ${effect.selects_parts.join(', ')}`
}

/** A node whose requirement changes: its id, its mode and the opening of its description. */
export function effectNode(node: NodeEffect): string {
  return `${node.id} (${node.mode}): ${node.opening}`
}

/**
 * What the rules of one version ask of a node, one rule to a line under
 * `label`: its heading, its requirement and its filters. No rule is the
 * built-in requirement.
 */
export function askedLines(label: 'before' | 'after', asked: readonly Asked[]): string[] {
  if (asked.length === 0) return [`${label}: the built-in requirement`]
  return asked.map((rule) => {
    const require = rule.require === undefined ? '' : `: ${rule.require}`
    const only = rule.only === undefined || rule.only.length === 0 ? '' : `; only: ${rule.only.join(', ')}`
    // `fresh` keeps the records of the current phase of its version: the
    // phase is said, since it is what differs when the text is the same.
    const fresh = rule.fresh_in === undefined ? '' : ` (fresh: of phase ${rule.fresh_in})`
    return `${label}: \`${rule.rule}\`${require}${only}${fresh}`
  })
}

/**
 * The records of `leftOut` a node's panel lists: those left out on `node`,
 * and the releases left out of a hold in force on it.
 */
export function leftOutOn(node: NodeData, leftOut: readonly LeftOutRecord[]): LeftOutRecord[] {
  const holds = new Set(node.holds.map((hold) => hold.id))
  return leftOut.filter((record) => (record.hold !== undefined ? holds.has(record.hold) : record.node === node.id))
}

/** What a hold is marked with where a `hold` rule of the node leaves it out, as `inka review` words it. */
export function leftOutBy(rule: string): string {
  return `left out by the rule \`${rule}\` of the policy: it stops nothing here`
}

/**
 * A review state as a target's header spells it: an acceptance of an earlier
 * text is named as `web-ui.md` names it.
 */
export function reviewLabel(state: ReviewState): string {
  switch (state.state) {
    case 'not_accepted':
      return 'not accepted'
    case 'accepted_by_others':
      return 'accepted by others'
    case 'on_hold':
      return 'on hold'
    case 'changed_since_accepted':
      return 'changed since accepted'
    default:
      return state.state
  }
}

/** A queue section's heading, by the names of `web-ui.md`. */
export function groupHeading(group: ReviewGroup): string {
  switch (group) {
    case 'not_accepted':
      return 'Not accepted'
    case 'changed_since_accepted':
      return 'Changed since accepted'
    case 'accepted_by_others':
      return 'Accepted by others'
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
    case 'not_accepted':
      return []
    case 'changed_since_accepted':
      return [`${judges(state.by)} accepted an earlier version`]
    case 'accepted_by_others':
      return [`by ${judges(state.by)}`]
    case 'on_hold':
      // Nothing in the page writes a release yet, so no control is named.
      return [`by ${judges(state.by)} (until a release of the hold; neither an acceptance nor an edit ends it)`]
    case 'blocked': {
      // A hold is in force on a target whether or not a record can be made
      // on it, so it is said beside what blocks the target.
      const lines = state.reasons.map(blockedReason)
      const last = lines.length - 1
      if (state.held_by.length > 0 && last >= 0) {
        lines[last] = `${lines[last]}; on hold by ${judges(state.held_by)} until a release of the hold`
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
      return `acceptances no longer count: the current phase is past until:${reason.until}`
    case 'on_neither_side':
      return 'no objective reaches it, so it is on neither side and takes no record'
  }
}
