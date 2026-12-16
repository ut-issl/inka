/**
 * The GitHub tokens of the review app, kept in the browser.
 *
 * The access token lasts 8 hours; the refresh token renews it, through the
 * issuer, which holds the app's secret, and GitHub gives a new refresh token
 * each time, the old one then refused. Tabs of the origin share the tokens,
 * and one tab at a time renews them (a Web Lock): a tab that waited for the
 * lock finds the tokens another tab renewed and uses them. A request a token
 * is refused for is tried once more with the latest token.
 */

import { IssuerError, post } from './issuer'
import { generationOf, IDENTITY_LOCK, NAMES, stillLoggedIn, type Store } from './store'

/** The tokens as they are kept: each with the instant it expires at, in milliseconds. */
export interface Tokens {
  access: string
  accessExpiresAt: number
  refresh: string
  refreshExpiresAt: number
  /**
   * The generation of the login the tokens are of (`NAMES.generation`),
   * written with them: a renewal keeps what it gets only while it is still
   * the generation, so a renewal of an older login does not replace a newer
   * login's tokens.
   */
  generation?: number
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
 * The browser has no Web Locks: without them, a write another tab began
 * before a logout could land after it, so the login writes nothing. Every
 * browser whose WebCrypto has Ed25519, which the key needs, has them.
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

const kept = (exchanged: Exchanged, now: number, generation: number): Tokens => ({
  access: exchanged.access_token,
  accessExpiresAt: now + exchanged.expires_in * 1000,
  refresh: exchanged.refresh_token,
  refreshExpiresAt: now + exchanged.refresh_token_expires_in * 1000,
  generation,
})

/** The tokens of a login just finished, and the generation of that login. */
export interface NewLogin {
  tokens: Tokens
  generation: number
}

/** The tokens of one browser, renewed as they near their end. */
export class TokenKeeper {
  constructor(
    private readonly store: Store,
    private readonly issuer: string,
    private readonly fetcher: typeof fetch = fetch,
    private readonly locking: Locking = webLocks,
    private readonly clock: () => number = Date.now,
  ) {}

  /** The tokens kept, if any. */
  kept(): Promise<Tokens | undefined> {
    return this.store.get<Tokens>(NAMES.tokens)
  }

  /**
   * Exchanges the code GitHub redirected with, and keeps the tokens as those
   * of a new login: the generation is one more, written with them, and the
   * certificate of the login before is deleted in the same write, so that
   * the new tokens are never held beside a certificate another login was
   * given, which could be another account's. The key, and the account it was
   * certified for, are kept: a login of the same account certifies the same
   * key again. `generation` is the login's when the login started, the
   * generation now when not given: after a logout or another login since,
   * the code is not exchanged, and what it gets is not kept.
   */
  async exchange(code: string, verifier: string, generation?: number): Promise<NewLogin> {
    const at = generation ?? (await generationOf(this.store))
    await stillLoggedIn(this.store, at)
    const exchanged = await post<Exchanged>(
      this.issuer,
      '/github/web/token',
      { code, code_verifier: verifier },
      this.fetcher,
    )
    const next = at + 1
    const tokens = kept(exchanged, this.clock(), next)
    await this.locking(IDENTITY_LOCK, async () => {
      await stillLoggedIn(this.store, at)
      await this.store.putAll({ [NAMES.tokens]: tokens, [NAMES.generation]: next }, [NAMES.certificate])
    })
    return { tokens, generation: next }
  }

  /** Keeps renewed `tokens`, unless a logout or another login came since their generation. */
  private keep(tokens: Tokens): Promise<void> {
    return this.locking(IDENTITY_LOCK, async () => {
      await stillLoggedIn(this.store, tokens.generation ?? 0)
      await this.store.put(NAMES.tokens, tokens)
    })
  }

  /**
   * An access token good for a while yet, renewed first when it is not.
   * `refused` is a token a request was just refused with: it is renewed even
   * if it has not expired, unless another tab has renewed it already.
   */
  async access(refused?: string): Promise<string> {
    const tokens = await this.kept()
    if (tokens === undefined) throw new LoginNeeded('not logged in')
    if (tokens.access !== refused && tokens.accessExpiresAt - RENEW_BEFORE_MS > this.clock()) {
      return tokens.access
    }
    return this.locking(LOCK, async () => {
      // Read again under the lock: another tab may have renewed meanwhile.
      const now = await this.kept()
      if (now === undefined) throw new LoginNeeded('not logged in')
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
      // Renewed for the login the tokens read were of, not for whichever is the latest.
      const renewed = kept(exchanged, this.clock(), now.generation ?? 0)
      await this.keep(renewed)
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
