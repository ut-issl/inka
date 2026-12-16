/**
 * The GitHub tokens of the review app, kept in the browser as part of the
 * login's record.
 *
 * The access token lasts 8 hours; the refresh token renews it, through the
 * issuer, which holds the app's secret, and GitHub gives a new refresh token
 * each time, the old one then refused. Tabs of the origin share the tokens,
 * and one tab at a time renews them (a Web Lock): a tab that waited for the
 * lock finds the tokens another tab renewed and uses them. A request a token
 * is refused for is tried once more with the latest token.
 *
 * The Web Lock is only for that: so that two tabs do not spend one refresh
 * token twice. Whether renewed tokens may be written at all is the store's
 * to say, by the login's generation.
 */

import { IssuerError, post } from './issuer'
import type { SessionAt } from './store'

/** The tokens as they are kept: each with the instant it expires at, in milliseconds. */
export interface Tokens {
  access: string
  accessExpiresAt: number
  refresh: string
  refreshExpiresAt: number
}

/** The answer of `POST /github/web/token` and `POST /github/web/refresh`. */
interface Exchanged {
  access_token: string
  expires_in: number
  refresh_token: string
  refresh_token_expires_in: number
}

/** How long before it expires an access token is renewed. */
export const RENEW_BEFORE_MS = 5 * 60 * 1000

/** The name of the Web Lock the tab that renews holds. */
export const LOCK = 'inka-tokens'

/** Runs `act` holding the lock `name`. */
export type Locking = <T>(name: string, act: () => Promise<T>) => Promise<T>

/** Whether the browser has Web Locks, which the login needs. */
export function hasWebLocks(): boolean {
  return typeof navigator !== 'undefined' && navigator.locks !== undefined
}

/**
 * The browser has no Web Locks: two tabs could spend one refresh token
 * twice, so no token is renewed. Every browser whose WebCrypto has Ed25519,
 * which the key needs, has them.
 */
export class NoWebLocks extends Error {
  constructor() {
    super('this browser has no Web Locks, which the login needs; use a current browser')
    this.name = 'NoWebLocks'
  }
}

/** The browser's Web Locks; refused with `NoWebLocks` where there are none. */
export const webLocks: Locking = (name, act) =>
  hasWebLocks()
    ? (navigator.locks.request(name, act) as Promise<Awaited<ReturnType<typeof act>>>)
    : Promise.reject(new NoWebLocks())

/** The login is over: the user must log in again. */
export class LoginNeeded extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'LoginNeeded'
  }
}

const kept = (exchanged: Exchanged, now: number): Tokens => ({
  access: exchanged.access_token,
  accessExpiresAt: now + exchanged.expires_in * 1000,
  refresh: exchanged.refresh_token,
  refreshExpiresAt: now + exchanged.refresh_token_expires_in * 1000,
})

/**
 * Exchanges the code GitHub redirected with, through the issuer at `issuer`,
 * for the tokens of a login. They are kept nowhere: the login is written
 * once it has all of its parts.
 */
export async function exchange(
  issuer: string,
  code: string,
  verifier: string,
  fetcher: typeof fetch,
  now: number,
): Promise<Tokens> {
  return kept(
    await post<Exchanged>(issuer, '/github/web/token', { code, code_verifier: verifier }, fetcher),
    now,
  )
}

/** The tokens of the login one page shows, renewed as they near their end. */
export class TokenKeeper {
  constructor(
    private readonly session: SessionAt,
    private readonly issuer: string,
    private readonly fetcher: typeof fetch = (input, init) => fetch(input, init),
    private readonly locking: Locking = webLocks,
    private readonly clock: () => number = Date.now,
  ) {}

  private async tokens(): Promise<Tokens> {
    const login = await this.session.login()
    if (login === null) throw new LoginNeeded('not logged in')
    return login.tokens
  }

  /**
   * An access token good for a while yet, renewed first when it is not.
   * `refused` is a token a request was just refused with: it is renewed even
   * if it has not expired, unless another tab has renewed it already.
   *
   * @throws `LoginChanged` when the login is no longer the one the page shows.
   */
  async access(refused?: string): Promise<string> {
    const tokens = await this.tokens()
    if (tokens.access !== refused && tokens.accessExpiresAt - RENEW_BEFORE_MS > this.clock()) {
      return tokens.access
    }
    return this.locking(LOCK, async () => {
      // Read again under the lock: another tab may have renewed meanwhile.
      const now = await this.tokens()
      if (now.access !== tokens.access && now.accessExpiresAt - RENEW_BEFORE_MS > this.clock()) {
        return now.access
      }
      if (now.refreshExpiresAt <= this.clock()) {
        throw new LoginNeeded('the login to GitHub has expired')
      }
      let exchanged: Exchanged
      try {
        exchanged = await post<Exchanged>(
          this.issuer,
          '/github/web/refresh',
          { refresh_token: now.refresh },
          this.fetcher,
        )
      } catch (error) {
        if (error instanceof IssuerError && error.status === 401) {
          throw new LoginNeeded('GitHub no longer takes the login')
        }
        throw error
      }
      const renewed = kept(exchanged, this.clock())
      // In place of the tokens that were renewed, and of no others.
      await this.session.commit((login) =>
        login !== null && login.tokens.refresh === now.refresh ? { ...login, tokens: renewed } : login,
      )
      return renewed.access
    })
  }

  /**
   * Answers `request` made with an access token, made once more with the
   * latest token when GitHub or the issuer refuses the first (401).
   */
  async authorized(request: (token: string) => Promise<Response>): Promise<Response> {
    const token = await this.access()
    const response = await request(token)
    if (response.status !== 401) return response
    return request(await this.access(token))
  }
}
