import { act, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { FigureContent } from '../generated/FigureContent'
import { node as factoryNode, snapshot } from '../test/factory'
import { image, item, reference, referring, text } from '../test/items'
import { FigureGate, FigureImage, useFiguresNotShown } from './Figure'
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

  test('an answer about an earlier asking is not taken once the image was asked for again and is shown', async () => {
    // Arrange: the image shows nothing, and the server is slow to say why.
    let answer: (response: Response) => void = () => {}
    asked(() => new Promise<Response>((settle) => (answer = settle)))
    const { rerender } = render(<Shown page={{ read: 1 }} />)
    await settle()
    fireEvent.error(screen.getByRole('img'))

    // Act: the page is read again with the same digest, the image loads, and then the answer comes.
    rerender(<Shown page={{ read: 2 }} />)
    await settle()
    fireEvent.load(screen.getByRole('img'))
    await act(async () => answer(new Response(null, { status: 409 })))

    // Assert: the image that loaded stays, and nothing is said in its place.
    expect(screen.getByRole('img', { name: 'Figure 1' })).toBeInTheDocument()
    expect(screen.queryByRole('alert')).toBeNull()

    // And an image that fails after it is asked for again, as any other.
    asked(() => new Response(null, { status: 404, statusText: 'Not Found' }))
    rerender(<Shown page={{ read: 3 }} figure={image('figures/wheel layout.svg', 'b')} />)
    await settle()
    fireEvent.error(screen.getByRole('img'))
    expect(await screen.findByRole('alert')).toHaveTextContent('the server answered 404 Not Found')
    rerender(<Shown page={{ read: 4 }} figure={image('figures/wheel layout.svg', 'b')} />)
    await settle()
    expect(screen.getByRole('status')).toHaveTextContent('The image is being fetched')
  })

  test('an answer that comes after the image is gone from the screen is taken by nothing', async () => {
    let answer: (response: Response) => void = () => {}
    asked(() => new Promise<Response>((settle) => (answer = settle)))
    const { unmount } = render(<Shown />)
    await settle()
    fireEvent.error(screen.getByRole('img'))

    unmount()
    await act(async () => answer(new Response(null, { status: 409 })))

    expect(screen.queryByRole('alert')).toBeNull()
  })

  test('a figure whose digest changed is never said to be shown while its new image is pending', async () => {
    // Arrange: every state the image reports of itself, and what the steps of the target read from them.
    const node = (digit: string) =>
      referring(snapshot([factoryNode('wheels', { mode: 'fiat' })]).nodes[0]!, [reference('layout', 'Figure 1')], [
        item('layout', 'figure', 'Figure 1', [text('The layout.')], { figure: image('figures/layout.svg', digit) }),
      ])
    const read: Array<{ digit: string; unseen: boolean }> = []
    function Probe({ digit }: { digit: string }) {
      const unseen = useFiguresNotShown(node(digit))
      read.push({ digit, unseen: unseen !== null })
      return null
    }
    function Both({ digit }: { digit: string }) {
      return (
        <FigureGate>
          <FigureImage item="layout" name="Figure 1" figure={image('figures/layout.svg', digit)} />
          <Probe digit={digit} />
        </FigureGate>
      )
    }
    const { rerender } = render(<Both digit="a" />)
    await settle()
    fireEvent.load(screen.getByRole('img'))
    expect(read.at(-1)).toEqual({ digit: 'a', unseen: false })

    // Act: the figure has another digest, and its image does not load yet.
    rerender(<Both digit="b" />)
    await settle()

    // Assert: in no render was the new figure read as on screen.
    const ofB = read.filter((one) => one.digit === 'b')
    expect(ofB.length).toBeGreaterThan(0)
    expect(ofB.every((one) => one.unseen)).toBe(true)
    fireEvent.load(screen.getByRole('img'))
    expect(read.at(-1)).toEqual({ digit: 'b', unseen: false })
  })
})
