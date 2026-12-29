import { act, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { FigureContent } from '../generated/FigureContent'
import { image } from '../test/items'
import { FigureImage } from './Figure'
import { PageItemsContext } from './ItemReference'

const layout = image('figures/wheel layout.svg', 'a')
const ADDRESS = `./api/files/figures/wheel%20layout.svg?sha256=${'a'.repeat(64)}`

/** The image of a figure, on the page `page`. */
function Shown({ figure = layout, page = {} }: { figure?: FigureContent; page?: object }) {
  return (
    <PageItemsContext.Provider value={{ page, items: new Map() }}>
      <FigureImage item="layout" name="Figure 1" figure={figure} />
    </PageItemsContext.Provider>
  )
}

/** Lets the address of the image be found. */
async function settle() {
  await act(async () => {})
}

/** The server asked again about an image that showed nothing. */
function asked(response: () => Response | Promise<Response>) {
  const fetcher = vi.fn(response)
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('FigureImage', () => {
  test('asks the server for the file by the digest the local view holds, and says that it is being fetched', async () => {
    render(<Shown />)
    await settle()

    expect(screen.getByRole('img', { name: 'Figure 1' })).toHaveAttribute('src', ADDRESS)
    expect(screen.getByRole('status')).toHaveTextContent('The image is being fetched: figures/wheel layout.svg')
  })

  test('shows the image only as an image element, and says nothing more once it is shown', async () => {
    const { container } = render(<Shown />)
    await settle()

    fireEvent.load(screen.getByRole('img'))

    expect(screen.queryByRole('status')).toBeNull()
    expect(screen.queryByRole('alert')).toBeNull()
    // No markup of the file is in the page: one element, which loads it.
    expect(container.querySelectorAll('img')).toHaveLength(1)
    expect(container.querySelector('svg, object, embed, iframe')).toBeNull()
  })

  test('says that the image has changed, and shows none, once the file no longer has the digest', async () => {
    const fetcher = asked(() => new Response(null, { status: 409 }))
    render(<Shown />)
    await settle()

    fireEvent.error(screen.getByRole('img'))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image has changed since the page was read, and is not shown: figures/wheel layout.svg. Reload the page to see it as it is now.',
    )
    expect(screen.queryByRole('img')).toBeNull()
    expect(fetcher).toHaveBeenCalledWith(ADDRESS, { cache: 'no-store' })
  })

  test('says why when the file cannot be fetched', async () => {
    asked(() => new Response(null, { status: 404, statusText: 'Not Found' }))
    render(<Shown />)
    await settle()

    fireEvent.error(screen.getByRole('img'))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image could not be fetched: the server answered 404 Not Found. Reload the page to ask for it again.',
    )
    expect(screen.queryByRole('img')).toBeNull()
  })

  test('says why when the server cannot be reached', async () => {
    asked(() => Promise.reject(new TypeError('Failed to fetch')))
    render(<Shown />)
    await settle()

    fireEvent.error(screen.getByRole('img'))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image could not be fetched: the server could not be reached: Failed to fetch.',
    )
  })

  test('says so when the file is there and the browser shows no image of it', async () => {
    asked(() => new Response('not an image'))
    render(<Shown />)
    await settle()

    fireEvent.error(screen.getByRole('img'))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image could not be fetched: the browser could not show the file as an image.',
    )
  })

  test('shows nothing of a file whose type is not one a figure has', async () => {
    render(<Shown figure={image('figures/page.html', 'a', 'text/html')} />)

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image could not be fetched: `figures/page.html` is of a type the page does not show: text/html.',
    )
    expect(screen.queryByRole('img')).toBeNull()
  })

  test('an image that could not be fetched is asked for again when the page is read again', async () => {
    asked(() => new Response(null, { status: 404, statusText: 'Not Found' }))
    const { rerender } = render(<Shown page={{ read: 1 }} />)
    await settle()
    fireEvent.error(screen.getByRole('img'))
    await screen.findByRole('alert')

    rerender(<Shown page={{ read: 2 }} />)
    await settle()

    expect(screen.getByRole('status')).toHaveTextContent('The image is being fetched')
    fireEvent.load(screen.getByRole('img'))
    expect(screen.queryByRole('status')).toBeNull()
  })

  test('an image on screen stays when the page is read again with the same digest', async () => {
    const { rerender } = render(<Shown page={{ read: 1 }} />)
    await settle()
    const shown = screen.getByRole('img')
    fireEvent.load(shown)

    rerender(<Shown page={{ read: 2 }} />)
    await settle()

    // The same element, still shown: it is the image of the digest.
    expect(screen.getByRole('img')).toBe(shown)
    expect(screen.queryByRole('status')).toBeNull()
  })

  test('a figure whose digest changed is fetched afresh', async () => {
    const { rerender } = render(<Shown page={{ read: 1 }} />)
    await settle()
    fireEvent.load(screen.getByRole('img'))

    rerender(<Shown page={{ read: 2 }} figure={image('figures/wheel layout.svg', 'b')} />)
    await settle()

    expect(screen.getByRole('status')).toHaveTextContent('The image is being fetched')
    expect(screen.getByRole('img')).toHaveAttribute('src', expect.stringContaining('b'.repeat(64)))
  })
})
