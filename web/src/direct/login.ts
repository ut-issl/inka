/**
 * Logging in and out of the application opened directly, and what the page
 * holds of the login when it opens.
 */

import type { Core } from '../model/core'
import type { DirectConfig } from './config'
import { type Clock, CoreTooOld, type Held, heldCertificate, issue, renewIfDue } from './identity'
import { authorizeUrl, CALLBACK_PATH, challengeOf, keepPending, randomText, takePending } from './pkce'
import { generationOf, type Store } from './store'
import type { TokenKeeper } from './tokens'

/** What the page holds of the login. */
export type LoginState =
  /** The application has no review app yet: no one can log in. */
  | { status: 'unavailable' }
  /** Not logged in: the page is read-only. */
  | { status: 'visitor' }
  /** Logged in, with a certificate that signs what the user records. */
  | { status: 'signed-in'; held: Held }
  /** The login is over (expired, or GitHub no longer takes it): log in again. */
  | { status: 'login-again'; reason: string }
  /**
   * The certificate held is not valid yet by this browser's clock, which is
   * then behind: nothing is signed until it is. The certificate is kept.
   */
  | { status: 'clock-behind'; validAfter: number }
  /**
   * The browser holds a certificate under an issuer key newer than the core
   * this page loaded: the page is older than the certificate, and the user
   * reloads it to have the core that trusts that key. Nothing is deleted.
   */
  | { status: 'reload' }

/**
 * Sends the user to GitHub to log in, and back to where they are afterwards.
 * The login's generation now is kept with it: a logout before GitHub sends
 * the user back ends this login too.
 */
export async function beginLogin(
  config: DirectConfig,
  store: Store,
  go: (url: string) => void = (url) => window.location.assign(url),
  storage: Storage = sessionStorage,
  here: string = window.location.pathname + window.location.search,
): Promise<void> {
  const verifier = randomText()
  const state = randomText(16)
  const generation = await generationOf(store)
  keepPending({ verifier, state, returnTo: returnToOf(here), generation }, storage)
  go(authorizeUrl(config, await challengeOf(verifier), state))
}

/**
 * Where to come back to after a login started at `here`: its path and query
 * on this origin, never another host (a path that begins with `//` would
 * name one); `/` from the callback itself, with or without its query, which
 * a finished or failed login has already used.
 */
export function returnToOf(here: string): string {
  const url = new URL(here, 'https://app.invalid')
  if (url.pathname === CALLBACK_PATH) return '/'
  return url.pathname.replace(/^\/+/, '/') + url.search
}

/** Whether `url` is GitHub's redirect back after a login. */
export function isCallback(url: URL): boolean {
  return url.pathname === CALLBACK_PATH
}

/**
 * Finishes a login GitHub redirected back with: checks the state against the
 * one this tab kept, exchanges the code through the issuer, and has the
 * browser's key certified, with this login's token. Returns where to go
 * back to, and the generation of the login. A logout or another login since
 * the login started, in any tab, makes it keep nothing: the code is not even
 * exchanged. `exchanged` is told, with the generation of the new login,
 * once its tokens are kept, and the certificate of the login before is gone
 * with it, so that the other tabs stop showing that login before this one
 * has its certificate, and so that this page knows which login it shows
 * should the certificate not be had.
 *
 * @throws An `Error` saying why, when the redirect is not one this tab asked
 * for or GitHub refused.
 */
export async function finishLogin(
  url: URL,
  config: DirectConfig,
  core: Core,
  store: Store,
  tokens: TokenKeeper,
  fetcher: typeof fetch = fetch,
  storage: Storage = sessionStorage,
  exchanged: (generation: number) => void = () => undefined,
): Promise<{ returnTo: string; held: Held; generation: number }> {
  const pending = takePending(storage)
  const refused = url.searchParams.get('error')
  if (refused !== null) throw new Error(`GitHub did not log you in: ${refused}`)
  const code = url.searchParams.get('code')
  const state = url.searchParams.get('state')
  if (pending === null || code === null || state === null || state !== pending.state) {
    throw new Error('this login was not started from this tab; log in again')
  }
  // The certificate is asked for with this login's own token, at its own
  // generation: not with whatever tokens the browser holds by then.
  const login = await tokens.exchange(code, pending.verifier, pending.generation)
  exchanged(login.generation)
  const held = await issue(config, core, store, tokens, fetcher, undefined, {
    token: login.tokens.access,
    generation: login.generation,
  })
  return { returnTo: pending.returnTo, held, generation: login.generation }
}

/**
 * What the page holds of the login as it opens: the certificate, renewed
 * first when it nears its end.
 */
export async function openingState(
  config: DirectConfig,
  core: Core,
  store: Store,
  tokens: TokenKeeper,
  fetcher: typeof fetch = fetch,
  clock?: Clock,
): Promise<LoginState> {
  if (config.githubClientId === '') return { status: 'unavailable' }
  let current: Held | undefined
  let renewed: Held | undefined
  try {
    current = await heldCertificate(core, store)
    const kept = await tokens.kept()
    if (current === undefined) {
      return kept === undefined
        ? { status: 'visitor' }
        : { status: 'login-again', reason: 'the browser holds no certificate' }
    }
    renewed = await renewIfDue(config, core, store, current, fetcher, clock)
  } catch (error) {
    // A certificate under an issuer key this page's core does not know yet:
    // the page is older than the issuer's key; a reload loads the core that
    // trusts it.
    if (error instanceof CoreTooOld) return { status: 'reload' }
    throw error
  }
  if (renewed === undefined) {
    return { status: 'login-again', reason: 'the certificate has expired' }
  }
  return signedInAt(renewed, (clock ?? (() => Date.now() / 1000))())
}

/**
 * Signed in with `held` at `now` (Unix seconds) while its certificate is
 * valid, up to its `valid_before`, which it is not valid at; a login again
 * from then on. When the certificate is not valid yet, the clock is behind:
 * the issuer dates a certificate five minutes back, so a browser behind it by
 * more cannot use one it was just given.
 */
export function signedInAt(held: Held, now: number): LoginState {
  if (now < held.summary.valid_after) {
    return { status: 'clock-behind', validAfter: held.summary.valid_after }
  }
  if (now >= held.summary.valid_before) {
    return { status: 'login-again', reason: 'the certificate has expired' }
  }
  return { status: 'signed-in', held }
}
