import { afterEach, describe, expect, test, vi } from 'vitest'

import { image } from '../test/items'
import type { ProjectRead } from './project'

const project = vi.hoisted(() => ({ served: true, read: null as ProjectRead | null }))
vi.mock('./project', () => ({
  servedByInka: () => project.served,
  readOfPage: () => project.read,
}))

const { figureAddress, servedAddress, whyNotShown } = await import('./figures')

const SVG = new TextEncoder().encode('<svg xmlns="http://www.w3.org/2000/svg"/>')

async function digestOf(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', bytes as Uint8Array<ArrayBuffer>)
  return `sha256:${[...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, '0')).join('')}`
}

/** The page of an application opened directly, built from a commit with `files`. */
function openedDirectly(files: Record<string, Uint8Array>) {
  project.served = false
  project.read = { project: 'github.com/o/r/tree/main', files: new Map(Object.entries(files)), state: 'commit' }
}

afterEach(() => {
  project.served = true
  project.read = null
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

describe('under inka serve', () => {
  test('the image is asked for by its path and the digest the local view holds', async () => {
    const figure = image('figures/wheel layout/a#1.svg', 'c')

    const address = await figureAddress({}, figure)

    const expected = `./api/files/figures/wheel%20layout/a%231.svg?sha256=${'c'.repeat(64)}`
    expect(address).toMatchObject({ kind: 'address', url: expected, served: true })
    expect(servedAddress(figure)).toBe(expected)
  })

  test('no address is made of a digest that is not one, or of a type a figure does not have', async () => {
    expect(await figureAddress({}, { ...image('a.svg'), digest: 'sha256:../../session' })).toMatchObject({ kind: 'failed' })
    expect(await figureAddress({}, image('a.html', 'a', 'text/html'))).toMatchObject({ kind: 'failed' })
    expect(servedAddress({ ...image('a.svg'), digest: 'md5:abc' })).toBeNull()
  })

  test('an image that shows nothing has changed when the server answers 409, and could not be fetched otherwise', async () => {
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response(null, { status: 409 }))))
    expect(await whyNotShown('./api/files/a.svg?sha256=00')).toEqual({ kind: 'changed' })

    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response(null, { status: 500, statusText: 'Internal Server Error' }))))
    expect(await whyNotShown('./api/files/a.svg?sha256=00')).toEqual({
      kind: 'failed',
      reason: 'the server answered 500 Internal Server Error',
    })
  })
})

describe('opened directly in a browser', () => {
  test('the image is read from the commit the page was built from, as an object of the media type of its kind', async () => {
    openedDirectly({ 'figures/layout.svg': SVG })
    const made: Blob[] = []
    vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
      made.push(blob as Blob)
      return 'blob:the-image'
    })
    const revoked = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {})
    const fetcher = vi.fn()
    vi.stubGlobal('fetch', fetcher)

    const address = await figureAddress({}, { ...image('figures/layout.svg'), digest: await digestOf(SVG) })

    expect(address).toMatchObject({ kind: 'address', url: 'blob:the-image', served: false })
    expect(made[0]!.type).toBe('image/svg+xml')
    expect([...new Uint8Array(await made[0]!.arrayBuffer())]).toEqual([...SVG])
    // Nothing is asked of a server, and the address is let go of when it is released.
    expect(fetcher).not.toHaveBeenCalled()
    if (address.kind === 'address') address.release()
    expect(revoked).toHaveBeenCalledWith('blob:the-image')
  })

  test('an image whose bytes no longer have the digest the local view holds has changed', async () => {
    openedDirectly({ 'figures/layout.svg': SVG })

    const address = await figureAddress({}, image('figures/layout.svg', 'd'))

    expect(address).toEqual({ kind: 'changed' })
  })

  test('an image the commit does not hold could not be fetched, and the page says which', async () => {
    openedDirectly({})

    const address = await figureAddress({}, image('figures/layout.svg'))

    expect(address).toEqual({
      kind: 'failed',
      reason: '`figures/layout.svg` is not in the commit the page was built from',
    })
  })
})
