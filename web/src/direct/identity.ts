/**
 * Who the application opened directly records as: the certificate the
 * issuer gives the browser's key after a login with GitHub, renewed as it
 * nears its end, as `inka auth` does for a device's key.
 *
 * - A certificate is asked for with a challenge the key signs, under the
 *   namespace of a request, and the login of the review app.
 * - It is renewed when fewer than 7 days of it are left, with a challenge
 *   the key signs under the namespace of a renewal, while the login is fewer
 *   than 90 days old; past that, the user logs in again.
 * - A key the owner stopped gets no certificate: a new key is made in its
 *   place, as `inka auth` does.
 */

import type { Core } from '../model/core'
import type { DirectConfig } from './config'
import { IssuerError, post } from './issuer'
import { type BrowserKey, keptKey, newKey } from './key'
import { generationOf, IDENTITY_LOCK, NAMES, stillLoggedIn, type Store } from './store'
import { type Locking, type TokenKeeper, webLocks } from './tokens'

/** The time now, in Unix seconds. */
export type Clock = () => number

const nowSeconds: Clock = () => Date.now() / 1000

/** The sshsig namespace of the proof that asks for a certificate. */
export const REQUEST_NAMESPACE = 'certificate-request@inka-project.org'

/** The sshsig namespace of the proof that asks for a renewal. */
export const RENEWAL_NAMESPACE = 'certificate-renewal@inka-project.org'

/** How long before its end a certificate is renewed: 7 days. */
export const RENEW_BEFORE_SECONDS = 7 * 24 * 60 * 60

/** For how many days after the login a certificate is renewed: 90. */
export const LOGIN_DAYS = 90

/** What the page reads of a certificate (`certificateSummary` of the core). */
export interface Summary {
  reviewer: string
  display_name: string
  provider: string
  account: string
  key_fingerprint: string
  valid_after: number
  valid_before: number
  logged_in: string | null
}

/** The certificate the browser holds, with what is read of it. */
export interface Held {
  certificate: string
  summary: Summary
}

/** The login of the review app, as the issuer takes it in a request. */
const login = (token: string) => ({ provider: 'github-web', access_token: token })

/** The challenge the issuer hands out. */
async function challenge(config: DirectConfig, fetcher: typeof fetch): Promise<string> {
  const answer = await post<{ challenge: string }>(config.issuer, '/challenge', {}, fetcher)
  return answer.challenge
}

/** The sshsig, base64, of `key` over the characters of `text` under `namespace`. */
async function proof(core: Core, key: BrowserKey, namespace: string, text: string): Promise<string> {
  const message = new TextEncoder().encode(text)
  const signature = await key.sign(core.signedData(namespace, message))
  return core.sshsig(key.publicKey, namespace, message, signature)
}

/** `certificate` with what is read of it. */
function held(core: Core, certificate: string): Held {
  return { certificate, summary: JSON.parse(core.certificateSummary(certificate)) as Summary }
}

/** The certificate the browser holds, if any. */
export async function heldCertificate(core: Core, store: Store): Promise<Held | undefined> {
  const certificate = await store.get<string>(NAMES.certificate)
  if (certificate === undefined) return undefined
  try {
    return held(core, certificate)
  } catch {
    // One no issuer inka ships stands behind: as if none.
    return undefined
  }
}

/** Asks for a certificate for `key` with the login of `token`. */
async function certify(
  config: DirectConfig,
  core: Core,
  key: BrowserKey,
  token: string,
  fetcher: typeof fetch,
): Promise<string> {
  const value = await challenge(config, fetcher)
  const answer = await post<{ certificate: string }>(
    config.issuer,
    '/certificate',
    {
      public_key: core.publicKeyLine(key.publicKey),
      challenge: value,
      signature: await proof(core, key, REQUEST_NAMESPACE, value),
      login: login(token),
    },
    fetcher,
  )
  return answer.certificate
}

/**
 * Makes a key if the browser has none, asks for its certificate with the
 * login the tokens hold, and keeps it. A key the owner stopped is replaced
 * by a new one, certified in the same login.
 *
 * One tab at a time does this (`IDENTITY_LOCK`), so that two logins finishing
 * at once in two tabs do not keep one tab's key with the other's
 * certificate: the second finds the first's key and has that certified. A
 * logout meanwhile makes it keep nothing; so does one since `generation`,
 * the login's when the login started, when it is given.
 */
export async function issue(
  config: DirectConfig,
  core: Core,
  store: Store,
  tokens: TokenKeeper,
  fetcher: typeof fetch = fetch,
  locking: Locking = webLocks,
  since?: number,
): Promise<Held> {
  const generation = since ?? (await generationOf(store))
  await stillLoggedIn(store, generation)
  // The token first: renewing it takes the lock this holds below.
  const token = await tokens.access()
  return locking(IDENTITY_LOCK, async () => {
    await stillLoggedIn(store, generation)
    let key = await keptKey(store)
    if (key === undefined) key = await newKey(store)
    let certificate: string
    try {
      certificate = await certify(config, core, key, token, fetcher)
    } catch (error) {
      if (!(error instanceof IssuerError && error.code === 'key_stopped')) throw error
      await stillLoggedIn(store, generation)
      await store.delete(NAMES.certificate)
      key = await newKey(store)
      certificate = await certify(config, core, key, token, fetcher)
    }
    await stillLoggedIn(store, generation)
    await store.put(NAMES.certificate, certificate)
    return held(core, certificate)
  })
}

/** What the browser's certificate needs, at `now` (Unix seconds). */
export type Due = 'none' | 'renewal' | 'login'

/** The UTC day `day` (`YYYY-MM-DD`) at its start, in Unix seconds. */
const dayStart = (day: string) => Date.parse(`${day}T00:00:00Z`) / 1000

export function due(summary: Summary, now: number): Due {
  const loginOver =
    summary.logged_in === null || now >= dayStart(summary.logged_in) + LOGIN_DAYS * 24 * 60 * 60
  if (summary.valid_before - now >= RENEW_BEFORE_SECONDS) return 'none'
  if (loginOver) return now < summary.valid_before ? 'none' : 'login'
  return 'renewal'
}

/**
 * Renews the certificate when fewer than 7 days of it are left, with the
 * browser's key alone. An expired one past the login's 90 days, or one the
 * issuer will not renew, is dropped: the user logs in again.
 *
 * One tab at a time renews (`IDENTITY_LOCK`); a tab that waited finds the
 * certificate another tab renewed and uses it. Whether what is held is still
 * valid is asked of `clock` again once the issuer has answered, since the
 * answer can come after the certificate's end.
 */
export async function renewIfDue(
  config: DirectConfig,
  core: Core,
  store: Store,
  current: Held,
  fetcher: typeof fetch = fetch,
  clock: Clock = nowSeconds,
  locking: Locking = webLocks,
): Promise<Held | undefined> {
  if (due(current.summary, clock()) === 'none') return current
  const generation = await generationOf(store)
  return locking(IDENTITY_LOCK, async () => {
    await stillLoggedIn(store, generation)
    // Another tab may have renewed it while this one waited.
    const latest = (await heldCertificate(core, store)) ?? current
    const need = due(latest.summary, clock())
    if (need === 'none') return latest
    const key = await keptKey(store)
    if (need === 'login' || key === undefined) {
      await store.delete(NAMES.certificate)
      return undefined
    }
    let renewed: string
    try {
      const value = await challenge(config, fetcher)
      const answer = await post<{ certificate: string }>(
        config.issuer,
        '/renew',
        {
          certificate: latest.certificate,
          challenge: value,
          signature: await proof(core, key, RENEWAL_NAMESPACE, value),
        },
        fetcher,
      )
      renewed = answer.certificate
    } catch {
      // Refused (past the login's days, or the key was stopped), or the
      // issuer could not be reached: what is held is used to its end, asked
      // of the clock now that the answer has come; then the user logs in.
      if (clock() < latest.summary.valid_before) return latest
      await stillLoggedIn(store, generation)
      await store.delete(NAMES.certificate)
      return undefined
    }
    await stillLoggedIn(store, generation)
    await store.put(NAMES.certificate, renewed)
    return held(core, renewed)
  })
}

/** What logging out did. */
export interface LogOutResult {
  /** Why the key could not be stopped, when it was to be and was not; the browser is cleared all the same. */
  stopFailure?: string
}

/** The channel a tab tells the others of a logout on. */
export const LOGOUT_CHANNEL = 'inka-logout'

/**
 * Logs out: deletes the tokens, the key, its certificate and the work not
 * sent, and starts a new generation of the login, so that an operation
 * another tab started before does not keep what it gets afterwards. With
 * `stop`, for a device that is not the user's, the key is first stopped at
 * the issuer, so that no certificate is given to it again; the browser is
 * cleared even when that fails, and the failure is returned.
 */
export async function logOut(
  config: DirectConfig,
  store: Store,
  tokens: TokenKeeper,
  stop: boolean,
  current: Held | undefined,
  fetcher: typeof fetch = fetch,
  locking: Locking = webLocks,
  announce: () => void = tellOtherTabs,
): Promise<LogOutResult> {
  const result: LogOutResult = {}
  if (stop && current !== undefined) {
    try {
      const token = await tokens.access()
      await post(
        config.issuer,
        '/stop',
        { login: login(token), key_fingerprint: current.summary.key_fingerprint },
        fetcher,
      )
    } catch (error) {
      result.stopFailure = error instanceof Error ? error.message : String(error)
    }
  }
  await locking(IDENTITY_LOCK, async () => {
    const next = (await generationOf(store)) + 1
    await store.clear()
    await store.put(NAMES.generation, next)
  })
  announce()
  return result
}

/** Tells the other tabs of this origin that the user logged out. */
function tellOtherTabs(): void {
  if (typeof BroadcastChannel === 'undefined') return
  const channel = new BroadcastChannel(LOGOUT_CHANNEL)
  channel.postMessage('logged-out')
  channel.close()
}
