// The core a project is computed with when it names a version of inka: the
// core of that version, served by version on the application's origin, or
// the bundle's own when it is of that version. The origin and the module
// loader are stand-ins; the bundle's core is the test build.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { beforeAll, beforeEach, describe, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import { type Core, CoreMissing, coreOfVersion, forgetVersions, type Importing, provideCore } from './core'

function repositoryRoot(): string {
  let dir = process.cwd()
  while (!existsSync(join(dir, 'crate/inka-core-wasm'))) {
    const above = dirname(dir)
    if (above === dir) throw new Error('the tests run inside the repository')
    dir = above
  }
  return dir
}

let bundled: Core
beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repositoryRoot(), 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  bundled = wasm as unknown as Core
})

beforeEach(() => {
  provideCore(bundled)
  forgetVersions()
})

/** An origin that serves the core of `served` and answers its page for anything else. */
function origin(served: string | null) {
  return vi.fn((url: string) => {
    if (served !== null && url === `/core/${served}/inka_core_wasm_bg.wasm`) {
      return Promise.resolve(new Response(new Uint8Array([0, 97, 115, 109]), { headers: { 'Content-Type': 'application/wasm' } }))
    }
    return Promise.resolve(new Response('<!doctype html>', { headers: { 'Content-Type': 'text/html' } }))
  }) as unknown as typeof fetch
}

/** A loader whose module stands for the core it was asked for. */
function loader() {
  const asked: string[] = []
  const importer: Importing = (url) => {
    asked.push(url)
    return Promise.resolve({ default: () => Promise.resolve(), url } as never)
  }
  return { importer, asked }
}

describe('the core of the version a project names', () => {
  test('is the bundle’s when the project names none', async () => {
    const fetcher = origin(null)
    expect(await coreOfVersion(undefined, fetcher)).toBe(bundled)
    expect(fetcher).not.toHaveBeenCalled()
  })

  test('is the one served for that version, loaded once', async () => {
    // Arrange
    const { importer, asked } = loader()

    // Act
    const first = await coreOfVersion('0.0.20', origin('0.0.20'), importer)
    const again = await coreOfVersion('0.0.20', origin('0.0.20'), importer)

    // Assert
    expect(first).not.toBe(bundled)
    expect(again).toBe(first)
    expect(asked).toEqual(['/core/0.0.20/inka_core_wasm.js'])
  })

  test('of the bundle is the version of the package it is built from', () => {
    // Read apart from the core, so that a version fixed wrongly in it fails.
    const manifest = JSON.parse(
      readFileSync(join(repositoryRoot(), 'crate/inka-core-wasm/package.json'), 'utf8'),
    ) as { version: string }
    expect(bundled.coreVersion()).toBe(manifest.version)
  })

  test('is the bundle’s when none is served and the bundle is of that version', async () => {
    const version = bundled.coreVersion()
    expect(await coreOfVersion(version, origin(null), loader().importer)).toBe(bundled)
  })

  test('is not had when none is served, the page the origin answers in its place not being one', async () => {
    await expect(coreOfVersion('0.0.1', origin(null), loader().importer)).rejects.toThrow(CoreMissing)
    await expect(coreOfVersion('0.0.1', origin(null), loader().importer)).rejects.toThrow(
      /names inka 0\.0\.1, and the core of inka 0\.0\.1 is not served here/,
    )
  })

  test('is not asked for when what is named is not a version', async () => {
    const fetcher = origin(null)
    await expect(coreOfVersion('../../evil', fetcher, loader().importer)).rejects.toThrow(/is not a version/)
    await expect(coreOfVersion('0.1.2-a/../../x', fetcher, loader().importer)).rejects.toThrow(/is not a version/)
    await expect(coreOfVersion('01.2.3', fetcher, loader().importer)).rejects.toThrow(/is not a version/)
    expect(fetcher).not.toHaveBeenCalled()
  })

  test('is asked for under a pre-release tag with hyphens, as the manifest accepts it', async () => {
    const { importer, asked } = loader()
    await coreOfVersion('1.2.3-rc-1', origin('1.2.3-rc-1'), importer)
    expect(asked).toEqual(['/core/1.2.3-rc-1/inka_core_wasm.js'])
  })

  test('is imported again under a fresh URL after its glue failed to import', async () => {
    // Arrange: the first import fails, as a load the page's module map keeps
    // as failed would.
    const asked: string[] = []
    let fail = true
    const importer: Importing = (url) => {
      asked.push(url)
      if (fail) {
        fail = false
        return Promise.reject(new TypeError('Failed to fetch dynamically imported module'))
      }
      return Promise.resolve({ default: () => Promise.resolve(), url } as never)
    }

    // Act
    await expect(coreOfVersion('0.0.21', origin('0.0.21'), importer)).rejects.toThrow(/dynamically imported/)
    const loaded = await coreOfVersion('0.0.21', origin('0.0.21'), importer)

    // Assert
    expect(loaded).not.toBe(bundled)
    expect(asked).toEqual(['/core/0.0.21/inka_core_wasm.js', '/core/0.0.21/inka_core_wasm.js?attempt=1'])
  })

  test('is read from `[project] inka-version`', () => {
    const manifest = (text: string) => new TextEncoder().encode(text)
    expect(bundled.projectVersion(manifest('[project]\nname = "p"\ninka-version = "0.1.2"\n'))).toBe('0.1.2')
    expect(bundled.projectVersion(manifest('[project]\nname = "p"\n'))).toBeUndefined()
    expect(bundled.projectVersion(manifest('not toml ['))).toBeUndefined()
    expect(bundled.projectVersion(new Uint8Array([0xff]))).toBeUndefined()
  })
})
