import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, Route, Routes } from 'react-router'
import { describe, expect, test } from 'vitest'

import aocsPage from '../../fixtures/aocs.page.json'
import type { Snapshot } from '../generated/Snapshot'
import { viewOf } from '../model/view'
import { edge, node, snapshot } from '../test/factory'
import { expectInert, PAYLOADS } from '../test/hostile'
import { ReviewSurface } from './ReviewSurface'

function renderAt(path: string, page: Snapshot) {
  render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route path="/review/:id?" element={<ReviewSurface snapshot={page} nodes={viewOf(page).nodes} />} />
      </Routes>
    </MemoryRouter>,
  )
}

/** Three targets to walk, one declined, one blocked. */
function queued(): Snapshot {
  const page = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('leaf'),
    node('other'),
    node('vetoed'),
    node('waiting', { mode: 'bind', evidence: { kind: 'test', target: 'tests/x.rs' } }),
    edge('root', 'leaf'),
    edge('root', 'other'),
    edge('root', 'vetoed'),
    edge('root', 'waiting'),
  ])
  const set = (id: string, review: Snapshot['nodes'][number]['review']) => {
    page.nodes.find((candidate) => candidate.id === id)!.review = review
  }
  set('vetoed', { state: 'declined', by: ['iwata'], ended_by: 'edit_or_retraction', undecided: false })
  set('waiting', { state: 'blocked', reasons: [{ cause: 'missing_evidence', target: 'tests/x.rs' }], held_by: [] })
  page.queue = {
    walk: ['leaf', 'other', 'root'],
    groups: [
      { state: 'unapproved', targets: ['leaf', 'other', 'root'] },
      { state: 'declined', targets: ['vetoed'] },
      { state: 'blocked', targets: ['waiting'] },
    ],
  }
  return page
}

describe('ReviewSurface', () => {
  test('lists the queue as `inka review --list` does: a section per state, counted', () => {
    renderAt('/review', queued())

    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    expect(within(queue).getByText('4 targets need review')).toBeInTheDocument()
    expect(within(queue).getAllByRole('heading').map((heading) => heading.textContent)).toEqual([
      'Unapproved (3)',
      'Declined (1)',
      'Blocked (1)',
    ])
    expect(within(queue).getAllByRole('link').map((link) => link.textContent)).toEqual([
      'structure:leaf',
      'structure:other',
      'objective:root',
      expect.stringContaining('structure:vetoed'),
      expect.stringContaining('bind:waiting'),
    ])
  })

  test('says what resolves a declined and a blocked target', () => {
    renderAt('/review', queued())

    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    expect(within(queue).getByText('by iwata (edit or retract to resolve)')).toBeInTheDocument()
    expect(within(queue).getByText('no imported test evidence provides `tests/x.rs`')).toBeInTheDocument()
  })

  test('says of a hold that a release ends it, and names the hold on a blocked target', () => {
    const page = queued()
    const set = (id: string, review: Snapshot['nodes'][number]['review']) => {
      page.nodes.find((candidate) => candidate.id === id)!.review = review
    }
    set('vetoed', { state: 'on_hold', by: ['iwata'], undecided: false })
    page.queue.groups = page.queue.groups.map((group) =>
      group.state === 'declined' ? { ...group, state: 'on_hold' } : group,
    )
    set('waiting', {
      state: 'blocked',
      reasons: [{ cause: 'missing_evidence', target: 'tests/x.rs' }],
      held_by: ['iwata', 'sato'],
    })
    renderAt('/review', page)

    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    expect(within(queue).getByText(/^On hold/)).toBeInTheDocument()
    expect(within(queue).queryByText(/^Declined/)).not.toBeInTheDocument()
    expect(
      within(queue).getByText('by iwata (until a release of the hold; neither an approval nor an edit ends it)'),
    ).toBeInTheDocument()
    expect(within(queue).queryByText(/edit or retract/)).not.toBeInTheDocument()
    expect(
      within(queue).getByText(
        'no imported test evidence provides `tests/x.rs`; on hold by iwata, sato until a release of the hold',
      ),
    ).toBeInTheDocument()
  })

  test('gives every reason a target is blocked for, one to a line, in the order of the page', () => {
    // Arrange: a bind past its until whose evidence is not imported, held.
    const page = queued()
    page.nodes.find((candidate) => candidate.id === 'waiting')!.review = {
      state: 'blocked',
      reasons: [
        { cause: 'until_expired', until: 'M1' },
        { cause: 'missing_evidence', target: 'tests/x.rs' },
      ],
      held_by: ['iwata'],
    }

    // Act
    renderAt('/review/waiting', page)

    // Assert: in the queue and in the local view, a line for each reason,
    // and who holds it after the last.
    const lines = [
      'approvals no longer count: the current phase is past until:M1',
      'no imported test evidence provides `tests/x.rs`; on hold by iwata until a release of the hold',
    ]
    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    const entry = within(queue).getAllByRole('link').find((link) => link.textContent?.includes('waiting'))!
    const detail = [...entry.querySelectorAll('.queue__detail')].map((line) => line.textContent)
    expect(detail).toEqual(lines)
    const local = [...screen.getByRole('article').querySelectorAll('.local__details li')].map(
      (line) => line.textContent,
    )
    expect(local.slice(-2)).toEqual(lines)
  })

  test('says of a hold that fails the overall result what it is and why, with nothing left to decide', () => {
    // Arrange: every node approved, and a hold in force on no node.
    const page = snapshot([node('root', { mode: 'objective', root: true }), node('leaf'), edge('root', 'leaf')])
    page.queue = { walk: [], groups: [] }
    page.failing_holds = [
      {
        id: 'sha256:aa11',
        approver: 'sato',
        target: 'objective:gone',
        comment: 'too strong',
        in_force_on: [],
        lost_at: [],
        side: 'pro',
        text: null,
        abstained: false,
        tags: [],
        without_target: false,
        destinations: [],
      },
      {
        id: 'sha256:bb22',
        approver: 'Abe@Example.com',
        target: 'fiat:held',
        comment: 'not shown',
        in_force_on: ['leaf'],
        lost_at: ['first', 'second'],
        side: 'pro',
        text: null,
        abstained: false,
        tags: [],
        without_target: false,
        destinations: [],
      },
    ]

    // Act
    renderAt('/review', page)

    // Assert: both holds, by their identifiers, and why each fails; and the
    // page does not say that nothing needs a decision and leave it there.
    const holds = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
    expect(within(holds).getByText('2 holds fail the overall result')).toBeInTheDocument()
    expect(
      within(holds).getByText('sha256:aa11 by sato on objective:gone: too strong (in force on no node)'),
    ).toBeInTheDocument()
    expect(within(holds).getByText('no node is left for it to be in force on')).toBeInTheDocument()
    expect(
      within(holds).getByText('sha256:bb22 by Abe@Example.com on fiat:held: not shown (in force on leaf)'),
    ).toBeInTheDocument()
    expect(
      within(holds).getByText('what listed its node is gone, and the climb from it is lost at first, second'),
    ).toBeInTheDocument()
    expect(screen.queryByText('Nothing needs a decision.')).not.toBeInTheDocument()
    expect(
      screen.getByText('No target needs a decision; the argument does not pass while the holds above stand.'),
    ).toBeInTheDocument()
  })

  test('shows no holds and says nothing needs a decision on a page that has none', () => {
    const page = snapshot([node('root', { mode: 'objective', root: true })])
    page.queue = { walk: [], groups: [] }

    renderAt('/review', page)

    expect(screen.queryByRole('alert', { name: 'Holds that fail the overall result' })).not.toBeInTheDocument()
    expect(screen.getByText('Nothing needs a decision.')).toBeInTheDocument()
  })

  test.each(PAYLOADS)('shows %s as text wherever a failing hold can put it', (_name, payload) => {
    // Arrange: the payload in everything a hold record says, shown above a
    // target and above an empty walk.
    const page = queued()
    page.failing_holds = [
      {
        id: payload,
        approver: payload,
        target: payload,
        comment: payload,
        in_force_on: [payload],
        lost_at: [payload],
        side: 'pro',
        text: null,
        abstained: false,
        tags: [],
        without_target: false,
        destinations: [],
      },
    ]
    const empty = snapshot([node('root', { mode: 'objective', root: true })])
    empty.queue = { walk: [], groups: [] }
    empty.failing_holds = page.failing_holds

    for (const each of [page, empty]) {
      // Act
      const { unmount } = render(
        <MemoryRouter initialEntries={['/review']}>
          <Routes>
            <Route path="/review/:id?" element={<ReviewSurface snapshot={each} nodes={viewOf(each).nodes} />} />
          </Routes>
        </MemoryRouter>,
      )

      // Assert: on screen, and nothing in it can run or load. The surface
      // has a field of its own beside it, so it is the holds that are held
      // to it, and the payload that is looked for as text.
      const holds = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
      expectInert(holds)
      expect(holds.textContent).toContain(payload)
      unmount()
    }
  })

  test('opens on the first target of the walk, with its place and what remains', () => {
    renderAt('/review', queued())

    expect(screen.getByRole('heading', { name: 'structure:leaf' })).toBeInTheDocument()
    expect(screen.getByText('Target 1 of 3 · 2 after this one')).toBeInTheDocument()
    expect(screen.queryByRole('link', { name: 'Previous' })).toBeNull()
  })

  test('skipping moves to the next target of the walk, in queue order', async () => {
    const user = userEvent.setup()
    renderAt('/review', queued())

    await user.click(screen.getByRole('link', { name: 'Skip' }))
    expect(screen.getByRole('heading', { name: 'structure:other' })).toBeInTheDocument()

    await user.click(screen.getByRole('link', { name: 'Skip' }))
    expect(screen.getByRole('heading', { name: 'objective:root' })).toBeInTheDocument()
    expect(screen.getByText('Target 3 of 3 · 0 after this one')).toBeInTheDocument()
    expect(screen.queryByRole('link', { name: 'Skip' })).toBeNull()
  })

  test('opens any queued target directly: the order is not a gate', async () => {
    const user = userEvent.setup()
    renderAt('/review', queued())

    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    await user.click(within(queue).getByRole('link', { name: /structure:vetoed/ }))

    expect(screen.getByRole('heading', { name: 'structure:vetoed' })).toBeInTheDocument()
    expect(screen.getByText('Not in the walk · 3 targets can take a decision')).toBeInTheDocument()
    expect(within(queue).getByRole('link', { name: /structure:vetoed/ })).toHaveAttribute('aria-current', 'true')
  })

  test('follows a child to that child’s own local view', async () => {
    const user = userEvent.setup()
    renderAt('/review/root', queued())

    await user.click(within(screen.getByRole('region', { name: 'Contract content' })).getByRole('link', { name: 'other' }))

    expect(screen.getByRole('heading', { name: 'structure:other' })).toBeInTheDocument()
  })

  test('lists the node’s parents apart from the contract content, each leading to its own local view', async () => {
    const user = userEvent.setup()
    renderAt('/review/leaf', queued())

    const context = screen.getByRole('complementary', { name: 'Supplementary navigation' })
    expect(within(screen.getByRole('region', { name: 'Contract content' })).queryByText('root')).toBeNull()
    await user.click(within(context).getByRole('link', { name: 'root' }))

    expect(screen.getByRole('heading', { name: 'objective:root' })).toBeInTheDocument()
  })

  test('offers the way to the same node in the graph', () => {
    renderAt('/review/leaf', queued())

    expect(screen.getByRole('link', { name: 'Show in graph' })).toHaveAttribute('href', '/graph/leaf')
  })

  test('says so when asked for a target the argument does not have', () => {
    renderAt('/review/ghost', queued())

    expect(screen.getByRole('alert')).toHaveTextContent('no block named ghost')
  })

  test('says so when nothing needs a decision', () => {
    const page = queued()
    page.queue = { walk: [], groups: [] }
    renderAt('/review', page)

    expect(screen.getByText('nothing needs review')).toBeInTheDocument()
    expect(screen.getByText('Nothing needs a decision.')).toBeInTheDocument()
  })

  test('shows the aocs queue exactly as the server sent it', () => {
    const page = aocsPage as unknown as Snapshot
    renderAt('/review', page)

    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    const listed = within(queue)
      .getAllByRole('link')
      .map((link) => link.querySelector('.queue__id')?.textContent)
    expect(listed).toEqual(page.queue.groups.flatMap((group) => group.targets))
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(page.queue.walk[0] as string)
  })
})
