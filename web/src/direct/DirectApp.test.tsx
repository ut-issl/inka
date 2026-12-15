// The page of the application opened directly, as a visitor, as a user signed
// in, and where no review app is set up.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeAll, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import { type Core, provideCore } from '../model/core'
import { DirectApp } from './DirectApp'
import { memoryStore, NAMES } from './store'

function repositoryRoot(): string {
  let dir = process.cwd()
  while (!existsSync(join(dir, 'crate/inka-core-wasm'))) {
    const above = dirname(dir)
    if (above === dir) throw new Error('the tests run inside the repository')
    dir = above
  }
  return dir
}

const repository = repositoryRoot()

beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  provideCore(wasm as unknown as Core)
})

const CONFIG = { issuer: 'https://issuer.example', githubClientId: 'Iv23liReview', origin: 'https://app.example' }

test('a visitor gets a read-only page and a login', async () => {
  render(<DirectApp config={CONFIG} store={memoryStore()} />)
  expect(await screen.findByText(/This page is read-only/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Log in with GitHub' })).toBeInTheDocument()
})

test('without a review app, no one is offered a login', async () => {
  render(<DirectApp config={{ ...CONFIG, githubClientId: '' }} store={memoryStore()} />)
  expect(await screen.findByText(/not set up yet/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
})

test('a user signed in sees who they record as, and the ways out', async () => {
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Log out' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: /not my device/ })).toBeInTheDocument()
})

afterEach(() => {
  vi.restoreAllMocks()
  window.history.replaceState(null, '', '/')
})

test('a login that cannot start says why', async () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('the storage is full')
  })
  render(<DirectApp config={CONFIG} store={memoryStore()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Log in with GitHub' }))
  expect(await screen.findByText(/The login could not start: the storage is full/)).toBeInTheDocument()
})

test('a failure where no review app is set up offers no login', async () => {
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  render(<DirectApp config={{ ...CONFIG, githubClientId: '' }} store={memoryStore()} />)
  expect(await screen.findByText(/not started from this tab/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
})
