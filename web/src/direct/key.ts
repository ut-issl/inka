/**
 * The key the application opened directly signs with: an ed25519 key made
 * in the browser by WebCrypto, whose private half cannot be read out, kept
 * in the browser's storage as it is. Only its public half, and signatures,
 * leave it.
 */

import { NAMES, type Store } from './store'

/** The key as it is kept. */
interface Kept {
  privateKey: CryptoKey
  /** The 32 bytes of the public key. */
  publicKey: Uint8Array
}

/** A key that signs raw bytes and gives its public half. */
export interface BrowserKey {
  /** The 32 bytes of the public key. */
  readonly publicKey: Uint8Array
  /** The 64 bytes of the ed25519 signature of `data`. */
  sign(data: Uint8Array): Promise<Uint8Array>
}

const ED25519 = { name: 'Ed25519' }

function keyOf(kept: Kept): BrowserKey {
  return {
    publicKey: kept.publicKey,
    sign: async (data) =>
      // A copy on an ArrayBuffer of its own, as WebCrypto types its input.
      new Uint8Array(await crypto.subtle.sign(ED25519, kept.privateKey, new Uint8Array(data))),
  }
}

/** Makes a new key, which cannot be read out, and keeps it in place of any other. */
export async function newKey(store: Store): Promise<BrowserKey> {
  const pair = (await crypto.subtle.generateKey(ED25519, false, ['sign', 'verify'])) as CryptoKeyPair
  const publicKey = new Uint8Array(await crypto.subtle.exportKey('raw', pair.publicKey))
  const kept: Kept = { privateKey: pair.privateKey, publicKey }
  await store.put(NAMES.key, kept)
  return keyOf(kept)
}

/** The key kept, if any. */
export async function keptKey(store: Store): Promise<BrowserKey | undefined> {
  const kept = await store.get<Kept>(NAMES.key)
  return kept === undefined ? undefined : keyOf(kept)
}

/**
 * The SHA-256 fingerprint of the ed25519 public key `publicKey` (32 bytes),
 * `SHA256:<base64 without padding>`, as OpenSSH and the issuer write it.
 */
export async function fingerprintOf(publicKey: Uint8Array): Promise<string> {
  const name = new TextEncoder().encode('ssh-ed25519')
  const blob = new Uint8Array(4 + name.length + 4 + publicKey.length)
  const view = new DataView(blob.buffer)
  view.setUint32(0, name.length)
  blob.set(name, 4)
  view.setUint32(4 + name.length, publicKey.length)
  blob.set(publicKey, 8 + name.length)
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', blob))
  return `SHA256:${btoa(String.fromCharCode(...digest)).replace(/=+$/, '')}`
}
