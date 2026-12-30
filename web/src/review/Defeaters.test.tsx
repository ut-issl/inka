import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useEffect, useMemo, useState } from 'react'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { HoldData } from '../generated/HoldData'
import type { NodeData } from '../generated/NodeData'
import type { Snapshot } from '../generated/Snapshot'
import { viewOf } from '../model/view'
import { defeater, edge, node, snapshot, unsigned } from '../test/factory'
import { expectInert, PAYLOADS } from '../test/hostile'
import { ReviewSurface } from './ReviewSurface'

const reviewer = { approver: 'iwata', display_name: null, token: 'the-token', certificate: null }
const FIRST = `sha256:${'1'.repeat(64)}`
const AFTER = `sha256:${'2'.repeat(64)}`

/** A page on which the leaf has the hash `hash`. */
function page(hash: string, holds: HoldData[] = []): Snapshot {
  const built = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('leaf', { mode: 'fiat' }),
    node('doubt', { mode: 'fiat' }),
    edge('root', 'leaf'),
    defeater('root', 'doubt'),
  ])
  for (const each of built.nodes) {
    each.side = each.id === 'doubt' ? 'con' : 'pro'
    each.situation = each.id === 'doubt' ? 'con_without_shape' : 'pro'
    each.holds = []
  }
  const leaf = find(built, 'leaf')
  leaf.view_hash = hash
  leaf.holds = holds
  built.deadlines = { offered: ['M1', 'M2'], passed: ['M0'], unnamable: ['phase two'], ahead: ['M1', 'phase two', 'M2'] }
  built.queue = { walk: ['leaf', 'doubt', 'root'], groups: [{ state: 'not_accepted', targets: ['leaf', 'doubt', 'root'] }] }
  return built
}

function find(built: Snapshot, id: string): NodeData {
  return built.nodes.find((candidate) => candidate.id === id)!
}

function hold(comment: string): HoldData {
  return {
    id: 'sha256:aa',
    by: unsigned('sato'),
    comment,
    target: 'fiat:leaf',
    text: null,
    abstained: false,
    released: false,
    tags: [],
    without_target: false,
    same_as_now: true,
    remaining_holders: [],
  }
}

/** A reading of the page that fails: the page before it stays. */
const FAILS = 'fails'

/**
 * The surface over `pages`: each reading — asked for, or on the window
 * coming back into focus — moves on to the next, and stays on the last. A
 * reading that `FAILS` keeps the page before it and is counted.
 */
function Harness({ pages }: { pages: ReadonlyArray<Snapshot | typeof FAILS> }) {
  const [index, setIndex] = useState(0)
  useEffect(() => {
    const focused = () => setIndex((last) => last + 1)
    window.addEventListener('focus', focused)
    return () => window.removeEventListener('focus', focused)
  }, [])
  const read = pages.slice(0, Math.min(index, pages.length - 1) + 1)
  const shown = read.filter((each): each is Snapshot => each !== FAILS).at(-1)!
  const failedReads = read.filter((each) => each === FAILS).length
  const nodes = useMemo(() => viewOf(shown).nodes, [shown])
  return (
    <MemoryRouter initialEntries={['/review/leaf']}>
      <Routes>
        <Route
          path="/review/:id?"
          element={
            <ReviewSurface
              snapshot={shown}
              nodes={nodes}
              reviewer={reviewer}
              onReload={() => setIndex((last) => last + 1)}
              failedReads={failedReads}
            />
          }
        />
      </Routes>
      <Where />
    </MemoryRouter>
  )
}

/** Where the router is, for a test to read. */
function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>
}

/** The server's answers, one for each request in turn. */
function answers(...bodies: unknown[]) {
  const fetcher = vi.fn()
  for (const body of bodies) fetcher.mockImplementationOnce(() => Promise.resolve(Response.json(body)))
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

function sentAll(fetcher: ReturnType<typeof vi.fn>): unknown[] {
  return fetcher.mock.calls.map((call) => JSON.parse((call as [string, RequestInit])[1].body as string) as unknown)
}

const WROTE = { outcome: 'recorded', records: ['sha256:h1'], defeaters: ['fiat:overreach'] }
const RECORDED = { outcome: 'recorded', records: ['sha256:r1'] }

afterEach(() => vi.unstubAllGlobals())

describe('a defeater written from the review', () => {
  test('is raised on the view shown, and the judgement is then made on the view with it', async () => {
    // Arrange: the page read after the defeater has another hash for the leaf.
    const user = userEvent.setup()
    const fetcher = answers(WROTE, RECORDED)
    render(<Harness pages={[page(FIRST), page(AFTER), page(AFTER)]} />)

    // Act: Raise defeater, with an id, a text and a phase.
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    const form = screen.getByRole('group', { name: 'Raise defeater' })
    expect(within(form).getByRole('combobox')).toHaveTextContent('noneM1M2')
    expect(form).toHaveTextContent('not offered, since the project is past them: `M0`')
    expect(form).toHaveTextContent('not offered, since an `until:` cannot be written with the name: `phase two`')
    await user.type(within(form).getByLabelText('Id of the defeater'), 'overreach')
    await user.type(within(form).getByLabelText('Text'), 'The claim goes **beyond** its ground.')
    expect(within(form).getByRole('region', { name: 'Preview' }).querySelector('strong')).toHaveTextContent('beyond')
    await user.selectOptions(within(form).getByLabelText('until'), 'M2')
    await user.click(within(form).getByRole('button', { name: 'Write defeater' }))

    // Assert: what was written is said, and the judgement is offered again.
    expect(await screen.findByText('Wrote defeater fiat:overreach on fiat:leaf.')).toBeInTheDocument()
    await user.click(await screen.findByRole('button', { name: 'Accept' }))

    // The accept names the hash of the view shown last.
    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      {
        target: 'leaf',
        view_hash: FIRST,
        side: 'pro',
        decision: {
          label: 'raise',
          id: 'overreach',
          description: 'The claim goes **beyond** its ground.',
          until: 'M2',
          from_hold: null,
        },
      },
      { target: 'leaf', view_hash: AFTER, side: 'pro', decision: { label: 'accept', comment: null } },
    ])
  })

  test('from a hold releases the hold, drops the judgement made before, and offers it again', async () => {
    const user = userEvent.setup()
    const fetcher = answers(WROTE, RECORDED)
    render(<Harness pages={[page(FIRST, [hold('the ground is not given')]), page(AFTER), page(AFTER)]} />)

    // Act: Accept, then turn the hold into a defeater, its comment the text.
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.click(screen.getByRole('button', { name: 'Turn into defeater' }))
    const form = screen.getByRole('group', { name: 'Turn into defeater' })
    expect(within(form).getByLabelText('Text')).toHaveValue('the ground is not given')
    await user.type(within(form).getByLabelText('Id of the defeater'), 'overreach')
    await user.click(within(form).getByRole('button', { name: 'Write defeater' }))

    // Assert: the judgement is asked again, on the view with the defeater.
    expect(await screen.findByText('Wrote defeater fiat:overreach on fiat:leaf.')).toBeInTheDocument()
    expect(await screen.findByRole('region', { name: 'Judgement' })).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      {
        target: 'leaf',
        view_hash: FIRST,
        side: 'pro',
        decision: {
          label: 'raise',
          id: 'overreach',
          description: 'the ground is not given',
          until: null,
          from_hold: 'sha256:aa',
        },
      },
      { target: 'leaf', view_hash: AFTER, side: 'pro', decision: { label: 'accept', comment: null } },
    ])
  })

  test('does not take a comment with `{$` as the text, and says why', async () => {
    const user = userEvent.setup()
    answers()
    // The core says why the comment cannot be the text.
    const held = { ...hold('the mass is {$mass}'), comment_not_text: 'the comment of the hold has `{$`: type the text' }
    render(<Harness pages={[page(FIRST, [held])]} />)

    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))
    await user.click(screen.getByRole('button', { name: 'Turn into defeater' }))

    const form = screen.getByRole('group', { name: 'Turn into defeater' })
    expect(within(form).getByLabelText('Text')).toHaveValue('')
    expect(form).toHaveTextContent('the comment of the hold has `{$`')
  })

  test('keeps what was typed when the server refuses it, says why, and says that the text changed', async () => {
    // Arrange: the page read again after the refusal has another text for
    // the leaf.
    const user = userEvent.setup()
    answers({ outcome: 'refused', message: 'the id `doubt` is taken' })
    render(<Harness pages={[page(FIRST), page(AFTER)]} />)

    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    await user.type(screen.getByLabelText('Id of the defeater'), 'doubt')
    await user.type(screen.getByLabelText('Text'), 'again')
    await user.click(screen.getByRole('button', { name: 'Write defeater' }))

    expect(await screen.findByText('Nothing was recorded: the id `doubt` is taken')).toBeInTheDocument()
    expect(screen.getByLabelText('Id of the defeater')).toHaveValue('doubt')
    expect(screen.getByLabelText('Text')).toHaveValue('again')
    expect(
      await screen.findByText(
        'fiat:leaf reads differently now than when this form was opened: what it says now is shown above.',
      ),
    ).toBeInTheDocument()
  })

  test('a write that failed part-way says what it left and what to do, in the words of the core', async () => {
    const user = userEvent.setup()
    answers({
      outcome: 'failed',
      message: 'failed to write project/argument/a.inka: the disk is full',
      note: 'note: the source was left as this write made it, with the defeater `overreach` in it',
    })
    render(<Harness pages={[page(FIRST)]} />)

    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    await user.type(screen.getByLabelText('Id of the defeater'), 'overreach')
    await user.type(screen.getByLabelText('Text'), 'more')
    await user.click(screen.getByRole('button', { name: 'Write defeater' }))

    expect(
      await screen.findByText('The write did not end: failed to write project/argument/a.inka: the disk is full'),
    ).toBeInTheDocument()
    expect(
      screen.getByText('note: the source was left as this write made it, with the defeater `overreach` in it'),
    ).toBeInTheDocument()
  })

  test('previews a text that names values as the block will read, with the values the core puts in', async () => {
    // Arrange: the server reads `{$mass}` as the project defines it.
    const user = userEvent.setup()
    const fetcher = answers({ outcome: 'rendered', text: 'The mass is **12 kg**.' })
    render(<Harness pages={[page(FIRST)]} />)
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))

    // Act
    await user.type(screen.getByLabelText('Text'), 'The mass is **{{$mass}**.')

    // Assert: the preview has the value, not the name.
    const preview = screen.getByRole('region', { name: 'Preview' })
    await waitFor(() => expect(preview.querySelector('strong')).toHaveTextContent('12 kg'))
    expect(preview).not.toHaveTextContent('{$mass}')
    const [url, init] = fetcher.mock.calls.at(-1) as [string, RequestInit]
    expect(url).toBe('./api/preview')
    expect(JSON.parse(init.body as string)).toEqual({ text: 'The mass is **{$mass}**.', namespace: 'root' })
  })

  test('says of a name the project does not define what the core says, in the preview', async () => {
    const user = userEvent.setup()
    answers({ outcome: 'undefined', messages: ['undefined variable `volume`'] })
    render(<Harness pages={[page(FIRST)]} />)
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))

    await user.type(screen.getByLabelText('Text'), 'the {{$volume}')

    const preview = screen.getByRole('region', { name: 'Preview' })
    await waitFor(() => expect(preview).toHaveTextContent('undefined variable `volume`'))
    // Under the words, the text as it is typed, rendered.
    expect(preview.querySelector('.md')).toHaveTextContent('the {$volume}')
  })

  test('previews a text that names no value as it is, asking nothing', async () => {
    const user = userEvent.setup()
    const fetcher = answers()
    render(<Harness pages={[page(FIRST)]} />)
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))

    await user.type(screen.getByLabelText('Text'), 'plain **text**')
    await new Promise((settle) => setTimeout(settle, 300))

    expect(screen.getByRole('region', { name: 'Preview' }).querySelector('strong')).toHaveTextContent('text')
    expect(fetcher).not.toHaveBeenCalled()
  })

  test.each(PAYLOADS)('shows %s as text in a preview the core read', async (_name, payload) => {
    const user = userEvent.setup()
    answers({ outcome: 'undefined', messages: [payload] })
    render(<Harness pages={[page(FIRST)]} />)
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))

    await user.type(screen.getByLabelText('Text'), 'the {{$volume}')

    const preview = screen.getByRole('region', { name: 'Preview' })
    await waitFor(() => expect(preview.textContent).toContain(payload.split('\n')[0]))
    expectInert(preview)
  })

  test('offers no judgement until the page with the defeater is read, also when a reading fails', async () => {
    // Arrange: the first reading after the write fails; the next has the
    // defeater, with another hash for the leaf.
    const user = userEvent.setup()
    const fetcher = answers(WROTE, RECORDED)
    const before = page(FIRST)
    render(<Harness pages={[before, FAILS, page(AFTER), page(AFTER)]} />)
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    await user.type(screen.getByLabelText('Id of the defeater'), 'overreach')
    await user.type(screen.getByLabelText('Text'), 'more')

    // Act
    await user.click(screen.getByRole('button', { name: 'Write defeater' }))

    // Assert: the reading is waited for, and its failure is said in the
    // steps; nothing is offered on the view without the defeater.
    expect(await screen.findByText('Wrote defeater fiat:overreach on fiat:leaf.')).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Reading the project again' })).toHaveTextContent(
      'The defeater was written, but the project could not be read again: it is read again when the window comes back.',
    )
    expect(screen.queryByRole('region', { name: 'Judgement' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Accept' })).not.toBeInTheDocument()

    // The window comes back, the page is read, and the judgement is on it.
    window.dispatchEvent(new Event('focus'))
    await user.click(await screen.findByRole('button', { name: 'Accept' }))
    await screen.findByText('Recorded accept of fiat:leaf.')
    expect((sentAll(fetcher)[1] as { view_hash: string }).view_hash).toBe(AFTER)
  })

  test('keeps the form and what was typed, and writes nothing, while the node takes no record', async () => {
    // Arrange: read again after a refusal, the leaf has no view hash: the
    // evidence it rests on is gone.
    const user = userEvent.setup()
    const fetcher = answers({ outcome: 'refused', message: 'the id `doubt` is taken' })
    const blocked = page(FIRST)
    find(blocked, 'leaf').view_hash = null
    find(blocked, 'leaf').review = {
      state: 'blocked',
      reasons: [{ cause: 'missing_evidence', target: 'mass-test' }],
      held_by: [],
    }
    render(<Harness pages={[page(FIRST), blocked]} />)
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    await user.type(screen.getByLabelText('Id of the defeater'), 'doubt')
    await user.type(screen.getByLabelText('Text'), 'again')

    // Act
    await user.click(screen.getByRole('button', { name: 'Write defeater' }))

    // Assert
    expect(
      await screen.findByText('fiat:leaf takes no decision now: no imported test evidence provides `mass-test`'),
    ).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Write defeater' })).toBeDisabled()
    expect(screen.getByLabelText('Text')).toHaveValue('again')
    expect(fetcher).toHaveBeenCalledTimes(1)
  })

  test('keeps a defeater being written from a hold when the hold goes meanwhile', async () => {
    // Arrange: the only hold on the leaf is released by someone else while
    // the form is open.
    const user = userEvent.setup()
    answers()
    render(<Harness pages={[page(FIRST, [hold('the ground is not given')]), page(FIRST)]} />)
    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))
    await user.click(screen.getByRole('button', { name: 'Turn into defeater' }))
    await user.type(screen.getByLabelText('Id of the defeater'), 'overreach')

    // Act: the window comes back, and the page read has no hold.
    window.dispatchEvent(new Event('focus'))
    await new Promise((settle) => setTimeout(settle, 20))

    // Assert: the form and the draft stay, on the same target.
    expect(screen.getByRole('group', { name: 'Turn into defeater' })).toBeInTheDocument()
    expect(screen.getByLabelText('Id of the defeater')).toHaveValue('overreach')
    expect(screen.getByTestId('where')).toHaveTextContent('/review/leaf')

    // Closed, the steps go on.
    await user.click(screen.getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.getByTestId('where')).toHaveTextContent('/review/doubt'))
  })

  test('a defeater of a node of the con side is an answer', () => {
    answers()
    const built = page(FIRST)
    render(
      <MemoryRouter initialEntries={['/review/doubt']}>
        <Routes>
          <Route
            path="/review/:id?"
            element={<ReviewSurface snapshot={built} nodes={viewOf(built).nodes} reviewer={reviewer} />}
          />
        </Routes>
      </MemoryRouter>,
    )

    expect(screen.getByRole('button', { name: 'Answer defeater' })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Raise defeater' })).not.toBeInTheDocument()
  })

  test.each(PAYLOADS)('shows %s as text in the preview and as the comment it starts from', async (_name, payload) => {
    const user = userEvent.setup()
    answers()
    render(<Harness pages={[page(FIRST, [hold(payload.replace('{$', '{'))])]} />)

    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))
    await user.click(screen.getByRole('button', { name: 'Turn into defeater' }))

    const preview = screen.getByRole('region', { name: 'Preview' })
    expectInert(preview)
    expectInert(screen.getByRole('region', { name: 'Writing a defeater' }).querySelector('.hold')!)
  })

  test.each(PAYLOADS)('shows %s as text in what a failed write says', async (_name, payload) => {
    const user = userEvent.setup()
    answers({ outcome: 'failed', message: payload, note: payload })
    render(<Harness pages={[page(FIRST)]} />)

    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    await user.type(screen.getByLabelText('Id of the defeater'), 'overreach')
    await user.type(screen.getByLabelText('Text'), 'more')
    await user.click(screen.getByRole('button', { name: 'Write defeater' }))

    const said = await screen.findByText((_, element) => element?.classList.contains('outcome__note') ?? false)
    expectInert(said.parentElement!)
  })
})
