/**
 * The review of the parts of the policy, and the one write its page makes.
 *
 * What the page shows is what `inka review --policy` shows, computed by the
 * core in the browser from the project the page on screen was computed from
 * — the `shown` page each call is handed. A decision on a part is made by
 * the same core on that project, and what it wrote, the record and the
 * version of the policy stored beside the records, is written by the server
 * only if the project is still as that page read it.
 */

import type { Choice } from '../generated/Choice'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { PartDecisionData } from '../generated/PartDecisionData'
import type { PolicyPage } from '../generated/PolicyPage'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Snapshot } from '../generated/Snapshot'
import { type AccountsOutcome, convertAccounts, convertsAccounts, decideOnPart, policyPage } from './project'

export type { AccountsOutcome }

/**
 * The review of the parts of the policy of the project `shown` was computed
 * from: against the version `replaced` states, or, when it is `null`, the one
 * the records put forward. Never throws: what could not be computed is an
 * `unavailable` page with the reason.
 */
export async function loadPolicy(shown: Snapshot, replaced: Choice | null): Promise<PolicyPage> {
  return policyPage(shown, replaced)
}

/**
 * Records one decision on a part of the policy, or about a hold on one, taken
 * on the version `version` of the policy that was on screen, which replaces
 * `replaced` as the reviewer stated it. Never throws: a decision that could
 * not be made or written is a `failed` outcome with the reason.
 */
export async function recordOnPart(
  reviewer: ReviewerSession,
  shown: Snapshot,
  version: string,
  replaced: Choice,
  decision: PartDecisionData,
): Promise<DecisionResponse> {
  return decideOnPart(reviewer, { version, replaced, decision }, shown)
}

/**
 * Whether this page offers the conversion of the names in a role to accounts
 * to a reviewer: the page of `inka serve` does, and the application opened
 * directly in a browser does not yet.
 */
export function offersAccounts(): boolean {
  return convertsAccounts()
}

/**
 * Converts the names in `roles` of the policy `shown` shows to accounts, as
 * `inka policy accounts` does, asking GitHub only when `online`. Never
 * throws: a conversion that could not be made is a `failed` outcome with the
 * reason, and one on a project that changed since is `changed`; neither
 * wrote anything.
 */
export async function convertNames(
  reviewer: ReviewerSession,
  shown: Snapshot,
  roles: readonly string[],
  online: boolean,
): Promise<AccountsOutcome> {
  return convertAccounts(reviewer, shown, roles, online)
}
