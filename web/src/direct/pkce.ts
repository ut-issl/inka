/**
 * The login of the application opened directly: a redirect to GitHub with
 * PKCE (RFC 7636), so that a code caught on its way back is of no use
 * without the verifier this tab keeps.
 */

import type { DirectConfig } from './config'

/** GitHub's page that asks the user to let the review app act for them. */
export const AUTHORIZE_URL = 'https://github.com/login/oauth/authorize'

/** The path GitHub redirects back to, under the application's origin. */
export const CALLBACK_PATH = '/auth/callback'

const base64url = (bytes: Uint8Array) =>
  btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '')

/** A new random value of `bytes` bytes, base64url without padding. */
export function randomText(bytes = 32): string {
  return base64url(crypto.getRandomValues(new Uint8Array(bytes)))
}

/** The S256 challenge of `verifier`. */
export async function challengeOf(verifier: string): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier))
  return base64url(new Uint8Array(digest))
}

/** The URL GitHub asks the user at, for a login of `config`'s review app. */
export function authorizeUrl(config: DirectConfig, challenge: string, state: string): string {
  const url = new URL(AUTHORIZE_URL)
  url.searchParams.set('client_id', config.githubClientId)
  url.searchParams.set('redirect_uri', `${config.origin}${CALLBACK_PATH}`)
  url.searchParams.set('state', state)
  url.searchParams.set('code_challenge', challenge)
  url.searchParams.set('code_challenge_method', 'S256')
  return url.toString()
}

/** What a tab keeps of a login it started, until GitHub sends the user back. */
export interface Pending {
  verifier: string
  state: string
  /** Where the user was, to go back to once logged in. */
  returnTo: string
  /**
   * The login's generation when the login started: a logout since, in any
   * tab, makes the login keep nothing when GitHub sends the user back.
   */
  generation: number
}

const PENDING = 'inka-login'

/** Keeps `pending` in this tab only: another tab cannot finish the login. */
export function keepPending(pending: Pending, storage: Storage = sessionStorage): void {
  storage.setItem(PENDING, JSON.stringify(pending))
}

/**
 * The login this tab started, when `state` is its state, taken out so that
 * it is finished once. A redirect with another state, or with none, is not
 * this login's: it takes nothing out, and the login can still be finished.
 */
export function takePending(state: string | null, storage: Storage = sessionStorage): Pending | null {
  const pending = pendingOf(storage.getItem(PENDING))
  if (pending === null || pending.state !== state) return null
  storage.removeItem(PENDING)
  return pending
}

function pendingOf(text: string | null): Pending | null {
  if (text === null) return null
  try {
    const value = JSON.parse(text) as Partial<Pending>
    if (
      typeof value.verifier === 'string' &&
      typeof value.state === 'string' &&
      typeof value.returnTo === 'string' &&
      Number.isInteger(value.generation)
    ) {
      return {
        verifier: value.verifier,
        state: value.state,
        returnTo: value.returnTo,
        generation: value.generation as number,
      }
    }
  } catch {
    // Not one: as if none.
  }
  return null
}
