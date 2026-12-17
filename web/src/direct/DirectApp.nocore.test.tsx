// The page where the core cannot be loaded (the Wasm is not served, or the
// browser refuses it): nothing can be signed or read, but what the browser
// holds of a login can still be cleared, which needs no core.

import { fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { CONFIG, Tab, World } from '../test/loginWorld'
import { CERTIFICATE, testCore } from '../test/testCore'
import { DirectApp } from './DirectApp'
import { type MemoryStore, memoryStore, SESSION } from './store'

vi.mock('../model/core', () => ({
  core: () => Promise.reject(new Error('the core could not be loaded')),
  provideCore: () => undefined,
}))

let world: World
let store: MemoryStore
beforeEach(() => {
  world = new World(CERTIFICATE)
  world.now = Date.now()
  store = memoryStore()
  vi.stubGlobal('fetch', world.fetcherFor('page'))
})
afterEach(() => {
  vi.unstubAllGlobals()
})

test('a browser whose page cannot load the core can still be cleared of its login', async () => {
  // A login from before, made by a page that had the core.
  await (await new Tab('other', world, store, testCore()).load()).logIn(1001)
  store.values.set('held:work', ['a judgement'])
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/the core could not be loaded/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: "Clear this browser's login" }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect([...store.values.keys()]).toEqual([SESSION])
  expect(await store.session()).toEqual({ generation: 2, login: null })
})
