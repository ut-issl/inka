// The branch view registers the one source it keeps: under StrictMode React
// calls a state initializer twice and keeps the first result, so a source
// registered from the initializer would be the one thrown away, and an undo
// on the kept one would find no reading.

import { render, waitFor } from '@testing-library/react'
import { StrictMode } from 'react'
import { expect, test, vi } from 'vitest'

const registered: unknown[] = []

vi.mock('../App', () => ({ App: () => null }))
vi.mock('../model/project', async (original) => ({
  ...(await original<typeof import('../model/project')>()),
  readFrom: (given: unknown) => {
    registered.push(given)
  },
}))

const { Branch } = await import('./DirectApp')
const { openedBy } = await import('./github')

test('under StrictMode, the source registered is the one the view keeps, and only it', async () => {
  // Act
  render(
    <StrictMode>
      <Branch
        opened={openedBy('/owner/repo/tree/main') as never}
        request={() => new Promise<Response>(() => {})}
        recording={null}
        onHeld={() => {}}
      />
    </StrictMode>,
  )

  // Assert: registered, every time with the same instance.
  await waitFor(() => expect(registered.length).toBeGreaterThan(0))
  expect(new Set(registered).size).toBe(1)
})
