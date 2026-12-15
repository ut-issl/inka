/**
 * A stand-in for the data layer in the component tests: the page, the
 * session, a decision and a preview are each one request to a stubbed
 * `fetch`, whose answer is what the core in the browser would have computed.
 *
 * The surfaces are tested on what the page holds and what they send, not on
 * how the page is computed: that is the core's, tested against the native
 * build in `crate/inka-core-wasm`, and the data layer that hands it the
 * project is tested in `src/model/project.test.ts` with the real core.
 * `setup.ts` puts this module in place of `model/source` and
 * `model/session` for every test.
 */

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { Page } from '../generated/Page'
import type { Preview } from '../generated/Preview'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'

/** Where the stand-in asks for a decision and a preview. */
export const DECISIONS_URL = './api/decisions'
export const PREVIEW_URL = './api/preview'

export class SourceError extends Error {
  override readonly name = 'SourceError'
}

export async function loadPage(url: string, signal?: AbortSignal): Promise<Page> {
  let response: Response
  try {
    response = await fetch(url, { signal: signal ?? null, headers: { Accept: 'application/json' } })
  } catch (error) {
    throw new SourceError(`could not reach \`${url}\`: ${text(error)}`)
  }
  if (!response.ok) throw new SourceError(`\`${url}\` answered ${response.status} ${response.statusText}`)
  try {
    return (await response.json()) as Page
  } catch (error) {
    throw new SourceError(`\`${url}\` did not answer JSON: ${text(error)}`)
  }
}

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

export async function recordDecision(
  reviewer: ReviewerSession,
  _shown: Snapshot,
  target: string,
  viewHash: string,
  decision: DecisionData,
  side: Side | null = null,
): Promise<DecisionResponse> {
  const request: DecisionRequest =
    side === null
      ? { target, view_hash: viewHash, decision }
      : { target, view_hash: viewHash, side, decision }
  return send(reviewer, request)
}

export async function recordAboutHold(
  reviewer: ReviewerSession,
  _shown: Snapshot,
  decision: DecisionData,
): Promise<DecisionResponse> {
  return send(reviewer, { target: null, view_hash: null, decision })
}

async function send(reviewer: ReviewerSession, request: DecisionRequest): Promise<DecisionResponse> {
  let response: Response
  try {
    response = await fetch(DECISIONS_URL, {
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

export async function previewText(reviewer: ReviewerSession, _shown: Snapshot, written: string): Promise<Preview> {
  try {
    const response = await fetch(PREVIEW_URL, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Inka-Session': reviewer.token },
      body: JSON.stringify({ text: written }),
    })
    return (await response.json()) as Preview
  } catch (error) {
    return { outcome: 'failed', message: `could not reach the server: ${text(error)}` }
  }
}

function text(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** The stand-in's sessions always start. */
export function startFailure(): string | null {
  return null
}
