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
import { ISSUER_TIMEOUT_MS, IssuerError, post } from './issuer'
import { type BrowserKey, fingerprintOf, keptKey, newKey } from './key'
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

/**
 * The page's core is older than a certificate the browser holds or was just
 * given: one under an issuer key the core does not trust yet, which the
 * issuer started signing with after this page was loaded. Nothing is
 * deleted; reloading the page loads the core that trusts the key.
 */
export class CoreTooOld extends Error {
  constructor() {
    super('the certificate is under an issuer key newer than this page; reload the page')
    this.name = 'CoreTooOld'
  }
}

/** Whether `error`, of the core reading a certificate, says no issuer key it trusts signed it. */
const untrustedIssuer = (error: unknown) =>
  error instanceof Error && error.message.includes('under any of the issuer keys inka trusts')

/**
 * The certificate the browser holds, if any.
 *
 * @throws `CoreTooOld` when it is under an issuer key this page's core does
 * not trust: a newer page does, and the certificate is kept for it.
 */
export async function heldCertificate(core: Core, store: Store): Promise<Held | undefined> {
  const certificate = await store.get<string>(NAMES.certificate)
  if (certificate === undefined) return undefined
  try {
    return held(core, certificate)
  } catch (error) {
    if (untrustedIssuer(error)) throw new CoreTooOld()
    // One that does not even read as a certificate: as if none.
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

/** GitHub's API, which tells whose a token is. */
export const GITHUB_API = 'https://api.github.com'

/** The account `token` logs in as, `github:<account number>`, as a certificate's summary names it. */
async function accountOf(token: string, fetcher: typeof fetch): Promise<string> {
  let answer: Response
  try {
    answer = await fetcher(`${GITHUB_API}/user`, {
      headers: { Accept: 'application/vnd.github+json', Authorization: `Bearer ${token}` },
      signal: AbortSignal.timeout(ISSUER_TIMEOUT_MS),
    })
  } catch {
    throw new Error('GitHub could not be asked whose the login is')
  }
  if (!answer.ok) throw new Error(`GitHub did not say whose the login is (${answer.status})`)
  const user = (await answer.json()) as { id?: unknown }
  if (typeof user.id !== 'number') throw new Error('GitHub did not say whose the login is')
  return `github:${user.id}`
}

/** The account a certificate is of, as `NAMES.keyAccount` keeps it. */
const accountOfSummary = (summary: Summary) => `${summary.provider}:${summary.account}`

/** The login a certificate is asked for with: its access token, and its generation. */
export interface LoginOf {
  token: string
  generation: number
}

/**
 * Makes a key if the browser has none, asks for its certificate with the
 * login `of` (the tokens kept, at the generation now, when not given), and
 * keeps it. A key the owner stopped is replaced by a new one, certified in
 * the same login; so is a key certified for another account than the
 * login's, so that two accounts never share a key, which either could stop.
 *
 * One tab at a time does this (`IDENTITY_LOCK`), so that two logins finishing
 * at once in two tabs do not keep one tab's key with the other's
 * certificate. A logout or another login since the login's generation makes
 * it keep nothing.
 */
export async function issue(
  config: DirectConfig,
  core: Core,
  store: Store,
  tokens: TokenKeeper,
  fetcher: typeof fetch = fetch,
  locking: Locking = webLocks,
  of?: LoginOf,
): Promise<Held> {
  const generation = of?.generation ?? (await generationOf(store))
  await stillLoggedIn(store, generation)
  // The token first: renewing it takes the lock this holds below.
  const token = of?.token ?? (await tokens.access())
  // Whose the login is, asked before the lock is taken, as the token is.
  const account = await accountOf(token, fetcher)
  return locking(IDENTITY_LOCK, async () => {
    await stillLoggedIn(store, generation)
    let key = await keptKey(store)
    const sameAccount = (await store.get<string>(NAMES.keyAccount)) === account
    if (key === undefined || !sameAccount) {
      // No key, a key of another account, or one whose account is not known.
      await store.delete(NAMES.certificate)
      await store.delete(NAMES.keyAccount)
      key = await newKey(store)
    }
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
    let got: Held
    try {
      got = held(core, certificate)
    } catch (error) {
      // Under an issuer key newer than this page: a reload asks again with
      // the core that trusts it; this certificate is not kept unread.
      if (untrustedIssuer(error)) throw new CoreTooOld()
      throw error
    }
    await store.putAll({ [NAMES.certificate]: certificate, [NAMES.keyAccount]: accountOfSummary(got.summary) })
    return got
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
 * issuer will not renew, is dropped: the user logs in again. A renewed one
 * the page's core does not trust is not kept in place of what is held; once
 * what is held has ended, `CoreTooOld` is thrown when that renewed one is
 * under an issuer key newer than the page, which a reload then trusts.
 *
 * One tab at a time renews (`IDENTITY_LOCK`); a tab that waited finds the
 * certificate another tab renewed and uses it, and one that finds none, which
 * a newer login removed, renews nothing. Whether what is held is still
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
    // Another tab may have renewed it while this one waited: what is held now
    // is renewed, never `current`. None held means a newer login removed it
    // (its certificate is not had yet, or its issuance failed): the user logs
    // in again, and the certificate of the login before is not renewed beside
    // that login's tokens.
    const stored = await store.get<string>(NAMES.certificate)
    if (stored === undefined) return undefined
    const latest = stored === current.certificate ? current : await heldCertificate(core, store)
    if (latest === undefined) return undefined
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
    // Read before it is kept: one this core does not trust (an issuer key
    // newer than this page's core) replaces nothing, and what is held is used
    // to its end, as when the issuer refuses.
    let got: Held
    try {
      got = held(core, renewed)
    } catch (error) {
      if (clock() < latest.summary.valid_before) return latest
      // Under an issuer key newer than this page: the page is reloaded to
      // have the core that trusts it; what is held is not deleted for that.
      if (untrustedIssuer(error)) throw new CoreTooOld()
      await stillLoggedIn(store, generation)
      await store.delete(NAMES.certificate)
      return undefined
    }
    await stillLoggedIn(store, generation)
    await store.put(NAMES.certificate, renewed)
    return got
  })
}

/** What logging out did. */
export interface LogOutResult {
  /** Why the key could not be stopped, when it was to be and was not; the browser is cleared all the same. */
  stopFailure?: string
}

/** The channel a tab tells the others of a logout, or of a login it finished, on. */
export const LOGOUT_CHANNEL = 'inka-logout'

/** The message of a login finished, on `LOGOUT_CHANNEL`; any other but `LOGIN_CHANGED` is a logout. */
export const LOGGED_IN = 'logged-in'

/**
 * The message, on `LOGOUT_CHANNEL`, of a login whose tokens are kept, which
 * removed the certificate of the login before, and whose own certificate may
 * not be had yet: a tab opens what the browser holds again, as on `LOGGED_IN`.
 */
export const LOGIN_CHANGED = 'login-changed'

/**
 * The login is not the one the page showed when the user asked to log out:
 * another tab logged in or out since. Nothing was cleared or stopped; the page
 * shows what the browser holds now, and the user asks again.
 */
export class LoginChanged extends Error {
  constructor() {
    super('the login changed in another tab since this page showed it; nothing was logged out')
    this.name = 'LoginChanged'
  }
}

/**
 * Logs out: deletes the tokens, the key, its certificate and the work not
 * sent, and starts a new generation of the login, in one write, so that an
 * operation another tab started before does not keep what it gets
 * afterwards. With `stop`, for a device that is not the user's, the key the
 * browser holds is first stopped at the issuer, so that no certificate is
 * given to it again: under the same lock as the deletion, so that no other
 * tab replaces the key between the two, and the issuer's answer must name
 * that key. The stop is asked for only with a login of the account the key
 * was certified for, which alone may stop it. The browser is cleared even
 * when the stop fails or is not asked for, and why is returned; with `stop`
 * and no key left to stop (another tab logged out meanwhile), that is
 * returned too, since nothing confirms the key was stopped.
 *
 * `shown` is the generation of the login the page showed when the user
 * asked: when the login is another by then (a login or logout in another
 * tab), nothing is stopped or cleared, and `LoginChanged` is thrown, so that
 * a page that still shows an older login does not end, or stop the key of, a
 * newer one.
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
  shown?: number,
): Promise<LogOutResult> {
  const result: LogOutResult = {}
  const failed = (error: unknown) => {
    result.stopFailure = error instanceof Error ? error.message : String(error)
  }
  // The token, and whose it is, first: renewing it takes the lock this
  // holds below, and asking GitHub is not done under it.
  let token: string | undefined
  let account: string | undefined
  if (stop && current !== undefined) {
    try {
      token = await tokens.access()
      account = await accountOf(token, fetcher)
    } catch (error) {
      token = undefined
      failed(error)
    }
  }
  await locking(IDENTITY_LOCK, async () => {
    if (shown !== undefined && (await generationOf(store)) !== shown) throw new LoginChanged()
    const key = token === undefined ? undefined : await keptKey(store)
    // Only the account the key was certified for may stop it: the tokens may
    // be of another login that has not replaced the key yet. The issuer would
    // refuse; the stop is not asked for, and the user is told before anything
    // is taken for stopped.
    const owner = await store.get<string>(NAMES.keyAccount)
    if (token !== undefined && key !== undefined && owner !== account) {
      failed(
        new Error(
          `the login is of ${account ?? 'an unknown account'}, not of ${owner ?? 'the account'} the key was certified for; ` +
            'log in as that account, or stop the key with inka auth --stop',
        ),
      )
    } else if (token !== undefined && key === undefined) {
      failed(new Error('the browser held no key to stop any more (another tab logged out meanwhile); the issuer was not asked'))
    } else if (token !== undefined && key !== undefined) {
      try {
        const fingerprint = await fingerprintOf(key.publicKey)
        const answer = await post<{ row?: { key_fingerprint?: unknown } }>(
          config.issuer,
          '/stop',
          { login: login(token), key_fingerprint: fingerprint },
          fetcher,
        )
        if (answer.row?.key_fingerprint !== fingerprint) {
          failed(new Error(`the issuer did not say it stopped this browser's key ${fingerprint}`))
        }
      } catch (error) {
        failed(error)
      }
    }
    await store.clearTo({ [NAMES.generation]: (await generationOf(store)) + 1 })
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
