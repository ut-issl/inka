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
}

/** The names the application keeps its values under. */
export const NAMES = {
  tokens: 'tokens',
  key: 'key',
  certificate: 'certificate',
  /**
   * The login's generation: one more at each logout. An operation that
   * started before a logout finds another generation when it comes to write,
   * and writes nothing, so a logout is not undone by a tab still at work.
   */
  generation: 'generation',
} as const

/** The name of the Web Lock every write of the login is made under, in every tab. */
export const IDENTITY_LOCK = 'inka-identity'

/** A logout came between the start of an operation and its write. */
export class LoggedOut extends Error {
  constructor() {
    super('you logged out meanwhile; log in again')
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

/** The prefix of the names of held work (#450), which logging out deletes with the rest. */
export const HELD_PREFIX = 'held:'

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
  }
}
