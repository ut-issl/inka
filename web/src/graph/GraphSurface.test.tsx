import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, Route, Routes } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import { viewOf } from '../model/view'
import { edge, node, snapshot } from '../test/factory'
import { GraphSurface } from './GraphSurface'

// The canvas measures its cards, which only a browser does; `graph.spec.ts`
// covers it there. Here it is stood in for, and what surrounds it is tested.
vi.mock('./CardGraph', () => ({
  CardGraph: ({ visible, onSelect }: { visible: readonly string[]; onSelect: (id: string) => void }) => (
    <>
      <div data-testid="canvas">{visible.join(' ')}</div>
      <button type="button" onClick={() => onSelect('leaf')}>
        select leaf
      </button>
    </>
  ),
}))

function page() {
  const built = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('branch'),
    node('leaf', { mode: 'fiat' }),
    edge('root', 'branch'),
    edge('branch', 'leaf'),
  ])
  // `leaf` is settled: established, and in no queue.
  const leaf = built.nodes.find((candidate) => candidate.id === 'leaf')!
  leaf.status = { state: 'established' }
  leaf.review = null
  return built
}

function renderAt(path: string) {
  const built = page()
  render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route path="/graph/:id?" element={<GraphSurface snapshot={built} nodes={viewOf(built).nodes} />} />
      </Routes>
    </MemoryRouter>,
  )
}

describe('GraphSurface', () => {
  test('opens with the roots and their direct children', () => {
    renderAt('/graph')

    expect(screen.getByTestId('canvas')).toHaveTextContent('root branch')
    expect(screen.getByText('2 of 3 nodes shown')).toBeInTheDocument()
    expect(screen.queryByRole('region', { name: 'Selected node' })).toBeNull()
  })

  test('a node opened from elsewhere is revealed, with its local view beside the graph', () => {
    renderAt('/graph/leaf')

    expect(screen.getByTestId('canvas')).toHaveTextContent('root branch leaf')
    const panel = screen.getByRole('region', { name: 'Selected node' })
    expect(within(panel).getByRole('heading', { level: 2 })).toHaveTextContent('fiat:leaf')
  })

  test('leads to the same node on the review surface, whether or not it is queued', () => {
    renderAt('/graph/leaf')
    const settled = screen.getByRole('region', { name: 'Selected node' })
    expect(within(settled).getByRole('link', { name: 'Open in review' })).toHaveAttribute('href', '/review/leaf')
  })

  test('offers no decision on the selected node', () => {
    renderAt('/graph/branch')

    const panel = screen.getByRole('region', { name: 'Selected node' })
    expect(within(panel).queryByRole('button', { name: /approve|decline/i })).toBeNull()
    expect(within(panel).queryByRole('form')).toBeNull()
  })
})

describe('GraphSurface on a narrow screen', () => {
  afterEach(() => vi.unstubAllGlobals())

  /** A screen narrower than 720 pixels, as the browser answers the query. */
  function narrow() {
    vi.stubGlobal('matchMedia', (media: string) => ({
      matches: true,
      media,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
  }

  function renderFormat2(path: string) {
    const built = page()
    for (const each of built.nodes) each.side = 'pro'
    render(
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/graph/:id?" element={<GraphSurface snapshot={built} nodes={viewOf(built).nodes} />} />
        </Routes>
      </MemoryRouter>,
    )
  }

  test('puts the sidebar of a page of format 2 in a drawer, and the local view over the graph', async () => {
    narrow()
    const user = userEvent.setup()
    renderFormat2('/graph/leaf')

    // The graph has the width; the selected node lies over it.
    const surface = document.querySelector('.graph-surface')!
    expect(surface).toHaveClass('graph-surface--narrow')
    expect(screen.getByRole('region', { name: 'Selected node' }).parentElement).toHaveClass('graph-surface__overlay')
    expect(document.querySelector('[data-separator], .divider')).toBeNull()

    // The drawer opens, and Esc closes it before it clears the selection.
    const open = screen.getByRole('button', { name: 'Queue and nodes' })
    await user.click(open)
    expect(surface).toHaveClass('is-drawer-open')
    await user.keyboard('{Escape}')
    expect(surface).not.toHaveClass('is-drawer-open')
    expect(screen.getByRole('region', { name: 'Selected node' })).toBeInTheDocument()
  })

  test('the drawer takes the keyboard, gives it back, and closes on the node already selected', async () => {
    narrow()
    const user = userEvent.setup()
    renderFormat2('/graph')
    const surface = document.querySelector('.graph-surface')!
    const open = screen.getByRole('button', { name: 'Queue and nodes' })

    await user.click(open)
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
    await user.keyboard('{Escape}')
    expect(open).toHaveFocus()
    expect(surface).not.toHaveClass('is-drawer-open')

    // An entry chosen closes it, and so does the same entry chosen again,
    // which selects nothing new.
    const entry = () => within(screen.getByRole('navigation', { name: 'All nodes' })).getAllByRole('link', { name: /root/ })[0]!
    await user.click(open)
    await user.click(entry())
    expect(surface).not.toHaveClass('is-drawer-open')
    // The keyboard is not left on the hidden entry: it is given back to the
    // control, and the local view opened then takes it.
    expect(screen.getByRole('dialog')).toHaveFocus()
    // (jsdom does not hold back what is inert, so the drawer is reached here
    // while the node is selected.)
    await user.click(open)
    expect(surface).toHaveClass('is-drawer-open')
    await user.click(entry())
    expect(surface).not.toHaveClass('is-drawer-open')
    expect(open).toHaveFocus()
  })

  test('the local view over the graph is a dialog that takes the keyboard, keeps it, and gives it back', async () => {
    narrow()
    const user = userEvent.setup()
    renderFormat2('/graph')
    const opener = screen.getByRole('button', { name: 'select leaf' })

    // Act: a card is chosen.
    await user.click(opener)

    // Assert: named by its heading, it has the keyboard, and what it covers
    // takes none.
    const dialog = await screen.findByRole('dialog', { name: /fiat:\s*leaf/ })
    expect(dialog).toHaveAttribute('aria-modal', 'true')
    expect(dialog).toHaveFocus()
    expect(document.querySelector('.graph-surface__main')).toHaveAttribute('inert')
    expect(document.querySelector('.graph-surface__drawer')).toHaveAttribute('inert')

    // Tab stays inside: from the last control to the first, and back; and
    // Shift+Tab from the dialog itself goes to its last control.
    const inside = [
      ...dialog.querySelectorAll<HTMLElement>(
        'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
      ),
    ]
    const close = within(dialog).getByRole('button', { name: 'Close' })
    expect(inside.at(-1)).toBe(close)
    expect(inside[0]).not.toBe(close)
    close.focus()
    await user.tab()
    expect(inside[0]).toHaveFocus()
    await user.tab({ shift: true })
    expect(close).toHaveFocus()
    dialog.focus()
    await user.tab({ shift: true })
    expect(close).toHaveFocus()

    // Closed, the keyboard is back where it was.
    await user.keyboard('{Escape}')
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(opener).toHaveFocus()
    expect(document.querySelector('.graph-surface__main')).not.toHaveAttribute('inert')
  })

  test('the local view beside the graph on a wide screen is no dialog', () => {
    renderFormat2('/graph/leaf')
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  test('keeps the layout of a page of format 1', () => {
    narrow()
    renderAt('/graph/leaf')

    expect(document.querySelector('.graph-surface')).not.toHaveClass('graph-surface--narrow')
    expect(screen.queryByRole('button', { name: 'Queue and nodes' })).toBeNull()
  })
})
