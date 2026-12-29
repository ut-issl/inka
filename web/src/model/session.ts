/**
 * The recording session, and the one write the Web UI can make.
 *
 * Whether decisions can be recorded, and as whom, is the server's to say: it
 * was fixed when `inka serve` started, and the page can neither choose nor
 * change it. A decision is made by the core in the browser on the project the
 * page on screen was computed from — the `shown` page each call is handed —
 * and what it wrote is written by the server only if the project is still as
 * that page read it: a decision names the view hash that was on screen, and
 * is recorded only if that is still the target's hash.
 */

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { Preview } from '../generated/Preview'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'
import { decide, preview, recordsNothing, sessionOf, sessionUndecided } from './project'

export { recordsNothing, sessionUndecided }

/**
 * Asks the server who it records as. A server that cannot be asked is treated
 * as one that does not record: the page then offers no decision.
 */
export async function loadSession(url: string, _signal?: AbortSignal): Promise<Session> {
  return sessionOf(url)
}

/**
 * Records one decision on `target`, taken on the content that hashed to
 * `viewHash` and on the `side` the target was shown on. Never throws: a
 * decision that could not be made or written is a `failed` outcome with the
 * reason.
 */
export async function recordDecision(
  reviewer: ReviewerSession,
  shown: Snapshot,
  target: string,
  viewHash: string,
  decision: DecisionData,
  side: Side | null = null,
): Promise<DecisionResponse> {
  // The side the target was shown on goes with the hash: the core records
  // only on a target that is still on it. A node on neither side has none,
  // and takes no record, which the core says.
  const request: DecisionRequest =
    side === null
      ? { target, view_hash: viewHash, decision }
      : { target, view_hash: viewHash, side, decision }
  return decide(reviewer, request, shown)
}

/**
 * Records one decision about a hold that names no node: a release, or an
 * abstain on the hold. Never throws, as {@link recordDecision}.
 */
export async function recordAboutHold(
  reviewer: ReviewerSession,
  shown: Snapshot,
  decision: DecisionData,
): Promise<DecisionResponse> {
  return decide(reviewer, { target: null, view_hash: null, decision }, shown)
}

/**
 * How `written`, the text of a defeater being written, would read as a block
 * of `namespace`, that of the node it is written on: its values and the
 * display names of its items put in by the core. Never throws: what could
 * not be computed is a `failed` preview.
 */
export async function previewText(
  _reviewer: ReviewerSession,
  shown: Snapshot,
  written: string,
  namespace: string,
): Promise<Preview> {
  return preview(written, shown, namespace)
}
