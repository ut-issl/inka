// A test certificate given again, to another key and another account: the
// fields of `iwata-test-certificate.txt` with the key and the key id
// replaced, signed by the test issuer key that signed it
// (`inka_core::identity::test_issuer`, whose private keys are public on
// purpose). The test build of the core trusts it as it trusts the original.

/** The extension of the day of the login, as `inka_core::identity::LOGGED_IN_EXTENSION` names it. */
const LOGGED_IN = 'logged-in@inka-project.org'

/** The seeds of the test issuer keys, as `test_issuer` has them. */
const ISSUER_SEEDS = [0x15, 0x16]

const u32 = (value: number) => {
  const bytes = new Uint8Array(4)
  new DataView(bytes.buffer).setUint32(0, value)
  return bytes
}

const sshString = (bytes: Uint8Array) => concat([u32(bytes.length), bytes])

function concat(parts: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const all = new Uint8Array(new ArrayBuffer(parts.reduce((sum, part) => sum + part.length, 0)))
  let at = 0
  for (const part of parts) {
    all.set(part, at)
    at += part.length
  }
  return all
}

async function issuerKey(seed: number): Promise<{ privateKey: CryptoKey; publicKey: Uint8Array }> {
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array<number>(32).fill(seed),
  ])
  const exportable = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
  const jwk = await crypto.subtle.exportKey('jwk', exportable)
  return { privateKey: exportable, publicKey: new Uint8Array(Buffer.from(jwk.x!, 'base64url')) }
}

/** The 32 bytes of the key of the line `ssh-ed25519 <base64>`. */
export function keyOfLine(line: string): Uint8Array {
  const blob = new Uint8Array(Buffer.from(line.trim().split(/\s+/)[1]!, 'base64'))
  return blob.subarray(blob.length - 32)
}

/** What else a certificate given again changes. */
export interface Reissue {
  /** Its validity, in Unix seconds: from, and up to. */
  validity?: [number, number]
  /** The day of the login (`YYYY-MM-DD`), in the extension `logged-in@inka-project.org`. */
  loggedIn?: string
  /**
   * The seed of the issuer key that signs it instead: one the test build of
   * the core does not trust, as a key the issuer started signing with after
   * a page was loaded.
   */
  signerSeed?: number
}

/** The extensions `extensions` (their encoding) with `name` set to `value`, in the order of their names. */
function withExtension(extensions: Uint8Array, name: string, value: string): Uint8Array<ArrayBuffer> {
  const view = new DataView(extensions.buffer, extensions.byteOffset, extensions.byteLength)
  const entries = new Map<string, Uint8Array>()
  let at = 0
  const field = () => {
    const length = view.getUint32(at)
    const bytes = extensions.subarray(at + 4, at + 4 + length)
    at += 4 + length
    return bytes
  }
  while (at < extensions.length) {
    const key = new TextDecoder().decode(field())
    entries.set(key, field())
  }
  entries.set(name, sshString(new TextEncoder().encode(value)))
  return concat(
    [...entries.keys()]
      .sort()
      .flatMap((key) => [sshString(new TextEncoder().encode(key)), sshString(entries.get(key)!)]),
  )
}

/** The 16 bytes of a validity from `after` up to `before`. */
function validityOf([after, before]: [number, number]): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(16)
  const view = new DataView(bytes.buffer)
  view.setBigUint64(0, BigInt(after))
  view.setBigUint64(8, BigInt(before))
  return bytes
}

/**
 * `certificate` (a line `ssh-ed25519-cert-v01@openssh.com <base64>`) given
 * again to the key `publicKey` (32 bytes), with the key id `keyId`, and what
 * `changes` says.
 */
export async function reissued(
  certificate: string,
  publicKey: Uint8Array,
  keyId: string,
  changes: Reissue = {},
): Promise<string> {
  const [kind, base64] = certificate.trim().split(/\s+/) as [string, string]
  const bytes = new Uint8Array(Buffer.from(base64, 'base64'))
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let at = 0
  const field = () => {
    const length = view.getUint32(at)
    const value = bytes.subarray(at + 4, at + 4 + length)
    at += 4 + length
    return value
  }
  const raw = (length: number) => {
    const value = bytes.subarray(at, at + length)
    at += length
    return value
  }
  const type = field()
  const nonce = field()
  field() // the key replaced
  const serial = raw(8)
  const certType = raw(4)
  field() // the key id replaced
  const principals = field()
  const validity = raw(16)
  const critical = field()
  const extensions = field()
  const reserved = field()
  const signatureKey = field()
  const signer = await (async () => {
    if (changes.signerSeed !== undefined) return issuerKey(changes.signerSeed)
    for (const seed of ISSUER_SEEDS) {
      const key = await issuerKey(seed)
      const blob = sshString(key.publicKey)
      if (Buffer.from(signatureKey.subarray(signatureKey.length - blob.length)).equals(Buffer.from(blob))) return key
    }
    throw new Error('the test certificate is not signed by a test issuer key')
  })()
  const signed = concat([
    sshString(type),
    sshString(nonce),
    sshString(publicKey),
    serial,
    certType,
    sshString(new TextEncoder().encode(keyId)),
    sshString(principals),
    changes.validity === undefined ? validity : validityOf(changes.validity),
    sshString(critical),
    sshString(changes.loggedIn === undefined ? extensions : withExtension(extensions, LOGGED_IN, changes.loggedIn)),
    sshString(reserved),
    sshString(
      changes.signerSeed === undefined
        ? signatureKey
        : concat([sshString(new TextEncoder().encode('ssh-ed25519')), sshString(signer.publicKey)]),
    ),
  ])
  const signature = new Uint8Array(await crypto.subtle.sign({ name: 'Ed25519' }, signer.privateKey, signed))
  const whole = concat([
    signed,
    sshString(concat([sshString(new TextEncoder().encode('ssh-ed25519')), sshString(signature)])),
  ])
  return `${kind} ${Buffer.from(whole).toString('base64')}`
}
