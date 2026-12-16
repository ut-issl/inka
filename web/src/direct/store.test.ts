// The browser's store: a write the browser gives up as it commits settles
// with an error, and closes the database, instead of leaving the caller
// waiting for ever. jsdom has no IndexedDB, so a fake plays the one event.

import { afterEach, expect, test, vi } from 'vitest'

import { browserStore } from './store'

afterEach(() => {
  vi.unstubAllGlobals()
})

test('a write the browser aborts as it commits is refused, and the database closed', async () => {
  let closed = false
  const transaction: {
    error: DOMException
    objectStore: () => unknown
    oncomplete: (() => void) | null
    onerror: (() => void) | null
    onabort: (() => void) | null
  } = {
    error: new DOMException('the disk is full', 'QuotaExceededError'),
    objectStore: () => ({ put: () => ({ result: undefined }) }),
    oncomplete: null,
    onerror: null,
    onabort: null,
  }
  const database = {
    transaction: () => {
      // The request succeeded; the commit is what fails, with no error on the request.
      queueMicrotask(() => transaction.onabort?.())
      return transaction
    },
    close: () => {
      closed = true
    },
  }
  vi.stubGlobal('indexedDB', {
    open: () => {
      const request: { result: unknown; onsuccess: (() => void) | null; onerror: (() => void) | null } = {
        result: database,
        onsuccess: null,
        onerror: null,
      }
      queueMicrotask(() => request.onsuccess?.())
      return request
    },
  })
  await expect(browserStore().put('tokens', { access: 'a' })).rejects.toThrow(/disk is full/)
  expect(closed).toBe(true)
})

test('clearing to a value is one transaction, which the browser commits all or none of', async () => {
  const transactions: string[][] = []
  const database = {
    transaction: () => {
      const requests: string[] = []
      transactions.push(requests)
      const transaction: {
        objectStore: () => unknown
        oncomplete: (() => void) | null
        onerror: (() => void) | null
        onabort: (() => void) | null
      } = {
        objectStore: () => ({
          clear: () => {
            requests.push('clear')
            return { result: undefined }
          },
          put: (value: unknown, name: string) => {
            requests.push(`put ${name}=${JSON.stringify(value)}`)
            return { result: name }
          },
          count: () => ({ result: 0 }),
        }),
        oncomplete: null,
        onerror: null,
        onabort: null,
      }
      queueMicrotask(() => transaction.oncomplete?.())
      return transaction
    },
    close: () => undefined,
  }
  vi.stubGlobal('indexedDB', {
    open: () => {
      const request: { result: unknown; onsuccess: (() => void) | null; onerror: (() => void) | null } = {
        result: database,
        onsuccess: null,
        onerror: null,
      }
      queueMicrotask(() => request.onsuccess?.())
      return request
    },
  })
  await browserStore().clearTo({ generation: 5 })
  await browserStore().putAll({ tokens: 't', generation: 6 })
  expect(transactions).toEqual([['clear', 'put generation=5'], ['put tokens="t"', 'put generation=6']])
})
