import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, Route, Routes } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import { viewOf } from '../model/view'
import { edge, node, snapshot } from '../test/factory'
import { GraphSurface } from './GraphSurface'

// The canvas measures its cards, which only a browser does; `graph.spec.ts`
// covers it there. Here it is stood in for, and what surrounds it is tested.
vi.mock('./CardGraph', () => ({
  CardGraph: ({ visible }: { visible: readonly string[] }) => <div data-testid="canvas">{visible.join(' ')}</div>,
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

  test('keeps the layout of a page of format 1', () => {
    narrow()
    renderAt('/graph/leaf')

    expect(document.querySelector('.graph-surface')).not.toHaveClass('graph-surface--narrow')
    expect(screen.queryByRole('button', { name: 'Queue and nodes' })).toBeNull()
  })
})
