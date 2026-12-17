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
 * - A key the owner stopped gets no certificate: a login makes a new key in
 *   its place, as `inka auth` does.
 *
 * Nothing here compares generations: what may be written is the store's to
 * say (`store.ts`).
 */

import type { Core } from '../model/core'
import type { DirectConfig } from './config'
import { countHeld } from './held'
import { ISSUER_TIMEOUT_MS, IssuerError, post } from './issuer'
import { type BrowserKey, browserKey, fingerprintOf } from './key'
import { LoginChanged, type SessionAt } from './store'
import { type Locking, TokenKeeper, webLocks } from './tokens'

/** What needs no core: the settings, and the browser's network, clock and locks. */
export interface Network {
  config: DirectConfig
  fetcher: typeof fetch
  /** The time now, in milliseconds. */
  now: () => number
  locking: Locking
}

/** What the login works with: the network, and the core, which reads certificates and builds what a key signs. */
export interface Browser extends Network {
  core: Core
}

/** The browser's network as it is; a test replaces parts of it. */
export function network(config: DirectConfig): Network {
  return { config, fetcher: (input, init) => fetch(input, init), now: Date.now, locking: webLocks }
}

/** The browser as it is, with the core `core`. */
export function browser(config: DirectConfig, core: Core): Browser {
  return { ...network(config), core }
}

/** The time now, in Unix seconds. */
export const seconds = (of: Network) => of.now() / 1000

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

/** A certificate with what is read of it. */
export interface Held {
  certificate: string
  summary: Summary
}

/** The login of the review app, as the issuer takes it in a request. */
const loginOf = (token: string) => ({ provider: 'github-web', access_token: token })

/** The challenge the issuer hands out. */
async function challenge(of: Browser): Promise<string> {
  const answer = await post<{ challenge: string }>(of.config.issuer, '/challenge', {}, of.fetcher)
  return answer.challenge
}

/** The sshsig, base64, of `key` over the characters of `text` under `namespace`. */
async function proof(core: Core, key: BrowserKey, namespace: string, text: string): Promise<string> {
  const message = new TextEncoder().encode(text)
  const signature = await key.sign(core.signedData(namespace, message))
  return core.sshsig(key.publicKey, namespace, message, signature)
}

/**
 * The page's core is older than a certificate: one under an issuer key the
 * core does not trust, which the issuer began to sign with after this page
 * was loaded. Nothing is deleted for it; a reload loads the core the
 * application serves now, which trusts the key once the application is
 * deployed with it.
 */
export class CoreTooOld extends Error {
  constructor() {
    super('the certificate is under an issuer key newer than this page; reload the page')
    this.name = 'CoreTooOld'
  }
}

/**
 * Whether `error`, of the core reading a certificate, says its signer is
 * none of the issuer keys the core ships: the core names that error so
 * (`certificateSummary`). A certificate that names a key the core ships and
 * does not verify, as one with an empty validity, is not such an error: no
 * newer core reads it.
 */
const untrustedIssuer = (error: unknown) => error instanceof Error && error.name === 'UnknownIssuerKey'

/**
 * `certificate` with what is read of it.
 *
 * @throws `CoreTooOld` when its signer is none of the issuer keys the core
 * ships, and the core's own error when it does not hold for another reason,
 * or does not read as a certificate at all.
 */
export function held(core: Core, certificate: string): Held {
  try {
    return { certificate, summary: JSON.parse(core.certificateSummary(certificate)) as Summary }
  } catch (error) {
    throw untrustedIssuer(error) ? new CoreTooOld() : error
  }
}

/** The account a certificate is of, as a login's record names it. */
export const accountOfSummary = (summary: Summary) => `${summary.provider}:${summary.account}`

/** Asks the issuer for a certificate for `key` with the login of `token`. */
export async function certify(of: Browser, key: BrowserKey, token: string): Promise<string> {
  const value = await challenge(of)
  const answer = await post<{ certificate: string }>(
    of.config.issuer,
    '/certificate',
    {
      public_key: of.core.publicKeyLine(key.publicKey),
      challenge: value,
      signature: await proof(of.core, key, REQUEST_NAMESPACE, value),
      login: loginOf(token),
    },
    of.fetcher,
  )
  return answer.certificate
}

/** GitHub's API, which tells whose a token is. */
export const GITHUB_API = 'https://api.github.com'

/** The account `token` logs in as, `github:<account number>`, as a certificate's summary names it. */
export async function accountOf(token: string, fetcher: typeof fetch): Promise<string> {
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

/** What a certificate needs, at `now` (Unix seconds). */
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
 * The certificate of the login `session` shows, renewed first when fewer
 * than 7 days of it are left, with the login's key alone; none when there
 * is no login, or when the certificate has ended and cannot be renewed (past
 * the login's 90 days, or refused): the user logs in again. Nothing is
 * deleted for that.
 *
 * A renewed certificate is read by the core before it is written, and is
 * written in place of the one it renews and of no other. When the issuer
 * cannot be reached or refuses, or gives one the core does not hold, the
 * certificate held is used to its end, asked of the clock again once the
 * issuer has answered.
 *
 * @throws `LoginChanged` when the login is no longer the one `session` shows.
 * @throws `CoreTooOld` when the certificate held, which a newer page wrote,
 * is under an issuer key this page's core does not trust, or when the one
 * held has ended and its renewal is under such a key: a reload reads it.
 */
export async function renewIfDue(of: Browser, session: SessionAt): Promise<Held | undefined> {
  const login = await session.login()
  if (login === null) return undefined
  let latest: Held
  try {
    latest = held(of.core, login.certificate)
  } catch (error) {
    if (error instanceof CoreTooOld) throw error
    return undefined
  }
  const need = due(latest.summary, seconds(of))
  if (need === 'none') return latest
  if (need === 'login') return undefined
  const toItsEnd = () => (seconds(of) < latest.summary.valid_before ? latest : undefined)
  let renewed: Held
  try {
    const value = await challenge(of)
    const answer = await post<{ certificate: string }>(
      of.config.issuer,
      '/renew',
      {
        certificate: latest.certificate,
        challenge: value,
        signature: await proof(of.core, browserKey(login.key), RENEWAL_NAMESPACE, value),
      },
      of.fetcher,
    )
    renewed = held(of.core, answer.certificate)
    if (
      renewed.summary.key_fingerprint !== latest.summary.key_fingerprint ||
      accountOfSummary(renewed.summary) !== login.account
    ) {
      throw new Error('the issuer renewed another certificate')
    }
  } catch (error) {
    // Not when the login changed while the issuer was asked: the certificate
    // read before is then another login's, or no one's.
    await session.login()
    const still = toItsEnd()
    // Renewed under an issuer key newer than this page: not written, and
    // what is held is used to its end; past it, a reload renews with the
    // core that trusts the key.
    if (still === undefined && error instanceof CoreTooOld) throw error
    return still
  }
  // Only the certificate is changed, in the login held when it is written.
  // Two tabs that renew at once each write a certificate that holds; the
  // later one stays.
  await session.commit((now) => now && { ...now, certificate: renewed.certificate })
  return renewed
}

/** What logging out did. */
export interface LogOutResult {
  /** The generation the logout started: that of the browser with no login. */
  generation: number
  /** Why the key could not be stopped, when it was to be and was not; the browser is cleared all the same. */
  stopFailure?: string
}

/** How the stop of a key went, when one was asked for: why it failed, or nothing when the issuer stopped it. */
export interface Stop {
  failure?: string
}

/**
 * A logout was refused because the login changed in another tab, after the
 * issuer had been asked to stop the key: nothing was cleared, and how the
 * stop went is still told, by the tab that asked.
 */
export class LogoutRefused extends LoginChanged {
  constructor(readonly stop: Stop) {
    super()
    this.name = 'LogoutRefused'
  }
}

/**
 * More work is held in the browser, and not sent, than the user was told the
 * logout deletes: nothing was cleared. `held` is how much is held now, and
 * `stop` how the stop went, when the issuer had been asked to stop the key
 * by then.
 */
export class MoreHeld extends Error {
  constructor(
    readonly held: number,
    readonly stop?: Stop,
  ) {
    super(`${held} judgements are held in this browser and not sent`)
    this.name = 'MoreHeld'
  }
}

/**
 * Asks the issuer to stop the key of `fingerprint` with the login of
 * `session`. As any request made with the token, it is made once more with
 * the latest token when the issuer refuses the first (401). `asked` is told
 * each time the issuer is asked.
 */
async function stopKey(of: Network, session: SessionAt, fingerprint: string, asked: () => void): Promise<void> {
  const tokens = new TokenKeeper(session, of.config.issuer, of.fetcher, of.locking, of.now)
  const ask = (token: string) => {
    asked()
    return post<{ row?: { key_fingerprint?: unknown } }>(
      of.config.issuer,
      '/stop',
      { login: loginOf(token), key_fingerprint: fingerprint },
      of.fetcher,
    )
  }
  const token = await tokens.access()
  let answer: { row?: { key_fingerprint?: unknown } }
  try {
    answer = await ask(token)
  } catch (error) {
    if (!(error instanceof IssuerError && error.status === 401)) throw error
    answer = await ask(await tokens.access(token))
  }
  if (answer.row?.key_fingerprint !== fingerprint) {
    throw new Error(`the issuer did not say it stopped this browser's key ${fingerprint}`)
  }
}

/**
 * Logs out of the login `session` shows: deletes the login and the work not
 * sent and starts a new generation, in one write, so that nothing another
 * tab began under the login is written after it. It needs no core.
 *
 * With `stop`, for a device that is not the user's, the login's key is first
 * stopped at the issuer, with the login's own token, so that no certificate
 * is given to it again; the issuer's answer must name that key. The browser
 * is cleared even when the stop fails, and why is returned.
 *
 * `confirmed` is how many judgements held and not sent, for every branch and
 * user, the user was told the logout deletes. It deletes no more: the count
 * is read before the issuer is asked anything, and again in the write that
 * clears.
 *
 * @throws `LoginChanged` when the login is no longer the one `session`
 * shows: nothing is cleared. It is a `LogoutRefused`, which says how the stop
 * went, when the issuer had been asked to stop the key by then.
 * @throws `MoreHeld` when more is held than `confirmed`: nothing is cleared.
 */
export async function logOut(
  of: Network,
  session: SessionAt,
  stop: boolean,
  confirmed = 0,
): Promise<LogOutResult> {
  const login = await session.login()
  const before = countHeld(await session.store.kept())
  if (before > confirmed) throw new MoreHeld(before)
  // How the stop went, once it is known.
  let stopped: Stop | undefined
  let asked = false
  if (stop && login === null) {
    stopped = { failure: 'this browser holds no key to stop' }
  } else if (stop && login !== null) {
    try {
      await stopKey(of, session, await fingerprintOf(login.key.publicKey), () => {
        asked = true
      })
      stopped = {}
    } catch (error) {
      const failure = error instanceof Error ? error.message : String(error)
      if (error instanceof LoginChanged) {
        if (!asked) throw error
        throw new LogoutRefused({ failure: `the issuer refused the login's token, and ${failure}` })
      }
      stopped = { failure }
    }
  }
  let generation: number
  try {
    generation = (
      await session.commit(() => null, {
        advance: true,
        clear: true,
        refuse: (kept) => {
          const held = countHeld(kept)
          return held > confirmed ? new MoreHeld(held, asked ? stopped : undefined) : undefined
        },
      })
    ).generation
  } catch (error) {
    if (error instanceof LoginChanged && asked && stopped !== undefined) throw new LogoutRefused(stopped)
    throw error
  }
  return stopped?.failure === undefined ? { generation } : { generation, stopFailure: stopped.failure }
}

/**
 * The channel a page tells the other tabs of the origin on, once it has
 * logged in or out: the message is the generation that started.
 */
export const SESSION_CHANNEL = 'inka-session'
