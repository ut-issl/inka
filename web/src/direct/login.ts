/**
 * Logging in to the application opened directly, and what the page holds of
 * the login when it opens.
 */

import {
  accountOf,
  accountOfSummary,
  type Browser,
  certify,
  CoreTooOld,
  type Held,
  held,
  renewIfDue,
  seconds,
} from './identity'
import { IssuerError } from './issuer'
import { browserKey, fingerprintOf, makeKey } from './key'
import { authorizeUrl, CALLBACK_PATH, challengeOf, keepPending, randomText, takePending } from './pkce'
import type { DirectConfig } from './config'
import type { SessionAt, Store } from './store'
import { exchange } from './tokens'

/** What the page holds of the login. */
export type LoginState =
  /** The application has no review app yet: no one can log in. */
  | { status: 'unavailable' }
  /** Not logged in: the page is read-only. */
  | { status: 'visitor' }
  /** Logged in, with a certificate that signs what the user records. */
  | { status: 'signed-in'; held: Held }
  /** The login is over (expired, or the certificate cannot be renewed): log in again. */
  | { status: 'login-again'; reason: string }
  /**
   * The certificate held is not valid yet by this browser's clock, which is
   * then behind: nothing is signed until it is. The login is kept.
   */
  | { status: 'clock-behind'; validAfter: number }
  /**
   * A certificate of the login is under an issuer key newer than this page's
   * core: the page is reloaded to have the core that trusts it. Nothing is
   * deleted.
   */
  | { status: 'reload' }

/**
 * Sends the user to GitHub to log in, and back to where they are afterwards.
 * The login starts from the one the page shows, `session`: its generation is
 * kept with it, so a logout or another login before GitHub sends the user
 * back makes this one write nothing.
 *
 * @throws `LoginChanged` when the login is already another than the page
 * shows: the user is not sent to GitHub.
 */
export async function beginLogin(
  config: DirectConfig,
  session: SessionAt,
  go: (url: string) => void = (url) => window.location.assign(url),
  storage: Storage = sessionStorage,
  here: string = window.location.pathname + window.location.search,
): Promise<void> {
  await session.login()
  const verifier = randomText()
  const state = randomText(16)
  keepPending({ verifier, state, returnTo: returnToOf(here), generation: session.generation }, storage)
  go(authorizeUrl(config, await challengeOf(verifier), state))
}

/**
 * Where to come back to after a login started at `here`: its path and query
 * on this origin, never another host (a path that begins with `//` would
 * name one); `/` from the callback itself, with or without its query, which
 * a finished or failed login has already used.
 */
export function returnToOf(here: string): string {
  // Collapsed before it is parsed, which `//` alone would make fail, and
  // after, since `/.//host` is normalized to a path that begins with `//`.
  const url = new URL(here.replace(/^\/+/, '/'), 'https://app.invalid')
  if (url.pathname === CALLBACK_PATH) return '/'
  return url.pathname.replace(/^\/+/, '/') + url.search
}

/** Whether `url` is GitHub's redirect back after a login. */
export function isCallback(url: URL): boolean {
  return url.pathname === CALLBACK_PATH
}

/** A login finished: where to go back to, its certificate, and the generation it started. */
export interface Finished {
  returnTo: string
  held: Held
  generation: number
}

/**
 * Finishes a login GitHub redirected back with. Everything the login is made
 * of is got first, in memory: the state is checked against the one this tab
 * kept, the code exchanged through the issuer, GitHub asked whose the login
 * is, a key made (the key held is kept when it is the same account's, and
 * replaced when the issuer says it was stopped) and its certificate given and
 * read. Then the login is written, whole, in one write, as a new generation.
 * A step that fails leaves the browser as it was.
 *
 * @throws `LoginChanged` when a logout or another login came, in any tab,
 * since this login started: nothing is written, and the code is not even
 * exchanged when it came before GitHub sent the user back.
 * @throws `CoreTooOld` when the issuer signed the certificate with a key
 * newer than this page's core: nothing is written.
 * @throws An `Error` saying why, when the redirect is not one this tab asked
 * for, or GitHub or the issuer refused.
 */
export async function finishLogin(
  url: URL,
  of: Browser,
  store: Store,
  storage: Storage = sessionStorage,
): Promise<Finished> {
  // A redirect is this tab's login only by its state: any other, whatever it
  // says, uses nothing up and is told nothing of.
  const pending = takePending(url.searchParams.get('state'), storage)
  if (pending === null) throw new Error('this login was not started from this tab; log in again')
  const refused = url.searchParams.get('error')
  if (refused !== null) throw new Error(`GitHub did not log you in: ${refused}`)
  const code = url.searchParams.get('code')
  if (code === null) throw new Error('GitHub sent no code back; log in again')
  // Refused by the store at once when the login changed since it started.
  const before = await store.commit(pending.generation, (login) => login)
  const tokens = await exchange(of.config.issuer, code, pending.verifier, of.fetcher, of.now())
  const account = await accountOf(tokens.access, of.fetcher)
  // The same account keeps its key; another account never gets it.
  let key = before.login?.account === account ? before.login.key : await makeKey()
  let certificate: string
  try {
    certificate = await certify(of, browserKey(key), tokens.access)
  } catch (error) {
    if (!(error instanceof IssuerError && error.code === 'key_stopped')) throw error
    key = await makeKey()
    certificate = await certify(of, browserKey(key), tokens.access)
  }
  const got = held(of.core, certificate)
  if (
    accountOfSummary(got.summary) !== account ||
    got.summary.key_fingerprint !== (await fingerprintOf(key.publicKey))
  ) {
    throw new Error('the issuer gave a certificate for another account or key')
  }
  const { generation } = await store.commit(pending.generation, () => ({ account, tokens, key, certificate }), {
    advance: true,
  })
  return { returnTo: pending.returnTo, held: got, generation }
}

/**
 * What the page holds of the login `session` shows as it opens: the
 * certificate, renewed first when it nears its end.
 *
 * @throws `LoginChanged` when the login changed while it opened.
 */
export async function openingState(of: Browser, session: SessionAt): Promise<LoginState> {
  if (of.config.githubClientId === '') return { status: 'unavailable' }
  const login = await session.login()
  if (login === null) return { status: 'visitor' }
  // Known without asking: the refresh token has ended, so no token can be had.
  if (login.tokens.refreshExpiresAt <= of.now()) {
    return { status: 'login-again', reason: 'the login to GitHub has expired' }
  }
  let current: Held | undefined
  try {
    current = await renewIfDue(of, session)
  } catch (error) {
    if (error instanceof CoreTooOld) return { status: 'reload' }
    throw error
  }
  if (current === undefined) {
    return { status: 'login-again', reason: 'the certificate has expired or cannot be read' }
  }
  return signedInAt(current, seconds(of))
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
