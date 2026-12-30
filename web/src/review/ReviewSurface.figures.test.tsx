import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { StrictMode, useMemo, useState } from 'react'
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
      {/* The page read again by itself, as when the window comes back. */}
      <button type="button" onClick={() => setIndex((last) => last + 1)}>
        read again
      </button>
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

  describe('accepted while a hold is in force on it', () => {
    /** The target under a hold of another reviewer, then as it reads once the hold is released, read twice. */
    function pages(): Snapshot[] {
      const held = pageWith('a')
      held.nodes[0]!.holds = [
        {
          id: 'sha256:aa',
          by: { reviewer: 'sato', display_name: null, frontend: 'serve' },
          comment: 'not given',
          target: 'fiat:wheels',
          text: null,
          abstained: false,
          released: false,
          tags: [],
          without_target: false,
          same_as_now: true,
          remaining_holders: [],
        },
      ]
      return [held, pageWith('a'), pageWith('a')]
    }

    /** Answers what is asked about the image with `image`, and records every decision sent. */
    function serving(image: () => Response) {
      const decisions: unknown[] = []
      vi.stubGlobal(
        'fetch',
        vi.fn((url: string, init?: RequestInit) => {
          if (String(url).includes('/api/files/')) return Promise.resolve(image())
          decisions.push((JSON.parse(String(init?.body)) as { decision: unknown }).decision)
          return Promise.resolve(Response.json({ outcome: 'recorded', records: ['sha256:01'] }))
        }),
      )
      return decisions
    }

    /** Accepts with the image on screen, makes the image show nothing, and releases the hold. */
    async function acceptThenLoseTheImage(user: ReturnType<typeof userEvent.setup>) {
      fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))
      await user.click(screen.getByRole('button', { name: 'Accept' }))
      fireEvent.error(screen.getByRole('img', { name: 'Figure 1' }))
      await waitFor(() => expect(screen.queryByRole('img')).toBeNull())
      await user.type(screen.getByLabelText('Comment'), 'it is given')
      await user.click(screen.getByRole('button', { name: 'Release hold' }))
    }

    test('the accept that waited for the hold waits for an image that is being fetched again, and is sent once it is shown', async () => {
      const user = userEvent.setup()
      const decisions = serving(() => new Response(null, { status: 404, statusText: 'Not Found' }))
      await show(...pages())

      await acceptThenLoseTheImage(user)

      // The page read again asks for the image again: the accept is kept, and not sent.
      const recording = await screen.findByRole('region', { name: 'Recording the judgement' })
      await waitFor(() =>
        expect(recording).toHaveTextContent(
          'The image of “Figure 1” is being fetched: the accept is recorded once it is shown.',
        ),
      )
      expect(decisions).toEqual([{ label: 'release', hold: 'sha256:aa', comment: 'it is given' }])

      fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))

      await screen.findByText('Recorded accept of fiat:wheels.')
      expect(decisions).toEqual([
        { label: 'release', hold: 'sha256:aa', comment: 'it is given' },
        { label: 'accept', comment: null },
      ])
    })

    test('the accept that waited for the hold is dropped, and that is said, when the image has changed by then', async () => {
      const user = userEvent.setup()
      const decisions = serving(() => new Response(null, { status: 409 }))
      await show(...pages())

      await acceptThenLoseTheImage(user)
      await screen.findByRole('region', { name: 'Recording the judgement' })
      // Asked for again on the page read again, the image shows nothing again.
      fireEvent.error(await screen.findByRole('img', { name: 'Figure 1' }))

      // Assert: nothing but the release was sent, the surface says why, and the
      // target stays, with no accept offered until its image is shown.
      await screen.findByText(
        'Nothing was recorded: the image of “Figure 1” has changed since the page was read. The accept is dropped: give it again once the image is shown.',
      )
      expect(decisions).toEqual([{ label: 'release', hold: 'sha256:aa', comment: 'it is given' }])
      expect(offered()).not.toContain('Accept')
      expect(screen.queryByText(/was not recorded: the target was left/)).toBeNull()
    })
  })

  describe('accepted again with the reason the server asked for', () => {
    const needsReason = {
      outcome: 'refused',
      message: '`iwata` already has a record on `wheels` as it reads now: a further record must say why, a comment is required',
      comment_required: true,
    }

    /** Refuses the first decision for want of a reason, records the others, and answers 404 about the image. */
    function serving() {
      const decisions: unknown[] = []
      vi.stubGlobal(
        'fetch',
        vi.fn((url: string, init?: RequestInit) => {
          if (String(url).includes('/api/files/')) {
            return Promise.resolve(new Response(null, { status: 404, statusText: 'Not Found' }))
          }
          decisions.push((JSON.parse(String(init?.body)) as { decision: unknown }).decision)
          return Promise.resolve(Response.json(decisions.length === 1 ? needsReason : { outcome: 'recorded', records: ['sha256:01'] }))
        }),
      )
      return decisions
    }

    /** Accepts with the image on screen; the server asks for a reason, and the image shows nothing meanwhile. */
    async function acceptAndBeAsked(user: ReturnType<typeof userEvent.setup>) {
      fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))
      await user.click(screen.getByRole('button', { name: 'Accept' }))
      const asked = await screen.findByRole('region', { name: 'A reason is needed' })
      fireEvent.error(screen.getByRole('img', { name: 'Figure 1' }))
      await waitFor(() => expect(screen.queryByRole('img')).toBeNull())
      return asked
    }

    test('the accept waits for an image that is being fetched, with the reason kept, and is sent once it is shown', async () => {
      const user = userEvent.setup()
      const decisions = serving()
      await show(pageWith('a'), pageWith('a'), pageWith('a'), pageWith('a'))
      const asked = await acceptAndBeAsked(user)
      // The page is read again, and the image asked for again.
      await user.click(screen.getByRole('button', { name: 'read again' }))
      await screen.findByRole('img', { name: 'Figure 1' })

      await user.type(within(asked).getByLabelText('Comment'), 'checked with sato')
      await user.click(within(asked).getByRole('button', { name: 'Accept' }))

      // Nothing more is sent, the prompt says what it waits for, and the reason stays.
      await waitFor(() =>
        expect(within(asked).getByRole('status')).toHaveTextContent(
          'The image of “Figure 1” is being fetched: the accept is recorded once it is shown.',
        ),
      )
      expect(decisions).toEqual([{ label: 'accept', comment: null }])
      expect(within(asked).getByLabelText('Comment')).toHaveValue('checked with sato')

      fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))

      await screen.findByText('Recorded accept of fiat:wheels.')
      expect(decisions).toEqual([
        { label: 'accept', comment: null },
        { label: 'accept', comment: 'checked with sato' },
      ])
    })

    test('the accept waits for an image that is being fetched also where React sets every effect up twice, as in development', async () => {
      const user = userEvent.setup()
      const decisions = serving()
      window.history.replaceState(null, '', '#/review/wheels')
      render(
        <StrictMode>
          <Harness pages={[pageWith('a'), pageWith('a'), pageWith('a'), pageWith('a')]} />
        </StrictMode>,
      )
      await act(async () => {})
      const asked = await acceptAndBeAsked(user)
      await user.click(screen.getByRole('button', { name: 'read again' }))
      await screen.findByRole('img', { name: 'Figure 1' })

      await user.type(within(asked).getByLabelText('Comment'), 'checked with sato')
      await user.click(within(asked).getByRole('button', { name: 'Accept' }))

      // The accept waits: it is not dropped as if the steps were gone.
      await waitFor(() =>
        expect(within(asked).getByRole('status')).toHaveTextContent(
          'The image of “Figure 1” is being fetched: the accept is recorded once it is shown.',
        ),
      )
      expect(decisions).toEqual([{ label: 'accept', comment: null }])

      fireEvent.load(screen.getByRole('img', { name: 'Figure 1' }))

      await screen.findByText('Recorded accept of fiat:wheels.')
      expect(decisions).toEqual([
        { label: 'accept', comment: null },
        { label: 'accept', comment: 'checked with sato' },
      ])
    })

    test('the accept is dropped, and that is said, when the image could not be fetched', async () => {
      const user = userEvent.setup()
      const decisions = serving()
      await show(pageWith('a'), pageWith('a'))
      const asked = await acceptAndBeAsked(user)

      await user.type(within(asked).getByLabelText('Comment'), 'checked with sato')
      await user.click(within(asked).getByRole('button', { name: 'Accept' }))

      await screen.findByText(
        'Nothing was recorded: the image of “Figure 1” could not be fetched. The accept is dropped: give it again once the image is shown.',
      )
      expect(decisions).toEqual([{ label: 'accept', comment: null }])
      expect(screen.queryByRole('region', { name: 'A reason is needed' })).toBeNull()
      expect(offered()).not.toContain('Accept')
    })
  })
})
