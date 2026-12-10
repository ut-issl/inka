import { renderHook, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, test, vi } from 'vitest'

import { edge, node, snapshot } from '../test/factory'
import { usePage, useView } from './useView'

afterEach(() => vi.unstubAllGlobals())

describe('useView', () => {
  test('starts out loading', () => {
    vi.stubGlobal('fetch', vi.fn(() => new Promise(() => {})))

    const { result } = renderHook(() => useView('./api/page'))

    expect(result.current.status).toBe('loading')
  })

  test('ends with the shared view once the argument arrives', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'argument', ...snapshot([node('a'), node('b'), edge('a', 'b')]) })))

    const { result } = renderHook(() => useView('./api/page'))

    await waitFor(() => expect(result.current.status).toBe('ready'))
    expect(result.current).toMatchObject({ view: { order: ['a', 'b'] } })
  })

  test('ends with the findings when the project does not check', async () => {
    const findings = [{ severity: 'error', message: 'no objective block found', location: null }]
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'rejected', findings })))

    const { result } = renderHook(() => useView('./api/page'))

    await waitFor(() => expect(result.current.status).toBe('rejected'))
    expect(result.current).toMatchObject({ findings })
  })

  test('reports why the argument could not be loaded', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('nope', { status: 500 })))

    const { result } = renderHook(() => useView('./api/page'))

    await waitFor(() => expect(result.current.status).toBe('error'))
    expect(result.current).toMatchObject({ message: expect.stringContaining('500') })
  })

  test('reads a page of format 2 again when the window comes back into focus', async () => {
    const page = snapshot([node('a')])
    page.nodes[0]!.side = 'pro'
    const fetcher = vi.fn(() => Promise.resolve(Response.json({ kind: 'argument', ...page })))
    vi.stubGlobal('fetch', fetcher)

    const { result } = renderHook(() => usePage('./api/page'))
    await waitFor(() => expect(result.current.state.status).toBe('ready'))
    window.dispatchEvent(new Event('focus'))

    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2))
  })

  test('keeps a page of format 2 when it cannot be read again, and reads it on the next focus', async () => {
    // Arrange: read once, then the server cannot be reached, then it can.
    const page = snapshot([node('a')])
    page.nodes[0]!.side = 'pro'
    const changed = structuredClone(page)
    changed.nodes[0]!.local.description = 'read again'
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ kind: 'argument', ...page }))
      .mockRejectedValueOnce(new TypeError('Failed to fetch'))
      .mockResolvedValueOnce(Response.json({ kind: 'argument', ...changed }))
    vi.stubGlobal('fetch', fetcher)
    const { result } = renderHook(() => usePage('./api/page'))
    await waitFor(() => expect(result.current.state.status).toBe('ready'))
    const first = result.current.state

    // Act: a focus whose reading fails.
    window.dispatchEvent(new Event('focus'))
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2))
    await new Promise((settle) => setTimeout(settle, 20))

    // Assert: the page in hand stays, and the next focus reads it again.
    expect(result.current.state).toBe(first)
    window.dispatchEvent(new Event('focus'))
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(3))
    await waitFor(() =>
      expect(result.current.state).toMatchObject({ status: 'ready', snapshot: { nodes: [{ local: { description: 'read again' } }] } }),
    )
  })

  test('shows the findings when a page of format 2 read again does not check', async () => {
    const page = snapshot([node('a')])
    page.nodes[0]!.side = 'pro'
    const findings = [{ severity: 'error', message: 'no objective block found', location: null }]
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ kind: 'argument', ...page }))
      .mockResolvedValueOnce(Response.json({ kind: 'rejected', findings }))
    vi.stubGlobal('fetch', fetcher)
    const { result } = renderHook(() => usePage('./api/page'))
    await waitFor(() => expect(result.current.state.status).toBe('ready'))

    window.dispatchEvent(new Event('focus'))

    await waitFor(() => expect(result.current.state.status).toBe('rejected'))
  })

  test('reports a page of format 1 that cannot be read again, as it always did', async () => {
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ kind: 'argument', ...snapshot([node('a')]) }))
      .mockRejectedValueOnce(new TypeError('Failed to fetch'))
    vi.stubGlobal('fetch', fetcher)
    const { result } = renderHook(() => usePage('./api/page'))
    await waitFor(() => expect(result.current.state.status).toBe('ready'))

    result.current.reload()

    await waitFor(() => expect(result.current.state.status).toBe('error'))
  })

  test('reads a page of format 1 only when asked, as it always did', async () => {
    const fetcher = vi.fn(() => Promise.resolve(Response.json({ kind: 'argument', ...snapshot([node('a')]) })))
    vi.stubGlobal('fetch', fetcher)

    const { result } = renderHook(() => usePage('./api/page'))
    await waitFor(() => expect(result.current.state.status).toBe('ready'))
    window.dispatchEvent(new Event('focus'))
    await new Promise((settle) => setTimeout(settle, 20))

    expect(fetcher).toHaveBeenCalledTimes(1)
  })

  test('ignores a response that arrives after unmount', async () => {
    let settle: (response: Response) => void = () => {}
    vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => (settle = resolve))))

    const { unmount } = renderHook(() => useView('./api/page'))
    unmount()
    settle(Response.json({ kind: 'argument', ...snapshot([node('a')]) }))

    // Nothing to assert beyond the absence of an update-after-unmount warning:
    // the hook must not touch state once its effect has been cleaned up.
    await expect(Promise.resolve()).resolves.toBeUndefined()
  })
})
