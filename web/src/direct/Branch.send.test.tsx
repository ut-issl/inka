// The branch view sends what is held when asked: one sending at a time, made
// with one token taken as it starts, and what became of it said above the
// list. GitHub is a repository in memory, the core the test build.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeAll, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { Page } from '../generated/Page'
import { type Core, provideCore } from '../model/core'
import { computePage, decide, forgetProject, readFrom } from '../model/project'
import { filesUnder, Repository } from '../test/githubRepository'
import { BranchSource, type Recording } from './branchSource'
import { openedBy } from './github'
import type { Held, Summary } from './identity'
import { type Login, memoryStore, SessionAt } from './store'

vi.mock('../App', () => ({ App: () => null }))

const { Branch } = await import('./DirectApp')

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
const CERTIFICATE = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()

let core: Core
beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  core = wasm as unknown as Core
  provideCore(core)
})

test('sending from the page sends once, with one token, says where the work went, and lists nothing held', async () => {
  // Arrange: a pull request from `feature`, and one acceptance held on it in this browser.
  const github = new Repository()
  const fixture = filesUnder(join(repository, 'tests/fixtures/review-loop'))
  github.commitFiles('main', fixture)
  github.commitFiles('feature', fixture, 'feature')
  github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
  const store = memoryStore()
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array<number>(32).fill(3),
  ])
  const privateKey = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, false, ['sign'])
  const exportable = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
  const jwk = await crypto.subtle.exportKey('jwk', exportable)
  const login: Login = {
    account: 'github:1001',
    tokens: { access: 'ghu_1', accessExpiresAt: 1, refresh: 'ghr_1', refreshExpiresAt: 2 },
    key: { privateKey, publicKey: new Uint8Array(Buffer.from(jwk.x as string, 'base64url')) },
    certificate: CERTIFICATE,
  }
  const { generation } = await store.commit(0, () => login, { advance: true })
  const held: Held = { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
  let tokens = 0
  const recording: Recording = {
    held,
    session: new SessionAt(store, generation),
    bound: async () => {
      tokens += 1
      return github.request
    },
  }
  const opened = openedBy('/owner/repo/pull/1') as never
  readFrom(new BranchSource(opened, () => Promise.resolve(core), github.request, () => {}, () => Promise.resolve(core), recording))
  const shown: Page = await computePage(undefined)
  if (shown.kind !== 'argument') throw new Error('the page was rejected')
  const node = shown.nodes.find((candidate) => candidate.review !== null && candidate.view_hash !== null && candidate.side !== null)
  if (node === undefined) throw new Error('no node to judge')
  await decide(
    { approver: 'iwata', display_name: null, token: '', certificate: CERTIFICATE },
    { target: node.id, view_hash: node.view_hash, side: node.side as never, decision: { label: 'accept', comment: null } },
    shown,
  )
  forgetProject()
  const depth = github.depthOf('feature')
  render(<Branch opened={opened} request={github.request} recording={recording} />)
  // The page reads the branch, as the application does once it is mounted.
  await waitFor(async () => {
    await computePage(undefined)
    expect(screen.getByRole('button', { name: 'Send as one commit' })).toBeEnabled()
  })

  // Act: two clicks at once.
  const button = screen.getByRole('button', { name: 'Send as one commit' })
  await Promise.all([userEvent.click(button), userEvent.click(button)])

  // Assert
  await waitFor(() => expect(screen.getByRole('status').textContent).toMatch(/Sent 1 held item as one commit, \S+, onto feature/))
  expect(screen.getByRole('link', { name: '#1' })).toBeInTheDocument()
  expect(github.depthOf('feature')).toBe(depth + 1)
  expect(tokens).toBe(1)
  expect(screen.queryByRole('region', { name: 'Held judgements' })).toBeNull()
})
