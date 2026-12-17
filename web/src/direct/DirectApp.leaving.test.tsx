// While a logout runs, the page offers nothing else (L5): the branch, with
// its judgements and its Undo, is not shown until the logout has ended.

import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, beforeEach, expect, test, vi } from 'vitest'

vi.mock('../App', () => ({ App: () => <div data-testid="branch" /> }))

/** The sources the page read through, the last one last. */
const sources: unknown[] = []
vi.mock('../model/project', async (original) => ({
  ...(await original<typeof import('../model/project')>()),
  readFrom: (given: unknown) => {
    sources.push(given)
  },
}))

const { provideCore } = await import('../model/core')
const { CONFIG, Tab, World } = await import('../test/loginWorld')
const { CERTIFICATE, testCore } = await import('../test/testCore')
const { DirectApp } = await import('./DirectApp')
const { memoryStore } = await import('./store')

beforeAll(() => {
  provideCore(testCore())
})

let world: InstanceType<typeof World>
beforeEach(() => {
  world = new World(CERTIFICATE)
  world.now = Date.now()
  vi.stubGlobal('fetch', world.fetcherFor('page'))
  window.history.replaceState(null, '', '/owner/repo/tree/main')
})
afterEach(() => {
  vi.unstubAllGlobals()
  window.history.replaceState(null, '', '/')
})

test('L5: while a logout runs the branch is not shown, and it is not shown again by a login that changed', async () => {
  // Arrange: signed in on a branch.
  const store = memoryStore()
  await (await new Tab('other', world, store, testCore()).load()).logIn(1001)
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByTestId('branch')).toBeInTheDocument()

  // Act: a logout that stops the key, held at the issuer.
  let release!: () => void
  const released = new Promise<void>((resolve) => {
    release = resolve
  })
  let arrive!: () => void
  const arrived = new Promise<void>((resolve) => {
    arrive = resolve
  })
  world.gate = async (asked) => {
    if (asked.path === '/stop') {
      arrive()
      await released
    }
  }
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  await arrived

  // Assert: logging out, and no branch to judge or undo on.
  expect(screen.getByText('Logging out…')).toBeInTheDocument()
  expect(screen.queryByTestId('branch')).not.toBeInTheDocument()

  // Once it has ended, the page is the logged-out one, read-only.
  release()
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  await waitFor(() => expect(screen.getByTestId('branch')).toBeInTheDocument())
})

test('L5: a judgement still on its way when the logout ended does not replace how the logout went', async () => {
  // Arrange: signed in on a branch; the issuer will refuse to stop the key.
  const store = memoryStore()
  await (await new Tab('other', world, store, testCore()).load()).logIn(1001)
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByTestId('branch')).toBeInTheDocument()
  const recording = (sources.at(-1) as { recording: { changed: () => void } }).recording
  world.certified.clear()

  // Act: the user logs out; then a judgement begun before it finds the login changed, and tells the page.
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  expect(await screen.findByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  recording.changed()

  // Assert: the page still says it logged out, and that the key could not be stopped.
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(screen.getByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  expect(screen.queryByText(/The login changed in another tab/)).not.toBeInTheDocument()
})

test('L3: a judgement refused because the login changed has the page ask for a reload', async () => {
  const store = memoryStore()
  await (await new Tab('other', world, store, testCore()).load()).logIn(1001)
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByTestId('branch')).toBeInTheDocument()
  const recording = (sources.at(-1) as { recording: { changed: () => void } }).recording
  recording.changed()
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(screen.queryByTestId('branch')).not.toBeInTheDocument()
})
