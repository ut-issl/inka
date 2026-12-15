/**
 * Where the page comes from: computed in the browser by the core, from the
 * project's files as `inka serve` reads them at the moment of the request.
 *
 * The page is never cached and never embedded in the served HTML. Its shape
 * is defined in Rust and its TypeScript type is generated from that
 * definition (`src/generated/`); the core that computes it is built from the
 * same source as the `inka` that serves the files.
 */

import type { Page } from '../generated/Page'
import { choiceOf, computePage, sessionStartFailure } from './project'

/** Raised when the page could not be obtained at all. */
export class SourceError extends Error {
  override readonly name = 'SourceError'
}

/**
 * The page named by `url` — `page`, with the queue choice as its query —
 * computed from the project as the server reads it now.
 *
 * @throws {SourceError} when the project cannot be read or the page cannot
 * be computed.
 */
export async function loadPage(url: string, signal?: AbortSignal): Promise<Page> {
  try {
    return await computePage(choiceOf(url), signal)
  } catch (error) {
    throw new SourceError(error instanceof Error ? error.message : String(error))
  }
}

/** Why the session of this page did not start, when it did not. */
export function startFailure(): string | null {
  return sessionStartFailure()
}
