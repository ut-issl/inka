// An IndexedDB small enough to read, with the semantics the login's store
// relies on, for jsdom, which has none:
//
// - a transaction commits all of its writes or none of them;
// - a read-write transaction sees no other's writes, and none sees its own,
//   until it has committed: they run one at a time;
// - a transaction commits once its requests are done and their handlers have
//   made no more, and is aborted by `abort()` or by a failure as it commits.
//
// One instance is one browser: every page of a test that is handed it shares
// what it holds, as the tabs of an origin do.

type Handler = (() => void) | null

interface FakeRequest<T = unknown> {
  result: T
  error: DOMException | null
  onsuccess: Handler
  onerror: Handler
}

/** What a test reads of the fake, and how it makes it fail. */
export class FakeIndexedDB {
  /** What is committed: the one object store's values by key. */
  values = new Map<string, unknown>()
  /** How many transactions committed a write. */
  commits = 0
  private made = false
  private writing: Promise<void> = Promise.resolve()
  private failure: DOMException | undefined
  private closing: (() => void) | undefined

  /** Makes the next read-write transaction fail as it commits: nothing of it is kept. */
  failNextCommit(message = 'the disk is full'): void {
    this.failure = new DOMException(message, 'QuotaExceededError')
  }

  /**
   * Makes the next read-write transaction end as its page's tab is closed
   * before it commits: nothing of it is kept, and no handler is called.
   */
  closeTabAtNextCommit(closed: () => void = () => undefined): void {
    this.closing = closed
  }

  open(): FakeRequest<unknown> & { onupgradeneeded: Handler } {
    const request: FakeRequest<unknown> & { onupgradeneeded: Handler } = {
      result: undefined,
      error: null,
      onsuccess: null,
      onerror: null,
      onupgradeneeded: null,
    }
    queueMicrotask(() => {
      request.result = {
        createObjectStore: () => undefined,
        close: () => undefined,
        transaction: (_names: string, mode: IDBTransactionMode) => this.transaction(mode),
      }
      if (!this.made) {
        this.made = true
        request.onupgradeneeded?.()
      }
      request.onsuccess?.()
    })
    return request
  }

  private transaction(mode: IDBTransactionMode) {
    let working = new Map<string, unknown>()
    const pending: (() => void)[] = []
    let over = false
    let wrote = false
    let release: () => void = () => undefined
    const transaction: {
      error: DOMException | null
      oncomplete: Handler
      onerror: Handler
      onabort: Handler
      objectStore: () => unknown
      abort: () => void
    } = {
      error: null,
      oncomplete: null,
      onerror: null,
      onabort: null,
      objectStore: () => objects,
      abort: () => {
        if (over) return
        over = true
        release()
        queueMicrotask(() => transaction.onabort?.())
      },
    }
    const asked = <T>(act: () => T): FakeRequest<T> => {
      const request: FakeRequest<T> = { result: undefined as T, error: null, onsuccess: null, onerror: null }
      pending.push(() => {
        request.result = act()
        request.onsuccess?.()
      })
      return request
    }
    const written = <T>(act: () => T): FakeRequest<T> => {
      if (mode !== 'readwrite') throw new DOMException('the transaction is read-only', 'ReadOnlyError')
      return asked(() => {
        wrote = true
        return act()
      })
    }
    const objects = {
      get: (key: string) => asked(() => working.get(key)),
      getAllKeys: () => asked(() => [...working.keys()].sort()),
      getAll: () => asked(() => [...working.keys()].sort().map((key) => working.get(key))),
      count: () => asked(() => working.size),
      put: (value: unknown, key: string) => written(() => void working.set(key, value)),
      delete: (key: string) => written(() => void working.delete(key)),
      clear: () => written(() => working.clear()),
    }
    const step = () =>
      queueMicrotask(() => {
        if (over) return
        const next = pending.shift()
        if (next !== undefined) {
          next()
          step()
          return
        }
        over = true
        if (mode === 'readwrite' && wrote) {
          if (this.closing !== undefined) {
            const closed = this.closing
            this.closing = undefined
            release()
            closed()
            return
          }
          if (this.failure !== undefined) {
            transaction.error = this.failure
            this.failure = undefined
            release()
            transaction.onabort?.()
            return
          }
          this.values = working
          if (wrote) this.commits += 1
        }
        release()
        transaction.oncomplete?.()
      })
    const start = () => {
      working = new Map(this.values)
      step()
    }
    if (mode === 'readwrite') {
      const turn = this.writing
      this.writing = new Promise<void>((resolve) => {
        release = resolve
      })
      void turn.then(start)
    } else {
      queueMicrotask(start)
    }
    return transaction
  }
}
