// The page of the application opened directly: as a visitor, signed in, where
// no review app is set up, coming back from GitHub, and (L3) when the login
// changes in another tab, which the page does not follow: it asks for a
// reload. The issuer and GitHub are the stand-in of `test/loginWorld.ts`.

import { StrictMode } from 'react'

import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, beforeEach, expect, test, vi } from 'vitest'

import { provideCore } from '../model/core'
import { CONFIG, Tab, World } from '../test/loginWorld'
import { CERTIFICATE, testCore } from '../test/testCore'
import { DirectApp, HeldPanel } from './DirectApp'
import { SESSION_CHANNEL } from './identity'
import { keepPending } from './pkce'
import { type MemoryStore, memoryStore, SESSION } from './store'

beforeAll(() => {
  provideCore(testCore())
})

let world: World
let store: MemoryStore
/** Another tab's end of the channel, and what it was told. */
let other: BroadcastChannel
let told: unknown[]
beforeEach(() => {
  world = new World(CERTIFICATE)
  // The page reads the browser's clock: the certificates are of now.
  world.now = Date.now()
  store = memoryStore()
  vi.stubGlobal('fetch', world.fetcherFor('page'))
  other = new BroadcastChannel(SESSION_CHANNEL)
  told = []
  other.onmessage = (event: MessageEvent) => told.push(event.data)
})
afterEach(() => {
  other.close()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  window.sessionStorage.clear()
  window.history.replaceState(null, '', '/')
})

/** Another tab of the browser. */
const otherTab = () => new Tab('other', world, store, testCore()).load()

/** The page, with `account` logged in before it opened. */
async function signedIn(account = 1001) {
  await (await otherTab()).logIn(account)
  const page = render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  return page
}

const actions = () => screen.queryAllByRole('button').map((button) => button.textContent)

test('a visitor gets a read-only page and a login', async () => {
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/This page is read-only/)).toBeInTheDocument()
  expect(actions()).toEqual(['Log in with GitHub'])
})

test('without a review app, no one is offered a login', async () => {
  render(<DirectApp config={{ ...CONFIG, githubClientId: '' }} store={store} />)
  expect(await screen.findByText(/not set up yet/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
})

test('a user signed in sees who they record as, and the ways out', async () => {
  await signedIn()
  expect(actions()).toEqual(['Log out', "Log out and stop this device's key (not my device)"])
})

test('a browser without Web Locks is told so, offered no login, and can still be cleared', async () => {
  await (await otherTab()).logIn(1001)
  store.values.set('held:work', ['a judgement'])
  const locks = Object.getOwnPropertyDescriptor(navigator, 'locks')
  Object.defineProperty(navigator, 'locks', { configurable: true, value: undefined })
  try {
    render(<DirectApp config={CONFIG} store={store} />)
    expect(await screen.findByText(/lacks Web Locks/)).toBeInTheDocument()
    expect(actions()).toEqual(["Clear this browser's login"])
    // Clearing needs no lock.
    fireEvent.click(screen.getByRole('button', { name: "Clear this browser's login" }))
    expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
    expect([...store.values.keys()]).toEqual([SESSION])
    expect(await store.session()).toEqual({ generation: 2, login: null })
  } finally {
    if (locks) Object.defineProperty(navigator, 'locks', locks)
  }
})

test('a browser whose WebCrypto makes no ed25519 key is told so, offered no login, and can still be cleared', async () => {
  // With a login held from before.
  await (await otherTab()).logIn(1001)
  vi.spyOn(crypto.subtle, 'generateKey').mockRejectedValue(new DOMException('Ed25519', 'NotSupportedError'))
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/ed25519 keys in WebCrypto/)).toBeInTheDocument()
  expect(actions()).toEqual(["Clear this browser's login"])
  // Asked once, as the page opened, and of the browser alone.
  expect(crypto.subtle.generateKey).toHaveBeenCalledTimes(1)
  expect(world.asked.filter((asked) => asked.tab === 'page')).toEqual([])
  fireEvent.click(screen.getByRole('button', { name: "Clear this browser's login" }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(await store.session()).toEqual({ generation: 2, login: null })
  // Clearing made no key and asked no one.
  expect(crypto.subtle.generateKey).toHaveBeenCalledTimes(1)
  expect(world.asked.filter((asked) => asked.tab === 'page')).toEqual([])
})

test('L3: a login is not started from a page that shows another login than the browser holds', async () => {
  render(<DirectApp config={CONFIG} store={store} />)
  const button = await screen.findByRole('button', { name: 'Log in with GitHub' })
  // Another tab logs in, and its message has not come yet.
  await (await otherTab()).logIn(2002)
  const after = await store.session()
  fireEvent.click(button)
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload'])
  // The user was not sent to GitHub: nothing was kept to finish, and the other login is as it was.
  expect(window.sessionStorage.length).toBe(0)
  expect(await store.session()).toEqual(after)
})

test('a login that cannot start says why', async () => {
  render(<DirectApp config={CONFIG} store={store} />)
  const button = await screen.findByRole('button', { name: 'Log in with GitHub' })
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('the storage is full')
  })
  fireEvent.click(button)
  expect(await screen.findByText(/The login could not start: the storage is full/)).toBeInTheDocument()
  // The start that failed is over: the login is offered again.
  expect(screen.getByRole('button', { name: 'Log in with GitHub' })).toBeEnabled()
})

test('coming back from GitHub, the page finishes the login once, and tells the other tabs', async () => {
  keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/o/r/tree/main', generation: 0 })
  window.history.replaceState(null, '', `/auth/callback?code=${encodeURIComponent(world.code(1001))}&state=S`)
  const replaced = vi.spyOn(window.history, 'replaceState')
  // In StrictMode, whose effects run twice in development: the callback is used once.
  render(
    <StrictMode>
      <DirectApp config={CONFIG} store={store} />
    </StrictMode>,
  )
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(world.asked.filter((asked) => asked.path === '/github/web/token')).toHaveLength(1)
  expect(window.location.pathname).toBe('/o/r/tree/main')
  // No second opening found the callback used up and left it for the start.
  expect(replaced.mock.calls.map((call) => call[2])).toEqual(['/o/r/tree/main'])
  expect(await store.session()).toMatchObject({ generation: 1, login: { account: 'github:1001' } })
  await waitFor(() => expect(told).toEqual([1]))
})

test('a redirect this tab did not ask for fails, is used up, and offers a login again', async () => {
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/not started from this tab/)).toBeInTheDocument()
  expect(window.location.pathname + window.location.search).toBe('/')
  expect(actions()).toEqual(['Log in with GitHub', "Clear this browser's login"])
  expect(world.asked).toEqual([])
})

test('a login that fails at the issuer leaves the browser as it was, and says why', async () => {
  await (await otherTab()).logIn(1001)
  const before = await store.session()
  keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/', generation: 1 })
  window.history.replaceState(null, '', `/auth/callback?code=${encodeURIComponent(world.code(2002))}&state=S`)
  world.gate = async (asked) => {
    if (asked.path === '/certificate') throw new TypeError('the network is down')
  }
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/the issuer could not be reached/)).toBeInTheDocument()
  expect(await store.session()).toEqual(before)
  expect(told).toEqual([])
})

test('a login the issuer signs with a key newer than the page asks for a reload, and writes nothing', async () => {
  keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/', generation: 0 })
  window.history.replaceState(null, '', `/auth/callback?code=${encodeURIComponent(world.code(1001))}&state=S`)
  world.signerSeed = 0x77
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/signed with an issuer key this page does not trust/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload', 'Log in with GitHub', "Clear this browser's login"])
  expect(await store.session()).toEqual({ generation: 0, login: null })
  expect(told).toEqual([])
})

test('a certificate a newer page wrote asks for a reload, and nothing is deleted', async () => {
  const tab = await otherTab()
  await tab.logIn(1001)
  world.signerSeed = 0x77
  const newer = await world.renewed((await store.session()).login!.certificate)
  await store.commit(1, (now) => now && { ...now, certificate: newer })
  const before = await store.session()
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/signed with an issuer key this page does not trust/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload', 'Log in with GitHub', "Clear this browser's login"])
  expect(await store.session()).toEqual(before)
})

test('where a reload cannot mend the certificate held, a login again does, and deletes nothing', async () => {
  await (await otherTab()).logIn(1001)
  // The certificate held is one this page's core will never trust, whatever is reloaded.
  world.signerSeed = 0x77
  const bad = await world.renewed((await store.session()).login!.certificate)
  await store.commit(1, (now) => now && { ...now, certificate: bad })
  world.signerSeed = undefined
  store.values.set('held:work', ['a judgement'])
  const before = (await store.session()).login!
  const page = render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/signed with an issuer key this page does not trust/)).toBeInTheDocument()
  // The login starts from the login shown, as any does, and the browser is as it was.
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  fireEvent.click(screen.getByRole('button', { name: 'Log in with GitHub' }))
  await waitFor(() => expect(window.sessionStorage.getItem('inka-login')).not.toBeNull())
  const pending = JSON.parse(window.sessionStorage.getItem('inka-login')!) as { state: string; generation: number }
  expect(pending.generation).toBe(1)
  expect((await store.session()).login).toEqual(before)
  page.unmount()
  // GitHub sends the user back: the login of the same account replaces the record and keeps its key.
  window.history.replaceState(
    null,
    '',
    `/auth/callback?code=${encodeURIComponent(world.code(1001))}&state=${pending.state}`,
  )
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  const after = await store.session()
  expect(after.generation).toBe(2)
  expect(after.login?.key).toBe(before.key)
  expect(after.login?.certificate).not.toBe(bad)
  expect(store.values.get('held:work')).toEqual(['a judgement'])
})

test('logging out clears the browser, tells the other tabs, and offers a login', async () => {
  await signedIn()
  store.values.set('held:work', ['a judgement'])
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect([...store.values.keys()]).toEqual([SESSION])
  expect(await store.session()).toEqual({ generation: 2, login: null })
  await waitFor(() => expect(told).toEqual([2]))
  expect(world.stopped.size).toBe(0)
})

/** A judgement held and not sent, as the browser keeps one. */
const heldItem = (id: string, target: string) => ({
  id,
  made: '2026-12-15T00:00:00Z',
  what: 'decision' as const,
  target,
  viewHash: 'sha256:x',
  side: null,
  label: 'accept',
  appends: {},
  files: {},
  basis: {},
})

test('what is held is listed with a way to undo each, and the ones the branch changed are marked', () => {
  const first = heldItem('a', 'fiat:one')
  const second = heldItem('b', 'fiat:two')
  const undone: string[] = []
  render(
    <HeldPanel
      state={{ work: { base: 'tip', items: [first, second] }, affected: [second] }}
      onUndo={(held) => undone.push(held.id)}
    />,
  )
  expect(screen.getByText(/2 items are held in this browser/)).toBeInTheDocument()
  expect(screen.getByText(/accept on fiat:two \(changed on the branch\)/)).toBeInTheDocument()
  screen.getAllByRole('button', { name: 'Undo' })[0]?.click()
  expect(undone).toEqual(['a'])
})

test('logging out with work held asks first, for every branch and user, and keeps it all when the user says no', async () => {
  await signedIn()
  // Held on a branch this page does not show, and by another account before.
  store.values.set('held:github.com/owner/repo/tree/feature:github:1001', { base: 'tip', items: [heldItem('a', 'x')] })
  store.values.set('held:github.com/owner/other/tree/main:github:2002', {
    base: 'tip',
    items: [heldItem('b', 'y'), heldItem('c', 'z')],
  })
  const before = new Map(store.values)
  const asked: string[] = []
  vi.spyOn(window, 'confirm').mockImplementation((message) => {
    asked.push(String(message))
    return false
  })
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  await waitFor(() => expect(asked).toHaveLength(1))
  expect(asked[0]).toMatch(/3 items are held in this browser and not sent/)
  // Nothing was deleted, the key was not stopped, and the page is as it was.
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  expect(new Map(store.values)).toEqual(before)
  expect(world.asked.some((request) => request.path === '/stop')).toBe(false)
  expect(screen.getByText(/Recording as ✓/)).toBeInTheDocument()
})

test('logging out with work held deletes it once the user agrees to that much', async () => {
  await signedIn()
  store.values.set('held:github.com/owner/repo/tree/feature:github:1001', { base: 'tip', items: [heldItem('a', 'x')] })
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect([...store.values.keys()]).toEqual([SESSION])
})

test('work held after the user agreed is not deleted: the page asks again with what is held now', async () => {
  await signedIn()
  const name = 'held:github.com/owner/repo/tree/feature:github:1001'
  store.values.set(name, { base: 'tip', items: [heldItem('a', 'x')] })
  const asked: string[] = []
  vi.spyOn(window, 'confirm').mockImplementation((message) => {
    asked.push(String(message))
    // Another tab holds one more just after the first question; the second question is declined.
    if (asked.length === 1) store.values.set(name, { base: 'tip', items: [heldItem('a', 'x'), heldItem('b', 'y')] })
    return asked.length === 1
  })
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  await waitFor(() => expect(asked).toHaveLength(2))
  expect(asked[0]).toMatch(/1 item is held/)
  expect(asked[1]).toMatch(/2 items are held/)
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  expect((await store.session()).generation).toBe(1)
  expect((store.values.get(name) as { items: unknown[] }).items).toHaveLength(2)
})

/** Holds the next request of `path` until `release`; `arrived` settles once it is asked. */
function holdingRequest(path: string) {
  let release!: () => void
  let arrive!: () => void
  const arrived = new Promise<void>((resolve) => {
    arrive = resolve
  })
  const released = new Promise<void>((resolve) => {
    release = resolve
  })
  const before = world.gate
  world.gate = async (asked) => {
    if (asked.path === path) {
      world.gate = before
      arrive()
      await released
    }
    await before(asked)
  }
  return { arrived, release }
}

const FEATURE = 'held:github.com/owner/repo/tree/feature:github:1001'
const stops = () => world.asked.filter((request) => request.path === '/stop')

/**
 * Clicks "not my device" with one item held, and has another tab hold one
 * more while the issuer is asked to stop the key: the page asks a second
 * time, which `again` answers.
 */
async function leaveWhileMoreIsHeld(again: boolean): Promise<string[]> {
  store.values.set(FEATURE, { base: 'tip', items: [heldItem('a', 'x')] })
  const asked: string[] = []
  vi.spyOn(window, 'confirm').mockImplementation((message) => {
    asked.push(String(message))
    return asked.length === 1 || again
  })
  const stop = holdingRequest('/stop')
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  await stop.arrived
  store.values.set(FEATURE, { base: 'tip', items: [heldItem('a', 'x'), heldItem('b', 'y')] })
  stop.release()
  await waitFor(() => expect(asked).toHaveLength(2))
  expect(asked[1]).toMatch(/2 items are held/)
  return asked
}

test('H4: work held while the key is being stopped is asked about again, and the key is stopped once', async () => {
  await signedIn()
  await leaveWhileMoreIsHeld(true)
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(stops()).toHaveLength(1)
  expect(world.stopped.size).toBe(1)
  expect([...store.values.keys()]).toEqual([SESSION])
  expect(screen.queryByText(/could not be stopped/)).not.toBeInTheDocument()
})

test('H4: a stop that failed before the second question is still said once the user has logged out', async () => {
  await signedIn()
  world.certified.clear()
  await leaveWhileMoreIsHeld(true)
  expect(await screen.findByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  expect(stops()).toHaveLength(1)
  expect([...store.values.keys()]).toEqual([SESSION])
})

test('H4: keeping the work at the second question keeps the login, and says the key is stopped already', async () => {
  await signedIn()
  await leaveWhileMoreIsHeld(false)
  expect(await screen.findByText(/the key was stopped at the issuer\s+already/)).toBeInTheDocument()
  // The page is the signed-in one again, not a failure that offers a login.
  expect(screen.getByText(/Recording as ✓/)).toBeInTheDocument()
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
  expect(stops()).toHaveLength(1)
  expect((await store.session()).generation).toBe(1)
  expect((store.values.get(FEATURE) as { items: unknown[] }).items).toHaveLength(2)
})

test('H4: keeping the work after a stop that failed says the key could not be stopped', async () => {
  await signedIn()
  world.certified.clear()
  await leaveWhileMoreIsHeld(false)
  expect(await screen.findByText(/You did not log out.*The key could not be stopped: not_your_key/)).toBeInTheDocument()
  expect(screen.getByText(/Recording as ✓/)).toBeInTheDocument()
})

test('H4: how the stop went stays said when a later logout of the same login is given up too', async () => {
  await signedIn()
  await leaveWhileMoreIsHeld(false)
  expect(await screen.findByText(/the key was stopped at the issuer\s+already/)).toBeInTheDocument()
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  // A plain logout, asked about the work held, and given up.
  vi.spyOn(window, 'confirm').mockReturnValue(false)
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  await waitFor(() => expect(window.confirm).toHaveBeenCalledTimes(3))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  expect(screen.getByText(/the key was stopped at the issuer\s+already/)).toBeInTheDocument()
  expect(screen.getByText(/Recording as ✓/)).toBeInTheDocument()
})

test('H4: a stop that failed is still said when a later, plain logout of the same login goes through', async () => {
  await signedIn()
  world.certified.clear()
  await leaveWhileMoreIsHeld(false)
  expect(await screen.findByText(/You did not log out.*The key could not be stopped: not_your_key/)).toBeInTheDocument()
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  expect(await screen.findByText(/You are logged out.*but the key could not\s+be stopped: not_your_key/)).toBeInTheDocument()
  expect(stops()).toHaveLength(1)
  expect([...store.values.keys()]).toEqual([SESSION])
})

test('H4: a stop that failed is still said when a later logout of the same login fails', async () => {
  await signedIn()
  world.certified.clear()
  await leaveWhileMoreIsHeld(false)
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  store.failNextCommit(new Error('the storage is full'))
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  expect(await screen.findByText(/Logging out failed: the storage is full/)).toBeInTheDocument()
  expect(screen.getByText(/The key could not be stopped: not_your_key/)).toBeInTheDocument()
  expect(stops()).toHaveLength(1)
})

test('H4: the issuer is not asked to stop the key again by a later logout of the same login', async () => {
  await signedIn()
  await leaveWhileMoreIsHeld(false)
  await waitFor(() => expect(screen.getByRole('button', { name: /not my device/ })).toBeEnabled())
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(stops()).toHaveLength(1)
  expect(screen.queryByText(/could not be stopped/)).not.toBeInTheDocument()
})

test('H4: how the stop went stays said beside the reload when the login changes in another tab afterwards', async () => {
  await signedIn()
  await leaveWhileMoreIsHeld(false)
  expect(await screen.findByText(/the key was stopped at the issuer\s+already/)).toBeInTheDocument()
  await waitFor(() => expect(screen.getByRole('button', { name: 'Log out' })).toBeEnabled())
  other.postMessage(2)
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(screen.getByText(/the key was stopped at the issuer before the login\s+changed/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload'])
})

test('L3: declining the question after the login changed in another tab shows the reload, not the old login', async () => {
  await signedIn()
  store.values.set(FEATURE, { base: 'tip', items: [heldItem('a', 'x')] })
  vi.spyOn(window, 'confirm').mockImplementation(() => {
    // While the question is open, another tab logs out and someone logs in: one generation each.
    void store.commit(1, () => null, { advance: true }).then(() => store.commit(2, (login) => login, { advance: true }))
    return false
  })
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(screen.queryByText(/Recording as ✓/)).not.toBeInTheDocument()
  expect(actions()).toEqual(['Reload'])
})

test('logging out of a device that is not mine stops its key, and says so when it could not', async () => {
  await signedIn()
  // The issuer refuses the stop: the browser is cleared all the same.
  world.certified.clear()
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  expect(await screen.findByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  expect(await store.session()).toEqual({ generation: 2, login: null })
  // The page's own message does not come back to it and hide the warning.
  await waitFor(() => expect(told).toEqual([2]))
  expect(screen.getByText(/but the key could not be stopped/)).toBeInTheDocument()
})

test('a logout runs once: while it runs nothing more is offered, and its warning stays', async () => {
  await signedIn()
  world.certified.clear()
  let release!: () => void
  const held = new Promise<void>((resolve) => {
    release = resolve
  })
  world.gate = async (asked) => {
    if (asked.path === '/stop') await held
  }
  const stop = screen.getByRole('button', { name: /not my device/ })
  fireEvent.click(stop)
  expect(await screen.findByText('Logging out…')).toBeInTheDocument()
  await waitFor(() => expect(world.asked.some((asked) => asked.path === '/stop')).toBe(true))
  // Every way out is closed while the logout runs; clicking again does nothing.
  for (const button of screen.getAllByRole('button')) expect(button).toBeDisabled()
  fireEvent.click(stop)
  fireEvent.click(screen.getByRole('button', { name: 'Log out' }))
  release()
  expect(await screen.findByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  await new Promise((resolve) => setTimeout(resolve, 30))
  expect(world.asked.filter((asked) => asked.path === '/stop')).toHaveLength(1)
  expect(screen.getByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  expect(screen.queryByText(/The login changed in another tab/)).not.toBeInTheDocument()
  expect(screen.queryByText('Logging out…')).not.toBeInTheDocument()
  expect(await store.session()).toEqual({ generation: 2, login: null })
  expect(told).toEqual([2])
})

test.each<[string, (world: World) => void, RegExp]>([
  ['stopped the key', () => undefined, /the key was stopped at the issuer before the login changed/],
  ['refused to stop it', (w) => w.certified.clear(), /the key could not be stopped: not_your_key/],
])(
  'L3: a logout refused after the issuer %s says so beside the reload, and no message ends it early',
  async (_how, arrange, outcome) => {
    await signedIn()
    arrange(world)
    let release!: () => void
    const held = new Promise<void>((resolve) => {
      release = resolve
    })
    world.gate = async (asked) => {
      if (asked.path === '/stop') await held
    }
    fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
    await waitFor(() => expect(world.asked.some((asked) => asked.path === '/stop')).toBe(true))
    // Another tab logs out meanwhile, and says so: the logout here still runs.
    world.gate = async () => undefined
    const result = await (await otherTab()).logOut()
    other.postMessage(result.generation)
    await new Promise((resolve) => setTimeout(resolve, 30))
    expect(screen.getByText('Logging out…')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Reload' })).not.toBeInTheDocument()
    expect(screen.queryByText(/The login changed in another tab/)).not.toBeInTheDocument()
    release()
    // Its own end shows the reload, with how the stop it asked for went.
    expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
    expect(screen.getByText(outcome)).toBeInTheDocument()
    expect(screen.getByText(/Nothing was cleared from this browser/)).toBeInTheDocument()
    expect(actions()).toEqual(['Reload'])
    expect(screen.getByRole('button', { name: 'Reload' })).toBeEnabled()
    expect(await store.session()).toEqual({ generation: 2, login: null })
  },
)

test('the tab that could not stop a key goes on saying so when another tab logs in afterwards', async () => {
  await signedIn()
  world.certified.clear()
  fireEvent.click(screen.getByRole('button', { name: /not my device/ }))
  expect(await screen.findByText(/but the key could not be stopped: not_your_key/)).toBeInTheDocument()
  // Another tab logs in from the cleared browser, and says so.
  const finished = await (await otherTab()).logIn(2002)
  const after = await store.session()
  other.postMessage(finished.generation)
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(
    screen.getByText(/this browser was cleared of that login, but its key could not be stopped: not_your_key/),
  ).toBeInTheDocument()
  expect(screen.getByText(/inka auth --stop/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload'])
  // The other tab's login is as it was.
  expect(await store.session()).toEqual(after)
})

test('a login is started once: a second click keeps what the first kept to finish it', async () => {
  render(<DirectApp config={CONFIG} store={store} />)
  const button = await screen.findByRole('button', { name: 'Log in with GitHub' })
  const kept = vi.spyOn(Storage.prototype, 'setItem')
  // jsdom goes nowhere: the page stays, as it does while the browser is on its way to GitHub.
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  fireEvent.click(button)
  fireEvent.click(button)
  await waitFor(() => expect(kept).toHaveBeenCalledTimes(1))
  expect(button).toBeDisabled()
  const state = (JSON.parse(String(kept.mock.calls[0]![1])) as { state: string }).state
  fireEvent.click(button)
  await new Promise((resolve) => setTimeout(resolve, 30))
  expect(kept).toHaveBeenCalledTimes(1)
  expect((JSON.parse(window.sessionStorage.getItem('inka-login')!) as { state: string }).state).toBe(state)
})

test('a login that is over can be cleared from the browser, without logging in', async () => {
  world.now = Date.now() - 40 * 86_400_000
  await (await otherTab()).logIn(1001)
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Your login is over/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: "Clear this browser's login" }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(await store.session()).toEqual({ generation: 2, login: null })
})

test('L3: told of a login or logout in another tab, the page shows nothing but a reload', async () => {
  await signedIn()
  // A message about the login this page shows, or about one before it, is late: it changes nothing.
  other.postMessage(0)
  other.postMessage(1)
  other.postMessage('1')
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(screen.getByText(/Recording as ✓/)).toBeInTheDocument()
  const asked = world.asked.length
  other.postMessage(2)
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload'])
  // Nothing is read again, and nothing asked: a reload does that.
  expect(world.asked.length).toBe(asked)
  expect(screen.queryByText(/Recording as ✓/)).not.toBeInTheDocument()
})

test.each(['Log out', "Log out and stop this device's key (not my device)"])(
  'L3: "%s" in a page whose login another tab replaced ends nothing, and asks for a reload',
  async (button) => {
    await signedIn()
    // Another account logs in in another tab, and its message has not come yet.
    await (await otherTab()).logIn(2002)
    const after = await store.session()
    const asked = world.asked.length
    fireEvent.click(screen.getByRole('button', { name: button }))
    expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
    expect(actions()).toEqual(['Reload'])
    expect(await store.session()).toEqual(after)
    expect(world.asked.length).toBe(asked)
    expect(world.stopped.size).toBe(0)
    expect(told).toEqual([])
  },
)

test('L3: a login this tab began before another tab logged in writes nothing, and asks for a reload', async () => {
  keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/o/r', generation: 0 })
  await (await otherTab()).logIn(2002)
  const after = await store.session()
  window.history.replaceState(null, '', `/auth/callback?code=${encodeURIComponent(world.code(1001))}&state=S`)
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/The login changed in another tab/)).toBeInTheDocument()
  expect(actions()).toEqual(['Reload'])
  expect(await store.session()).toEqual(after)
  // A reload opens what the browser holds, not the callback again.
  expect(window.location.pathname + window.location.search).toBe('/')
})
