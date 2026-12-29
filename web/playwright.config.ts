import { fileURLToPath } from 'node:url'

import { defineConfig, devices } from '@playwright/test'

/**
 * End-to-end configuration.
 *
 * The graph's canvas has to measure its cards before it can place them, which
 * only a real browser does, so the invariants that live there — no overlap,
 * children below parents, what expanding and collapsing show — are covered
 * here rather than in the jsdom suite, together with the two surfaces end to
 * end.
 *
 * Three pairs of servers run for it, each pair as in development — an
 * `inka serve` and the dev server that forwards `/api` to it:
 *
 * - a read-only pair on the aocs fixture, for everything that only looks;
 * - a recording pair (`--as e2e`) on a throwaway copy of that fixture, for the
 *   tests that record decisions, so nothing they decide is written into the
 *   repository and the read-only tests never see a decision control;
 * - a recording pair on a throwaway copy of `e2e/fixtures/holds`, for the
 *   review of a project in which reviewers hold nodes;
 * - a recording pair on a throwaway copy of `e2e/fixtures/policy`, a project
 *   with a policy, for the policy page.
 *
 * A ninth server stands alone: an `inka serve` that serves the built bundle
 * itself, under the content security policy it sets, on a throwaway copy of
 * `e2e/fixtures/hostile` — a project whose text tries to act in the page. No
 * dev server is in front of it, because what is tested there is what an
 * installed `inka` hands a browser.
 *
 * A tenth stands alone in the same way, on a throwaway copy of
 * `e2e/fixtures/items` — a project with a term, a figure and a table — since
 * the image of a figure is shown under that policy too.
 *
 * Every server listens on a port of its own and none is ever reused: a server
 * left running for development — an `inka serve` on another project, or a dev
 * server that forwards to one — would otherwise be tested in place of these,
 * on whatever argument it happens to hold. A port that is taken fails the run
 * instead.
 */
const READ_ONLY = { serve: 'http://127.0.0.1:8787', frontend: 'http://localhost:5187' }
const RECORDING = { serve: 'http://127.0.0.1:8788', frontend: 'http://localhost:5188' }
const HOSTILE = { serve: 'http://127.0.0.1:8789' }
const HOLDS = { serve: 'http://127.0.0.1:8790', frontend: 'http://localhost:5190' }
const POLICY = { serve: 'http://127.0.0.1:8791', frontend: 'http://localhost:5191' }
const ITEMS = { serve: 'http://127.0.0.1:8792' }

/**
 * The environment of every `inka serve`: a configuration directory that does
 * not exist, so no key or certificate on the machine running the tests is
 * read. With one, the read-only server would record as its reviewer, into the
 * fixture, and the recording servers would refuse `--as e2e`. The helpers that
 * start a server pass their environment on.
 */
const NO_DEVICE = { INKA_CONFIG_DIR: fileURLToPath(new URL('./e2e/no-device', import.meta.url)) }

/**
 * The dev server in front of one `inka serve`.
 *
 * Vite refuses a second dev server for the same project unless it is told to
 * skip that check, and the four pairs are four dev servers on this project by
 * design.
 */
function frontend(pair: { serve: string; frontend: string }) {
  return {
    command: `npm run dev -- --port ${new URL(pair.frontend).port} --strictPort --bypass-lock`,
    url: pair.frontend,
    env: { INKA_SERVE: pair.serve },
    reuseExistingServer: false,
    stdout: 'ignore' as const,
  }
}

export default defineConfig({
  testDir: './e2e',
  fullyParallel: true,
  reporter: process.env.CI ? 'github' : 'list',
  use: {
    viewport: { width: 1500, height: 850 },
    trace: 'on-first-retry',
  },
  projects: [
    {
      name: 'read-only',
      testIgnore: /(recording|hostile|holds|policy|items)\.spec\.ts$/,
      use: { ...devices['Desktop Chrome'], baseURL: READ_ONLY.frontend },
    },
    {
      name: 'recording',
      testMatch: /recording\.spec\.ts$/,
      // One project, mutated by each decision: its tests run in order.
      fullyParallel: false,
      use: { ...devices['Desktop Chrome'], baseURL: RECORDING.frontend },
    },
    {
      name: 'holds',
      testMatch: /holds\.spec\.ts$/,
      // One project, mutated by each decision: its tests run in order.
      fullyParallel: false,
      use: { ...devices['Desktop Chrome'], baseURL: HOLDS.frontend },
    },
    {
      name: 'policy',
      testMatch: /policy\.spec\.ts$/,
      // One project, mutated by each decision: its tests run in order.
      fullyParallel: false,
      use: { ...devices['Desktop Chrome'], baseURL: POLICY.frontend },
    },
    {
      name: 'hostile',
      testMatch: /hostile\.spec\.ts$/,
      // One project, and the last test records a decision in it.
      fullyParallel: false,
      use: { ...devices['Desktop Chrome'], baseURL: HOSTILE.serve },
    },
    {
      name: 'items',
      testMatch: /items\.spec\.ts$/,
      // One project, and the last test records a decision in it.
      fullyParallel: false,
      use: { ...devices['Desktop Chrome'], baseURL: ITEMS.serve },
    },
  ],
  webServer: [
    {
      command: 'cargo run --locked -p inka-cli -- serve ../tests/fixtures/aocs --port 8787',
      env: NO_DEVICE,
      url: `${READ_ONLY.serve}/api/files`,
      reuseExistingServer: false,
      // A cold build of `inka` comes first.
      timeout: 600_000,
      stdout: 'ignore',
    },
    {
      command: 'node e2e/recording-server.mjs 8788 e2e',
      env: NO_DEVICE,
      url: `${RECORDING.serve}/api/files`,
      reuseExistingServer: false,
      timeout: 600_000,
      stdout: 'ignore',
    },
    {
      command: 'node e2e/hostile-server.mjs 8789 e2e',
      env: NO_DEVICE,
      url: `${HOSTILE.serve}/api/files`,
      reuseExistingServer: false,
      // The bundle is built first, then `inka`.
      timeout: 600_000,
      stdout: 'ignore',
    },
    {
      command: 'node e2e/holds-server.mjs 8790 e2e',
      env: NO_DEVICE,
      url: `${HOLDS.serve}/api/files`,
      reuseExistingServer: false,
      timeout: 600_000,
      stdout: 'ignore',
    },
    {
      command: 'node e2e/policy-server.mjs 8791 e2e',
      env: NO_DEVICE,
      url: `${POLICY.serve}/api/files`,
      reuseExistingServer: false,
      timeout: 600_000,
      stdout: 'ignore',
    },
    {
      command: 'node e2e/items-server.mjs 8792 e2e',
      env: NO_DEVICE,
      url: `${ITEMS.serve}/api/files`,
      reuseExistingServer: false,
      // The bundle is built first, then `inka`.
      timeout: 600_000,
      stdout: 'ignore',
    },
    frontend(READ_ONLY),
    frontend(RECORDING),
    frontend(HOLDS),
    frontend(POLICY),
  ],
})
