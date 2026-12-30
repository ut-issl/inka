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

/**
 * The front end a page records in, as the core names it: the Web UI opened
 * directly in a browser, or that of `inka serve` (the default).
 */
export type Frontend = 'browser' | 'serve'

/** The functions of the core the page calls. */
export interface Core {
  page(files: Map<string, Uint8Array>, reviewer?: string, certificate?: string, choice?: string): string
  decide(
    files: Map<string, Uint8Array>,
    approver: string,
    request: string,
    timestamp: string,
    certificate?: string,
    frontend?: Frontend,
  ): { response: string; writes: Map<string, Uint8Array> }
  /** `text` as a new block of `namespace` (the root when left out) would read, as JSON text. */
  preview(files: Map<string, Uint8Array>, text: string, namespace?: string): string
  /**
   * The review of the parts of the policy, as JSON text; `replaced` is the
   * version the reviewer stated as replaced, as JSON text. A core from before
   * the page of the policy has no such function.
   */
  policyPage?(files: Map<string, Uint8Array>, reviewer?: string, certificate?: string, replaced?: string): string
  /** A decision on a part of the policy; absent from a core from before the page of the policy. */
  decideOnPart?(
    files: Map<string, Uint8Array>,
    approver: string,
    request: string,
    timestamp: string,
    certificate?: string,
    frontend?: Frontend,
  ): { response: string; writes: Map<string, Uint8Array> }
  start(
    files: Map<string, Uint8Array>,
    approver: string,
    timestamp: string,
    certificate?: string,
    frontend?: Frontend,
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
   * The image files the figures of the project made of `files` name, by
   * their path: what a page that reads a project file by file fetches once
   * it has the argument files, for the core to check and hash.
   */
  figureFiles(files: Map<string, Uint8Array>): string[]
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
  /**
   * The version of inka the core is built from, as in `0.1.2`: stated with
   * every request that has a recording `inka serve` write or sign.
   */
  coreVersion(): string
  /** The version of inka `inka.toml` names in `[project] inka-version`, if it names one. */
  projectVersion(manifest: Uint8Array): string | undefined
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

/** Where the cores of released versions are served, on the application's origin. */
export const CORES = '/core/'

/**
 * A version as `[project] inka-version` writes it, by the rule of the core's
 * manifest: three numbers without leading zeros, and an optional pre-release
 * tag of letters, digits, dots and hyphens. No `/` can be in it, so it makes
 * one segment of a path and nothing else.
 */
const VERSION = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$/

/**
 * The versions whose glue failed to import, with the number of attempts. A
 * browser may keep a module load that failed in the page's module map, so a
 * retry imports the glue under a URL that load has not recorded.
 */
const failedImports = new Map<string, number>()

/** The cores of other versions, loaded once each. */
const versioned = new Map<string, Promise<Core>>()

/** Raised when no core of the version a project names can be had. */
export class CoreMissing extends Error {
  override readonly name = 'CoreMissing'
}

/** Imports the module of a core's glue; a test hands in its own. */
export type Importing = (url: string) => Promise<{ default: (init: { module_or_path: BufferSource }) => Promise<unknown> }>

const importing: Importing = (url) => import(/* @vite-ignore */ url) as ReturnType<Importing>

/**
 * The core a project naming `version` in `[project] inka-version` is
 * computed with: the core of that version of inka, as the release of it
 * serves it at `/core/<version>/` on the application's origin, so that the
 * page is the one that inka computes. Without a version, or when no core of
 * it is served but the bundle's own core is of it, the bundle's core.
 *
 * @throws {CoreMissing} when the version is not one, or no core of it is
 * served and the bundle's is of another.
 */
export async function coreOfVersion(
  version: string | undefined,
  fetcher: typeof fetch = fetch,
  importer: Importing = importing,
): Promise<Core> {
  const bundled = await core()
  if (version === undefined) return bundled
  if (!VERSION.test(version)) throw new CoreMissing(`\`${version}\` is not a version of inka`)
  let loading = versioned.get(version)
  if (loading === undefined) {
    loading = (async () => {
      const base = `${CORES}${version}/`
      let wasmResponse: Response | null = null
      try {
        wasmResponse = await fetcher(`${base}inka_core_wasm_bg.wasm`)
      } catch {
        wasmResponse = null
      }
      // A name the application does not serve answers its page: only
      // WebAssembly is a core.
      const served =
        wasmResponse !== null &&
        wasmResponse.ok &&
        (wasmResponse.headers.get('Content-Type') ?? '').includes('application/wasm')
      if (!served) {
        if (bundled.coreVersion() === version) return bundled
        throw new CoreMissing(
          `this project names inka ${version}, and the core of inka ${version} is not served here; ` +
            `the application computes with the core of the version a project names, as that inka does`,
        )
      }
      const attempt = failedImports.get(version) ?? 0
      const glueUrl = attempt === 0 ? `${base}inka_core_wasm.js` : `${base}inka_core_wasm.js?attempt=${attempt}`
      let glue: Awaited<ReturnType<Importing>>
      try {
        glue = await importer(glueUrl)
      } catch (error) {
        failedImports.set(version, attempt + 1)
        throw error
      }
      await glue.default({ module_or_path: await (wasmResponse as Response).arrayBuffer() })
      return glue as unknown as Core
    })()
    versioned.set(version, loading)
    // A load that failed is not kept: it is tried again the next time.
    loading.catch(() => {
      if (versioned.get(version) === loading) versioned.delete(version)
    })
  }
  return loading
}

/** Forgets the cores of other versions: for tests, which start afresh. */
export function forgetVersions(): void {
  versioned.clear()
  failedImports.clear()
}
