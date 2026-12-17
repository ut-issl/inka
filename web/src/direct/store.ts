/**
 * What the application opened directly keeps in the browser, on its own
 * origin: the login, as one record, and the judgements not sent yet.
 *
 * The login is one value, the session: its generation, and, while someone is
 * logged in, the account, its GitHub tokens, the key it signs with and the
 * key's certificate. It is written whole, in one IndexedDB transaction, so
 * the browser never holds part of a login, or parts of two.
 *
 * Every write of the login goes through `commit`, and every write of work not
 * sent through `keep`. Each reads the generation and writes in that same
 * transaction, and writes nothing when the generation is not the one the
 * writer saw. A login and a logout each start a new generation, so whatever
 * was begun before one cannot write after it. No lock is needed for that: the
 * transaction is what makes it hold.
 *
 * IndexedDB holds the record because it keeps a `CryptoKey` whose private
 * half cannot be read out as it is. A test is given the same store in memory.
 */

import type { KeptKey } from './key'
import type { Tokens } from './tokens'

/** A login: everything the browser holds of one account's, written together. */
export interface Login {
  /** The account, `<provider>:<account>` as its certificate names it, such as `github:1001`. */
  account: string
  tokens: Tokens
  key: KeptKey
  /** The OpenSSH certificate line the issuer gave `key` for `account`. */
  certificate: string
}

/** The one record of the login: its generation, and the login when there is one. */
export interface Session {
  /** One more at each login and at each logout. */
  generation: number
  login: Login | null
}

/**
 * The login is not the one the writer saw: another tab logged in or out
 * since. Nothing was written; the page asks for a reload.
 */
export class LoginChanged extends Error {
  constructor() {
    super('the login changed in another tab; reload the page')
    this.name = 'LoginChanged'
  }
}

/** How a commit writes beyond the login itself. */
export interface How {
  /** Starts a new generation: a login, or a logout. */
  advance?: boolean
  /** Deletes everything else the store holds, the work not sent included: a logout. */
  clear?: boolean
  /**
   * Asked in the same transaction, with everything else the store holds: the
   * error it answers is thrown, and nothing is written. A logout refuses with
   * it to delete more work than the user was told of.
   */
  refuse?: (kept: ReadonlyMap<string, unknown>) => Error | undefined
}

/** What `keep` makes of the value kept under a name; `undefined` keeps nothing there. */
export type Keeping<T> = (value: T | undefined) => T | undefined

/** What a commit makes of the login held. */
export type Change = (login: Login | null) => Login | null

/** The browser's store. */
export interface Store {
  /** The session now; generation 0 and no login in a browser that never held one. */
  session(): Promise<Session>
  /**
   * In one transaction: when the generation is `expected`, puts the login
   * `change` makes of the one held, all or nothing, and answers the session
   * written.
   *
   * @throws `LoginChanged` when the generation is another, and writes nothing.
   */
  commit(expected: number, change: Change, how?: How): Promise<Session>
  /** Everything the store holds beside the session, by name: the work not sent. */
  kept(): Promise<Map<string, unknown>>
  /**
   * In one transaction: when the generation is `expected`, puts under `name`
   * what `change` makes of the value kept there, or deletes it, and answers
   * what is kept there then.
   *
   * @throws `LoginChanged` when the generation is another, and writes nothing.
   */
  keep<T>(expected: number, name: string, change: Keeping<T>): Promise<T | undefined>
}

/** The store as a page that showed the session of one generation sees it. */
export class SessionAt {
  constructor(
    readonly store: Store,
    readonly generation: number,
  ) {}

  /**
   * The login of this generation.
   *
   * @throws `LoginChanged` when the browser's is another generation by now.
   */
  async login(): Promise<Login | null> {
    const session = await this.store.session()
    if (session.generation !== this.generation) throw new LoginChanged()
    return session.login
  }

  /** `Store.commit` at this generation. */
  commit(change: Change, how?: How): Promise<Session> {
    return this.store.commit(this.generation, change, how)
  }

  /** `Store.keep` at this generation. */
  keep<T>(name: string, change: Keeping<T>): Promise<T | undefined> {
    return this.store.keep(this.generation, name, change)
  }
}

/** The name the session is kept under. */
export const SESSION = 'session'

const NONE: Session = { generation: 0, login: null }

/** What is kept under the session's name read as a session; none when it is not one. */
function sessionOf(value: unknown): Session {
  if (typeof value !== 'object' || value === null) return NONE
  const { generation, login } = value as Partial<Session>
  if (typeof generation !== 'number' || !Number.isInteger(generation)) return NONE
  return { generation, login: login ?? null }
}

/**
 * The session `change` and `how` make of `stored`, or `stored` itself when
 * they change nothing.
 *
 * @throws `LoginChanged` when `stored` is not of the generation `expected`.
 */
function next(
  stored: Session,
  expected: number,
  change: Change,
  how: How,
  kept: () => ReadonlyMap<string, unknown>,
): Session {
  if (stored.generation !== expected) throw new LoginChanged()
  const refusal = how.refuse?.(kept())
  if (refusal !== undefined) throw refusal
  const login = change(stored.login)
  if (login === stored.login && !how.advance && !how.clear) return stored
  return { generation: how.advance ? expected + 1 : expected, login }
}

/** A store in memory, for the tests. */
export interface MemoryStore extends Store {
  /** Everything kept, by name: the session, and whatever a test puts beside it. */
  values: Map<string, unknown>
  /** Makes the next commit that writes fail as it commits, with nothing written. */
  failNextCommit(error: Error): void
}

/** `values` without the session: what is kept beside it. */
function beside(values: ReadonlyMap<string, unknown>): Map<string, unknown> {
  const kept = new Map(values)
  kept.delete(SESSION)
  return kept
}

/** A store in memory, for the tests: a commit is one step, as a transaction is. */
export function memoryStore(): MemoryStore {
  const values = new Map<string, unknown>()
  let failure: Error | undefined
  return {
    values,
    failNextCommit: (error) => {
      failure = error
    },
    session: async () => sessionOf(values.get(SESSION)),
    commit: async (expected, change, how = {}) => {
      // No await between the read and the write: one step.
      const stored = sessionOf(values.get(SESSION))
      const written = next(stored, expected, change, how, () => beside(values))
      if (written === stored) return stored
      if (failure !== undefined) {
        const error = failure
        failure = undefined
        throw error
      }
      if (how.clear) values.clear()
      values.set(SESSION, written)
      return written
    },
    kept: async () => beside(values),
    keep: async <T>(expected: number, name: string, change: Keeping<T>) => {
      // No await between the read and the write: one step.
      if (sessionOf(values.get(SESSION)).generation !== expected) throw new LoginChanged()
      const before = values.get(name) as T | undefined
      const after = change(before)
      if (after === before) return before
      if (failure !== undefined) {
        const error = failure
        failure = undefined
        throw error
      }
      if (after === undefined) values.delete(name)
      else values.set(name, after)
      return after
    },
  }
}

const DATABASE = 'inka'
const OBJECTS = 'values'

function opened(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1)
    request.onupgradeneeded = () => request.result.createObjectStore(OBJECTS)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error ?? new Error('the browser storage cannot be opened'))
  })
}

/**
 * Runs `act` in one transaction, which commits all of its requests or none,
 * and answers what `done` was given. An error `act` throws, or one handed to
 * `fail`, aborts the transaction and is the rejection.
 */
function within<T>(
  mode: IDBTransactionMode,
  act: (objects: IDBObjectStore, done: (value: T) => void, fail: (error: unknown) => void) => void,
): Promise<T> {
  return opened().then(
    (database) =>
      new Promise<T>((resolve, reject) => {
        const transaction = database.transaction(OBJECTS, mode)
        let result: T | undefined
        let thrown: { error: unknown } | undefined
        const fail = (error: unknown) => {
          thrown = { error }
          transaction.abort()
        }
        transaction.oncomplete = () => {
          database.close()
          resolve(result as T)
        }
        // A write can fail as it commits, after its requests succeeded: the
        // transaction is then aborted with no error on any request.
        const refused = (fallback: string) => () => {
          database.close()
          reject(thrown ? thrown.error : (transaction.error ?? new Error(fallback)))
        }
        transaction.onerror = refused('the browser storage refused')
        transaction.onabort = refused('the browser storage gave up the write')
        try {
          act(
            transaction.objectStore(OBJECTS),
            (value) => {
              result = value
            },
            fail,
          )
        } catch (error) {
          fail(error)
        }
      }),
  )
}

/** The store in this origin's IndexedDB. */
export function browserStore(): Store {
  return {
    session: () =>
      within<Session>('readonly', (objects, done) => {
        const read = objects.get(SESSION)
        read.onsuccess = () => done(sessionOf(read.result))
      }),
    commit: (expected, change, how = {}) =>
      within<Session>('readwrite', (objects, done, fail) => {
        const write = (values: Map<string, unknown>) => {
          try {
            const stored = sessionOf(values.get(SESSION))
            const written = next(stored, expected, change, how, () => beside(values))
            if (written !== stored) {
              if (how.clear) objects.clear()
              objects.put(written, SESSION)
            }
            done(written)
          } catch (error) {
            fail(error)
          }
        }
        // Only a commit that may be refused for what is kept reads it all.
        if (how.refuse !== undefined) {
          everything(objects, write)
          return
        }
        const read = objects.get(SESSION)
        read.onsuccess = () => write(new Map([[SESSION, read.result as unknown]]))
      }),
    kept: () => within<Map<string, unknown>>('readonly', (objects, done) => everything(objects, (values) => done(beside(values)))),
    keep: <T>(expected: number, name: string, change: Keeping<T>) =>
      within<T | undefined>('readwrite', (objects, done, fail) => {
        const session = objects.get(SESSION)
        session.onsuccess = () => {
          const read = objects.get(name)
          read.onsuccess = () => {
            try {
              if (sessionOf(session.result).generation !== expected) throw new LoginChanged()
              const before = read.result as T | undefined
              const after = change(before)
              if (after !== before) {
                if (after === undefined) objects.delete(name)
                else objects.put(after, name)
              }
              done(after)
            } catch (error) {
              fail(error)
            }
          }
        }
      }),
  }
}

/** Reads every value of `objects`, by name, in the transaction they are of, and hands them to `then`. */
function everything(objects: IDBObjectStore, then: (values: Map<string, unknown>) => void): void {
  const names = objects.getAllKeys()
  names.onsuccess = () => {
    const values = objects.getAll()
    values.onsuccess = () => {
      const read = new Map<string, unknown>()
      names.result.forEach((name, at) => {
        if (typeof name === 'string') read.set(name, values.result[at])
      })
      then(read)
    }
  }
}
