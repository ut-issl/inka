/**
 * A stand-in for the data layer in the component tests: the page, the
 * session, a decision and a preview are each one request to a stubbed
 * `fetch`, whose answer is what the core in the browser would have computed.
 *
 * The surfaces are tested on what the page holds and what they send, not on
 * how the page is computed: that is the core's, tested against the native
 * build in `crate/inka-core-wasm`, and the data layer that hands it the
 * project is tested in `src/model/project.test.ts` with the real core.
 * `setup.ts` puts this module in place of `model/source`, `model/session`
 * and `model/policy` for every test.
 */

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { Choice } from '../generated/Choice'
import type { ConversionReport } from '../generated/ConversionReport'
import type { Page } from '../generated/Page'
import type { PartDecisionData } from '../generated/PartDecisionData'
import type { PartDecisionRequest } from '../generated/PartDecisionRequest'
import type { PolicyPage } from '../generated/PolicyPage'
import type { Preview } from '../generated/Preview'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'

/** Where the stand-in asks for a decision and a preview. */
export const DECISIONS_URL = './api/decisions'
export const PREVIEW_URL = './api/preview'
/** Where the stand-in asks for the review of the policy, and for a decision on a part. */
export const POLICY_URL = './api/policy'
export const PART_DECISIONS_URL = './api/policy/decisions'
/** Where the stand-in asks for the conversion of names to accounts. */
export const ACCOUNTS_URL = './api/accounts'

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

/** The stand-in of `model/policy`: the review of the policy against `replaced`, named in the query. */
export async function loadPolicy(_shown: Snapshot, replaced: Choice | null): Promise<PolicyPage> {
  const url =
    replaced === null ? POLICY_URL : `${POLICY_URL}?replaced=${encodeURIComponent(JSON.stringify(replaced))}`
  try {
    const response = await fetch(url, { headers: { Accept: 'application/json' } })
    return (await response.json()) as PolicyPage
  } catch (error) {
    return { kind: 'unavailable', message: `could not reach \`${url}\`: ${text(error)}` }
  }
}

/** The stand-in of `model/policy`: one decision on a part, sent as the request the core reads. */
export async function recordOnPart(
  reviewer: ReviewerSession,
  _shown: Snapshot,
  version: string,
  replaced: Choice,
  decision: PartDecisionData,
): Promise<DecisionResponse> {
  const request: PartDecisionRequest = { version, replaced, decision }
  try {
    const response = await fetch(PART_DECISIONS_URL, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Inka-Session': reviewer.token },
      body: JSON.stringify(request),
    })
    return (await response.json()) as DecisionResponse
  } catch (error) {
    return { outcome: 'failed', message: `could not reach the server: ${text(error)}` }
  }
}

/** The stand-in of `model/policy`: the page of a server, which offers the conversion. */
export function offersAccounts(): boolean {
  return true
}

/** The stand-in of `model/policy`: one conversion, sent as the server reads it but for the state. */
export async function convertNames(
  reviewer: ReviewerSession,
  _shown: Snapshot,
  roles: readonly string[],
  online: boolean,
): Promise<
  | { outcome: 'converted'; report: ConversionReport }
  | { outcome: 'changed' }
  | { outcome: 'failed'; message: string; partial?: true }
> {
  try {
    const response = await fetch(ACCOUNTS_URL, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Inka-Session': reviewer.token },
      body: JSON.stringify({ roles, online }),
    })
    if (response.status === 409) return { outcome: 'changed' }
    const answer = (await response.json()) as ConversionReport & { message?: string; partial?: boolean }
    if (!response.ok) {
      const message = answer.message ?? `the server answered ${response.status}`
      return answer.partial === true ? { outcome: 'failed', message, partial: true } : { outcome: 'failed', message }
    }
    return { outcome: 'converted', report: answer }
  } catch (error) {
    return { outcome: 'failed', message: `could not reach the server: ${text(error)}` }
  }
}

export async function previewText(
  reviewer: ReviewerSession,
  _shown: Snapshot,
  written: string,
  namespace: string,
): Promise<Preview> {
  try {
    const response = await fetch(PREVIEW_URL, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Inka-Session': reviewer.token },
      body: JSON.stringify(namespace === '' ? { text: written } : { text: written, namespace }),
    })
    return (await response.json()) as Preview
  } catch (error) {
    return { outcome: 'failed', message: `could not reach the server: ${text(error)}` }
  }
}

function text(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** The stand-in's pages are of the server's core: none is read-only for its core. */
export function recordsNothing(): string | null {
  return null
}

/** The stand-in's core is always there: its session is decided at once. */
export function sessionUndecided(): boolean {
  return false
}

/** The stand-in's sessions always start. */
export function startFailure(): string | null {
  return null
}
