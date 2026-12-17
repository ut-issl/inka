// The test build of the core (`crate/inka-core-wasm/pkg-test`), which trusts
// the test issuer keys, and a certificate one of them gave.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { Core } from '../model/core'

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

/** A certificate a test issuer key gave the key of the seed of 32 bytes `3`, for `iwata`, account `github:1001`. */
export const CERTIFICATE = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()

let loaded: Core | undefined

/** The test build of the core, loaded once. */
export function testCore(): Core {
  if (loaded === undefined) {
    wasm.initSync({
      module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
    })
    loaded = wasm as unknown as Core
  }
  return loaded
}
