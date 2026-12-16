/**
 * What the application opened directly keeps in the browser, on its own
 * origin: the GitHub tokens, the key it signs with, the key's certificate,
 * and the judgements not sent yet. Logging out clears all of it.
 *
 * IndexedDB holds them, because it keeps a `CryptoKey` whose private half
 * cannot be read out as it is. A test is given the same store in memory.
 */

/** A store of values by name. */
export interface Store {
  get<T>(name: string): Promise<T | undefined>
  put(name: string, value: unknown): Promise<void>
  delete(name: string): Promise<void>
  /** Deletes everything. */
  clear(): Promise<void>
  /** Puts each of `values` under its name, and deletes each name of `remove`, all or none. */
  putAll(values: Record<string, unknown>, remove?: readonly string[]): Promise<void>
  /** Deletes everything and puts `values` in its place, all or none. */
  clearTo(values: Record<string, unknown>): Promise<void>
  /** The names a value is kept under. */
  names(): Promise<string[]>
}

/** The names the application keeps its values under. */
export const NAMES = {
  tokens: 'tokens',
  key: 'key',
  certificate: 'certificate',
  /**
   * The login's generation: one more at each logout and at each login. An
   * operation that started before either finds another generation when it
   * comes to write, and writes nothing, so a logout is not undone by a tab
   * still at work, and what one login got does not mix with another's.
   */
  generation: 'generation',
  /** The account the key was certified for, `<provider>:<account>`: another account's login gets a new key. */
  keyAccount: 'key-account',
} as const

/** The name of the Web Lock every write of the login is made under, in every tab. */
export const IDENTITY_LOCK = 'inka-identity'

/** A logout, or another login, came between the start of an operation and its write. */
export class LoggedOut extends Error {
  constructor() {
    super('you logged out or logged in again meanwhile; log in again')
    this.name = 'LoggedOut'
  }
}

/** The login's generation now. */
export async function generationOf(store: Store): Promise<number> {
  return (await store.get<number>(NAMES.generation)) ?? 0
}

/**
 * Throws `LoggedOut` when the generation is no longer `generation`. Called
 * under `IDENTITY_LOCK`, right before a write, which then cannot follow a
 * logout.
 */
export async function stillLoggedIn(store: Store, generation: number): Promise<void> {
  if ((await generationOf(store)) !== generation) throw new LoggedOut()
}

/**
 * The prefix of the names of held work (#450), which logging out deletes with
 * the rest. It names the format of what is kept: a sending's claim and what
 * it may have published are kept with the work, and a page that knows
 * neither would rewrite the work without them, or undo what may be on
 * GitHub. A page of an earlier format reads and writes only names of its
 * own prefix, so it never sees this work; the next format takes a new one.
 */
export const HELD_PREFIX = 'held/2:'

/** The prefixes of held work of every format, the current one first: what a logout counts. */
export const HELD_PREFIXES = [HELD_PREFIX, 'held:'] as const

/** A store in memory, for the tests. */
export function memoryStore(): Store {
  const values = new Map<string, unknown>()
  return {
    get: async <T>(name: string) => values.get(name) as T | undefined,
    put: async (name, value) => {
      values.set(name, value)
    },
    delete: async (name) => {
      values.delete(name)
    },
    clear: async () => {
      values.clear()
    },
    putAll: async (given, remove = []) => {
      for (const name of remove) values.delete(name)
      for (const [name, value] of Object.entries(given)) values.set(name, value)
    },
    clearTo: async (given) => {
      values.clear()
      for (const [name, value] of Object.entries(given)) values.set(name, value)
    },
    names: async () => [...values.keys()],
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
 * Runs `act` in one transaction, which commits all of its requests or none;
 * answers the result of the request `act` returns.
 */
function within<T>(mode: IDBTransactionMode, act: (objects: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  return opened().then(
    (database) =>
      new Promise<T>((resolve, reject) => {
        const transaction = database.transaction(OBJECTS, mode)
        const request = act(transaction.objectStore(OBJECTS))
        transaction.oncomplete = () => {
          database.close()
          resolve(request.result)
        }
        transaction.onerror = () => {
          database.close()
          reject(transaction.error ?? new Error('the browser storage refused'))
        }
        // A write can fail as it commits, after its request succeeded: the
        // transaction is then aborted with no error on the request.
        transaction.onabort = () => {
          database.close()
          reject(transaction.error ?? new Error('the browser storage gave up the write'))
        }
      }),
  )
}

/** The store in this origin's IndexedDB. */
export function browserStore(): Store {
  return {
    get: <T>(name: string) => within('readonly', (objects) => objects.get(name) as IDBRequest<T | undefined>),
    put: async (name, value) => {
      await within('readwrite', (objects) => objects.put(value, name))
    },
    delete: async (name) => {
      await within('readwrite', (objects) => objects.delete(name))
    },
    clear: async () => {
      await within('readwrite', (objects) => objects.clear())
    },
    putAll: async (values, remove = []) => {
      await within('readwrite', (objects) => {
        for (const name of remove) objects.delete(name)
        return putEach(objects, values)
      })
    },
    clearTo: async (values) => {
      await within('readwrite', (objects) => {
        objects.clear()
        return putEach(objects, values)
      })
    },
    names: async () =>
      (await within('readonly', (objects) => objects.getAllKeys())).filter(
        (name): name is string => typeof name === 'string',
      ),
  }
}

/** Puts each of `values` in `objects`; answers the last request, or a count when there are none. */
function putEach(objects: IDBObjectStore, values: Record<string, unknown>): IDBRequest {
  let last: IDBRequest = objects.count()
  for (const [name, value] of Object.entries(values)) last = objects.put(value, name)
  return last
}
