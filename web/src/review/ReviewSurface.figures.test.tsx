import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useMemo, useState } from 'react'
import { HashRouter, Route, Routes } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import { FigureGate } from '../components/Figure'
import { PageItemsContext } from '../components/ItemReference'
import type { Snapshot } from '../generated/Snapshot'
import { viewOf } from '../model/view'
import { node, snapshot } from '../test/factory'
import { image, item, reference, referring, text } from '../test/items'
import { ReviewSurface } from './ReviewSurface'

const reviewer = { approver: 'iwata', display_name: null, token: 'the-token', certificate: null }

/** A page whose one target refers to a figure whose file has the digest of `digit`. */
function pageWith(digit: string): Snapshot {
  const page = snapshot([node('wheels', { mode: 'fiat', root: true })])
  const layout = item('layout', 'figure', 'Figure 1', [text('The pyramid layout.')], {
    figure: image('figures/layout.svg', digit),
  })
  page.nodes = page.nodes.map((one) => ({
    ...referring(one, [text('mounted as in '), reference('layout', 'Figure 1')], [layout]),
    situation: 'pro',
  }))
  page.queue = { walk: ['wheels'], groups: [{ state: 'not_accepted', targets: ['wheels'] }] }
  return page
}

/** The surface as the application draws it, over `pages`: each reload moves on to the next. */
function Harness({ pages }: { pages: readonly Snapshot[] }) {
  const [index, setIndex] = useState(0)
  const page = pages[Math.min(index, pages.length - 1)]!
  const nodes = useMemo(() => viewOf(page).nodes, [page])
  const items = useMemo(() => ({ page, items: new Map() }), [page])
  const surface = (
    <ReviewSurface snapshot={page} nodes={nodes} reviewer={reviewer} onReload={() => setIndex((last) => last + 1)} />
  )
  return (
    <HashRouter>
      <PageItemsContext.Provider value={items}>
        <FigureGate>
          <Routes>
            <Route path="/review/:id?" element={surface} />
          </Routes>
        </FigureGate>
      </PageItemsContext.Provider>
    </HashRouter>
  )
}

async function show(...pages: Snapshot[]) {
  window.history.replaceState(null, '', '#/review/wheels')
  render(<Harness pages={pages} />)
  await act(async () => {})
}

const judgement = () => screen.getByRole('region', { name: 'Judgement' })
const offered = () =>
  within(within(judgement()).getByRole('group', { name: 'Decision' }))
    .getAllByRole('button')
    .map((button) => button.textContent)

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('a target that refers to a figure', () => {
  test('is offered no accept while the image is being fetched, and says so', async () => {
    await show(pageWith('a'))

    expect(offered()).not.toContain('Accept')
    // What does not agree to the figure is still offered.
    expect(offered()).toEqual(expect.arrayContaining(['Place hold', 'Abstain']))
    expect(within(judgement()).getByRole('status', { name: 'A figure is not shown' })).toHaveTextContent(
      'The image of “Figure 1” is being fetched: the target can be accepted once it is shown.',
    )
  })

  test('is offered the accept once the image is on screen', async () => {
    await show(pageWith('a'))

    fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))

    expect(offered()).toContain('Accept')
    expect(within(judgement()).queryByRole('status', { name: 'A figure is not shown' })).toBeNull()
  })

  test('cannot be accepted once the image has changed, until the page is reloaded', async () => {
    const user = userEvent.setup()
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response(null, { status: 409 }))))
    await show(pageWith('a'), pageWith('b'))

    fireEvent.error(screen.getByRole('img', { name: 'Figure 1' }))
    const note = within(judgement()).getByRole('status', { name: 'A figure is not shown' })

    await waitFor(() =>
      expect(note).toHaveTextContent(
        'The image of “Figure 1” has changed since the page was read: the target cannot be accepted until the page is reloaded.',
      ),
    )
    expect(offered()).not.toContain('Accept')
    expect(screen.queryByRole('img')).toBeNull()

    // The page read again holds the digest the file has now: its image is fetched, and shown.
    await user.click(within(note).getByRole('button', { name: 'Reload' }))
    await act(async () => {})
    expect(offered()).not.toContain('Accept')
    fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))
    expect(offered()).toContain('Accept')
  })

  test('cannot be accepted when the image could not be fetched, until the page is reloaded', async () => {
    const user = userEvent.setup()
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response(null, { status: 404, statusText: 'Not Found' }))))
    await show(pageWith('a'), pageWith('a'))

    fireEvent.error(screen.getByRole('img', { name: 'Figure 1' }))
    const note = within(judgement()).getByRole('status', { name: 'A figure is not shown' })

    await waitFor(() =>
      expect(note).toHaveTextContent(
        'The image of “Figure 1” could not be fetched: the target cannot be accepted until the page is reloaded.',
      ),
    )
    expect(offered()).not.toContain('Accept')
    expect(screen.getByRole('alert')).toHaveTextContent('the server answered 404 Not Found')

    await user.click(within(note).getByRole('button', { name: 'Reload' }))
    await act(async () => {})
    fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))
    expect(offered()).toContain('Accept')
  })

  test('is offered no accept where nothing says that its image is on screen', async () => {
    // The steps drawn without the application around them: no image reports itself.
    const page = pageWith('a')
    window.history.replaceState(null, '', '#/review/wheels')
    render(
      <HashRouter>
        <Routes>
          <Route path="/review/:id?" element={<ReviewSurface snapshot={page} nodes={viewOf(page).nodes} reviewer={reviewer} />} />
        </Routes>
      </HashRouter>,
    )
    await act(async () => {})
    fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))

    expect(offered()).not.toContain('Accept')
  })
})
