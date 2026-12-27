// Who the page records as, as the surfaces are handed it: asked once, and
// asked again with each page read while the core could not say its version.

import { renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import type { ReviewerSession } from '../generated/ReviewerSession'
import * as session from '../model/session'
import { useSessionState } from './useSession'

const iwata: ReviewerSession = { approver: 'iwata', display_name: null, token: 't', certificate: null }

afterEach(() => {
  vi.restoreAllMocks()
})

test('a session that is decided is asked for once, however often the page is read', async () => {
  // Arrange
  const asked = vi.spyOn(session, 'loadSession').mockResolvedValue({ reviewer: iwata })
  vi.spyOn(session, 'sessionUndecided').mockReturnValue(false)

  // Act
  const { result, rerender } = renderHook(({ read }: { read: number }) => useSessionState('session', read), {
    initialProps: { read: 1 },
  })
  await waitFor(() => expect(result.current.known).toBe(true))
  rerender({ read: 2 })
  rerender({ read: 3 })

  // Assert
  expect(result.current).toEqual({ reviewer: iwata, known: true, recordsNothing: null })
  expect(asked).toHaveBeenCalledTimes(1)
})

test('a session not decided while the core did not load is asked for again with the next page read', async () => {
  // Arrange: nobody records while the core cannot say its version, and
  // the reviewer of the server once it can.
  let loads = false
  const asked = vi
    .spyOn(session, 'loadSession')
    .mockImplementation(() => Promise.resolve({ reviewer: loads ? iwata : null }))
  vi.spyOn(session, 'sessionUndecided').mockImplementation(() => !loads)

  // Act: the first read, then one after the core loads.
  const { result, rerender } = renderHook(({ read }: { read: number }) => useSessionState('session', read), {
    initialProps: { read: 1 },
  })
  await waitFor(() => expect(result.current.known).toBe(true))
  await waitFor(() => expect(asked).toHaveBeenCalledTimes(2))
  const before = result.current
  loads = true
  rerender({ read: 2 })

  // Assert: read-only without a reason while undecided; then the reviewer.
  expect(before).toEqual({ reviewer: null, known: true, recordsNothing: null })
  await waitFor(() => expect(result.current.reviewer).toEqual(iwata))
  expect(result.current.recordsNothing).toBeNull()
  // Decided now: a further read asks nothing.
  const settled = asked.mock.calls.length
  rerender({ read: 3 })
  await waitFor(() => expect(result.current.reviewer).toEqual(iwata))
  expect(asked).toHaveBeenCalledTimes(settled)
})
