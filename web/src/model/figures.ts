/**
 * Where the image of a figure is read from, by the digest the local view
 * holds (`web-ui.md`, Contract text).
 *
 * Under `inka serve` the image is the file of the project, asked for by its
 * path and that digest: the server answers with it only while its bytes
 * have the digest, and with 409 once they do not. The application opened
 * directly in a browser has the file in the commit the page was built from,
 * and holds its bytes to the digest itself.
 *
 * Either way the page gets an address for an image element and nothing
 * else: the bytes are never put into the document as markup, so an SVG runs
 * no script and loads nothing.
 */

import { FILES_URL } from '../config'
import type { FigureContent } from '../generated/FigureContent'
import { readOfPage, servedByInka } from './project'

/** The media types a figure has (`spec.md`, Terms, figures and tables). */
const SHOWN_TYPES = ['image/png', 'image/jpeg', 'image/svg+xml', 'image/webp']

/** Why an image is not shown: its bytes are no longer the ones the view holds, or it could not be had. */
export type NotShown = { readonly kind: 'changed' } | { readonly kind: 'failed'; readonly reason: string }

export type FigureAddress =
  | {
      readonly kind: 'address'
      /** What an image element is given. */
      readonly url: string
      /** Whether `inka serve` answers at the address, and can be asked why it shows nothing. */
      readonly served: boolean
      /** Lets go of the address once no element shows it. */
      readonly release: () => void
    }
  | NotShown

const failed = (reason: string): NotShown => ({ kind: 'failed', reason })

/** The digest of a figure in hexadecimal, as the server is asked by it; `null` when it is not one. */
function hexOf(digest: string): string | null {
  const found = /^sha256:([0-9a-f]{64})$/.exec(digest)
  return found === null ? null : found[1]!
}

/** The address `inka serve` answers with the image of `figure` at, while its bytes have the digest. */
export function servedAddress(figure: FigureContent): string | null {
  const hex = hexOf(figure.digest)
  if (hex === null) return null
  return `${FILES_URL}/${figure.path.split('/').map(encodeURIComponent).join('/')}?sha256=${hex}`
}

/**
 * The address of the image of `figure` for the page `page`, or why there is
 * none.
 */
export async function figureAddress(page: object | null, figure: FigureContent): Promise<FigureAddress> {
  if (!SHOWN_TYPES.includes(figure.media_type)) {
    return failed(`\`${figure.path}\` is of a type the page does not show: ${figure.media_type}`)
  }
  const hex = hexOf(figure.digest)
  if (hex === null) return failed(`the local view holds no digest of \`${figure.path}\``)
  if (servedByInka()) {
    return { kind: 'address', url: servedAddress(figure)!, served: true, release: () => {} }
  }
  // Opened directly: the file is in the commit the page was built from.
  const read = page === null ? null : readOfPage(page)
  const bytes = read?.files.get(figure.path)
  if (bytes === undefined) return failed(`\`${figure.path}\` is not in the commit the page was built from`)
  let digest: ArrayBuffer
  try {
    digest = await crypto.subtle.digest('SHA-256', bytes as Uint8Array<ArrayBuffer>)
  } catch (error) {
    return failed(`the digest of \`${figure.path}\` could not be computed: ${error instanceof Error ? error.message : String(error)}`)
  }
  const found = [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, '0')).join('')
  if (found !== hex) return { kind: 'changed' }
  const url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: figure.media_type }))
  return { kind: 'address', url, served: false, release: () => URL.revokeObjectURL(url) }
}

/**
 * Why an image element given `url`, an address of `inka serve`, shows
 * nothing: the server is asked once more, and says that the file changed
 * (409), that it is not there, or that it cannot be reached.
 */
export async function whyNotShown(url: string): Promise<NotShown> {
  let response: Response
  try {
    response = await fetch(url, { cache: 'no-store' })
  } catch (error) {
    return failed(`the server could not be reached: ${error instanceof Error ? error.message : String(error)}`)
  }
  if (response.status === 409) return { kind: 'changed' }
  if (!response.ok) return failed(`the server answered ${response.status} ${response.statusText}`.trimEnd())
  return failed('the browser could not show the file as an image')
}
