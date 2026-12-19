import '@testing-library/jest-dom/vitest'
import { afterEach, vi } from 'vitest'

import { Locks } from './locks'

// The surfaces are tested on what the page holds and what they send: the
// data layer is played by a stand-in that asks a stubbed `fetch` for what the
// core in the browser computes (see `server.ts`).
vi.mock('../model/source', () => import('./server'))
vi.mock('../model/session', () => import('./server'))
vi.mock('../model/policy', () => import('./server'))

// What the viewer remembers in the browser is not carried from one test to the next.
afterEach(() => {
  window.localStorage.clear()
})

// jsdom implements no layout, so scrolling has no meaning there; the viewer
// only ever uses it to keep a focused list entry in sight.
if (!Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = () => {}
}

// Nor does it observe sizes. The resizable panes ask for a `ResizeObserver`;
// one that never reports is true to an environment where nothing has a size.
if (!globalThis.ResizeObserver) {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  }
}

// Nor has it Web Locks, which the login of the application opened directly
// and the sending of its held work need: a stand-in that gives each name to
// one holder at a time, as the tabs of an origin share them (see `locks.ts`).
// A test of tabs at once hands in locks of its own.
if (!('locks' in navigator)) {
  const locks = new Locks()
  Object.defineProperty(navigator, 'locks', {
    configurable: true,
    value: { request: locks.request.bind(locks) },
  })
}
