/**
 * The inka core, built as Wasm from the source the command line is built
 * from (`crate/inka-core-wasm`), loaded once and shared.
 *
 * The page, the decision, the preview and the start of a session are
 * computed by it alone: this code hands it the project's files and reads back
 * JSON whose shape is defined in Rust and whose TypeScript types are generated
 * (`src/generated/`).
 */

import init, * as wasm from '../../../crate/inka-core-wasm/pkg/inka_core_wasm.js'

/** The functions of the core the page calls. */
export interface Core {
  page(files: Map<string, Uint8Array>, reviewer?: string, certificate?: string, choice?: string): string
  decide(
    files: Map<string, Uint8Array>,
    approver: string,
    request: string,
    timestamp: string,
    certificate?: string,
  ): { response: string; writes: Map<string, Uint8Array> }
  preview(files: Map<string, Uint8Array>, text: string): string
  start(
    files: Map<string, Uint8Array>,
    approver: string,
    timestamp: string,
    certificate?: string,
  ): { started: string; writes: Map<string, Uint8Array> }
}

let loaded: Promise<Core> | null = null

/**
 * The core, loaded on first use: the module is fetched from where the bundle
 * is served from, next to the script.
 */
export function core(): Promise<Core> {
  if (loaded === null) {
    const attempt = init().then(() => wasm as Core)
    loaded = attempt
    // A load that failed is not kept: the next page asks again, and gets
    // the core once it can be fetched.
    attempt.catch(() => {
      if (loaded === attempt) loaded = null
    })
  }
  return loaded
}

/**
 * Hands the core that is already instantiated, where the bundle does not
 * fetch it: the tests, which load the module's bytes from the disk.
 */
export function provideCore(instantiated: Core): void {
  loaded = Promise.resolve(instantiated)
}
