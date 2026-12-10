/**
 * The recording session, and the one write the Web UI can make.
 *
 * Whether decisions can be recorded, and as whom, is the server's to say: it
 * was fixed when `inka serve` started, and the page can neither choose nor
 * change it. A decision is one `POST` that carries the session's token and
 * names the view hash that was on screen; the server records it only if that
 * is still the target's current hash.
 */

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { Preview } from '../generated/Preview'
import type { PreviewRequest } from '../generated/PreviewRequest'
import type { Side } from '../generated/Side'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'

/**
 * Asks the server who it records as. A server that cannot be asked is treated
 * as one that does not record: the page then offers no decision.
 */
export async function loadSession(url: string, signal?: AbortSignal): Promise<Session> {
  try {
    const response = await fetch(url, { signal: signal ?? null, headers: { Accept: 'application/json' } })
    if (!response.ok) return { reviewer: null }
    const session = (await response.json()) as Partial<Session>
    return { reviewer: session.reviewer ?? null }
  } catch {
    return { reviewer: null }
  }
}

/**
 * Asks the server to record one decision on `target`, taken on the content
 * that hashed to `viewHash` and, in a project of format 2, on the `side` the
 * target was shown on. Never throws: a request that could not be made
 * or was turned away is a `failed` outcome with the reason.
 */
export async function recordDecision(
  url: string,
  reviewer: ReviewerSession,
  target: string,
  viewHash: string,
  decision: DecisionData,
  side: Side | null = null,
): Promise<DecisionResponse> {
  // The side the target was shown on goes with the hash: the server records
  // only on a target that is still on it. A project of format 1 has none,
  // and its request is spelled as it always was.
  const request: DecisionRequest =
    side === null
      ? { target, view_hash: viewHash, decision }
      : { target, view_hash: viewHash, side, decision }
  return send(url, reviewer, request)
}

/**
 * Asks the server to record one decision about a hold that names no node: a
 * release, or an abstain on the hold. Never throws, as {@link recordDecision}.
 */
export async function recordAboutHold(
  url: string,
  reviewer: ReviewerSession,
  decision: DecisionData,
): Promise<DecisionResponse> {
  return send(url, reviewer, { target: null, view_hash: null, decision })
}

async function send(url: string, reviewer: ReviewerSession, request: DecisionRequest): Promise<DecisionResponse> {
  let response: Response
  try {
    response = await fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Inka-Session': reviewer.token },
      body: JSON.stringify(request),
    })
  } catch (error) {
    return { outcome: 'failed', message: `could not reach the server: ${text(error)}` }
  }
  try {
    return (await response.clone().json()) as DecisionResponse
  } catch {
    const body = await response.text().catch(() => '')
    return { outcome: 'failed', message: body.trim() || `the server answered ${response.status}` }
  }
}

/**
 * Asks the server how `written`, the text of a defeater being written, would
 * read as a block of the project: its values put in by the core. Never
 * throws: a request that could not be made is a `failed` preview.
 */
export async function previewText(url: string, reviewer: ReviewerSession, written: string): Promise<Preview> {
  try {
    const response = await fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Inka-Session': reviewer.token },
      body: JSON.stringify({ text: written } satisfies PreviewRequest),
    })
    return (await response.json()) as Preview
  } catch (error) {
    return { outcome: 'failed', message: `could not reach the server: ${text(error)}` }
  }
}

function text(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
