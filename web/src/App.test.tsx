import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, test, vi } from 'vitest'

import { edge, node, snapshot, unsigned } from './test/factory'
import { App } from './App'

afterEach(() => vi.unstubAllGlobals())

describe('App', () => {
  test('says so while the argument is loading', () => {
    vi.stubGlobal('fetch', vi.fn(() => new Promise(() => {})))

    render(<App />)

    expect(screen.getByText(/Loading the argument/)).toBeInTheDocument()
  })

  test('shows why the argument could not be loaded instead of an empty graph', async () => {
    vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('offline')))

    render(<App />)

    await waitFor(() => expect(screen.getByRole('alert')).toBeInTheDocument())
    expect(screen.getByText(/could not reach/i)).toBeInTheDocument()
  })

  test('asks for the page again with what was chosen for the queue, and remembers it for the project', async () => {
    const built = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    built.project = 'p'
    const page = { kind: 'argument', ...built }
    const fetcher = vi.fn((url: string) =>
      Promise.resolve(String(url).includes('page') ? Response.json(page) : new Response('', { status: 404 })),
    )
    vi.stubGlobal('fetch', fetcher)
    const user = userEvent.setup()
    render(<App />)
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())

    await user.click(screen.getByText('Filter and order'))
    await user.click(screen.getByRole('checkbox', { name: 'Blocked' }))

    await waitFor(() => expect(fetcher.mock.calls.some(([url]) => String(url).endsWith('page?state=blocked'))).toBe(true))
    expect(window.localStorage.getItem('inka:p:queue.choice')).toContain('blocked')
  })

  test('opens on the review surface, with both surfaces and the count in sight', async () => {
    const page = { kind: 'argument', ...snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')]) }
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json(page)))

    render(<App />)

    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.getByRole('link', { name: 'Review' })).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Graph' })).toBeInTheDocument()
    expect(screen.getByText('established 0/2')).toBeInTheDocument()
  })

  test('names the policy page only for a project with a policy, and opens it on a route of its own', async () => {
    // Arrange: first a project without a policy, then one with.
    const without = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    const withPolicy = { ...without, policy_version: 'sha256:ff' }
    const policy = {
      kind: 'policy',
      proposal: { version: 'sha256:ff', formal: true, named: [], candidates: [], any_formal: true, proposed: null },
      review: {
        version: 'sha256:ff',
        formal: true,
        replaced: null,
        parts: [],
        holds: [],
        abstained: [],
        not_formal: null,
      },
      refused: null,
      records_nothing: null,
      named_roles: [],
    }
    const serving = (page: object) =>
      vi.fn((url: string) =>
        Promise.resolve(
          String(url).includes('api/policy')
            ? Response.json(policy)
            : String(url).includes('page')
              ? Response.json({ kind: 'argument', ...page })
              : new Response('', { status: 404 }),
        ),
      )
    vi.stubGlobal('fetch', serving(without))
    const user = userEvent.setup()
    const first = render(<App />)
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.queryByRole('link', { name: 'Policy' })).toBeNull()
    first.unmount()

    // Act
    vi.stubGlobal('fetch', serving(withPolicy))
    render(<App />)
    await user.click(await screen.findByRole('link', { name: 'Policy' }))

    // Assert: the page of the policy, apart from the review of the argument.
    const page = await screen.findByRole('region', { name: 'Policy review' })
    expect(page).toHaveTextContent('the policy is accepted: version sha256:ff is formal')
    expect(page).toHaveTextContent('no part of the policy has changed')
    expect(window.location.hash).toBe('#/policy')
    expect(screen.queryByRole('navigation', { name: 'Review queue' })).toBeNull()
    window.location.hash = ''
  })

  test('names the page of the items only for an argument that defines one, and opens it on a route of its own', async () => {
    // Arrange: first an argument without an item, then one with a term a node refers to.
    const without = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    const term = {
      id: 'rw',
      kind: 'term' as const,
      name: 'reaction wheel',
      tags: [],
      body: 'A flywheel.',
      pieces: [{ kind: 'text' as const, text: 'A flywheel.' }],
      comment: null,
      figure: null,
      referred_by: ['b'],
      reached_by: [],
    }
    const serving = (page: object) => vi.fn(() => Promise.resolve(Response.json({ kind: 'argument', ...page })))
    vi.stubGlobal('fetch', serving(without))
    const user = userEvent.setup()
    const first = render(<App />)
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.queryByRole('link', { name: 'Items' })).toBeNull()
    first.unmount()

    // Act
    vi.stubGlobal('fetch', serving({ ...without, items: [term] }))
    render(<App />)
    await user.click(await screen.findByRole('link', { name: 'Items' }))

    // Assert
    const item = await screen.findByRole('article', { name: 'term reaction wheel' })
    expect(item).toHaveTextContent('A flywheel.')
    expect(window.location.hash).toBe('#/items')
    await user.click(within(item).getByRole('link', { name: 'b' }))
    await waitFor(() => expect(window.location.hash).toBe('#/review/b'))
    window.location.hash = ''
  })

  test('shows a page of an earlier core, which lists no items and cuts no text into pieces', async () => {
    // Arrange: a page as a core before the terms, figures and tables gives it.
    const { items: _, ...earlier } = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    for (const each of earlier.nodes) {
      const local = each.local as Partial<typeof each.local>
      delete local.items
      delete local.pieces
    }
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'argument', ...earlier })))
    window.history.replaceState(null, '', '#/review/a')

    // Act
    render(<App />)

    // Assert
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.queryByRole('link', { name: 'Items' })).toBeNull()
    expect(screen.getByRole('region', { name: 'Contract content' })).toHaveTextContent('a description')
    window.location.hash = ''
  })

  test('a link followed the moment the page appears is not undone by the redirect that opens the review', async () => {
    // Arrange: a project with a policy, and a reader who follows the link to
    // its page as soon as the link is in the document — before the redirects
    // of the opening render have been made.
    const built = {
      ...snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')]),
      policy_version: 'sha256:ff',
    }
    const policy = {
      kind: 'policy',
      proposal: { version: 'sha256:ff', formal: true, named: [], candidates: [], any_formal: true, proposed: null },
      review: {
        version: 'sha256:ff',
        formal: true,
        replaced: null,
        parts: [],
        holds: [],
        abstained: [],
        not_formal: null,
      },
      refused: null,
      records_nothing: null,
      named_roles: [],
    }
    vi.stubGlobal(
      'fetch',
      vi.fn((url: string) =>
        Promise.resolve(
          String(url).includes('api/policy')
            ? Response.json(policy)
            : String(url).includes('page')
              ? Response.json({ kind: 'argument', ...built })
              : new Response('', { status: 404 }),
        ),
      ),
    )
    const followed = new Promise<void>((resolve) => {
      const observer = new MutationObserver(() => {
        const link = screen.queryByRole('link', { name: 'Policy' })
        if (link === null) return
        observer.disconnect()
        link.click()
        resolve()
      })
      observer.observe(document.body, { childList: true, subtree: true })
    })

    // Act
    render(<App />)
    await followed

    // Assert: the page of the policy, and it stays.
    await screen.findByRole('region', { name: 'Policy review' })
    await new Promise((settle) => setTimeout(settle, 20))
    expect(window.location.hash).toBe('#/policy')
    expect(screen.getByRole('region', { name: 'Policy review' })).toBeInTheDocument()
    window.location.hash = ''
  })

  test('says beside the count how many records the policy leaves out', async () => {
    // Arrange
    const built = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    const rules = [{ rule: 'accept fiat *', filters: ['signed'] }]
    built.left_out = [
      { id: 'sha256:01', label: 'accept', by: unsigned('bob'), target: 'fiat:b', node: 'b', rules },
      { id: 'sha256:02', label: 'accept', by: unsigned('carol'), target: 'fiat:b', node: 'b', rules },
    ]
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'argument', ...built })))

    // Act
    render(<App />)

    // Assert
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.getByText('established 0/2 · records left out by the policy: 2')).toBeInTheDocument()
  })

  test('says that the policy is not accepted, and which parts lack acceptances', async () => {
    // Arrange
    const built = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    built.policy_not_formal = {
      version: 'sha256:aa',
      replacing: [
        {
          replaces: 'sha256:bb',
          formal: true,
          kept_out_by: [],
          kept_out_through: [],
          missing: [{ part: 'role:chief', rules: ['accept policy'] }],
        },
      ],
      holds: [],
    }
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'argument', ...built })))

    // Act
    render(<App />)

    // Assert
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.getByText('established 0/2 · the policy is not accepted')).toBeInTheDocument()
    const notice = screen.getByRole('status', { name: 'The policy is not accepted' })
    expect(notice).toHaveTextContent('the policy is not accepted: its version sha256:aa is not formal')
    expect(notice).toHaveTextContent(
      'to replace sha256:bb, acceptances are missing of: role:chief: the acceptances do not meet the rule `accept policy` of that version',
    )
  })

  test('says nothing of the policy on a page of an earlier core, which has no such field', async () => {
    // Arrange: a page as a core before the formal versions of a policy gives it.
    const { policy_not_formal: _, ...earlier } = snapshot([
      node('a', { mode: 'objective', root: true }),
      node('b'),
      edge('a', 'b'),
    ])
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'argument', ...earlier })))

    // Act
    render(<App />)

    // Assert
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())
    expect(screen.getByText('established 0/2')).toBeInTheDocument()
    expect(screen.queryByRole('status', { name: 'The policy is not accepted' })).toBeNull()
  })

  test('says in one line that a page could not be read again, until it is', async () => {
    // Arrange: read once, then the server cannot be reached, then it can.
    const built = snapshot([node('a', { mode: 'objective', root: true })])
    built.nodes[0]!.side = 'pro'
    const page = { kind: 'argument', ...built }
    const readings: Array<() => Promise<Response>> = [
      () => Promise.resolve(Response.json(page)),
      () => Promise.reject(new TypeError('Failed to fetch')),
      () => Promise.resolve(Response.json(page)),
    ]
    // The page is read in turn; the session is never there.
    const fetcher = vi.fn((url: string) =>
      String(url).includes('page') ? readings.shift()!() : Promise.resolve(new Response('', { status: 404 })),
    )
    vi.stubGlobal('fetch', fetcher)
    render(<App />)
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())

    // Act
    window.dispatchEvent(new Event('focus'))

    // Assert: the review stays, and the line says why.
    expect(
      await screen.findByText(
        /^The page could not be read again: could not reach .*: Failed to fetch\. It is read again when the window comes back\.$/,
      ),
    ).toHaveAttribute('role', 'alert')
    expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument()
    window.dispatchEvent(new Event('focus'))
    await waitFor(() => expect(screen.queryByText(/could not be read again/)).not.toBeInTheDocument())
  })

  test('opens the walk on a failing hold once the server says who records, also when it says so late', async () => {
    // Arrange: a page with a hold that fails the overall result, read
    // before the session answers.
    window.location.hash = ''
    const built = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    for (const each of built.nodes) each.side = 'pro'
    built.queue = { walk: ['b', 'a'], groups: [{ state: 'not_accepted', targets: ['b', 'a'] }] }
    built.failing_holds = [
      {
        id: 'sha256:ff',
        by: unsigned('sato'),
        target: 'objective:gone',
        comment: 'too strong',
        in_force_on: [],
        lost_at: [],
        side: 'pro',
        text: null,
        abstained: false,
        released: false,
        tags: [],
        without_target: true,
        destinations: ['b'],
      },
    ]
    let answerSession: () => void = () => {}
    const session = new Promise<Response>((settle) => {
      answerSession = () => settle(Response.json({ reviewer: { approver: 'iwata', display_name: null, token: 't', certificate: null } }))
    })
    vi.stubGlobal(
      'fetch',
      vi.fn((url: string) =>
        String(url).includes('session') ? session : Promise.resolve(Response.json({ kind: 'argument', ...built })),
      ),
    )
    render(<App />)
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())

    // While the session has not answered, the walk is not pinned to a
    // target, nothing says the server records as nobody, and nothing is offered.
    await new Promise((settle) => setTimeout(settle, 20))
    expect(window.location.hash).toBe('#/review')
    expect(screen.queryByText(/started without --as/)).not.toBeInTheDocument()
    expect(screen.queryByText('read-only')).not.toBeInTheDocument()
    expect(screen.queryByRole('group', { name: 'Decision' })).not.toBeInTheDocument()

    // Act
    answerSession()

    // Assert: the hold comes first, and who records is said.
    await waitFor(() => expect(window.location.hash).toBe('#/review/hold/sha256%3Aff'))
    expect(screen.getByRole('banner')).toHaveTextContent('recording as ? iwata')
    expect(screen.queryByText(/started without --as/)).not.toBeInTheDocument()
  })

  test('names who records as the text it is, with the controls a display name may carry as their code points', async () => {
    // Arrange: a server that signs under a display name with a right-to-left
    // override in it, and a hold that opens the walk.
    window.location.hash = ''
    const built = snapshot([node('a', { mode: 'objective', root: true }), node('b'), edge('a', 'b')])
    for (const each of built.nodes) each.side = 'pro'
    built.queue = { walk: ['b', 'a'], groups: [{ state: 'not_accepted', targets: ['b', 'a'] }] }
    built.failing_holds = [
      {
        id: 'sha256:ff',
        by: unsigned('sato'),
        target: 'objective:gone',
        comment: 'too strong',
        in_force_on: [],
        lost_at: [],
        side: 'pro',
        text: null,
        abstained: false,
        released: false,
        tags: [],
        without_target: true,
        destinations: ['b'],
      },
    ]
    const reviewer = { approver: 'iwata', display_name: 'Iwata ‮Taro', token: 't' }
    vi.stubGlobal(
      'fetch',
      vi.fn((url: string) =>
        Promise.resolve(
          Response.json(String(url).includes('session') ? { reviewer } : { kind: 'argument', ...built }),
        ),
      ),
    )

    // Act
    render(<App />)
    await waitFor(() => expect(window.location.hash).toBe('#/review/hold/sha256%3Aff'))

    // Assert: the masthead and the decision say who records, with the
    // override drawn as its code point and not sent to the page.
    const banner = screen.getByRole('banner')
    expect(banner).toHaveTextContent('recording as ✓ Iwata <U+202E>Taro <iwata>')
    expect(banner.textContent).not.toContain('‮')
    expect(within(banner).getByRole('img', { name: 'control character U+202E' })).toHaveClass('stand-in')
    const decision = await screen.findByRole('group', { name: 'Decision' })
    expect(decision).toHaveTextContent('Recording as ✓ Iwata <U+202E>Taro <iwata>')
    expect(decision.textContent).not.toContain('‮')
  })

  test('says a server records as nobody once it has said so', async () => {
    window.location.hash = ''
    const built = snapshot([node('a', { mode: 'objective', root: true })])
    let answerSession: () => void = () => {}
    const session = new Promise<Response>((settle) => {
      answerSession = () => settle(Response.json({ reviewer: null }))
    })
    vi.stubGlobal(
      'fetch',
      vi.fn((url: string) =>
        String(url).includes('session') ? session : Promise.resolve(Response.json({ kind: 'argument', ...built })),
      ),
    )
    render(<App />)
    await waitFor(() => expect(screen.getByRole('navigation', { name: 'Review queue' })).toBeInTheDocument())

    // Before the answer, the page says nothing of it.
    expect(screen.queryByText('read-only')).not.toBeInTheDocument()

    answerSession()

    await waitFor(() => expect(screen.getByText('read-only')).toBeInTheDocument())
    expect(screen.getByText(/This server was started without --as/)).toBeInTheDocument()
  })

  test('shows the findings of a project that does not check, each with where it points', async () => {
    const findings = [
      {
        severity: 'error',
        message: 'expected a description fence',
        location: { path: 'argument/a.inka', line: 3, column: 5 },
      },
      { severity: 'error', message: 'no objective block found', location: null },
    ]
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(Response.json({ kind: 'rejected', findings })))

    render(<App />)

    await waitFor(() => expect(screen.getByRole('alert')).toBeInTheDocument())
    expect(screen.getByText('argument/a.inka:3:5')).toBeInTheDocument()
    expect(screen.getByText('expected a description fence')).toBeInTheDocument()
    expect(screen.getByText('no objective block found')).toBeInTheDocument()
  })
})
