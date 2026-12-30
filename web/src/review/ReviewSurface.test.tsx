import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useEffect, useMemo, useState } from 'react'
import { HashRouter, Route, Routes, useLocation } from 'react-router'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { FailingHold } from '../generated/FailingHold'
import type { HoldData } from '../generated/HoldData'
import type { NodeData } from '../generated/NodeData'
import type { Snapshot } from '../generated/Snapshot'
import type { StoredView } from '../generated/StoredView'
import { viewOf } from '../model/view'
import { defeater, edge, node, signed, snapshot, unsigned } from '../test/factory'
import { expectInert, PAYLOADS } from '../test/hostile'
import { ReviewSurface } from './ReviewSurface'

const reviewer = { approver: 'iwata', display_name: null, token: 'the-token', certificate: null }
const HASH = `sha256:${'0'.repeat(64)}`

/** A page: the root rests on a leaf and is argued against by a doubt. */
function basePage(): Snapshot {
  const page = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('leaf', { mode: 'fiat' }),
    node('doubt', { mode: 'fiat' }),
    edge('root', 'leaf'),
    defeater('root', 'doubt'),
  ])
  for (const each of page.nodes) {
    each.side = 'pro'
    each.situation = 'pro'
    each.holds = []
  }
  const doubt = find(page, 'doubt')
  doubt.side = 'con'
  doubt.situation = 'con_without_shape'
  doubt.status = { state: 'defeater_standing', reasons: [] }
  page.queue = { walk: ['leaf', 'doubt', 'root'], groups: [{ state: 'not_accepted', targets: ['leaf', 'doubt', 'root'] }] }
  return page
}

function find(page: Snapshot, id: string): NodeData {
  return page.nodes.find((candidate) => candidate.id === id)!
}

function stored(description: string): StoredView {
  return {
    kind: 'fiat',
    description,
    deadline: null,
    comments: {},
    supporters: [],
    defeaters: [],
    interface_hash: null,
    tags: [],
    items: [],
    references: [],
  }
}

function hold(id: string, approver: string, comment: string, overrides: Partial<HoldData> = {}): HoldData {
  return {
    id,
    by: unsigned(approver),
    comment,
    target: 'fiat:leaf',
    text: stored('the leaf as it was'),
    abstained: false,
    released: false,
    tags: [],
    without_target: false,
    same_as_now: false,
    remaining_holders: [],
    ...overrides,
  }
}

function failing(id: string, overrides: Partial<FailingHold> = {}): FailingHold {
  return {
    id,
    by: unsigned('sato'),
    target: 'objective:gone',
    comment: 'too strong',
    in_force_on: [],
    lost_at: [],
    side: 'pro',
    text: stored('the gone claim'),
    abstained: false,
    released: false,
    tags: [],
    without_target: true,
    destinations: ['leaf', 'root'],
    ...overrides,
  }
}

/** Where the router is, for a test to read. */
function Where() {
  const location = useLocation()
  return <p data-testid="where">{location.pathname}</p>
}

/** A reading of the page that fails: the page before it stays. */
const FAILS = 'fails'

/**
 * The surface over `pages`: each reload — asked for, or on the window coming
 * back into focus — moves on to the next, and stays on the last. A reading
 * that `FAILS` keeps the page before it and is counted.
 */
function Harness({ pages, recording }: { pages: ReadonlyArray<Snapshot | typeof FAILS>; recording: boolean }) {
  const [index, setIndex] = useState(0)
  useEffect(() => {
    const focused = () => setIndex((last) => last + 1)
    window.addEventListener('focus', focused)
    return () => window.removeEventListener('focus', focused)
  }, [])
  const read = pages.slice(0, Math.min(index, pages.length - 1) + 1)
  const page = read.filter((each): each is Snapshot => each !== FAILS).at(-1)!
  const failedReads = read.filter((each) => each === FAILS).length
  const nodes = useMemo(() => viewOf(page).nodes, [page])
  const surface = (
    <ReviewSurface
      snapshot={page}
      nodes={nodes}
      reviewer={recording ? reviewer : null}
      onReload={() => setIndex((last) => last + 1)}
      failedReads={failedReads}
    />
  )
  return (
    <HashRouter>
      <Where />
      <Routes>
        <Route path="/review/hold/:hold" element={surface} />
        <Route path="/review/:id?" element={surface} />
      </Routes>
    </HashRouter>
  )
}

function renderAt(path: string, pages: Snapshot | ReadonlyArray<Snapshot | typeof FAILS>, recording = true) {
  // The hash carries the route, as in the application: the surface opens a
  // target only at the address in force.
  window.history.replaceState(null, '', `#${path}`)
  render(<Harness pages={Array.isArray(pages) ? pages : [pages as Snapshot]} recording={recording} />)
}

function answer(body: unknown = { outcome: 'recorded' }) {
  const fetcher = vi.fn().mockImplementation(() => Promise.resolve(Response.json(body)))
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

/** Answers each request in turn with the next of `bodies`. */
function answers(...bodies: unknown[]) {
  const fetcher = vi.fn()
  for (const body of bodies) fetcher.mockImplementationOnce(() => Promise.resolve(Response.json(body)))
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

/** Holds every request until the test lets the answer through. */
function heldAnswer(body: unknown = { outcome: 'recorded' }) {
  let let_through: () => void = () => {}
  const fetcher = vi.fn(
    () =>
      new Promise<Response>((settle) => {
        let_through = () => settle(Response.json(body))
      }),
  )
  vi.stubGlobal('fetch', fetcher)
  return { fetcher, answer: () => let_through() }
}

const NEEDS_REASON = {
  outcome: 'refused',
  message: '`iwata` already has a record on `leaf` as it reads now: a further record must say why, a comment is required',
  comment_required: true,
}

function sentAll(fetcher: ReturnType<typeof vi.fn>): unknown[] {
  return fetcher.mock.calls.map((call) => JSON.parse((call as [string, RequestInit])[1].body as string) as unknown)
}

function where(): string {
  return screen.getByTestId('where').textContent ?? ''
}

afterEach(() => vi.unstubAllGlobals())

describe('the review of a project', () => {
  test.each([
    ['pro', ['Accept', 'Place hold', 'Abstain', 'Raise defeater']],
    ['con_without_shape', ['Place hold', 'Abstain', 'Answer defeater']],
    ['con_with_shape', ['Mark resolved', 'Not resolved', 'Abstain', 'Answer defeater']],
    ['pro_without_evidence', ['Place hold', 'Abstain', 'Raise defeater']],
    ['con_without_evidence', ['Place hold', 'Abstain', 'Dismiss', 'Answer defeater']],
  ] as const)('a node in the situation %s offers the words of that situation', (situation, offered) => {
    const page = basePage()
    find(page, 'leaf').situation = situation
    find(page, 'leaf').side = situation.startsWith('pro') ? 'pro' : 'con'
    renderAt('/review/leaf', page)

    const decision = screen.getByRole('group', { name: 'Decision' })
    expect(within(decision).getAllByRole('button').map((button) => button.textContent)).toEqual([
      ...offered,
      'Skip judgement',
      'Skip target',
    ])
  })

  test('the header names the side and the status by the words of a review', () => {
    const page = basePage()
    find(page, 'leaf').status = {
      state: 'blamed',
      reasons: [{ cause: 'on_hold', by: unsigned('sato'), comment: 'no', target: 'fiat:leaf' }],
    }
    renderAt('/review/doubt', page)
    const header = screen.getByRole('article').querySelector('header')!
    expect(header).toHaveTextContent('con')
    expect(header).toHaveTextContent('Defeater standing')

    // The root lists the leaf under `supporters:`, and the leaf on hold is named so.
    renderAt('/review/root', page)
    const lists = screen.getAllByRole('list', { name: 'supporters' })
    expect(lists.length).toBeGreaterThan(0)
    expect(within(lists[0]!).getByText('On hold')).toBeInTheDocument()
  })

  test('takes the judgement, then each hold, and records the accept once every hold is released', async () => {
    // Arrange: two holds of others on the leaf; the page after each release,
    // and the one read again before the accept.
    const user = userEvent.setup()
    const fetcher = answer()
    const first = basePage()
    find(first, 'leaf').holds = [
      hold('sha256:aa', 'sato', 'not given'),
      hold('sha256:bb', 'abe', 'too strong', { same_as_now: true }),
    ]
    const afterOne = basePage()
    find(afterOne, 'leaf').holds = [hold('sha256:bb', 'abe', 'too strong', { same_as_now: true })]
    const afterBoth = basePage()
    const readAgain = basePage()
    renderAt('/review/leaf', [first, afterOne, afterBoth, readAgain])

    // Act: step 1, Accept. Nothing is sent yet.
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    expect(fetcher).not.toHaveBeenCalled()

    // Steps 3 and 4: the first hold, with who, why and the text as it was.
    const firstHold = screen.getByRole('region', { name: 'A hold in force on the node' })
    expect(firstHold).toHaveTextContent('by ? sato in inka serve on fiat:leaf: not given')
    expect(firstHold).toHaveTextContent('the leaf as it was')
    expect(within(firstHold).getByRole('heading', { name: /Hold 1 of 2/ })).toHaveFocus()
    const release = within(firstHold).getByRole('button', { name: 'Release hold' })
    expect(release).toBeDisabled()
    await user.type(within(firstHold).getByLabelText('Comment'), 'it is given')
    await user.click(release)

    // The second hold: placed on the text the node has now, which is said
    // once; its heading has the keyboard, as the first's had.
    const second = await screen.findByText('by ? abe in inka serve on fiat:leaf: too strong')
    expect(screen.getByRole('heading', { name: /in force on fiat:leaf/ })).toHaveFocus()
    expect(screen.getByText('It was placed on the text the node has now, shown above.')).toBeInTheDocument()
    await user.type(screen.getByLabelText('Comment'), 'it is not')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))
    expect(second).not.toBeInTheDocument()

    // Step 5: the accept, on the view of step 1 and its side.
    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      { target: null, view_hash: null, decision: { label: 'release', hold: 'sha256:aa', comment: 'it is given' } },
      { target: null, view_hash: null, decision: { label: 'release', hold: 'sha256:bb', comment: 'it is not' } },
      { target: 'leaf', view_hash: HASH, side: 'pro', decision: { label: 'accept', comment: null } },
    ])
    // And the walk moves on, with nothing said of a judgement left behind.
    await waitFor(() => expect(where()).toBe('/review/doubt'))
    expect(screen.queryByText(/was not recorded/)).not.toBeInTheDocument()
  })

  test('asks for a reason when the accept after a release needs one, and sends it again with it', async () => {
    // Arrange: the release of a hold on the text the node has now is a
    // record of the reviewer's own on it, so the accept that follows must
    // say why, as `inka review` asks it to.
    const user = userEvent.setup()
    const needsReason = {
      outcome: 'refused',
      message: '`iwata` already has a record on `leaf` as it reads now: a further record must say why, a comment is required',
      comment_required: true,
    }
    const fetcher = vi.fn()
    for (const body of [{ outcome: 'recorded', records: ['sha256:rel'] }, needsReason, { outcome: 'recorded', records: ['sha256:acc'] }]) {
      fetcher.mockImplementationOnce(() => Promise.resolve(Response.json(body)))
    }
    vi.stubGlobal('fetch', fetcher)
    const first = basePage()
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given', { same_as_now: true })]
    const afterRelease = basePage()
    renderAt('/review/leaf', [first, afterRelease, structuredClone(afterRelease)])

    // Act
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.type(screen.getByLabelText('Comment'), 'it is given')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    // Assert: the refusal is shown, and the accept waits for its reason.
    const asked = await screen.findByRole('region', { name: 'A reason is needed' })
    expect(asked).toHaveTextContent('a further record must say why')
    expect(within(asked).getByRole('button', { name: 'Accept' })).toBeDisabled()
    await user.type(within(asked).getByLabelText('Comment'), 'checked with sato')
    await user.click(within(asked).getByRole('button', { name: 'Accept' }))

    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher).map((body) => (body as { decision: unknown }).decision)).toEqual([
      { label: 'release', hold: 'sha256:aa', comment: 'it is given' },
      { label: 'accept', comment: null },
      { label: 'accept', comment: 'checked with sato' },
    ])
  })

  test('records no accept while a hold is left in place, and says so', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    // The page read again is a new reading of the same project.
    renderAt('/review/leaf', [page, structuredClone(page)])

    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.click(screen.getByRole('button', { name: 'Skip hold' }))

    expect(await screen.findByText('no accept recorded: 1 hold remains on fiat:leaf')).toBeInTheDocument()
    expect(fetcher).not.toHaveBeenCalled()
  })

  test('keeps the comment of a judgement as a draft for the content on screen, until it is recorded', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded', records: ['sha256:hold'] })
    const page = basePage()
    page.project = 'p'
    renderAt('/review/leaf', page)
    await user.type(screen.getByLabelText('Comment'), 'the source is not cited')

    cleanup()
    renderAt('/review/leaf', page)
    expect(screen.getByLabelText('Comment')).toHaveValue('the source is not cited')

    // Not under another content of the target.
    cleanup()
    const reworded = basePage()
    reworded.project = 'p'
    find(reworded, 'leaf').view_hash = `sha256:${'1'.repeat(64)}`
    renderAt('/review/leaf', reworded)
    expect(screen.getByLabelText('Comment')).toHaveValue('')

    // Recorded, it is gone.
    cleanup()
    renderAt('/review/leaf', page)
    await user.click(screen.getByRole('button', { name: 'Place hold' }))
    expect(sentAll(fetcher)[0]).toMatchObject({ decision: { comment: 'the source is not cited' } })
    cleanup()
    renderAt('/review/leaf', page)
    expect(screen.getByLabelText('Comment')).toHaveValue('')
  })

  test('records no accept on a target that is gone by step 5, and says so', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    const gone = basePage()
    gone.nodes = gone.nodes.filter((candidate) => candidate.id !== 'leaf')
    renderAt('/review/leaf', [page, gone, structuredClone(gone)])

    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.type(screen.getByLabelText('Comment'), 'given')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    expect(await screen.findByText('no accept recorded: fiat:leaf is no longer in the argument')).toBeInTheDocument()
    expect(sentAll(fetcher)).toHaveLength(1)
  })

  test('a bind whose evidence is not there says so in its heading, and why', () => {
    const page = basePage()
    const leaf = find(page, 'leaf')
    leaf.mode = 'bind'
    leaf.situation = 'pro_without_evidence'
    leaf.without_evidence = { cause: 'missing_evidence', target: 't::shown' }
    renderAt('/review/leaf', page)

    const article = screen.getByRole('article')
    expect(article.querySelector('header')).toHaveTextContent('Evidence not there')
    expect(article).toHaveTextContent('no imported test evidence provides `t::shown`')
    expect(screen.queryByRole('button', { name: 'Accept' })).not.toBeInTheDocument()

    // A project that imports no test evidence is said to, in other words.
    leaf.without_evidence = { cause: 'no_evidence_configured', target: 't::shown' }
    renderAt('/review/leaf', page)
    const none = screen.getAllByRole('article').at(-1)!
    expect(none).toHaveTextContent('the project imports no test evidence: nothing provides `t::shown`')
    expect(none).not.toHaveTextContent('no imported test evidence provides')

    // A node whose evidence is there says nothing of it.
    renderAt('/review/root', basePage())
    expect(screen.getAllByRole('article').at(-1)!.querySelector('header')).not.toHaveTextContent('Evidence not there')
  })

  test('records a dismissal only with its reason', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded', records: ['sha256:new'] })
    const page = basePage()
    const doubt = find(page, 'doubt')
    doubt.mode = 'bind'
    doubt.situation = 'con_without_evidence'
    doubt.without_evidence = { cause: 'veriq_not_evaluated' }
    renderAt('/review/doubt', [page, basePage()])

    expect(screen.getByRole('button', { name: 'Dismiss' })).toBeDisabled()
    await user.type(screen.getByLabelText('Comment'), 'the unit was scrapped')
    await user.click(screen.getByRole('button', { name: 'Dismiss' }))

    await screen.findByText('Recorded dismiss of bind:doubt.')
    expect(sentAll(fetcher)).toEqual([
      {
        target: 'doubt',
        view_hash: HASH,
        side: 'con',
        decision: { label: 'dismiss', comment: 'the unit was scrapped' },
      },
    ])
  })

  /** {@link basePage} in a project whose phases from the current one on are `phases`. */
  function withPhases(phases: string[]): Snapshot {
    const page = basePage()
    page.deadlines = { offered: phases, passed: ['M0'], unnamable: [], ahead: phases }
    return page
  }

  test('in a project with phases an accept takes an until, none by default, and sends the phase chosen', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    renderAt('/review/leaf', [withPhases(['M1', 'M2']), withPhases(['M1', 'M2'])])

    // The phases from the current one on, and none first, which is chosen.
    const until = screen.getByLabelText('Until (optional)')
    expect(within(until).getAllByRole('option').map((option) => option.textContent)).toEqual(['no until', 'M1', 'M2'])
    expect(until).toHaveValue('')
    expect(
      screen.getByText('An accept given until a phase no longer counts once the project is past that phase.'),
    ).toBeInTheDocument()

    await user.selectOptions(until, 'M2')
    await user.click(screen.getByRole('button', { name: 'Accept' }))

    await screen.findByText('Recorded accept of fiat:leaf until M2.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'leaf', view_hash: HASH, side: 'pro', decision: { label: 'accept', comment: null, until: 'M2' } },
    ])
  })

  test('an accept recorded with no until chosen sends none', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    renderAt('/review/leaf', [withPhases(['M1']), withPhases(['M1'])])

    await user.click(screen.getByRole('button', { name: 'Accept' }))

    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'leaf', view_hash: HASH, side: 'pro', decision: { label: 'accept', comment: null } },
    ])
  })

  test('an accept that waits for a hold says the until it was given, and is sent with it', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const first = withPhases(['M1'])
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    renderAt('/review/leaf', [first, withPhases(['M1']), withPhases(['M1'])])

    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M1')
    await user.click(screen.getByRole('button', { name: 'Accept' }))

    const held = screen.getByRole('region', { name: 'A hold in force on the node' })
    expect(held).toHaveTextContent('Your accept until M1 is recorded once every hold on the node is released.')
    await user.type(within(held).getByLabelText('Comment'), 'it is given')
    await user.click(within(held).getByRole('button', { name: 'Release hold' }))

    await screen.findByText('Recorded accept of fiat:leaf until M1.')
    expect(sentAll(fetcher).at(-1)).toEqual({
      target: 'leaf',
      view_hash: HASH,
      side: 'pro',
      decision: { label: 'accept', comment: null, until: 'M1' },
    })
  })

  test('an until chosen that a refresh of the same node no longer offers is not sent, and does not come back', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    // The page read again offers M1 alone, and the one after it both again.
    renderAt('/review/leaf', [withPhases(['M1', 'M2']), withPhases(['M1']), withPhases(['M1', 'M2']), withPhases(['M1', 'M2'])])

    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M2')
    act(() => void window.dispatchEvent(new Event('focus')))

    // The phase is gone from the list, and nothing is chosen.
    const until = screen.getByLabelText('Until (optional)')
    expect(within(until).getAllByRole('option').map((option) => option.textContent)).toEqual(['no until', 'M1'])
    expect(until).toHaveValue('')

    // The phase is offered again: the choice made before is not.
    act(() => void window.dispatchEvent(new Event('focus')))
    expect(screen.getByLabelText('Until (optional)')).toHaveValue('')

    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'leaf', view_hash: HASH, side: 'pro', decision: { label: 'accept', comment: null } },
    ])
  })

  test('an until chosen is not sent with a dismissal once a refresh of the same node offers no phase', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded', records: ['sha256:new'] })
    const unevidenced = (page: Snapshot) => {
      const doubt = find(page, 'doubt')
      doubt.mode = 'bind'
      doubt.situation = 'con_without_evidence'
      doubt.without_evidence = { cause: 'veriq_not_evaluated' }
      return page
    }
    renderAt('/review/doubt', [unevidenced(withPhases(['M1'])), unevidenced(basePage()), unevidenced(basePage())])

    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M1')
    act(() => void window.dispatchEvent(new Event('focus')))
    expect(screen.queryByLabelText('Until (optional)')).not.toBeInTheDocument()

    await user.type(screen.getByLabelText('Comment'), 'the unit was scrapped')
    await user.click(screen.getByRole('button', { name: 'Dismiss' }))

    await screen.findByText('Recorded dismiss of bind:doubt.')
    expect(sentAll(fetcher).map((sent) => (sent as { decision: unknown }).decision)).toEqual([
      { label: 'dismiss', comment: 'the unit was scrapped' },
    ])
  })

  test('an accept that waits with an until the project no longer offers is dropped, which is said, and asked again', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const first = withPhases(['M1'])
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    // After the release the project is past M1: only M2 is offered.
    renderAt('/review/leaf', [first, withPhases(['M2']), withPhases(['M2'])])

    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M1')
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    const held = screen.getByRole('region', { name: 'A hold in force on the node' })
    await user.type(within(held).getByLabelText('Comment'), 'it is given')
    await user.click(within(held).getByRole('button', { name: 'Release hold' }))

    // Neither recorded without the phase chosen nor sent to be refused.
    await screen.findByText(
      'no accept recorded: it was given until M1, which is no longer a phase a record of this project can be given until',
    )
    expect(sentAll(fetcher)).toEqual([
      { target: null, view_hash: null, decision: { label: 'release', hold: 'sha256:aa', comment: 'it is given' } },
    ])
    // The reviewer stays on the target, and judges again on the phases there are.
    expect(where()).toBe('/review/leaf')
    expect(await screen.findByRole('button', { name: 'Accept' })).toBeInTheDocument()
    const until = screen.getByLabelText('Until (optional)')
    expect(within(until).getAllByRole('option').map((option) => option.textContent)).toEqual(['no until', 'M2'])
    expect(until).toHaveValue('')
    expect(screen.queryByText(/was not recorded/)).not.toBeInTheDocument()
  })

  test('a resolved takes an until as an accept does', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = withPhases(['M1'])
    find(page, 'doubt').situation = 'con_with_shape'
    renderAt('/review/doubt', [page, withPhases(['M1'])])

    expect(
      screen.getByText('A resolved given until a phase no longer counts once the project is past that phase.'),
    ).toBeInTheDocument()
    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M1')
    await user.click(screen.getByRole('button', { name: 'Mark resolved' }))

    await screen.findByText('Recorded resolved of fiat:doubt until M1.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'doubt', view_hash: HASH, side: 'con', decision: { label: 'resolved', comment: null, until: 'M1' } },
    ])
  })

  test('a dismissal takes an until, and a hold placed from the same step does not', async () => {
    const user = userEvent.setup()
    const fetcher = answer({ outcome: 'recorded', records: ['sha256:new'] })
    const page = withPhases(['M1'])
    const doubt = find(page, 'doubt')
    doubt.mode = 'bind'
    doubt.situation = 'con_without_evidence'
    doubt.without_evidence = { cause: 'veriq_not_evaluated' }
    renderAt('/review/doubt', [page, page])

    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M1')
    await user.type(screen.getByLabelText('Comment'), 'the unit was scrapped')
    await user.click(screen.getByRole('button', { name: 'Dismiss' }))
    await screen.findByText('Recorded dismiss of bind:doubt until M1.')

    cleanup()
    renderAt('/review/doubt', [page, page])
    await user.selectOptions(screen.getByLabelText('Until (optional)'), 'M1')
    await user.type(screen.getByLabelText('Comment'), 'it stands')
    await user.click(screen.getByRole('button', { name: 'Place hold' }))
    await screen.findByText('Recorded place hold of bind:doubt.')

    expect(sentAll(fetcher).map((sent) => (sent as { decision: unknown }).decision)).toEqual([
      { label: 'dismiss', comment: 'the unit was scrapped', until: 'M1' },
      { label: 'hold', comment: 'it stands' },
    ])
  })

  test('no until is offered without phases, on a node that takes nothing that agrees to it, or by an earlier core', () => {
    // A project without phases.
    renderAt('/review/leaf', basePage())
    expect(screen.getByRole('button', { name: 'Accept' })).toBeInTheDocument()
    expect(screen.queryByLabelText('Until (optional)')).not.toBeInTheDocument()
    cleanup()

    // A counterclaim that lists nothing takes a hold and an abstain only.
    renderAt('/review/doubt', withPhases(['M1']))
    expect(screen.getByRole('button', { name: 'Place hold' })).toBeInTheDocument()
    expect(screen.queryByLabelText('Until (optional)')).not.toBeInTheDocument()
    cleanup()

    // A page computed by a core that knows no `until` of a record: it
    // would record the judgement without it.
    const earlier = withPhases(['M1'])
    delete (earlier.deadlines as { ahead?: string[] }).ahead
    renderAt('/review/leaf', earlier)
    expect(screen.getByRole('button', { name: 'Accept' })).toBeInTheDocument()
    expect(screen.queryByLabelText('Until (optional)')).not.toBeInTheDocument()
  })

  test("shows the until of the reviewer's own judgement", () => {
    const page = withPhases(['M1', 'M2'])
    find(page, 'leaf').own = { label: 'accept', comment: 'fine for now', until: 'M2' }
    renderAt('/review/leaf', page)

    expect(screen.getByText('your judgement: accept until M2 — fine for now')).toBeInTheDocument()
  })

  test('a hold placed on a bind whose evidence was not there shows the reference its text was hashed with', () => {
    const page = basePage()
    page.failing_holds = [
      failing('sha256:held', {
        target: 'bind:gone',
        text: { ...stored('a test shows it'), kind: 'bind', evidence: { kind: 'test', reference: 't::shown' } },
      }),
    ]
    renderAt('/review/hold/sha256:held', page)

    expect(screen.getByText('test: "t::shown" (evidence not there)')).toBeInTheDocument()
  })

  test('records a hold at once, with its reason, and leaves out the hold just placed', async () => {
    const user = userEvent.setup()
    // The server names the record it wrote.
    const fetcher = answer({ outcome: 'recorded', records: ['sha256:new'] })
    const before = basePage()
    const after = basePage()
    // The page read after the record has the reviewer's own new hold.
    find(after, 'leaf').holds = [hold('sha256:new', 'iwata', 'not shown')]
    renderAt('/review/leaf', [before, after])

    expect(screen.getByRole('button', { name: 'Place hold' })).toBeDisabled()
    await user.type(screen.getByLabelText('Comment'), 'not shown')
    await user.click(screen.getByRole('button', { name: 'Place hold' }))

    await screen.findByText('Recorded place hold of fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'leaf', view_hash: HASH, side: 'pro', decision: { label: 'hold', comment: 'not shown' } },
    ])
    expect(screen.queryByRole('region', { name: 'A hold in force on the node' })).not.toBeInTheDocument()
    await waitFor(() => expect(where()).toBe('/review/doubt'))
  })

  test('an abstain on a hold is recorded about the hold, and names no node', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    renderAt('/review/leaf', page)

    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))
    await user.click(screen.getByRole('button', { name: 'Abstain' }))

    await screen.findByText('Recorded abstain on sha256:aa (on fiat:leaf).')
    expect(sentAll(fetcher)).toEqual([
      { target: null, view_hash: null, decision: { label: 'abstain', hold: 'sha256:aa', comment: null } },
    ])
  })

  test('a target the reviewer has judged offers Change decision, which asks for the reason', async () => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    find(page, 'leaf').own = { label: 'accept', comment: 'fine' }
    renderAt('/review/leaf', page)

    expect(screen.getByText('your judgement: accept — fine')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Accept' })).not.toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Change decision' }))

    for (const name of ['Accept', 'Place hold', 'Abstain']) {
      expect(screen.getByRole('button', { name })).toBeDisabled()
    }
    await user.type(screen.getByLabelText('Comment'), 'on second thought')
    expect(screen.getByRole('button', { name: 'Abstain' })).toBeEnabled()
  })

  test('says before and after a release what is left on a defeater that stands', async () => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    // Who holds it, and who would were one hold released, as the core says.
    find(page, 'doubt').holds = [
      hold('sha256:aa', 'sato', 'raised', { target: 'fiat:doubt', remaining_holders: [unsigned('abe')] }),
      hold('sha256:bb', 'abe', 'raised too', { target: 'fiat:doubt', remaining_holders: [unsigned('sato')] }),
    ]
    find(page, 'doubt').holders = [unsigned('sato'), unsigned('abe')]
    const after = basePage()
    find(after, 'doubt').holds = [hold('sha256:bb', 'abe', 'raised too', { target: 'fiat:doubt' })]
    find(after, 'doubt').holders = [unsigned('abe')]

    const none = basePage()
    renderAt('/review/doubt', [page, after, none])

    expect(screen.getByText(/2 holds remain on fiat:doubt: by \? sato in inka serve, \? abe in inka serve/)).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))
    expect(screen.getByText('released, 1 hold would remain on fiat:doubt: by ? abe in inka serve')).toBeInTheDocument()
    await user.type(screen.getByLabelText('Comment'), 'answered')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    // After the first release, abe's hold remains, and the page read after
    // it says so.
    const held = await screen.findByRole('region', { name: 'A hold in force on the node' })
    expect(held).toHaveTextContent('by ? abe in inka serve on fiat:doubt: raised too')
    const outcome = await screen.findByRole('status')
    await waitFor(() => expect(outcome).toHaveTextContent('1 hold remains on fiat:doubt: by ? abe in inka serve'))

    // After the last, none remains, which is said and stays said as the walk moves on.
    await user.type(within(held).getByLabelText('Comment'), 'answered too')
    await user.click(within(held).getByRole('button', { name: 'Release hold' }))
    await waitFor(() => expect(where()).toBe('/review/root'))
    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent('no hold remains on fiat:doubt: it can be removed'),
    )
  })

  test('says what a release would leave without counting a hold already released on this visit', async () => {
    // Arrange: the page in hand still lists the hold just released.
    const user = userEvent.setup()
    answer()
    const page = basePage()
    find(page, 'doubt').holds = [
      hold('sha256:aa', 'sato', 'raised', { target: 'fiat:doubt' }),
      hold('sha256:bb', 'abe', 'raised too', { target: 'fiat:doubt' }),
    ]
    renderAt('/review/doubt', page)
    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))

    // Act
    await user.type(screen.getByLabelText('Comment'), 'answered')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    // Assert
    await screen.findByText('by ? abe in inka serve on fiat:doubt: raised too')
    expect(screen.getByText('released, no hold would remain on fiat:doubt: it could be removed')).toBeInTheDocument()
  })

  test('a hold whose release on this visit did not end it still counts in what a later release would leave', async () => {
    // Arrange: the release of sato's hold does not meet a `release` rule,
    // and the page read after it lists the hold as released and in force.
    const user = userEvent.setup()
    answer()
    const page = basePage()
    find(page, 'doubt').holds = [
      hold('sha256:aa', 'sato', 'raised', { target: 'fiat:doubt' }),
      hold('sha256:bb', 'abe', 'raised too', { target: 'fiat:doubt' }),
    ]
    const after = basePage()
    find(after, 'doubt').holds = [
      hold('sha256:aa', 'sato', 'raised', { target: 'fiat:doubt', released: true, unmet: ['release *'] }),
      hold('sha256:bb', 'abe', 'raised too', { target: 'fiat:doubt', remaining_holders: [unsigned('sato')] }),
    ]
    renderAt('/review/doubt', [page, after])
    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))

    // Act
    await user.type(screen.getByLabelText('Comment'), 'answered')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    // Assert: abe's hold is asked about, and sato's would remain after it.
    await screen.findByText('by ? abe in inka serve on fiat:doubt: raised too')
    expect(
      await screen.findByText('released, 1 hold would remain on fiat:doubt: by ? sato in inka serve'),
    ).toBeInTheDocument()
    expect(screen.queryByText(/no hold would remain/)).not.toBeInTheDocument()
  })

  test('a judgement left waiting is dropped when the target is left, and that is said', async () => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    renderAt('/review/leaf', page)

    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('doubt'))

    expect(
      await screen.findByText(
        'The accept of fiat:leaf was not recorded: the target was left before every hold on it was dealt with.',
      ),
    ).toBeInTheDocument()
  })

  test('starts with a hold that fails the overall result, and goes on to the queue after an abstain', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff')]
    const after = basePage()
    after.failing_holds = [failing('sha256:ff', { abstained: true })]
    renderAt('/review', [page, after])

    expect(where()).toBe('/review/hold/sha256%3Aff')
    const screenOfIt = screen.getByRole('region', { name: 'Hold without a target' })
    expect(screenOfIt).toHaveTextContent('by ? sato in inka serve on objective:gone: too strong')
    expect(screenOfIt).toHaveTextContent('the gone claim')
    const offered = within(screenOfIt).getByRole('group', { name: 'Decision' })
    expect(within(offered).getAllByRole('button').map((button) => button.textContent)).toEqual([
      'Release hold',
      'Abstain',
      'Reattach hold',
      'Skip',
    ])

    await user.click(within(screenOfIt).getByRole('button', { name: 'Abstain' }))

    await screen.findByText('Recorded abstain on sha256:ff.')
    expect(sentAll(fetcher)).toEqual([
      { target: null, view_hash: null, decision: { label: 'abstain', hold: 'sha256:ff', comment: null } },
    ])
    await waitFor(() => expect(where()).toBe('/review/leaf'))
    // The hold is still listed, as one the reviewer abstained on.
    const listed = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
    expect(listed).toHaveTextContent('(you abstained on it)')
  })

  test('reattaches a hold only to a node the page offers for it', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { destinations: ['leaf'] })]
    renderAt('/review/hold/sha256%3Aff', page)

    await user.click(screen.getByRole('button', { name: 'Reattach hold' }))
    const offered = screen.getByRole('list', { name: 'Nodes it can be reattached to' })
    expect(within(offered).getAllByRole('radio')).toHaveLength(1)
    // The row of this step is the one a narrow screen keeps at the bottom edge.
    const rows = document.querySelectorAll('.decision__actions--step')
    expect(rows).toHaveLength(1)
    expect(rows[0]).toHaveTextContent('Back')
    expect(rows[0]).not.toContainElement(offered)
    await user.click(within(offered).getByRole('radio'))
    await user.click(screen.getByRole('button', { name: 'Reattach hold to fiat:leaf' }))

    await screen.findByText('Recorded reattach of sha256:ff to fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'leaf', view_hash: HASH, side: 'pro', decision: { label: 'reattach', hold: 'sha256:ff', comment: null } },
    ])
  })

  test("a hold of the reviewer's own placed before is taken up like any other", async () => {
    const user = userEvent.setup()
    answer({ outcome: 'recorded', records: ['sha256:new'] })
    const before = basePage()
    find(before, 'leaf').holds = [hold('sha256:old', 'iwata', 'placed last week')]
    const after = basePage()
    find(after, 'leaf').holds = [
      hold('sha256:old', 'iwata', 'placed last week'),
      hold('sha256:new', 'iwata', 'not shown'),
    ]
    renderAt('/review/leaf', [before, after])

    await user.type(screen.getByLabelText('Comment'), 'not shown')
    await user.click(screen.getByRole('button', { name: 'Place hold' }))

    const held = await screen.findByRole('region', { name: 'A hold in force on the node' })
    expect(held).toHaveTextContent('by ? iwata in inka serve on fiat:leaf: placed last week')
    expect(held).not.toHaveTextContent('not shown')
  })

  test('goes on to the queue after a release that does not end a failing hold, which stays listed', async () => {
    const user = userEvent.setup()
    const fetcher = answer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff')]
    // The release is recorded and does not meet the `release` rule on the
    // hold: the hold still fails the overall result.
    const after = basePage()
    after.failing_holds = [failing('sha256:ff', { released: true, unmet: ['release *'] })]
    renderAt('/review', [page, after])
    expect(where()).toBe('/review/hold/sha256%3Aff')

    await user.type(screen.getByLabelText('Comment'), 'no longer an objection')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    await waitFor(() =>
      expect(sentAll(fetcher)).toEqual([
        {
          target: null,
          view_hash: null,
          decision: { label: 'release', hold: 'sha256:ff', comment: 'no longer an objection' },
        },
      ]),
    )
    // The reviewer is not asked about it again: the walk goes on.
    await waitFor(() => expect(where()).toBe('/review/leaf'))
    // The hold is still listed, as one the reviewer released.
    const listed = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
    expect(listed).toHaveTextContent('sha256:ff')
    expect(listed).toHaveTextContent('(you released it: it stays in force)')
  })

  test('a failing hold the reviewer released without ending it is not asked about on a later page read', () => {
    const page = basePage()
    page.failing_holds = [
      failing('sha256:ff', { released: true, unmet: ['release *'] }),
      failing('sha256:gg', { comment: 'too weak' }),
    ]
    renderAt('/review', page)

    // The walk starts with the hold that is still to be dealt with.
    expect(where()).toBe('/review/hold/sha256%3Agg')
    // Both are listed for information.
    const listed = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
    expect(listed).toHaveTextContent('sha256:ff')
    expect(listed).toHaveTextContent('sha256:gg')
  })

  test('goes on to the hold after the one shown when a page read between them says it was released', async () => {
    // Arrange: three holds fail the overall result. The reviewer skips the
    // first; while the second is on screen, a page read on the window coming
    // back says they released it elsewhere, without ending it.
    const user = userEvent.setup()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff'), failing('sha256:gg'), failing('sha256:hh')]
    const refreshed = basePage()
    refreshed.failing_holds = [
      failing('sha256:ff'),
      failing('sha256:gg', { released: true, unmet: ['release *'] }),
      failing('sha256:hh'),
    ]
    renderAt('/review', [page, refreshed])
    await user.click(screen.getByRole('button', { name: 'Skip' }))
    expect(where()).toBe('/review/hold/sha256%3Agg')
    act(() => {
      window.dispatchEvent(new Event('focus'))
    })
    expect(
      await screen.findByText('You released it, and it stays in force: it stays listed while it stands.'),
    ).toBeInTheDocument()

    // Act
    await user.click(screen.getByRole('button', { name: 'Skip' }))

    // Assert: the walk goes on to the third, not back to the first.
    expect(where()).toBe('/review/hold/sha256%3Ahh')
  })

  test('a hold the reviewer released without ending it, opened, still takes its operations and says so', () => {
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { released: true, unmet: ['release *'] })]
    renderAt('/review/hold/sha256%3Aff', page)

    expect(
      screen.getByText('You released it, and it stays in force: it stays listed while it stands.'),
    ).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Release hold' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Reattach hold' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Abstain' })).toBeInTheDocument()
  })

  test('a comment typed for a release goes with the hold to a reattachment, and back', async () => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff')]
    renderAt('/review/hold/sha256%3Aff', page)

    await user.type(screen.getByLabelText('Comment'), 'it belongs on the leaf')
    await user.click(screen.getByRole('button', { name: 'Reattach hold' }))
    expect(screen.getByLabelText('Comment')).toHaveValue('it belongs on the leaf')
    await user.type(screen.getByLabelText('Comment'), ' after all')
    await user.click(screen.getByRole('button', { name: 'Back' }))
    expect(screen.getByLabelText('Comment')).toHaveValue('it belongs on the leaf after all')
  })

  test('says under a hold that fails the overall result each release of it the policy leaves out', () => {
    const page = basePage()
    page.failing_holds = [failing('sha256:ff')]
    page.left_out = [
      {
        id: 'sha256:01',
        label: 'release',
        by: unsigned('dave'),
        target: 'objective:gone',
        hold: 'sha256:ff',
        rules: [{ rule: 'release *', filters: ['signed'] }],
      },
    ]
    renderAt('/review/hold/sha256%3Aff', page)

    const listed = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
    expect(listed).toHaveTextContent(
      'release by ? dave in inka serve of hold sha256:ff: left out by the rule `release *` of the policy: not signed',
    )
  })

  test('leaves a release left out of a failing hold still in force on a node to the panel of that node', () => {
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { in_force_on: ['leaf'], lost_at: ['gone'] })]
    page.left_out = [
      {
        id: 'sha256:01',
        label: 'release',
        by: unsigned('dave'),
        target: 'fiat:leaf',
        hold: 'sha256:ff',
        rules: [{ rule: 'release *', filters: ['signed'] }],
      },
    ]
    renderAt('/review/hold/sha256%3Aff', page)

    const listed = screen.getByRole('alert', { name: 'Holds that fail the overall result' })
    expect(listed).not.toHaveTextContent('left out by the rule')
  })

  test('a hold the reviewer abstained on, opened, still takes its operations and says so', () => {
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { abstained: true })]
    renderAt('/review/hold/sha256%3Aff', page)

    expect(screen.getByText('You abstained on it: it stays listed while it stands.')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Release hold' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Reattach hold' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Abstain' })).toBeInTheDocument()
  })

  test('opens the first target at its own address, and keeps it while a page read meanwhile drops it from the walk', async () => {
    // Arrange: the leaf leaves the walk once its hold is released.
    const user = userEvent.setup()
    const fetcher = answer()
    const first = basePage()
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    const afterRelease = basePage()
    afterRelease.queue = { walk: ['doubt', 'root'], groups: [{ state: 'not_accepted', targets: ['doubt', 'root'] }] }
    renderAt('/review', [first, afterRelease, structuredClone(afterRelease)])
    await waitFor(() => expect(where()).toBe('/review/leaf'))

    // Act
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.type(screen.getByLabelText('Comment'), 'given')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    // Assert: the accept is the leaf's, as judged.
    await screen.findByText('Recorded accept of fiat:leaf.')
    expect(sentAll(fetcher).at(-1)).toEqual({
      target: 'leaf',
      view_hash: HASH,
      side: 'pro',
      decision: { label: 'accept', comment: null },
    })
  })

  test.each([
    ['the reason is not given', NEEDS_REASON, true],
    ['the request fails', { outcome: 'failed', message: 'the disk is full' }, false],
  ])('offers the judgement again when the accept is not recorded because %s', async (_why, refusal, asksForReason) => {
    // Arrange
    const user = userEvent.setup()
    const fetcher = answers({ outcome: 'recorded' }, refusal)
    const first = basePage()
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    const afterRelease = basePage()
    renderAt('/review/leaf', [first, afterRelease, structuredClone(afterRelease)])

    // Act
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.type(screen.getByLabelText('Comment'), 'given')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))
    if (asksForReason) {
      const asked = await screen.findByRole('region', { name: 'A reason is needed' })
      await user.click(within(asked).getByRole('button', { name: 'Record nothing' }))
    }

    // Assert: what was said stays, the judgement is offered again, and
    // nothing is sent again or moved on from.
    await screen.findByText(`Nothing was recorded: ${refusal.message}`)
    const judgement = await screen.findByRole('region', { name: 'Judgement' })
    expect(within(judgement).getByRole('button', { name: 'Accept' })).toBeEnabled()
    expect(screen.queryByText(/Reading the project again/)).not.toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent(`Nothing was recorded: ${refusal.message}`)
    expect(fetcher).toHaveBeenCalledTimes(2)
    expect(where()).toBe('/review/leaf')
  })

  test('moves nobody on when a write finishes after its target was left', async () => {
    // Arrange: the accept is sent once the page is read again, and its
    // answer held back.
    const user = userEvent.setup()
    const { fetcher, answer: letThrough } = heldAnswer()
    const page = basePage()
    renderAt('/review/leaf', [page, structuredClone(page)])
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(1))

    // Act: the reviewer opens another target, then the answer comes.
    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('root'))
    await waitFor(() => expect(where()).toBe('/review/root'))
    letThrough()

    // Assert: it is said, and the reviewer stays where they went.
    await screen.findByText('Recorded accept of fiat:leaf.')
    // A move on would be made with the answer; time is given for one to land.
    await new Promise((settle) => setTimeout(settle, 50))
    expect(where()).toBe('/review/root')
  })

  test('moves nobody on when a write about a hold finishes after its screen was left', async () => {
    const user = userEvent.setup()
    const { answer: letThrough } = heldAnswer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff')]
    renderAt('/review/hold/sha256%3Aff', page)
    await user.click(screen.getByRole('button', { name: 'Abstain' }))

    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('root'))
    await waitFor(() => expect(where()).toBe('/review/root'))
    letThrough()

    await screen.findByText('Recorded abstain on sha256:ff.')
    // A move on would be made with the answer; time is given for one to land.
    await new Promise((settle) => setTimeout(settle, 50))
    expect(where()).toBe('/review/root')
  })

  test('goes through the holds that fail the overall result in order, and on to the first target', async () => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff'), failing('sha256:gg', { comment: 'too weak' })]
    renderAt('/review', page)
    await waitFor(() => expect(where()).toBe('/review/hold/sha256%3Aff'))

    await user.click(screen.getByRole('button', { name: 'Skip' }))
    await waitFor(() => expect(where()).toBe('/review/hold/sha256%3Agg'))
    await user.click(screen.getByRole('button', { name: 'Skip' }))

    await waitFor(() => expect(where()).toBe('/review/leaf'))
    // Both are still listed.
    expect(screen.getByRole('alert', { name: 'Holds that fail the overall result' })).toHaveTextContent('2 holds fail')
  })

  test('asks for the reason an abstain on a hold of the reviewer\'s own needs, and sends it again with it', async () => {
    // Arrange
    const user = userEvent.setup()
    const fetcher = answers(NEEDS_REASON, { outcome: 'recorded' })
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { by: unsigned('iwata') })]
    renderAt('/review/hold/sha256%3Aff', page)

    // Act
    await user.click(screen.getByRole('button', { name: 'Abstain' }))
    const asked = await screen.findByRole('region', { name: 'A reason is needed' })
    expect(within(asked).getByRole('heading', { name: 'A reason is needed' })).toHaveFocus()
    await user.type(within(asked).getByLabelText('Comment'), 'it is mine')
    await user.click(within(asked).getByRole('button', { name: 'Abstain' }))

    // Assert
    await screen.findByText('Recorded abstain on sha256:ff.')
    expect(sentAll(fetcher)).toEqual([
      { target: null, view_hash: null, decision: { label: 'abstain', hold: 'sha256:ff', comment: null } },
      { target: null, view_hash: null, decision: { label: 'abstain', hold: 'sha256:ff', comment: 'it is mine' } },
    ])
  })

  test('holds the prompt of the reason, and offers nothing else, until the abstain sent again with it is answered', async () => {
    // Arrange: the abstain needs a reason; the one sent with it is held back.
    const user = userEvent.setup()
    let letThrough: () => void = () => {}
    const fetcher = vi
      .fn()
      .mockImplementationOnce(() => Promise.resolve(Response.json(NEEDS_REASON)))
      .mockImplementationOnce(
        () =>
          new Promise<Response>((settle) => {
            letThrough = () => settle(Response.json({ outcome: 'recorded' }))
          }),
      )
    vi.stubGlobal('fetch', fetcher)
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { by: unsigned('iwata') })]
    renderAt('/review/hold/sha256%3Aff', page)
    await user.click(screen.getByRole('button', { name: 'Abstain' }))
    const asked = await screen.findByRole('region', { name: 'A reason is needed' })
    await user.type(within(asked).getByLabelText('Comment'), 'it is mine')

    // Act
    await user.click(within(asked).getByRole('button', { name: 'Abstain' }))

    // Assert: while the answer is awaited, the prompt stays with its
    // controls held, and no other operation on the hold is offered.
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2))
    expect(screen.getByRole('region', { name: 'A reason is needed' })).toBeInTheDocument()
    for (const button of within(asked).getAllByRole('button')) expect(button).toBeDisabled()
    expect(screen.queryByRole('button', { name: 'Release hold' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Reattach hold' })).not.toBeInTheDocument()
    letThrough()
    await screen.findByText('Recorded abstain on sha256:ff.')
    expect(fetcher).toHaveBeenCalledTimes(2)
  })

  test('records nothing more about a hold when the reason asked for is not given', async () => {
    const user = userEvent.setup()
    const fetcher = answers(NEEDS_REASON)
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { by: unsigned('iwata') })]
    renderAt('/review/hold/sha256%3Aff', page)

    await user.click(screen.getByRole('button', { name: 'Abstain' }))
    await user.click(await screen.findByRole('button', { name: 'Record nothing' }))

    expect(await screen.findByRole('group', { name: 'Decision' })).toBeInTheDocument()
    expect(screen.getByText(/Nothing was recorded: .*a further record must say why/)).toBeInTheDocument()
    expect(fetcher).toHaveBeenCalledTimes(1)
    expect(where()).toBe('/review/hold/sha256%3Aff')
  })

  test('reattaches a hold on the node as it read when chosen, and asks for a new choice once it reads otherwise', async () => {
    // Arrange: the leaf is edited while the window is elsewhere; later it is
    // no longer offered.
    const user = userEvent.setup()
    const fetcher = answer()
    const EDITED = `sha256:${'1'.repeat(64)}`
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { destinations: ['leaf', 'root'] })]
    const edited = structuredClone(page)
    find(edited, 'leaf').view_hash = EDITED
    renderAt('/review/hold/sha256%3Aff', [page, edited])
    await user.click(screen.getByRole('button', { name: 'Reattach hold' }))
    const offered = () => screen.getByRole('list', { name: 'Nodes it can be reattached to' })
    await user.click(within(offered()).getByRole('radio', { name: /fiat:leaf/ }))

    // A search that hides the choice does not undo it.
    await user.type(screen.getByLabelText('Find a node by id or description'), 'root')
    expect(screen.getByRole('button', { name: 'Reattach hold to fiat:leaf' })).toBeEnabled()
    await user.clear(screen.getByLabelText('Find a node by id or description'))

    // Act: the page is read again, with the leaf edited.
    window.dispatchEvent(new Event('focus'))

    // Assert: the choice is to be made again, which is said, and is then
    // recorded on the leaf as it reads now.
    await waitFor(() => expect(screen.getByRole('button', { name: 'Reattach hold' })).toBeDisabled())
    expect(within(offered()).getByRole('radio', { name: /fiat:leaf/ })).not.toBeChecked()
    const said = 'fiat:leaf reads differently now, or is no longer offered: choose again.'
    expect(screen.getByText(said)).toBeInTheDocument()
    await user.click(within(offered()).getByRole('radio', { name: /fiat:leaf/ }))
    expect(screen.queryByText(said)).not.toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Reattach hold to fiat:leaf' }))
    await screen.findByText('Recorded reattach of sha256:ff to fiat:leaf.')
    expect(sentAll(fetcher)).toEqual([
      { target: 'leaf', view_hash: EDITED, side: 'pro', decision: { label: 'reattach', hold: 'sha256:ff', comment: null } },
    ])
  })

  test('drops the choice of a node to reattach to once the node is no longer offered', async () => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { destinations: ['leaf', 'root'] })]
    const moved = structuredClone(page)
    moved.failing_holds = [failing('sha256:ff', { destinations: ['root'] })]
    find(moved, 'leaf').side = 'con'
    renderAt('/review/hold/sha256%3Aff', [page, moved])
    await user.click(screen.getByRole('button', { name: 'Reattach hold' }))
    await user.click(screen.getByRole('radio', { name: /fiat:leaf/ }))
    expect(screen.getByRole('button', { name: 'Reattach hold to fiat:leaf' })).toBeEnabled()

    window.dispatchEvent(new Event('focus'))

    await waitFor(() => expect(screen.getByRole('button', { name: 'Reattach hold' })).toBeDisabled())
    expect(screen.queryByRole('radio', { name: /fiat:leaf/ })).not.toBeInTheDocument()
    expect(screen.getByText('fiat:leaf reads differently now, or is no longer offered: choose again.')).toBeInTheDocument()
  })

  test.each(PAYLOADS)('shows %s as text when the choice of a node to reattach to is dropped', async (_name, payload) => {
    const user = userEvent.setup()
    answer()
    const page = basePage()
    page.nodes.push(snapshot([node(payload, { mode: 'fiat' })]).nodes[0]!)
    find(page, payload).side = 'pro'
    page.failing_holds = [failing('sha256:ff', { destinations: [payload] })]
    const moved = structuredClone(page)
    moved.failing_holds = [failing('sha256:ff', { destinations: [] })]
    renderAt('/review/hold/sha256%3Aff', [page, moved])
    await user.click(screen.getByRole('button', { name: 'Reattach hold' }))
    await user.click(screen.getByRole('radio'))

    window.dispatchEvent(new Event('focus'))

    const said = await screen.findByText(/reads differently now, or is no longer offered: choose again\./)
    expectInert(said)
    expect(said.textContent).toContain(payload.split('\n')[0])
  })

  test('gives the judgement back when the page cannot be read again before the accept', async () => {
    // Arrange: the release is recorded; the reading of step 5 fails.
    const user = userEvent.setup()
    const fetcher = answer()
    const first = basePage()
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    const afterRelease = basePage()
    renderAt('/review/leaf', [first, afterRelease, FAILS])

    // Act
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.type(screen.getByLabelText('Comment'), 'given')
    await user.click(screen.getByRole('button', { name: 'Release hold' }))

    // Assert
    expect(await screen.findByText('no accept recorded: the project could not be read again')).toBeInTheDocument()
    expect(within(screen.getByRole('region', { name: 'Judgement' })).getByRole('button', { name: 'Accept' })).toBeEnabled()
    expect(sentAll(fetcher)).toHaveLength(1)
    expect(where()).toBe('/review/leaf')
  })

  test('draws nothing but the reading between the last hold and step 5', async () => {
    // Arrange: the release is recorded; the accept is never answered.
    const user = userEvent.setup()
    const fetcher = vi
      .fn()
      .mockImplementationOnce(() => Promise.resolve(Response.json({ outcome: 'recorded' })))
      .mockImplementation(() => new Promise(() => {}))
    vi.stubGlobal('fetch', fetcher)
    const first = basePage()
    find(first, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    const afterRelease = basePage()
    renderAt('/review/leaf', [first, afterRelease, structuredClone(afterRelease)])
    await user.click(screen.getByRole('button', { name: 'Accept' }))
    await user.type(screen.getByLabelText('Comment'), 'given')
    let judgementDrawn = false
    const watch = new MutationObserver(() => {
      if (document.querySelector('[aria-label="Judgement"]')) judgementDrawn = true
    })
    watch.observe(document.body, { childList: true, subtree: true })

    // Act
    await user.click(screen.getByRole('button', { name: 'Release hold' }))
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2))
    await new Promise((settle) => setTimeout(settle, 20))
    watch.disconnect()

    // Assert
    expect(judgementDrawn).toBe(false)
    expect(screen.getByText(/Reading the project again before the accept is recorded/)).toBeInTheDocument()
  })

  test('each side has a background of its own, and the word in the header says it', () => {
    renderAt('/review/doubt', basePage())
    const con = screen.getByRole('article')
    expect(con).toHaveClass('local--side-con')
    expect(con.querySelector('header')).toHaveTextContent('con')

    renderAt('/review/leaf', basePage())
    const pro = screen.getAllByRole('article')[1]!
    expect(pro).toHaveClass('local--side-pro')
    expect(pro).not.toHaveClass('local--side-con')
  })

  test('the defeaters a node lists are set apart and say whether each still stands', () => {
    renderAt('/review/root', basePage())

    const listed = screen.getByRole('list', { name: 'defeaters' })
    expect(listed).toHaveTextContent('Defeater standing')
    expect(screen.getByRole('list', { name: 'supporters' })).not.toHaveTextContent('Defeater')
  })

  test('the sidebar is a drawer that opens, closes on Esc, and closes when a target is chosen', async () => {
    // jsdom lays nothing out: what is held here is the state the narrow
    // layout draws from; the layout itself is the browser tests'.
    const user = userEvent.setup()
    renderAt('/review/leaf', basePage())
    const surface = screen.getByRole('region', { name: 'Review target' }).parentElement!
    const open = screen.getByRole('button', { name: 'Queue and nodes' })
    expect(surface).not.toHaveClass('is-drawer-open')
    expect(open).toHaveAttribute('aria-expanded', 'false')

    await user.click(open)
    expect(surface).toHaveClass('review', 'is-drawer-open')
    expect(open).toHaveAttribute('aria-expanded', 'true')
    await user.keyboard('{Escape}')
    expect(surface).not.toHaveClass('is-drawer-open')

    await user.click(open)
    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('doubt'))
    await waitFor(() => expect(where()).toBe('/review/doubt'))
    expect(surface).not.toHaveClass('is-drawer-open')
    await user.click(open)
    await user.click(screen.getByRole('button', { name: 'Close' }))
    expect(surface).not.toHaveClass('is-drawer-open')
  })

  test('the drawer takes the keyboard when it opens, gives it back when it closes, and closes on the entry shown', async () => {
    const user = userEvent.setup()
    renderAt('/review/leaf', basePage())
    const surface = screen.getByRole('region', { name: 'Review target' }).parentElement!
    const open = screen.getByRole('button', { name: 'Queue and nodes' })

    // Opened, its Close has the keyboard; Esc gives it back to the opener.
    await user.click(open)
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
    await user.keyboard('{Escape}')
    expect(open).toHaveFocus()

    // So does Close.
    await user.click(open)
    await user.click(screen.getByRole('button', { name: 'Close' }))
    expect(open).toHaveFocus()

    // Choosing the target already shown closes it too, and gives the
    // keyboard back to the control rather than leaving it on the entry.
    await user.click(open)
    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('leaf'))
    expect(surface).not.toHaveClass('is-drawer-open')
    expect(where()).toBe('/review/leaf')
    expect(open).toHaveFocus()

    // Another target chosen takes the keyboard to its first step.
    await user.click(open)
    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('doubt'))
    await waitFor(() => expect(where()).toBe('/review/doubt'))
    expect(screen.getByRole('heading', { name: 'Judgement' })).toHaveFocus()
  })

  test('on a narrow screen a hold on the text the node has now, whose stored text is missing, leaves the local view open', async () => {
    vi.stubGlobal('matchMedia', (media: string) => ({
      matches: true,
      media,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    const user = userEvent.setup()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given', { same_as_now: true, text: null })]
    renderAt('/review/leaf', page)

    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))

    // The local view is the text it was placed on: it is not folded, and
    // the hold points to it.
    expect(screen.queryByText(/folded while a hold is taken/)).not.toBeInTheDocument()
    expect(screen.getByRole('article')).toBeVisible()
    const held = screen.getByRole('region', { name: 'A hold in force on the node' })
    expect(held).toHaveTextContent('It was placed on the text the node has now, shown above.')
    expect(held).not.toHaveTextContent('The text it was placed on is not stored.')
  })

  test('on a narrow screen a hold has the screen: the local view is folded, and the hold shows its text', async () => {
    // Arrange: a screen narrower than 720 pixels.
    vi.stubGlobal('matchMedia', (media: string) => ({
      matches: true,
      media,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    const user = userEvent.setup()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given', { same_as_now: true })]
    renderAt('/review/leaf', page)
    expect(screen.getByRole('article')).toBeVisible()

    // Act
    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))

    // Assert: the local view is folded under a line that opens it, and the
    // hold shows the text it was placed on whole.
    const folded = screen.getByText(/folded while a hold is taken/).closest('details')!
    expect(folded).not.toHaveAttribute('open')
    expect(folded).toContainElement(screen.getByRole('article'))
    const held = screen.getByRole('region', { name: 'A hold in force on the node' })
    expect(held).toHaveTextContent('the leaf as it was')
    expect(held).not.toHaveTextContent('shown above')

    // Leaving the hold gives the local view back.
    await user.click(screen.getByRole('button', { name: 'Skip hold' }))
    await waitFor(() => expect(screen.queryByText(/folded while a hold is taken/)).not.toBeInTheDocument())
  })

  test('on a narrow screen the folded local view, once opened, stays open for the holds of the same target', async () => {
    // Arrange: a narrow screen, two holds on the leaf and one on the root.
    vi.stubGlobal('matchMedia', (media: string) => ({
      matches: true,
      media,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    const user = userEvent.setup()
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given'), hold('sha256:bb', 'abe', 'not checked')]
    find(page, 'root').holds = [hold('sha256:cc', 'sato', 'too strong', { target: 'objective:root' })]
    renderAt('/review/leaf', page)
    await user.click(screen.getByRole('button', { name: 'Skip judgement' }))
    const folded = () => screen.getByText(/folded while a hold is taken/).closest('details')!

    // Act: the reader opens it, and goes on to the next hold.
    await user.click(screen.getByText(/folded while a hold is taken/))
    await waitFor(() => expect(folded()).toHaveAttribute('open'))
    await user.click(screen.getByRole('button', { name: 'Skip hold' }))

    // Assert: the second hold of the leaf, with the local view still open.
    expect(screen.getByRole('region', { name: 'A hold in force on the node' })).toHaveTextContent('not checked')
    expect(folded()).toHaveAttribute('open')

    // Another target starts folded again.
    await user.click(within(screen.getByRole('navigation', { name: 'Review queue' })).getByText('root', { exact: true }))
    await user.click(await screen.findByRole('button', { name: 'Skip judgement' }))
    expect(screen.getByRole('region', { name: 'A hold in force on the node' })).toHaveTextContent('too strong')
    expect(folded()).not.toHaveAttribute('open')
  })

  test('only the row of buttons of the step on screen is the one kept at the bottom edge', async () => {
    const user = userEvent.setup()
    const page = basePage()
    find(page, 'leaf').own = { label: 'accept', comment: 'fine' }
    renderAt('/review/leaf', page)
    const rows = () => document.querySelectorAll('.decision__actions--step')

    // The row of Change decision.
    expect(rows()).toHaveLength(1)
    expect(rows()[0]).toHaveTextContent('Change decision')

    // The row of the form a defeater is written in, and no other.
    await user.click(screen.getByRole('button', { name: 'Raise defeater' }))
    expect(rows()).toHaveLength(1)
    expect(rows()[0]).toHaveTextContent('Write defeater')
    // The fields of the form stay in the flow, out of the row.
    expect(rows()[0]).not.toContainElement(screen.getByLabelText('Text'))

    // The row of the judgement.
    await user.click(screen.getByRole('button', { name: 'Cancel' }))
    await user.click(screen.getByRole('button', { name: 'Change decision' }))
    expect(rows()).toHaveLength(1)
    expect(rows()[0]).toHaveTextContent('Accept')
  })

  test('a node on neither side says so in its heading', () => {
    const page = basePage()
    find(page, 'leaf').side = null
    delete find(page, 'leaf').situation
    renderAt('/review/leaf', page)

    expect(screen.getByRole('article').querySelector('header')).toHaveTextContent('no side')
  })

  test('a lost branch is named as a hold that fails the overall result', () => {
    const page = basePage()
    page.failing_holds = [failing('sha256:ff', { without_target: false, in_force_on: ['leaf'], lost_at: ['gone'] })]
    renderAt('/review/hold/sha256%3Aff', page)

    expect(screen.getByRole('heading', { name: 'Hold that fails the overall result' })).toBeInTheDocument()
    expect(screen.getByText('in force on leaf')).toBeInTheDocument()
  })

  test('a read-only server shows everything, says why it offers nothing, and offers nothing', () => {
    const page = basePage()
    find(page, 'leaf').holds = [hold('sha256:aa', 'sato', 'not given')]
    page.failing_holds = [failing('sha256:ff')]
    renderAt('/review/leaf', page, false)

    expect(screen.getByText('This server was started without --as: it records nothing, and offers no operation.')).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Holds in force' })).toHaveTextContent('the leaf as it was')
    expect(screen.queryByRole('group', { name: 'Decision' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Accept|Release/ })).not.toBeInTheDocument()
  })

  test('says which defeaters are not registered', () => {
    const page = basePage()
    page.unregistered = ['doubt']
    renderAt('/review/leaf', page)

    expect(screen.getByRole('note')).toHaveTextContent('A defeater is not registered: doubt.')
  })

  test('says which places a hold does not reach, and what covers them', () => {
    const page = basePage()
    page.uncovered = [{ hold: 'sha256:aa', node: 'fiat:twin', listers: ['structure:right'] }]
    // A read-only server: a recording one covers them as it starts.
    renderAt('/review/leaf', page, false)

    const note = screen.getByRole('note', { name: 'Places a hold does not reach' })
    expect(note).toHaveTextContent('A hold does not reach a place its text stands')
    expect(note).toHaveTextContent('hold sha256:aa does not cover fiat:twin under structure:right')

    // A second page, without the key, adds no notice of its own.
    renderAt('/review/leaf', basePage(), false)
    expect(screen.queryAllByRole('note', { name: 'Places a hold does not reach' })).toHaveLength(1)
  })

  test('says which places no session can cover, and does not promise to cover them', () => {
    const page = basePage()
    page.uncovered = [
      { hold: 'sha256:aa', node: 'fiat:twin', listers: ['structure:right'] },
      { hold: 'sha256:bb', node: 'fiat:leaf', listers: ['structure:right'], text_not_stored: true },
    ]
    renderAt('/review/leaf', page, false)

    const note = screen.getByRole('note', { name: 'Places a hold does not reach' })
    // The session covers the one it can: "it", not "them".
    expect(note).toHaveTextContent('covers it with a hold of its own when it starts.')
    expect(note).toHaveTextContent(
      'No session can cover a place marked “text not stored”: the text its hold was placed on is not in the store. ' +
        'Restore that stored view, or release the hold.',
    )
    expect(note).toHaveTextContent('hold sha256:aa does not cover fiat:twin under structure:right')
    expect(note).not.toHaveTextContent('structure:right (text not stored) hold sha256:aa')
    expect(note).toHaveTextContent('hold sha256:bb does not cover fiat:leaf under structure:right (text not stored)')
  })

  test('promises no session when no place can be covered by one', () => {
    const page = basePage()
    page.uncovered = [{ hold: 'sha256:bb', node: 'fiat:leaf', listers: ['structure:right'], text_not_stored: true }]
    renderAt('/review/leaf', page, false)

    const note = screen.getByRole('note', { name: 'Places a hold does not reach' })
    expect(note).toHaveTextContent('A hold does not reach a place its text stands. No session can cover')
    expect(note).not.toHaveTextContent('covers it')
  })

  test.each(PAYLOADS)('shows %s as text in the places a hold does not reach', (_name, payload) => {
    const page = basePage()
    page.uncovered = [
      { hold: payload, node: payload, listers: [payload, payload] },
      { hold: payload, node: payload, listers: [payload], text_not_stored: true },
    ]
    renderAt('/review/leaf', page, false)

    const note = screen.getByRole('note', { name: 'Places a hold does not reach' })
    expectInert(note)
    expect(note.textContent).toContain(payload.split('\n')[0])
  })

  test('shows what changed since the reviewer accepted, line by line, below the local view', () => {
    const page = basePage()
    find(page, 'leaf').changed_since_accepted = {
      description: {
        before: 'one\ntwo',
        now: 'one\n2',
        lines: {
          kind: 'lines',
          lines: [
            { change: 'kept', text: 'one' },
            { change: 'removed', text: 'two' },
            { change: 'added', text: '2' },
          ],
        },
      },
      deadline: { before: null, now: { until: 'M1', promote: null } },
      comments: [{ anchor: 'block', before: null, now: 'new', lines: { kind: 'too_long', before: 3, now: 4 } }],
      supporters: { removed: [{ description: 'old', comment: null }], added: [] },
      defeaters: { removed: [], added: [{ kind: 'fiat', id: 'extra', description: 'more', comment: 'why' }] },
      interface_hash: null,
      items: {
        before: [{ kind: 'term', name: 'wheel', body: 'as it was', comment: null, image_hash: null, references: [] }],
        before_references: [0],
        now: [{ kind: 'term', name: 'wheel', body: 'as it is', comment: null, image_hash: null, references: [] }],
        now_references: [0],
        removed: [{ kind: 'term', name: 'wheel', body: 'as it was', comment: null, image_hash: null, references: [] }],
        added: [{ kind: 'term', name: 'wheel', body: 'as it is', comment: null, image_hash: null, references: [] }],
      },
    }
    renderAt('/review/leaf', page)

    const changed = screen.getByRole('region', { name: 'Changed since you accepted it' })
    expect(changed).toHaveTextContent('- two')
    expect(changed).toHaveTextContent('until: was none, is now M1')
    expect(changed).toHaveTextContent('too long to compare line by line: 3 lines before, 4 now')
    expect(changed).toHaveTextContent('- "old"')
    expect(changed).toHaveTextContent('+ fiat:extra "more" (comment: why)')
    expect(changed).toHaveTextContent('items:- term "wheel"+ term "wheel"')
    const view = screen.getByRole('article')
    expect(view.compareDocumentPosition(changed) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  test.each(PAYLOADS)('shows %s as text wherever a review puts it', (_name, payload) => {
    const page = basePage()
    page.unregistered = [payload]
    const leaf = find(page, 'leaf')
    leaf.own = { label: 'accept', comment: payload }
    leaf.holds = [
      hold(payload, payload, payload, {
        target: payload,
        text: { ...stored(payload), evidence: { kind: 'test', reference: payload } },
      }),
    ]
    leaf.without_evidence = { cause: 'no_evidence_configured', target: payload }
    leaf.changed_since_accepted = {
      description: { before: payload, now: payload, lines: { kind: 'lines', lines: [{ change: 'added', text: payload }] } },
      deadline: null,
      comments: [],
      supporters: { removed: [{ description: payload, comment: payload }], added: [] },
      defeaters: { removed: [], added: [] },
      interface_hash: null,
      items: {
        before: [],
        before_references: [],
        now: [],
        now_references: [],
        removed: [{ kind: 'term', name: payload, body: payload, comment: null, image_hash: null, references: [] }],
        added: [{ kind: 'term', name: payload, body: payload, comment: null, image_hash: null, references: [] }],
      },
    }
    renderAt('/review/leaf', page, false)

    const main = screen.getByRole('region', { name: 'Review target' })
    expectInert(main)
    expect(main.textContent).toContain(payload.split('\n')[0])

    // And on the screen of a hold that fails the overall result.
    const other = basePage()
    other.failing_holds = [
      failing(payload, { by: signed(payload, payload), target: payload, comment: payload, text: stored(payload), lost_at: [payload] }),
    ]
    renderAt(`/review/hold/${encodeURIComponent(payload)}`, other, false)
    for (const region of screen.getAllByRole('region', { name: 'Review target' })) expectInert(region)
  })
})
