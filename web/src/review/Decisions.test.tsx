import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, Route, Routes } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { Snapshot } from '../generated/Snapshot'
import { viewOf } from '../model/view'
import { edge, node, snapshot } from '../test/factory'
import { ReviewSurface } from './ReviewSurface'

const reviewer = { approver: 'iwata', key_id: 'iwata', token: 'the-token' }

/** Two targets to walk; a third is declined and takes no decision. */
function queued(): Snapshot {
  const page = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('leaf'),
    node('vetoed'),
    edge('root', 'leaf'),
    edge('root', 'vetoed'),
  ])
  page.nodes.find((candidate) => candidate.id === 'vetoed')!.review = {
    state: 'declined',
    by: ['sato'],
    ended_by: 'edit_or_retraction',
    undecided: false,
  }
  page.queue = {
    walk: ['leaf', 'root'],
    groups: [
      { state: 'unapproved', targets: ['leaf', 'root'] },
      { state: 'declined', targets: ['vetoed'] },
    ],
  }
  return page
}

/** As {@link queued}, after sato approved the leaf: established, and still iwata's to judge. */
function approvedBySato(): Snapshot {
  const page = queued()
  const leaf = page.nodes.find((candidate) => candidate.id === 'leaf')!
  leaf.status = { state: 'established' }
  leaf.review = { state: 'approved_by_others', approvers: ['sato'] }
  page.queue = {
    walk: ['leaf', 'root'],
    groups: [
      { state: 'unapproved', targets: ['root'] },
      { state: 'approved_by_others', targets: ['leaf'] },
      { state: 'declined', targets: ['vetoed'] },
    ],
  }
  return page
}

function renderAt(
  path: string,
  options: { reviewer?: typeof reviewer | null; onReload?: () => void; page?: Snapshot } = {},
) {
  const page = options.page ?? queued()
  render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route
          path="/review/:id?"
          element={
            <ReviewSurface
              snapshot={page}
              nodes={viewOf(page).nodes}
              reviewer={options.reviewer === undefined ? reviewer : options.reviewer}
              {...(options.onReload ? { onReload: options.onReload } : {})}
            />
          }
        />
      </Routes>
    </MemoryRouter>,
  )
}

function answer(body: unknown, status = 200) {
  const fetcher = vi.fn().mockResolvedValue(Response.json(body, { status }))
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

function sent(fetcher: ReturnType<typeof vi.fn>) {
  return JSON.parse((fetcher.mock.calls[0] as [string, RequestInit])[1].body as string) as unknown
}

afterEach(() => vi.unstubAllGlobals())

describe('recording a decision', () => {
  test('a read-only server offers no decision anywhere', () => {
    renderAt('/review/leaf', { reviewer: null })

    expect(screen.queryByRole('form', { name: 'Decision' })).toBeNull()
    expect(screen.queryByRole('button', { name: /approve|decline/i })).toBeNull()
  })

  test('a recording server offers one under the local view, saying who it records as', () => {
    renderAt('/review/leaf')

    const form = screen.getByRole('form', { name: 'Decision' })
    expect(form).toHaveTextContent('Recording as iwata')
    // The controls come after the whole local view, not before or inside it.
    const view = screen.getByRole('article')
    expect(view.compareDocumentPosition(form) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  test('a target that cannot take a decision gets no controls', () => {
    renderAt('/review/vetoed')

    expect(screen.getByRole('heading', { name: 'structure:vetoed' })).toBeInTheDocument()
    expect(screen.queryByRole('form', { name: 'Decision' })).toBeNull()
  })

  test('a target only others approved is listed as theirs and still takes a decision', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    renderAt('/review/leaf', { page: approvedBySato() })

    const section = screen.getByRole('heading', { name: 'Approved by others (1)' }).parentElement!
    expect(section).toHaveTextContent('by sato')
    expect(screen.getByRole('article')).toHaveTextContent('approved by others')
    await user.click(screen.getByRole('button', { name: 'Approve' }))

    expect(sent(fetcher)).toMatchObject({ target: 'leaf', decision: { label: 'approve' } })
  })

  test('a target others declined takes the decision of a reviewer who has not judged it', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    const page = queued()
    page.nodes.find((candidate) => candidate.id === 'vetoed')!.review = {
      state: 'declined',
      by: ['sato'],
      ended_by: 'edit_or_retraction',
      undecided: true,
    }
    page.queue.walk = ['leaf', 'vetoed', 'root']
    renderAt('/review/vetoed', { page })

    await user.click(screen.getByRole('button', { name: 'Approve' }))

    expect(sent(fetcher)).toMatchObject({ target: 'vetoed', decision: { label: 'approve' } })
  })

  test('a target a hold is in force on is offered a decline and no approval', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    const page = queued()
    page.nodes.find((candidate) => candidate.id === 'vetoed')!.review = {
      state: 'on_hold',
      by: ['sato'],
      undecided: true,
    }
    page.queue.walk = ['leaf', 'vetoed', 'root']
    renderAt('/review/vetoed', { page })

    // What the server would refuse is not there to press, and why is said.
    expect(screen.queryByRole('button', { name: 'Approve' })).not.toBeInTheDocument()
    expect(
      screen.getByText(
        'A decline must say why. An approval is not recorded while a hold is in force on this target.',
      ),
    ).toBeInTheDocument()

    // What it takes is: a hold of the reviewer's own.
    await user.type(screen.getByLabelText('Comment'), 'nor to me')
    await user.click(screen.getByRole('button', { name: 'Decline' }))

    expect(sent(fetcher)).toMatchObject({ target: 'vetoed', decision: { label: 'decline', comment: 'nor to me' } })
  })

  test('approving records against the hash on screen and moves on to the next target', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    const onReload = vi.fn()
    renderAt('/review/leaf', { onReload })

    await user.click(screen.getByRole('button', { name: 'Approve' }))

    expect(sent(fetcher)).toEqual({
      target: 'leaf',
      view_hash: `sha256:${'0'.repeat(64)}`,
      decision: { label: 'approve', comment: null },
    })
    expect(onReload).toHaveBeenCalledOnce()
    expect(await screen.findByRole('heading', { name: 'objective:root' })).toBeInTheDocument()
    expect(screen.getByRole('status')).toHaveTextContent('Recorded approve of structure:leaf.')
  })

  test('an approval may carry a comment', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    renderAt('/review/leaf')

    await user.type(screen.getByLabelText('Comment'), '  checked against the budget ')
    await user.click(screen.getByRole('button', { name: 'Approve' }))

    expect(sent(fetcher)).toMatchObject({ decision: { label: 'approve', comment: 'checked against the budget' } })
  })

  test('a decline needs a reason before it can be sent', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    renderAt('/review/leaf')
    expect(screen.getByRole('button', { name: 'Decline' })).toBeDisabled()

    await user.type(screen.getByLabelText('Comment'), '   ')
    expect(screen.getByRole('button', { name: 'Decline' })).toBeDisabled()

    await user.type(screen.getByLabelText('Comment'), 'the margin is not shown')
    await user.click(screen.getByRole('button', { name: 'Decline' }))

    expect(sent(fetcher)).toMatchObject({ decision: { label: 'decline', comment: 'the margin is not shown' } })
  })

  test('a project that changed since the target was shown is not recorded on: the page asks again and says so', async () => {
    const user = userEvent.setup()
    answer({ outcome: 'changed' }, 409)
    const onReload = vi.fn()
    renderAt('/review/leaf', { onReload })

    await user.click(screen.getByRole('button', { name: 'Approve' }))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The project has changed since structure:leaf was shown, so nothing was recorded. What it says now is on screen.',
    )
    expect(onReload).toHaveBeenCalledOnce()
    // Still on the same target, to read what it says now.
    expect(screen.getByRole('heading', { name: 'structure:leaf' })).toBeInTheDocument()
  })

  test('a refusal is shown with its reason and nothing moves', async () => {
    const user = userEvent.setup()
    answer({ outcome: 'refused', message: 'no block named `leaf` in the argument' }, 422)
    const onReload = vi.fn()
    renderAt('/review/leaf', { onReload })

    await user.click(screen.getByRole('button', { name: 'Approve' }))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Nothing was recorded for structure:leaf: no block named `leaf`',
    )
    expect(onReload).not.toHaveBeenCalled()
    expect(screen.getByRole('heading', { name: 'structure:leaf' })).toBeInTheDocument()
  })

  test('the last target of the walk cannot be decided twice while the page is still the old one', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    // `root` is last: after it, the walk has nowhere to go but `/review`,
    // which on the page not yet replaced shows the first target again.
    renderAt('/review/root')
    await user.click(screen.getByRole('link', { name: 'Previous' }))
    await user.click(screen.getByRole('button', { name: 'Approve' }))
    await screen.findByRole('heading', { name: 'objective:root' })
    await user.click(screen.getByRole('button', { name: 'Approve' }))

    // Both targets are decided; whichever the stale page shows, no control is left.
    expect(await screen.findByRole('status')).toHaveTextContent('Recorded approve of objective:root.')
    expect(screen.queryByRole('form', { name: 'Decision' })).toBeNull()
    expect(fetcher).toHaveBeenCalledTimes(2)
  })

  test('a decided target takes no second decision until the server’s next page replaces this one', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    renderAt('/review/leaf')

    await user.click(screen.getByRole('button', { name: 'Approve' }))
    await screen.findByRole('heading', { name: 'objective:root' })
    // Back to the decided target, on the same, stale page.
    await user.click(screen.getByRole('link', { name: 'Previous' }))

    expect(screen.getByRole('heading', { name: 'structure:leaf' })).toBeInTheDocument()
    expect(screen.queryByRole('form', { name: 'Decision' })).toBeNull()
    expect(fetcher).toHaveBeenCalledOnce()
  })

  test('a decision that completes after the reviewer moved on does not pull them back', async () => {
    const user = userEvent.setup()
    let settle: (response: Response) => void = () => {}
    vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => (settle = resolve))))
    renderAt('/review/leaf')

    await user.click(screen.getByRole('button', { name: 'Approve' }))
    // While the server answers, the reviewer opens a target of their choosing.
    const queue = screen.getByRole('navigation', { name: 'Review queue' })
    await user.click(within(queue).getByRole('link', { name: /structure:vetoed/ }))
    settle(Response.json({ outcome: 'recorded' }))

    expect(await screen.findByRole('status')).toHaveTextContent('Recorded approve of structure:leaf.')
    expect(screen.getByRole('heading', { name: 'structure:vetoed' })).toBeInTheDocument()
  })

  test('a message that arrives on another target says which target it is about', async () => {
    const user = userEvent.setup()
    let settle: (response: Response) => void = () => {}
    vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => (settle = resolve))))
    renderAt('/review/leaf')

    await user.click(screen.getByRole('button', { name: 'Approve' }))
    await user.click(screen.getByRole('link', { name: 'Skip' }))
    settle(Response.json({ outcome: 'changed' }, { status: 409 }))

    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('The project has changed since structure:leaf was shown, so nothing was recorded.')
    expect(alert).not.toHaveTextContent('on screen')
    expect(screen.getByRole('heading', { name: 'objective:root' })).toBeInTheDocument()
  })

  test('keeps the comment being written as a draft for the content on screen, until it is recorded', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded' })
    const page = queued()
    page.project = 'p'
    renderAt('/review/leaf', { page })
    await user.type(screen.getByRole('textbox', { name: 'Comment' }), 'the margin is thin')

    // Leaving and opening the target again finds what was typed.
    cleanup()
    renderAt('/review/leaf', { page })
    expect(screen.getByRole('textbox', { name: 'Comment' })).toHaveValue('the margin is thin')

    // Not under another content of the target.
    cleanup()
    const reworded = queued()
    reworded.project = 'p'
    reworded.nodes.find((candidate) => candidate.id === 'leaf')!.view_hash = `sha256:${'1'.repeat(64)}`
    renderAt('/review/leaf', { page: reworded })
    expect(screen.getByRole('textbox', { name: 'Comment' })).toHaveValue('')

    // Recorded, it is gone.
    cleanup()
    renderAt('/review/leaf', { page })
    await user.click(screen.getByRole('button', { name: 'Decline' }))
    expect(sent(fetcher)).toMatchObject({ decision: { label: 'decline', comment: 'the margin is thin' } })
    cleanup()
    renderAt('/review/leaf', { page })
    expect(screen.getByRole('textbox', { name: 'Comment' })).toHaveValue('')
  })
})
