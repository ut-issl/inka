// The world a login of the application opened directly lives in, for the
// tests: an issuer and GitHub that keep state as the real ones do (codes and
// refresh tokens are spent once, a stopped key gets no certificate), and the
// tabs of one browser, each with the login it loaded.
//
// Every request can be held, failed, or never answered, by `World.gate`, so
// that a test decides the order in which the tabs' steps happen.

import { countHeld, type HeldItem, heldIn, heldName, hold, undo } from '../direct/held'
import type { Core } from '../model/core'
import type { DirectConfig } from '../direct/config'
import { type Browser, logOut, type LogOutResult, renewIfDue, type Held } from '../direct/identity'
import { fingerprintOf } from '../direct/key'
import { beginLogin, type Finished, finishLogin } from '../direct/login'
import { SessionAt, type Store } from '../direct/store'
import { type Locking, TokenKeeper } from '../direct/tokens'
import { keyOfLine, reissued } from './reissue'

export const CONFIG: DirectConfig = {
  issuer: 'https://issuer.example',
  githubClientId: 'Iv23liReview',
  origin: 'https://app.example',
}

/** A request as the world was asked it. */
export interface Asked {
  /** The tab that asked. */
  tab: string
  /** The path, of the issuer or of GitHub's API. */
  path: string
  body: unknown
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

const refusal = (status: number, error: string) => json(status, { error, message: error })

/** The issuer and GitHub, with what they remember. */
export class World {
  /** The time, in milliseconds: 2026-12-15T00:00:00Z until a test moves it. */
  now = 1_797_292_800_000
  /** For how many days a certificate is given. */
  validDays = 30
  /** Every request, in the order asked. */
  asked: Asked[] = []
  /** Called before a request is answered: rejecting fails it, never settling leaves it unanswered. */
  gate: (asked: Asked) => Promise<void> = async () => undefined
  /** The account each live access token is of. */
  readonly access = new Map<string, number>()
  /** The account each refresh token not yet spent is of. */
  readonly refresh = new Map<string, number>()
  /** The fingerprints of the keys stopped. */
  readonly stopped = new Set<string>()
  /** The accounts each key was certified for, by fingerprint. */
  readonly certified = new Map<string, Set<number>>()
  /** A misbehaving issuer: every certificate is given for this account instead of the login's. */
  forgedAccount: number | undefined
  /** A misbehaving issuer, or one newer than the page: certificates are signed by the key of this seed. */
  signerSeed: number | undefined
  /** How often a refresh token was presented after it was spent. */
  respent = 0
  /** What a tab found broken of what must hold, for a test to see none. */
  readonly broken: string[] = []
  private readonly spent = new Set<string>()
  private readonly codes = new Set<string>()
  private readonly certificates = new Map<string, { key: Uint8Array; account: number; loggedIn: string }>()
  private count = 0

  /**
   * @param template A certificate of a test issuer key, which every certificate given is made from.
   */
  constructor(private readonly template: string) {}

  /** A code GitHub would redirect with after `account` approved. */
  code(account: number): string {
    const code = `code:${account}:${++this.count}`
    this.codes.add(code)
    return code
  }

  private tokens(account: number) {
    const n = ++this.count
    this.access.set(`ghu_${n}`, account)
    this.refresh.set(`ghr_${n}`, account)
    return {
      access_token: `ghu_${n}`,
      expires_in: 28_800,
      refresh_token: `ghr_${n}`,
      refresh_token_expires_in: 15_811_200,
    }
  }

  /**
   * A certificate for `key` and `account`, from now. `loggedIn` is the day of
   * the login a renewal keeps; a certificate given at a login is of today.
   */
  private async certificate(
    key: Uint8Array,
    account: number,
    loggedIn = new Date(this.now).toISOString().slice(0, 10),
  ): Promise<string> {
    const from = Math.floor(this.now / 1000)
    // Each one differs, as the issuer's do by their serial: by a second of its start.
    const certificate = await reissued(this.template, key, `github:${this.forgedAccount ?? account}`, {
      validity: [from - 300 - (++this.count % 60), from + this.validDays * 86_400],
      loggedIn,
      ...(this.signerSeed === undefined ? {} : { signerSeed: this.signerSeed }),
    })
    this.certificates.set(certificate, { key, account, loggedIn })
    return certificate
  }

  /** The certificate the issuer would give in place of `certificate`, which it gave: a renewal a newer page made. */
  async renewed(certificate: string): Promise<string> {
    const known = this.certificates.get(certificate)
    if (known === undefined) throw new Error('the issuer did not give that certificate')
    return this.certificate(known.key, known.account)
  }

  private accountOf(login: unknown): number | undefined {
    const token = (login as { access_token?: unknown } | undefined)?.access_token
    return typeof token === 'string' ? this.access.get(token) : undefined
  }

  private async answer(path: string, body: unknown, bearer: string | null): Promise<Response> {
    const given = (body ?? {}) as Record<string, unknown>
    switch (path) {
      case '/user': {
        const account = bearer === null ? undefined : this.access.get(bearer)
        return account === undefined ? refusal(401, 'bad_credentials') : json(200, { id: account })
      }
      case '/github/web/token': {
        const code = String(given.code)
        if (!this.codes.delete(code)) return refusal(400, 'bad_verification_code')
        return json(200, this.tokens(Number(code.split(':')[1])))
      }
      case '/github/web/refresh': {
        const token = String(given.refresh_token)
        const account = this.refresh.get(token)
        if (account === undefined) {
          if (this.spent.has(token)) this.respent += 1
          return refusal(401, 'bad_refresh_token')
        }
        this.refresh.delete(token)
        this.spent.add(token)
        return json(200, this.tokens(account))
      }
      case '/challenge':
        return json(200, { challenge: `challenge-${++this.count}` })
      case '/certificate': {
        const account = this.accountOf(given.login)
        if (account === undefined) return refusal(401, 'login_refused')
        const key = keyOfLine(String(given.public_key))
        const fingerprint = await fingerprintOf(key)
        if (this.stopped.has(fingerprint)) return refusal(400, 'key_stopped')
        this.certified.set(fingerprint, (this.certified.get(fingerprint) ?? new Set()).add(account))
        return json(200, { certificate: await this.certificate(key, account) })
      }
      case '/renew': {
        const known = this.certificates.get(String(given.certificate))
        if (known === undefined) return refusal(400, 'certificate_refused')
        if (this.stopped.has(await fingerprintOf(known.key))) return refusal(400, 'key_stopped')
        return json(200, { certificate: await this.certificate(known.key, known.account, known.loggedIn) })
      }
      case '/stop': {
        const account = this.accountOf(given.login)
        const fingerprint = String(given.key_fingerprint)
        if (account === undefined) return refusal(401, 'login_refused')
        if (!this.certified.get(fingerprint)?.has(account)) return refusal(403, 'not_your_key')
        this.stopped.add(fingerprint)
        return json(200, { row: { kind: 'stop', key_fingerprint: fingerprint } })
      }
      default:
        return refusal(404, 'not_found')
    }
  }

  /** The `fetch` of the tab `tab`. */
  fetcherFor(tab: string): typeof fetch {
    return (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(String(input))
      const body = init?.body ? (JSON.parse(String(init.body)) as unknown) : undefined
      const asked = { tab, path: url.pathname, body }
      this.asked.push(asked)
      await this.gate(asked)
      const authorization = new Headers(init?.headers).get('Authorization')
      return this.answer(url.pathname, body, authorization?.replace(/^Bearer /, '') ?? null)
    }) as typeof fetch
  }
}

/** A `Storage` of one tab. */
export class TabStorage implements Storage {
  private readonly items = new Map<string, string>()
  get length(): number {
    return this.items.size
  }
  clear(): void {
    this.items.clear()
  }
  getItem(key: string): string | null {
    return this.items.get(key) ?? null
  }
  key(index: number): string | null {
    return [...this.items.keys()][index] ?? null
  }
  removeItem(key: string): void {
    this.items.delete(key)
  }
  setItem(key: string, value: string): void {
    this.items.set(key, value)
  }
}

/** Runs one act at a time for each name, as Web Locks do across the tabs of an origin. */
export function oneAtATime(): Locking {
  const tails = new Map<string, Promise<unknown>>()
  return <T>(name: string, act: () => Promise<T>): Promise<T> => {
    const run = (tails.get(name) ?? Promise.resolve()).then(act, act)
    tails.set(
      name,
      run.catch(() => undefined),
    )
    return run
  }
}

/** Runs at once: no exclusion at all, as if Web Locks did nothing. */
export const noLock: Locking = (_name, act) => act()

/** One tab of the browser: the login it loaded, and what a user does in it. */
export class Tab {
  /** The generation of the login the tab shows. */
  generation = 0
  /** The browser's store as this tab reaches it: not at all once the tab is closed. */
  readonly store: Store
  private gone = false
  readonly storage = new TabStorage()
  readonly of: Browser
  /** Settles, by rejecting, when the tab is closed: a lock it holds is then given up. */
  private close: (reason: Error) => void = () => undefined
  private heldCount = 0
  /** How many held items the last write that cleared deleted. */
  private deleted: number | undefined
  private readonly closed = new Promise<never>((_, reject) => {
    this.close = reject
  })

  constructor(
    readonly name: string,
    readonly world: World,
    store: Store,
    core: Core,
    locking: Locking = oneAtATime(),
  ) {
    this.closed.catch(() => undefined)
    // A closed tab runs no more: what it was doing may still be waiting (for
    // a request that then times out, say), and must reach no store afterwards.
    const whileOpen = <T>(act: () => Promise<T>): Promise<T> =>
      this.gone ? new Promise<T>(() => undefined) : act()
    this.store = {
      session: () => whileOpen(() => store.session()),
      commit: (expected, change, how) =>
        whileOpen(() =>
          store.commit(
            expected,
            change,
            // What a write that clears deletes is counted in that write, for H4.
            how?.clear
              ? {
                  ...how,
                  refuse: (kept) => {
                    const refusal = how.refuse?.(kept)
                    if (refusal === undefined) this.deleted = countHeld(kept)
                    return refusal
                  },
                }
              : how,
          ),
        ),
      kept: () => whileOpen(() => store.kept()),
      keep: (expected, name, change) => whileOpen(() => store.keep(expected, name, change)),
    }
    this.of = {
      config: CONFIG,
      core,
      fetcher: world.fetcherFor(name),
      now: () => world.now,
      // A closed tab's lock is released, as the browser releases it.
      locking: (lock, act) => locking(lock, () => Promise.race([act(), this.closed])),
    }
  }

  /** Closes the tab: what it was doing never goes on, and its locks are given up. */
  closeNow(): void {
    this.gone = true
    this.close(new Error(`the tab ${this.name} was closed`))
  }

  private get session(): SessionAt {
    return new SessionAt(this.store, this.generation)
  }

  /** Loads the page: the tab shows the login the browser holds now. */
  async load(): Promise<this> {
    this.generation = (await this.store.session()).generation
    return this
  }

  /** Starts a login and is sent to GitHub: the state of the redirect back. */
  async begin(here = '/'): Promise<string> {
    let state = ''
    await beginLogin(
      CONFIG,
      this.session,
      (url) => {
        state = new URL(url).searchParams.get('state') ?? ''
      },
      this.storage,
      here,
    )
    return state
  }

  /** Comes back from GitHub, where `account` approved, and finishes the login. */
  async finish(account: number, state: string): Promise<Finished> {
    const url = new URL(`${CONFIG.origin}/auth/callback`)
    url.searchParams.set('code', this.world.code(account))
    url.searchParams.set('state', state)
    const finished = await finishLogin(url, this.of, this.store, this.storage)
    this.generation = finished.generation
    return finished
  }

  /** A whole login of `account`. */
  async logIn(account: number): Promise<Finished> {
    return this.finish(account, await this.begin())
  }

  tokens(): TokenKeeper {
    return new TokenKeeper(this.session, CONFIG.issuer, this.of.fetcher, this.of.locking, this.of.now)
  }

  /** Renews the access token, as after a request it was refused for. */
  async renewTokens(): Promise<string> {
    const login = await this.session.login()
    return this.tokens().access(login?.tokens.access)
  }

  renewCertificate(): Promise<Held | undefined> {
    return renewIfDue(this.of, this.session)
  }

  /**
   * Logs out as the page does: the user is told how much is held and not
   * sent, `confirmed` when the test says how much they were told, and the
   * logout deletes no more.
   */
  async logOut(stop = false, confirmed?: number): Promise<LogOutResult> {
    const told = confirmed ?? countHeld(await this.store.kept())
    this.deleted = undefined
    const result = await logOut(this.of, this.session, stop, told)
    // H4: the logout deleted no more than the user was told.
    if (this.deleted !== undefined && this.deleted > told) {
      this.world.broken.push(`the logout of ${this.name} deleted ${this.deleted} held items, and was told ${told}`)
    }
    this.generation = result.generation
    return result
  }

  /** A point where a test may let the other tab act first: asked of the world as a request is. */
  private pause(): Promise<void> {
    return this.world.gate({ tab: this.name, path: 'local:pause', body: undefined })
  }

  /** The name the work of the account logged in is held under; none when no one is. */
  async heldName(): Promise<string | undefined> {
    const login = await this.session.login()
    return login === null ? undefined : heldName('github.com/owner/repo/tree/main', login.account)
  }

  /**
   * Holds one more judgement under the login the tab shows, after what the
   * tab read as held: its id, or nothing when no one is logged in or another
   * tab held meanwhile.
   */
  async hold(): Promise<string | undefined> {
    const name = await this.heldName()
    if (name === undefined) return undefined
    const before = (await heldIn(this.store, name))?.items.map((item) => item.id) ?? []
    // Between what the tab read and its write, the other tab may act.
    await this.pause()
    const id = `${this.name}-${++this.heldCount}-${this.generation}`
    const item: HeldItem = {
      id,
      made: '2026-12-16T00:00:00Z',
      what: 'decision',
      target: null,
      viewHash: null,
      side: null,
      label: 'accept',
      appends: {},
      files: {},
      basis: {},
    }
    return (await hold(this.session, name, 'tip', item, before)) === null ? undefined : id
  }

  /** Undoes the judgement held last under the login the tab shows: the ids left held. */
  async undoLast(): Promise<string[] | undefined> {
    const name = await this.heldName()
    if (name === undefined) return undefined
    const last = (await heldIn(this.store, name))?.items.at(-1)
    if (last === undefined) return undefined
    await this.pause()
    return (await undo(this.session, name, last.id))?.items.map((item) => item.id) ?? []
  }
}
