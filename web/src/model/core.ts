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
  /** The OpenSSH line of the ed25519 public key of 32 bytes. */
  publicKeyLine(raw: Uint8Array): string
  /** What a key held in the browser signs, raw, for the sshsig of `message` under `namespace`. */
  signedData(namespace: string, message: Uint8Array): Uint8Array
  /** That sshsig, base64, from the raw signature of the key of `publicKey`. */
  sshsig(publicKey: Uint8Array, namespace: string, message: Uint8Array, signature: Uint8Array): string
  /** What the key of a drafted record's certificate signs, raw, for it. */
  recordToSign(line: string): Uint8Array
  /** The drafted record with the raw signature filled in, verified. */
  recordWithSignature(line: string, signature: Uint8Array): string
  /** What the page reads of a certificate it holds, as JSON text; no clock is read. */
  certificateSummary(certificate: string): string
  /**
   * Of the files at `paths`, every file of a project as a listing names
   * them, those a page computes with, `manifest` being `inka.toml`.
   */
  wantedFiles(manifest: Uint8Array | undefined, paths: string[]): string[]
  /**
   * The check of one step `inka eval` makes, on the store of records of a
   * commit (`head`) and of its parents, against `files`: each thing missing
   * as `inka eval` says it.
   */
  historyCheck(
    files: Map<string, Uint8Array>,
    head: { files: Map<string, Uint8Array>; links: string[] },
    parents: { id: string; files: Map<string, Uint8Array>; links: string[] }[],
  ): string[]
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
