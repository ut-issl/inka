// The policy page: what `inka review --policy` shows, drawn from what the
// core hands over, and the request each operation sends. The stand-in of the
// data layer answers the review and a decision from a stubbed `fetch`
// (`test/server.ts`).

import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, test, vi } from 'vitest'

import type { ConversionReport } from '../generated/ConversionReport'
import type { PartReview } from '../generated/PartReview'
import type { PolicyData } from '../generated/PolicyData'
import type { PolicyPage } from '../generated/PolicyPage'
import type { ReviewerSession } from '../generated/ReviewerSession'
import { node, snapshot, unsigned } from '../test/factory'
import { ACCOUNTS_URL, PART_DECISIONS_URL, POLICY_URL } from '../test/server'
import { PolicySurface } from './PolicySurface'

afterEach(() => vi.unstubAllGlobals())

const FILE = 'sha256:ff'
const BASE = 'sha256:aa'
const OTHER = 'sha256:bb'

const iwata: ReviewerSession = { approver: 'iwata', display_name: null, token: 'the-token', certificate: null }

/** A rule whose body changed, which changes the requirement of one node. */
const rule: PartReview = {
  part: 'rule:accept * #power',
  change: 'changed',
  before: 'accept * #power {\n    require: role(lead, 1)\n}\n',
  after: 'accept * #power {\n    require: role(chief, 1) or role(lead, 1)\n}\n',
  difference: {
    kind: 'lines',
    lines: [
      { change: 'kept', text: 'accept * #power {' },
      { change: 'removed', text: '    require: role(lead, 1)' },
      { change: 'added', text: '    require: role(chief, 1) or role(lead, 1)' },
      { change: 'kept', text: '}' },
    ],
  },
  missing: { part: 'rule:accept * #power', rules: ['accept policy'] },
  own: 'abstain',
  members: [],
  effects: [
    {
      part: 'rule:accept * #power',
      heading: 'accept * #power',
      change: 'changed',
      selects: ['leaf', 'cell'],
      selects_parts: [],
      changed: [
        {
          id: 'leaf',
          mode: 'fiat',
          opening: 'the leaf is given',
          before: [],
          after: [{ rule: 'accept * #power', require: 'role(lead, 1)', only: ['signed'] }],
        },
      ],
    },
  ],
}

/** The list, which changed since a rule was removed. */
const list: PartReview = {
  part: 'list',
  change: 'changed',
  before: 'role chief\naccept fiat *\n',
  after: 'role chief\n',
  difference: {
    kind: 'lines',
    lines: [
      { change: 'kept', text: 'role chief' },
      { change: 'removed', text: 'accept fiat *' },
    ],
  },
  missing: null,
  own: null,
  members: [],
  effects: [
    {
      part: 'rule:accept fiat *',
      heading: 'accept fiat *',
      change: 'removed',
      selects: ['leaf'],
      selects_parts: [],
      changed: [],
    },
  ],
}

const hold = { id: 'sha256:0d', part: 'list', by: unsigned('erin', 'review'), comment: 'a rule is missing' }

/** A change of two parts that the records say replaces `BASE`. */
function changed(overrides: Partial<PolicyData> = {}): PolicyData & { kind: 'policy' } {
  return {
    kind: 'policy',
    proposal: {
      version: FILE,
      formal: false,
      named: [],
      candidates: [BASE],
      any_formal: true,
      proposed: { kind: 'version', version: BASE },
    },
    review: {
      version: FILE,
      formal: false,
      replaced: { kind: 'version', version: BASE },
      parts: [rule, list],
      holds: [hold],
      abstained: [],
      not_formal: null,
    },
    refused: null,
    records_nothing: null,
    named_roles: [],
    ...overrides,
  }
}

/** A policy that is formal, with a hold on one of its parts. */
function formal(): PolicyPage {
  return {
    kind: 'policy',
    proposal: { version: FILE, formal: true, named: [], candidates: [], any_formal: true, proposed: null },
    review: { version: FILE, formal: true, replaced: null, parts: [], holds: [hold], abstained: [], not_formal: null },
    refused: null,
    records_nothing: null,
    named_roles: [],
  }
}

/**
 * A server that answers the review with `page` — given the version asked
 * against, when it is a function — and each decision with the next of
 * `answers`, a recorded one when they run out.
 */
function server(
  page: PolicyPage | ((replaced: unknown) => PolicyPage),
  answers: object[] = [],
  conversion: () => Response = () => new Response('', { status: 404 }),
) {
  const queue = [...answers]
  const fetcher = vi.fn((url: string, _init?: RequestInit) => {
    if (url.startsWith(ACCOUNTS_URL)) return Promise.resolve(conversion())
    if (url.startsWith(PART_DECISIONS_URL)) {
      return Promise.resolve(Response.json(queue.shift() ?? { outcome: 'recorded', records: ['sha256:01'] }))
    }
    if (url.startsWith(POLICY_URL)) {
      const query = new URL(url, 'http://localhost').searchParams.get('replaced')
      const replaced: unknown = query === null ? null : JSON.parse(query)
      return Promise.resolve(Response.json(typeof page === 'function' ? page(replaced) : page))
    }
    return Promise.resolve(new Response('', { status: 404 }))
  })
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

/** The decisions sent, in order. */
function sent(fetcher: ReturnType<typeof server>): unknown[] {
  return fetcher.mock.calls
    .filter(([url]) => url.startsWith(PART_DECISIONS_URL))
    .map(([, init]) => JSON.parse(init?.body as string) as unknown)
}

/** The conversions asked for, in order. */
function conversions(fetcher: ReturnType<typeof server>): unknown[] {
  return fetcher.mock.calls
    .filter(([url]) => url.startsWith(ACCOUNTS_URL))
    .map(([, init]) => JSON.parse(init?.body as string) as unknown)
}

/** The versions the review was asked against, in order; `null` for the one the records put forward. */
function askedAgainst(fetcher: ReturnType<typeof server>): unknown[] {
  return fetcher.mock.calls
    .filter(([url]) => url.startsWith(POLICY_URL) && !url.startsWith(PART_DECISIONS_URL))
    .map(([url]) => {
      const query = new URL(url, 'http://localhost').searchParams.get('replaced')
      return query === null ? null : (JSON.parse(query) as unknown)
    })
}

function shown() {
  const built = snapshot([node('leaf', { mode: 'objective', root: true })])
  built.policy_version = FILE
  return built
}

function renderPage(reviewer: ReviewerSession | null = iwata, onReload = vi.fn()) {
  render(<PolicySurface snapshot={shown()} reviewer={reviewer} onReload={onReload} />)
  return onReload
}

const part = (name: string) => screen.getByRole('region', { name: new RegExp(name.replace(/[*]/g, '\\*')) })

describe('PolicySurface', () => {
  test('lists the parts that changed, in the order given, each as the terminal lists it', async () => {
    // Arrange
    server(changed())

    // Act
    renderPage()

    // Assert: what is replaced, how many parts, and nothing but those parts.
    await screen.findByText(`the policy in the file, version ${FILE}, replaces version ${BASE}`)
    expect(screen.getByText('parts that changed: 2')).toBeInTheDocument()
    const headings = screen.getAllByRole('heading', { level: 3 }).map((heading) => heading.textContent)
    expect(headings).toEqual([
      '[1/2] rule:accept * #power changed · acceptances missing',
      '[2/2] list changed · no acceptance missing',
      'holds in force on parts: 1',
      // The conversion of names to accounts is offered last, on a page that records.
      'Names and accounts',
    ])
    const changedRule = part('rule:accept')
    expect(changedRule).toHaveTextContent(
      'rule:accept * #power: the acceptances do not meet the rule `accept policy` of that version',
    )
    expect(changedRule).toHaveTextContent('your last judgement on it: abstain')
    // The difference of the canonical forms, line by line.
    expect(changedRule).toHaveTextContent('- require: role(lead, 1)')
    expect(changedRule).toHaveTextContent('+ require: role(chief, 1) or role(lead, 1)')
    // A removed rule is shown with the list, and named.
    expect(part('list')).toHaveTextContent(
      'removed rule `accept fiat *`: selects 1 node; the requirement of 0 changes',
    )
    expect(part('list')).not.toHaveTextContent('your last judgement')
    // The holds in force on parts come last, in the words of `inka eval`.
    const held = screen.getByRole('group', { name: 'Hold on list' })
    expect(held).toHaveTextContent('list: on hold by ? erin in inka review: a rule is missing')
    expect(held).toHaveTextContent('hold sha256:0d')
  })

  test('opens the effect of a rule to each node, the opening of its description and what is asked before and after', async () => {
    // Arrange
    const user = userEvent.setup()
    server(changed())
    renderPage()
    await screen.findByText('parts that changed: 2')

    // Act: the line of the effect is the summary of a disclosure.
    const summary = within(part('rule:accept')).getByText('selects 2 nodes; the requirement of 1 changes')
    const details = summary.closest('details')
    expect(details).not.toBeNull()
    expect(details).not.toHaveAttribute('open')
    await user.click(summary)

    // Assert
    expect(details).toHaveAttribute('open')
    const opened = within(details as HTMLElement)
    expect(opened.getByText('leaf (fiat): the leaf is given')).toBeInTheDocument()
    expect(opened.getByText('before: the built-in requirement')).toBeInTheDocument()
    expect(opened.getByText('after: `accept * #power`: role(lead, 1); only: signed')).toBeInTheDocument()
    // A rule that changes the requirement of no node has nothing to open.
    expect(part('list').querySelector('details')).toBeNull()
  })

  test('records nothing on a part before the version replaced is confirmed', async () => {
    // Arrange
    const user = userEvent.setup()
    const fetcher = server(changed())
    const onReload = renderPage()
    await screen.findByText('parts that changed: 2')

    // Assert: the parts are shown, and no operation is offered yet.
    expect(screen.queryByRole('button', { name: 'Accept' })).toBeNull()
    expect(screen.queryByRole('button', { name: 'Release hold' })).toBeNull()
    expect(
      screen.getByText('Confirm the version this change replaces, or change it, before recording on a part.'),
    ).toBeInTheDocument()

    // Act: confirm what the records put forward, then accept a part.
    await user.click(screen.getByRole('button', { name: 'Confirm' }))
    await screen.findByText('You stated this version.')
    await user.click(await within(part('list')).findByRole('button', { name: 'Accept' }))

    // Assert: the record names the version confirmed, and the version on screen.
    await screen.findByText(`Recorded accept of list, replacing version ${BASE}.`)
    expect(sent(fetcher)).toEqual([
      {
        version: FILE,
        replaced: { kind: 'version', version: BASE },
        decision: { label: 'accept', part: 'list', comment: null },
      },
    ])
    expect(onReload).toHaveBeenCalledTimes(1)
  })

  test('asks the reviewer to choose first when the records put no version forward', async () => {
    // Arrange: two formal versions that have not been replaced.
    const user = userEvent.setup()
    const undecided = changed({ review: null })
    undecided.proposal = { ...undecided.proposal, candidates: [BASE, OTHER], proposed: null }
    const fetcher = server((replaced) => {
      if (replaced === null) return undecided
      const against = changed()
      against.proposal = undecided.proposal
      if (against.review !== null) against.review.replaced = replaced as { kind: 'version'; version: string }
      return against
    })
    renderPage()

    // Assert: no part is shown, and the choices are: each version, then no version.
    await screen.findByText('the records do not say which version this change replaces')
    expect(screen.queryByText(/parts that changed/)).toBeNull()
    expect(screen.queryByRole('button', { name: 'Confirm' })).toBeNull()
    const choices = screen.getAllByRole('radio').map((radio) => radio.closest('label')?.textContent?.trim())
    expect(choices).toEqual([
      `version ${BASE}`,
      `version ${OTHER}`,
      'no version: a restart',
      'another formal version, by its hash',
    ])
    const state = screen.getByRole('button', { name: 'State this version' })
    expect(state).toBeDisabled()

    // Act
    await user.click(screen.getByRole('radio', { name: `version ${OTHER}` }))
    await user.click(state)

    // Assert: the review is asked for against the version stated, and a record names it.
    await screen.findByText(`the policy in the file, version ${FILE}, replaces version ${OTHER}`)
    expect(askedAgainst(fetcher)).toEqual([null, { kind: 'version', version: OTHER }])
    await user.click(within(part('list')).getByRole('button', { name: 'Abstain' }))
    await waitFor(() => expect(sent(fetcher)).toHaveLength(1))
    expect(sent(fetcher)[0]).toEqual({
      version: FILE,
      replaced: { kind: 'version', version: OTHER },
      decision: { label: 'abstain', part: 'list', hold: null, comment: null },
    })
  })

  test('changes the version put forward to a restart, which the reviewer states', async () => {
    // Arrange
    const user = userEvent.setup()
    const fetcher = server((replaced) => {
      const page = changed()
      if (replaced !== null && page.review !== null) page.review.replaced = { kind: 'no_version' }
      return page
    })
    renderPage()
    await screen.findByText('parts that changed: 2')

    // Act
    await user.click(screen.getByRole('button', { name: 'Change' }))
    await user.click(screen.getByRole('radio', { name: 'no version: a restart' }))
    await user.click(screen.getByRole('button', { name: 'State this version' }))

    // Assert
    await screen.findByText(`the policy in the file, version ${FILE}, replaces no version: a restart`)
    expect(askedAgainst(fetcher)).toEqual([null, { kind: 'no_version' }])
    await user.click(within(part('list')).getByRole('button', { name: 'Accept' }))
    await screen.findByText('Recorded accept of list, replacing no version.')
    expect(sent(fetcher)).toEqual([
      { version: FILE, replaced: { kind: 'no_version' }, decision: { label: 'accept', part: 'list', comment: null } },
    ])
  })

  test('shows the refusal of a version stated that is not formal, and asks again', async () => {
    // Arrange
    const user = userEvent.setup()
    const sentence = 'the policy in the file cannot replace sha256:cc: it is not a formal version of the policy'
    server((replaced) => (replaced === null ? changed() : changed({ review: null, refused: sentence })))
    renderPage()
    await screen.findByText('parts that changed: 2')

    // Act: another version, by its hash.
    await user.click(screen.getByRole('button', { name: 'Change' }))
    await user.click(screen.getByRole('radio', { name: 'another formal version, by its hash' }))
    await user.type(screen.getByLabelText('Hash of the version'), 'sha256:cc')
    await user.click(screen.getByRole('button', { name: 'State this version' }))

    // Assert: the core's sentence, no part, and the choice again.
    expect(await screen.findByRole('alert')).toHaveTextContent(sentence)
    expect(screen.queryByText(/parts that changed/)).toBeNull()
    expect(screen.getByRole('button', { name: 'State this version' })).toBeInTheDocument()
  })

  test('sends the request of each operation on a part and on a hold', async () => {
    // Arrange
    const user = userEvent.setup()
    const fetcher = server(changed())
    renderPage()
    await user.click(await screen.findByRole('button', { name: 'Confirm' }))
    const onRule = () => within(part('rule:accept'))
    await onRule().findByRole('button', { name: 'Accept' })
    const replaced = { kind: 'version', version: BASE }

    // Act: a hold says why, and cannot be placed without.
    expect(onRule().getByRole('button', { name: 'Place hold' })).toBeDisabled()
    await user.type(onRule().getByLabelText('Comment'), 'why the chief?')
    await user.click(onRule().getByRole('button', { name: 'Place hold' }))
    await screen.findByText(`Recorded hold of rule:accept * #power, replacing version ${BASE}.`)
    await user.click(onRule().getByRole('button', { name: 'Accept' }))
    await user.click(within(part('list')).getByRole('button', { name: 'Abstain' }))
    // On the hold in force: a release says why; an abstain need not.
    const held = () => within(screen.getByRole('group', { name: 'Hold on list' }))
    expect(held().getByRole('button', { name: 'Release hold' })).toBeDisabled()
    await user.click(held().getByRole('button', { name: 'Abstain' }))
    await screen.findByText(`Recorded abstain of sha256:0d (on list), replacing version ${BASE}.`)
    await user.type(held().getByLabelText('Comment'), 'the rule is back')
    await user.click(held().getByRole('button', { name: 'Release hold' }))
    await screen.findByText(`Recorded release of sha256:0d (on list), replacing version ${BASE}.`)

    // Assert
    expect(sent(fetcher)).toEqual([
      { version: FILE, replaced, decision: { label: 'hold', part: 'rule:accept * #power', comment: 'why the chief?' } },
      // The comment of one record is not offered for the next.
      { version: FILE, replaced, decision: { label: 'accept', part: 'rule:accept * #power', comment: null } },
      { version: FILE, replaced, decision: { label: 'abstain', part: 'list', hold: null, comment: null } },
      { version: FILE, replaced, decision: { label: 'abstain', part: null, hold: 'sha256:0d', comment: null } },
      { version: FILE, replaced, decision: { label: 'release', hold: 'sha256:0d', comment: 'the rule is back' } },
    ])
    // Every request carries the session's token.
    const tokens = fetcher.mock.calls
      .filter(([url]) => url.startsWith(PART_DECISIONS_URL))
      .map(([, init]) => (init?.headers as Record<string, string>)['X-Inka-Session'])
    expect(tokens).toEqual(Array(5).fill('the-token'))
  })

  test('asks for the reason when a further record on the part needs one, and sends it again with it', async () => {
    // Arrange
    const user = userEvent.setup()
    const refusal =
      '`iwata` already has a record on `policy:list` as it reads now: a further record must say why, a comment is required'
    const fetcher = server(changed(), [{ outcome: 'refused', message: refusal, comment_required: true }])
    renderPage()
    await user.click(await screen.findByRole('button', { name: 'Confirm' }))
    const onList = () => within(part('list'))

    // Act
    await user.click(await onList().findByRole('button', { name: 'Accept' }))

    // Assert: the core's sentence, and no accept without a reason.
    expect(await onList().findByRole('alert')).toHaveTextContent(refusal)
    expect(onList().getByText('A further record of yours on this part must say why.')).toBeInTheDocument()
    expect(onList().getByRole('button', { name: 'Accept' })).toBeDisabled()
    expect(screen.queryByText(/Nothing was recorded/)).toBeNull()

    // Act: with the reason.
    await user.type(onList().getByLabelText('Comment'), 'read again')
    await user.click(onList().getByRole('button', { name: 'Accept' }))

    // Assert
    await screen.findByText(`Recorded accept of list, replacing version ${BASE}.`)
    expect(onList().queryByRole('alert')).toBeNull()
    expect(sent(fetcher).map((request) => (request as { decision: unknown }).decision)).toEqual([
      { label: 'accept', part: 'list', comment: null },
      { label: 'accept', part: 'list', comment: 'read again' },
    ])
  })

  test('says what a refusal, a change and a failure came to, and records nothing', async () => {
    // Arrange
    const user = userEvent.setup()
    server(changed(), [
      { outcome: 'refused', message: 'the policy has no part `list`' },
      { outcome: 'changed' },
      { outcome: 'failed', message: 'the server answered 500 to the write' },
    ])
    const onReload = renderPage()
    await user.click(await screen.findByRole('button', { name: 'Confirm' }))
    const accept = () => within(part('list')).getByRole('button', { name: 'Accept' })
    await within(part('list')).findByRole('button', { name: 'Accept' })

    // Act and assert, one answer at a time.
    await user.click(accept())
    await screen.findByText('Nothing was recorded: the policy has no part `list`')
    await user.click(accept())
    await screen.findByText(
      'The project has changed since the policy was shown, so nothing was recorded. What it says now is on screen.',
    )
    expect(onReload).toHaveBeenCalledTimes(1)
    await user.click(accept())
    await screen.findByText('Nothing was recorded: the server answered 500 to the write')
  })

  test('says that a write failed, with what it may have left, when the write was partial', async () => {
    // Arrange: the server could not put back all of a write that failed.
    const user = userEvent.setup()
    const note =
      'Part of the write may be in the project. Read it again, and look at what it holds, before deciding anything more.'
    server(changed(), [{ outcome: 'failed', message: 'records/iwata.jsonl could not be written', note }])
    renderPage()
    await user.click(await screen.findByRole('button', { name: 'Confirm' }))

    // Act
    await user.click(await within(part('list')).findByRole('button', { name: 'Accept' }))

    // Assert: not said to have recorded nothing.
    await screen.findByText('The write did not end: records/iwata.jsonl could not be written')
    expect(screen.getByText(note)).toBeInTheDocument()
    expect(screen.queryByText(/Nothing was recorded/)).toBeNull()
  })

  test('reads the project again, and does not say that nothing was recorded, when the write may have been made', async () => {
    // Arrange: the write failed part-way, or its answer was lost or did not read.
    const user = userEvent.setup()
    const partial =
      'Part of the write may be in the project. Read it again, and look at what it holds, before deciding anything more.'
    const unknown =
      'It is not known whether the record was written. Read the project again, and look at what it holds, before deciding again.'
    server(changed(), [
      { outcome: 'failed', message: 'records/iwata.jsonl could not be written', note: partial },
      { outcome: 'failed', message: 'no answer came from the server: Failed to fetch', note: unknown },
      { outcome: 'failed', message: 'the server did not answer that it wrote', note: unknown },
    ])
    const onReload = renderPage({ ...iwata, certificate: 'ssh-ed25519-cert-v01@openssh.com AAAA' })
    await user.click(await screen.findByRole('button', { name: 'Confirm' }))
    const accept = () => within(part('list')).getByRole('button', { name: 'Accept' })
    await within(part('list')).findByRole('button', { name: 'Accept' })

    // Act and assert, one answer at a time: the page is read again after each.
    await user.click(accept())
    await screen.findByText('The write did not end: records/iwata.jsonl could not be written')
    expect(screen.getByText(partial)).toBeInTheDocument()
    expect(onReload).toHaveBeenCalledTimes(1)
    await user.click(accept())
    await screen.findByText('The write did not end: no answer came from the server: Failed to fetch')
    expect(screen.getByText(unknown)).toBeInTheDocument()
    expect(onReload).toHaveBeenCalledTimes(2)
    await user.click(accept())
    await screen.findByText('The write did not end: the server did not answer that it wrote')
    expect(onReload).toHaveBeenCalledTimes(3)
    expect(screen.queryByText(/Nothing was recorded/)).toBeNull()
    expect(screen.queryByText(/^Recorded /)).toBeNull()
  })

  test('offers no operation while the review is computed again for a page read since', async () => {
    // Arrange: the review of the first page; that of the second waits.
    const user = userEvent.setup()
    let release: (response: Response) => void = () => {}
    const second = new Promise<Response>((resolve) => {
      release = resolve
    })
    let reviews = 0
    const fetcher = vi.fn((url: string, _init?: RequestInit) => {
      if (url.startsWith(PART_DECISIONS_URL)) {
        return Promise.resolve(Response.json({ outcome: 'recorded', records: ['sha256:01'] }))
      }
      reviews += 1
      return reviews <= 2 ? Promise.resolve(Response.json(changed())) : second
    })
    vi.stubGlobal('fetch', fetcher)
    const first = shown()
    const view = render(<PolicySurface snapshot={first} reviewer={iwata} />)
    await user.click(await screen.findByRole('button', { name: 'Confirm' }))
    await within(part('list')).findByRole('button', { name: 'Accept' })

    // Act: a page read since arrives, and its review is not there yet.
    view.rerender(<PolicySurface snapshot={shown()} reviewer={iwata} />)

    // Assert: the review of the earlier page stays on screen and takes no decision.
    await screen.findByText(
      'Reading the project again: nothing is recorded until the policy is shown as it reads now.',
    )
    expect(screen.getByText('parts that changed: 2')).toBeInTheDocument()
    for (const name of ['Accept', 'Place hold', 'Abstain', 'Release hold']) {
      expect(screen.queryByRole('button', { name })).toBeNull()
    }

    // Act: the review of the page in hand arrives.
    const later = changed()
    if (later.review !== null) later.review.parts = [list]
    release(Response.json(later))

    // Assert: the operations are back, on the review as it reads now.
    await screen.findByText('parts that changed: 1')
    await user.click(within(part('list')).getByRole('button', { name: 'Accept' }))
    await screen.findByText(`Recorded accept of list, replacing version ${BASE}.`)
    expect(screen.queryByText(/Reading the project again/)).toBeNull()
  })

  test('says that a formal policy is accepted and that no part has changed, with the holds still listed', async () => {
    // Arrange
    const user = userEvent.setup()
    const fetcher = server(formal())

    // Act
    renderPage()

    // Assert: nothing is replaced, so nothing is confirmed, and the hold takes its release at once.
    await screen.findByText(`the policy is accepted: version ${FILE} is formal`)
    expect(screen.getByText('no part of the policy has changed')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Confirm' })).toBeNull()
    expect(screen.queryByRole('button', { name: 'Change' })).toBeNull()
    expect(screen.queryByRole('button', { name: 'Accept' })).toBeNull()
    const held = within(screen.getByRole('group', { name: 'Hold on list' }))
    await user.type(held.getByLabelText('Comment'), 'answered')
    await user.click(held.getByRole('button', { name: 'Release hold' }))
    await screen.findByText(
      `Recorded release of sha256:0d (on list), on version ${FILE} of the policy, which is formal.`,
    )
    expect(sent(fetcher)).toEqual([
      {
        version: FILE,
        replaced: { kind: 'no_version' },
        decision: { label: 'release', hold: 'sha256:0d', comment: 'answered' },
      },
    ])
  })

  test('shows everything and offers no operation on a read-only server', async () => {
    // Arrange
    const fetcher = server(changed())

    // Act
    renderPage(null)

    // Assert: the parts, the effect and the hold are there, and nothing records.
    await screen.findByText('parts that changed: 2')
    expect(screen.getByText('selects 2 nodes; the requirement of 1 changes')).toBeInTheDocument()
    expect(screen.getByRole('group', { name: 'Hold on list' })).toBeInTheDocument()
    expect(
      screen.getByText('This page records nothing: every part is shown, and no operation is offered.'),
    ).toBeInTheDocument()
    for (const name of ['Confirm', 'Accept', 'Place hold', 'Abstain', 'Release hold']) {
      expect(screen.queryByRole('button', { name })).toBeNull()
    }
    expect(screen.queryByLabelText('Comment')).toBeNull()
    expect(sent(fetcher)).toEqual([])
  })

  describe('in a session that signs', () => {
    /** The session of a server on a device with a valid certificate. */
    const signing: ReviewerSession = {
      approver: 'iwata',
      display_name: 'Iwata Satoru',
      token: 'the-token',
      certificate: 'ssh-ed25519-cert-v01@openssh.com AAAA',
    }

    test('offers every operation and records each label on a part and on a hold', async () => {
      // Arrange: the core says of no session that it records nothing on a part.
      const user = userEvent.setup()
      const fetcher = server(changed())
      const onReload = renderPage(signing)
      await screen.findByText('parts that changed: 2')
      expect(screen.queryByRole('status', { name: 'This session records nothing on a part' })).toBeNull()
      await user.click(screen.getByRole('button', { name: 'Confirm' }))
      const onRule = () => within(part('rule:accept'))
      await onRule().findByRole('button', { name: 'Accept' })
      const replaced = { kind: 'version', version: BASE }

      // Act: an accept, a hold and an abstain on a part; an abstain and a release on a hold.
      await user.click(onRule().getByRole('button', { name: 'Accept' }))
      await screen.findByText(`Recorded accept of rule:accept * #power, replacing version ${BASE}.`)
      await user.type(onRule().getByLabelText('Comment'), 'why the chief?')
      await user.click(onRule().getByRole('button', { name: 'Place hold' }))
      await screen.findByText(`Recorded hold of rule:accept * #power, replacing version ${BASE}.`)
      await user.click(within(part('list')).getByRole('button', { name: 'Abstain' }))
      await screen.findByText(`Recorded abstain of list, replacing version ${BASE}.`)
      const held = () => within(screen.getByRole('group', { name: 'Hold on list' }))
      await user.click(held().getByRole('button', { name: 'Abstain' }))
      await screen.findByText(`Recorded abstain of sha256:0d (on list), replacing version ${BASE}.`)
      await user.type(held().getByLabelText('Comment'), 'the rule is back')
      await user.click(held().getByRole('button', { name: 'Release hold' }))
      await screen.findByText(`Recorded release of sha256:0d (on list), replacing version ${BASE}.`)

      // Assert: the five labels, each one decision, and the page read again after each.
      expect(sent(fetcher)).toEqual([
        { version: FILE, replaced, decision: { label: 'accept', part: 'rule:accept * #power', comment: null } },
        { version: FILE, replaced, decision: { label: 'hold', part: 'rule:accept * #power', comment: 'why the chief?' } },
        { version: FILE, replaced, decision: { label: 'abstain', part: 'list', hold: null, comment: null } },
        { version: FILE, replaced, decision: { label: 'abstain', part: null, hold: 'sha256:0d', comment: null } },
        { version: FILE, replaced, decision: { label: 'release', hold: 'sha256:0d', comment: 'the rule is back' } },
      ])
      expect(onReload).toHaveBeenCalledTimes(5)
    })

    test('says why when the server did not sign the record, and that nothing was recorded', async () => {
      // Arrange: the signing refused for a certificate that expired, and a server that is gone.
      const user = userEvent.setup()
      const expired =
        "the signed record does not verify: the record's timestamp 2026-12-27T09:00:00Z lies outside the certificate's validity, 1970-01-01T00:00:00Z to 2026-12-26T00:00:00Z"
      const gone = 'could not reach the server: Failed to fetch'
      server(changed(), [
        { outcome: 'failed', message: expired },
        { outcome: 'failed', message: gone },
      ])
      const onReload = renderPage(signing)
      await user.click(await screen.findByRole('button', { name: 'Confirm' }))
      const accept = () => within(part('list')).getByRole('button', { name: 'Accept' })
      await within(part('list')).findByRole('button', { name: 'Accept' })

      // Act and assert: the reason of the server, and the page is not read again for it.
      await user.click(accept())
      await screen.findByText(`Nothing was recorded: ${expired}`)
      await user.click(accept())
      await screen.findByText(`Nothing was recorded: ${gone}`)
      expect(onReload).not.toHaveBeenCalled()
      // The operation is still offered: the same decision can be taken again.
      expect(accept()).toBeEnabled()
    })

    test('reads the project again when the write of the signed record met a project that changed', async () => {
      // Arrange: the record was signed, and the write was answered with 409.
      const user = userEvent.setup()
      server(changed(), [{ outcome: 'changed' }])
      const onReload = renderPage(signing)
      await user.click(await screen.findByRole('button', { name: 'Confirm' }))

      // Act
      await user.click(await within(part('list')).findByRole('button', { name: 'Accept' }))

      // Assert
      await screen.findByText(
        'The project has changed since the policy was shown, so nothing was recorded. What it says now is on screen.',
      )
      expect(onReload).toHaveBeenCalledTimes(1)
      expect(screen.queryByText(/^Recorded /)).toBeNull()
    })
  })

  test('says why a page that holds its work in the browser records nothing on a part, and offers no operation', async () => {
    // Arrange: what the application opened directly says of its session.
    const sentence =
      'a record on a part of the policy is not held in the browser to be sent: `inka review --policy` writes one; nothing was written'
    server(changed({ records_nothing: sentence }))

    // Act
    renderPage({ ...iwata, certificate: 'ssh-ed25519-cert-v01@openssh.com AAAA' })

    // Assert
    await screen.findByText('parts that changed: 2')
    expect(screen.getByRole('status', { name: 'This session records nothing on a part' })).toHaveTextContent(sentence)
    for (const name of ['Confirm', 'Accept', 'Place hold', 'Abstain', 'Release hold']) {
      expect(screen.queryByRole('button', { name })).toBeNull()
    }
  })

  test('says who each account of a role is, and marks a comment that names someone else in words', async () => {
    // Arrange: the first lead signed as `alice`; the second, whose comment says `erin`, as `bob`.
    const role: PartReview = {
      part: 'role:lead',
      change: 'changed',
      before: 'role lead { alice, bob }\n',
      after: 'role lead { id(github:42), id(github:583231) }\n',
      difference: { kind: 'lines', lines: [{ change: 'added', text: 'role lead { id(github:42), id(github:583231) }' }] },
      missing: null,
      own: null,
      effects: [],
      members: [
        {
          provider: 'github',
          number: '583231',
          comment: 'alice',
          recorded: ['alice'],
          answer: { kind: 'not_asked' },
          verdict: 'agrees',
        },
        {
          provider: 'github',
          number: '42',
          comment: 'erin',
          recorded: ['bob'],
          answer: { kind: 'not_asked' },
          verdict: 'mismatch',
        },
      ],
    }
    const data = changed()
    server({ ...data, review: { ...data.review!, parts: [role, list] } })

    // Act
    renderPage()

    // Assert: one line for each account, under the role and under no other part.
    await screen.findByText('parts that changed: 2')
    const members = within(part('role:lead')).getByRole('list', { name: 'Who each account is' })
    expect(within(members).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'id(github:583231): `alice`, from a signed record',
      'id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`',
    ])
    // The mark is text, and it is on the member that differs alone.
    expect(within(members).getByText('MISMATCH').tagName).toBe('STRONG')
    expect(within(part('list')).queryByRole('list', { name: 'Who each account is' })).toBeNull()
  })

  test('shows the parts of a project computed by a core from before the accounts were shown', async () => {
    // Arrange: the parts carry no `members`, and the policy no `named_roles`.
    const data = changed()
    const older = (part: PartReview): PartReview => {
      const { members: _, ...rest } = part
      return rest as PartReview
    }
    const { named_roles: __, ...policy } = { ...data, review: { ...data.review!, parts: data.review!.parts.map(older) } }
    server(policy as typeof data)

    // Act
    renderPage()

    // Assert: the parts show, and nothing is said of accounts.
    await screen.findByText('parts that changed: 2')
    expect(screen.queryByRole('list', { name: 'Who each account is' })).toBeNull()
  })

  /** What a conversion of `lead` did: one member from a record, one left for lack of one, one whose numbers disagree. */
  const report: ConversionReport = {
    file: 'project.inkapolicy',
    written: true,
    members: [
      { role: 'lead', name: 'alice', outcome: { kind: 'converted', account: 'id(github:583231)', source: 'records' } },
      { role: 'lead', name: 'carol', outcome: { kind: 'no_record' } },
      {
        role: 'lead',
        name: 'frank',
        outcome: { kind: 'disagree', records: ['id(github:7)'], provider: 'id(github:9)' },
      },
    ],
    changed_roles: ['lead'],
  }

  const accounts = () => screen.getByRole('region', { name: 'Names and accounts' })

  test('converts the roles chosen without asking GitHub until the reviewer says so, and reads the page again', async () => {
    // Arrange
    const fetcher = server(changed({ named_roles: ['chief', 'lead'] }), [], () => Response.json(report))
    const user = userEvent.setup()
    const onReload = renderPage()
    await screen.findByText('parts that changed: 2')
    const section = accounts()

    // Act: every role is chosen and GitHub is not asked, until the reviewer changes either.
    const ask = within(section).getByRole('checkbox', { name: /^Ask GitHub for the account of each name/ })
    expect(ask).not.toBeChecked()
    expect(ask).toHaveAccessibleName(
      'Ask GitHub for the account of each name: this sends the login names in the roles chosen to GitHub',
    )
    await user.click(within(section).getByRole('button', { name: 'Convert names to accounts' }))
    await within(section).findByRole('list', { name: 'What became of each member' })
    await user.click(within(section).getByRole('checkbox', { name: 'chief' }))
    await user.click(ask)
    await user.click(within(section).getByRole('button', { name: 'Convert names to accounts' }))

    // Assert: what was asked for, with the token of the session, and a page read again after each write.
    await waitFor(() =>
      expect(conversions(fetcher)).toEqual([
        { roles: ['chief', 'lead'], online: false },
        { roles: ['lead'], online: true },
      ]),
    )
    const [, init] = fetcher.mock.calls.find(([url]) => url.startsWith(ACCOUNTS_URL))!
    expect(new Headers(init?.headers).get('X-Inka-Session')).toBe('the-token')
    await waitFor(() => expect(onReload).toHaveBeenCalledTimes(2))
  })

  test('says what became of each member in the words of the terminal, and marks numbers that disagree in text', async () => {
    // Arrange
    server(changed({ named_roles: ['lead'] }), [], () => Response.json(report))
    const user = userEvent.setup()
    renderPage()
    await screen.findByText('parts that changed: 2')

    // Act
    await user.click(within(accounts()).getByRole('button', { name: 'Convert names to accounts' }))

    // Assert: a line for each member, then what was written and that the role is to be accepted again.
    const members = await within(accounts()).findByRole('list', { name: 'What became of each member' })
    expect(within(members).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'role `lead`: `alice` becomes `id(github:583231)`, from a signed record',
      'role `lead`: `carol` is left: no record is signed under it; ticking the box asks GitHub',
      'role `lead`: `frank` is left: the numbers disagree: the signed records name `id(github:7)`, and GitHub names `id(github:9)`',
    ])
    // The mark is text, on the member whose numbers disagree alone.
    expect(within(members).getByText('the numbers disagree').tagName).toBe('STRONG')
    const said = within(accounts()).getByRole('status', { name: 'What the conversion did' })
    expect(said).toHaveTextContent('wrote `project.inkapolicy`: 1 converted, 2 left')
    expect(said).toHaveTextContent(
      'the version in the file is not formal until `role:lead` is accepted again: on this page, or with `inka review --policy`',
    )
    expect(within(said).getByRole('alert')).toHaveTextContent(
      'the numbers disagree for `frank`: a name that passed to another account is not converted',
    )
  })

  test('says that nothing was converted, and does not read the page again, when no member was', async () => {
    // Arrange
    const left: ConversionReport = {
      file: 'project.inkapolicy',
      written: false,
      members: [{ role: 'lead', name: 'carol', outcome: { kind: 'no_record' } }],
      changed_roles: [],
    }
    server(changed({ named_roles: ['lead'] }), [], () => Response.json(left))
    const user = userEvent.setup()
    const onReload = renderPage()
    await screen.findByText('parts that changed: 2')

    // Act
    await user.click(within(accounts()).getByRole('button', { name: 'Convert names to accounts' }))

    // Assert
    const said = await within(accounts()).findByRole('status', { name: 'What the conversion did' })
    expect(said).toHaveTextContent('nothing was converted: `project.inkapolicy` is not written')
    expect(within(said).queryByRole('alert')).toBeNull()
    expect(onReload).not.toHaveBeenCalled()
  })

  test('says that a policy changed since it was shown was not converted, and why a conversion failed', async () => {
    // Arrange: first a change, then a GitHub that gave no answer.
    const answers = [
      () => Response.json({ message: 'project.inkapolicy changed after it was read' }, { status: 409 }),
      () =>
        Response.json(
          { message: 'GitHub cannot be asked for the account of `alice`: it answered with the status 403; nothing is written' },
          { status: 502 },
        ),
    ]
    server(changed({ named_roles: ['lead'] }), [], () => answers.shift()!())
    const user = userEvent.setup()
    const onReload = renderPage()
    await screen.findByText('parts that changed: 2')
    const convert = () => user.click(within(accounts()).getByRole('button', { name: 'Convert names to accounts' }))

    // Act and assert: a change reads the page again; a failure says the server's reason.
    await convert()
    expect(await within(accounts()).findByRole('alert')).toHaveTextContent(
      'The project has changed since the policy was shown, so nothing was converted. What it says now is on screen.',
    )
    expect(onReload).toHaveBeenCalledTimes(1)
    await convert()
    await waitFor(() =>
      expect(within(accounts()).getByRole('alert')).toHaveTextContent(
        'Nothing was converted: GitHub cannot be asked for the account of `alice`: it answered with the status 403; nothing is written',
      ),
    )
    expect(onReload).toHaveBeenCalledTimes(1)
    expect(within(accounts()).queryByRole('list', { name: 'What became of each member' })).toBeNull()
  })

  test('offers no conversion on a read-only server, and none to make where no role names a member by name', async () => {
    // Arrange and act: a page that records nothing.
    const fetcher = server(changed({ named_roles: ['lead'] }))
    const readOnly = render(<PolicySurface snapshot={shown()} reviewer={null} />)
    await screen.findByText('parts that changed: 2')

    // Assert
    expect(screen.queryByRole('region', { name: 'Names and accounts' })).toBeNull()
    expect(screen.queryByRole('button', { name: 'Convert names to accounts' })).toBeNull()
    readOnly.unmount()

    // Arrange and act: a recording page of a policy whose roles hold accounts alone.
    const recording = server(changed())
    renderPage()
    await screen.findByText('parts that changed: 2')

    // Assert: neither page asked for a conversion.
    expect(accounts()).toHaveTextContent('No role names a member by name: there is nothing to convert.')
    expect(screen.queryByRole('button', { name: 'Convert names to accounts' })).toBeNull()
    expect(conversions(fetcher)).toEqual([])
    expect(conversions(recording)).toEqual([])
  })

  test('says that the policy file may have been changed, and reads the page again, when the write failed part-way', async () => {
    // Arrange: the server replaced the file and could not put it back.
    const message = 'failed to write project.inkapolicy: the directory does not sync; left as written: project.inkapolicy'
    server(changed({ named_roles: ['lead'] }), [], () => Response.json({ message, partial: true }, { status: 500 }))
    const user = userEvent.setup()
    const onReload = renderPage()
    await screen.findByText('parts that changed: 2')

    // Act
    await user.click(within(accounts()).getByRole('button', { name: 'Convert names to accounts' }))

    // Assert: not said as a conversion that wrote nothing, and what the file holds now is read.
    const alert = await within(accounts()).findByRole('alert')
    expect(alert).toHaveTextContent(`The conversion did not end: ${message}`)
    expect(alert).toHaveTextContent('The policy file may have been changed.')
    expect(alert).not.toHaveTextContent('Nothing was converted')
    expect(onReload).toHaveBeenCalledTimes(1)
  })

  test('says why there is nothing to review when the project has no policy', async () => {
    // Arrange
    const message = 'the project has no policy: there is no part of a policy to record on'
    server({ kind: 'unavailable', message })

    // Act
    renderPage()

    // Assert
    expect(await screen.findByRole('alert')).toHaveTextContent(message)
  })
})
