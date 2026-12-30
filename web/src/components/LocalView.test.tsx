import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, test } from 'vitest'

import type { HoldData } from '../generated/HoldData'
import type { LeftOutRecord } from '../generated/LeftOutRecord'
import type { NodeData } from '../generated/NodeData'
import { defeater, edge, node, signed, snapshot, unsigned } from '../test/factory'
import { expectInert, PAYLOADS } from '../test/hostile'
import { LocalView } from './LocalView'

const page = snapshot([
  node('parent', {
    mode: 'structure',
    description: 'The pointing budget **closes**.',
    comments: { block: 'shared with the thermal argument', children: 'one per error source' },
    deadline: { until: 'FM', promote: 'bind' },
  }),
  node('zeta', { description: 'zeta contract' }),
  node('alpha', { description: 'alpha contract' }),
  node('deep', { mode: 'fiat', description: 'never shown from the parent' }),
  edge('parent', 'zeta'),
  edge('parent', 'alpha', 'the dominant term'),
  edge('zeta', 'deep'),
])
const parent = page.nodes.find((candidate) => candidate.id === 'parent')!

describe('LocalView', () => {
  test('lists the records the policy leaves out on the node, and of a hold in force on it, apart from the contract', () => {
    // Arrange: an acceptance left out on `parent`, a release of a hold in
    // force on it, and an acceptance left out on another node.
    const hold: HoldData = {
      id: 'sha256:aa',
      by: unsigned('sato'),
      comment: 'not given',
      target: 'structure:parent',
      text: null,
      abstained: false,
      released: false,
      tags: [],
      without_target: false,
      same_as_now: true,
      remaining_holders: [],
    }
    const held = { ...parent, holds: [hold] }
    const rule = { rule: 'accept structure *', filters: ['signed'] }
    const target = 'structure:parent'
    const leftOut: LeftOutRecord[] = [
      { id: 'sha256:01', label: 'accept', by: unsigned('bob'), target, node: 'parent', rules: [rule] },
      { id: 'sha256:02', label: 'release', by: unsigned('dave'), target, hold: 'sha256:aa', rules: [rule] },
      { id: 'sha256:03', label: 'accept', by: unsigned('bob'), target: 'structure:zeta', node: 'zeta', rules: [rule] },
    ]

    // Act
    render(<LocalView node={held} leftOut={leftOut} />)

    // Assert
    const section = screen.getByRole('region', { name: 'Records left out by the policy' })
    expect(section).toHaveTextContent('records left out by the policy: 2')
    expect(within(section).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'accept by ? bob in inka serve on parent: left out by the rule `accept structure *` of the policy: not signed',
      'release by ? dave in inka serve of hold sha256:aa: left out by the rule `accept structure *` of the policy: not signed',
    ])
    expect(within(screen.getByRole('region', { name: 'Contract content' })).queryByText(/left out/)).toBeNull()
  })

  test('lists a record past its own until on the node with the phase it names and the current one', () => {
    // Arrange
    const leftOut: LeftOutRecord[] = [
      {
        id: 'sha256:01',
        label: 'accept',
        by: unsigned('bob'),
        target: 'structure:parent',
        node: 'parent',
        rules: [],
        until: { phase: 'M1', current: 'M2', listed: true },
      },
    ]

    // Act
    render(<LocalView node={parent} leftOut={leftOut} />)

    // Assert
    const section = screen.getByRole('region', { name: 'Records left out by the policy' })
    expect(within(section).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'accept by ? bob in inka serve on parent: left out by its own until:M1: the current phase `M2` is past it',
    ])
  })

  test('shows nothing of records left out when none is on the node', () => {
    render(<LocalView node={parent} leftOut={[]} />)

    expect(screen.queryByRole('region', { name: 'Records left out by the policy' })).toBeNull()
  })


  test.each(PAYLOADS)('shows %s as text wherever the argument or a record can put it', (_name, payload) => {
    // Arrange: the payload in every description, comment, evidence target,
    // contract body and record comment a local view shows.
    const hostile = snapshot([
      node('target', {
        mode: 'structure',
        description: payload,
        comments: { block: payload, children: payload, defeaters: payload, until: payload, promote: payload },
        deadline: { until: 'FM', promote: 'bind' },
      }),
      node('doubt', { mode: 'fiat', description: payload }),
      node('bound', {
        mode: 'bind',
        description: payload,
        evidence: { kind: 'test', target: payload, body: payload },
        comments: { test: payload },
      }),
      node('declined', { mode: 'fiat', description: payload }),
      edge('target', 'bound', payload),
      edge('target', 'declined', payload),
      defeater('target', 'doubt', payload),
    ])
    const find = (id: string) => hostile.nodes.find((candidate) => candidate.id === id)!
    find('bound').status = {
      state: 'blamed',
      reasons: [
        { cause: 'missing_evidence', target: payload },
        { cause: 'no_evidence_configured', target: payload },
      ],
    }
    find('bound').review = {
      state: 'blocked',
      reasons: [
        { cause: 'missing_evidence', target: payload },
        { cause: 'no_evidence_configured', target: payload },
      ],
      held_by: [signed(payload, payload)],
    }
    find('declined').status = {
      state: 'blamed',
      reasons: [{ cause: 'on_hold', by: unsigned('iwata'), comment: payload, target: 'fiat:declined' }],
    }
    find('declined').review = { state: 'on_hold', by: [unsigned('iwata')], undecided: false }
    const nodes = new Map(hostile.nodes.map((each) => [each.id, each]))

    for (const id of ['target', 'bound', 'declined']) {
      // Act
      const { container, unmount } = render(<LocalView node={find(id)} nodes={nodes} />)

      // Assert
      expectInert(container)
      unmount()
    }
  })

  test('shows who holds a node, why and where the hold was placed as the text it is', () => {
    for (const [, payload] of PAYLOADS) {
      const hostile = snapshot([node('held', { mode: 'fiat' }), node('doubt', { mode: 'fiat' })])
      const [held, doubt] = [hostile.nodes[0]!, hostile.nodes[1]!]
      const reason = { cause: 'on_hold', by: signed(payload, payload), comment: payload, target: payload } as const
      held.status = { state: 'blamed', reasons: [reason] }
      held.review = { state: 'on_hold', by: [signed(payload, payload)], undecided: true }
      doubt.status = { state: 'defeater_standing', reasons: [reason] }

      for (const shown of [held, doubt]) {
        const { container, unmount } = render(<LocalView node={shown} />)

        expect(container.textContent).toContain(`on hold by ✓ ${payload} <${payload}> in inka serve, placed on ${payload}: ${payload}`)
        expectInert(container)
        unmount()
      }
    }
  })

  test('names the state of a node of the con side in the words of the documents', () => {
    const page = snapshot([node('standing', { mode: 'fiat' }), node('waiting', { mode: 'fiat' }), node('resolved', { mode: 'fiat' })])
    const [standing, waiting, resolved] = [page.nodes[0]!, page.nodes[1]!, page.nodes[2]!]
    standing.status = { state: 'defeater_standing', reasons: [{ cause: 'defeater_standing' }] }
    waiting.status = { state: 'defeater_standing', reasons: [] }
    resolved.status = { state: 'defeater_resolved' }

    const first = render(<LocalView node={standing} />)
    expect(screen.getByText('Defeater standing')).toBeInTheDocument()
    expect(screen.getByText(/^the counterclaim stands/)).toBeInTheDocument()
    first.unmount()

    const second = render(<LocalView node={waiting} />)
    expect(screen.getByText('Defeater standing')).toBeInTheDocument()
    expect(screen.getByText('nothing it lists defeats it yet')).toBeInTheDocument()
    second.unmount()

    render(<LocalView node={resolved} />)
    expect(screen.getByText('Defeater resolved')).toBeInTheDocument()
    expect(screen.queryByText('Established')).not.toBeInTheDocument()
  })

  test('shows a comment of the argument as the text it is', () => {
    const comment = '<script>steal()</script> ![x](https://outside.invalid/x.png)'
    const hostile = snapshot([node('target', { comments: { block: comment } })])

    const { container } = render(<LocalView node={hostile.nodes[0]!} />)

    expect(container.querySelector('.local__comment')).toHaveTextContent(`// ${comment}`)
    expectInert(container)
  })

  test('names the target with its status and review state, in words', () => {
    render(<LocalView node={parent} />)

    expect(screen.getByRole('heading', { name: 'structure:parent' })).toBeInTheDocument()
    expect(screen.getByText('Not established')).toBeInTheDocument()
    expect(screen.getByText('not accepted')).toBeInTheDocument()
    expect(screen.getByText('no acceptance covers the current content')).toBeInTheDocument()
  })

  test('shows the content in the order `inka review` prints it', () => {
    render(<LocalView node={parent} />)

    const contract = screen.getByRole('region', { name: 'Contract content' })
    const text = contract.textContent ?? ''
    const order = [
      '// shared with the thermal argument',
      'The pointing budget closes.',
      '// one per error source',
      'supporters:',
      'zeta contract',
      '// the dominant term',
      'alpha contract',
      'until:',
      'FM',
      'promote:',
      'bind',
    ].map((piece) => text.indexOf(piece))

    expect(order.every((position) => position >= 0)).toBe(true)
    expect([...order].sort((a, b) => a - b)).toEqual(order)
  })

  test('lists the direct children in declaration order, each under the comment on its entry', () => {
    render(<LocalView node={parent} />)

    const children = within(screen.getByRole('region', { name: 'Contract content' })).getAllByRole('listitem')
    expect(children.map((child) => child.textContent)).toEqual([
      expect.stringContaining('zeta'),
      expect.stringContaining('// the dominant term'),
    ])
  })

  /** `claim` rests on `ground` and is argued against by `doubt` and `second`. */
  const argued = snapshot([
    node('claim', {
      description: 'The margin is ten percent.',
      comments: { children: 'what it rests on', defeaters: 'raised at the design review' },
      deadline: { until: 'FM' },
    }),
    node('ground', { mode: 'fiat', description: 'ground contract' }),
    node('doubt', { mode: 'fiat', description: 'The margin was **never** measured.' }),
    node('second', { mode: 'fiat', description: 'second doubt contract' }),
    node('answer', { mode: 'fiat', description: 'never shown from the claim' }),
    edge('claim', 'ground'),
    defeater('claim', 'doubt', 'raised by the thermal team'),
    defeater('claim', 'second'),
    defeater('doubt', 'answer'),
  ])
  const claim = argued.nodes.find((candidate) => candidate.id === 'claim')!

  test('shows each direct defeater with its description and the comment on its entry', () => {
    render(<LocalView node={claim} nodes={new Map(argued.nodes.map((each) => [each.id, each]))} />)

    const contract = screen.getByRole('region', { name: 'Contract content' })
    const defeaters = within(contract).getByRole('list', { name: 'defeaters' })
    const entries = within(defeaters).getAllByRole('listitem')
    expect(entries).toHaveLength(2)
    // The first under the comment on its entry, its description drawn as a
    // child's is; the second with no comment.
    expect(entries[0]).toHaveTextContent('// raised by the thermal team')
    expect(entries[0]).toHaveTextContent('doubt')
    expect(entries[0]).toHaveTextContent('The margin was never measured.')
    expect(within(entries[0]!).getByText('never').tagName).toBe('STRONG')
    expect(entries[1]).toHaveTextContent('second doubt contract')
    expect(entries[1]!.querySelector('.local__comment')).toBeNull()
    // Nothing deeper: the answer to the doubt is not this node's to show.
    expect(contract).not.toHaveTextContent('never shown from the claim')
  })

  test('puts the defeaters after the children and before the deadline, under their own name', () => {
    render(<LocalView node={claim} />)

    const text = screen.getByRole('region', { name: 'Contract content' }).textContent ?? ''
    const order = [
      'The margin is ten percent.',
      '// what it rests on',
      'supporters:',
      'ground contract',
      '// raised at the design review',
      'defeaters:',
      '// raised by the thermal team',
      'The margin was never measured.',
      'second doubt contract',
      'until:',
    ].map((piece) => text.indexOf(piece))

    expect(order.every((position) => position >= 0)).toBe(true)
    expect([...order].sort((a, b) => a - b)).toEqual(order)
    // The two lists are told apart by their names, in words.
    expect(screen.getByRole('list', { name: 'supporters' })).toHaveTextContent('ground contract')
    expect(screen.getByRole('list', { name: 'supporters' })).not.toHaveTextContent('never measured')
  })

  test('shows a defeater on a node that lists nothing else', () => {
    const page = snapshot([
      node('leaf', { mode: 'fiat', description: 'taken as given' }),
      node('doubt', { mode: 'fiat', description: 'it was never given' }),
      defeater('leaf', 'doubt'),
    ])

    render(<LocalView node={page.nodes.find((candidate) => candidate.id === 'leaf')!} />)

    expect(screen.queryByRole('list', { name: 'children' })).toBeNull()
    expect(screen.getByRole('list', { name: 'defeaters' })).toHaveTextContent('it was never given')
  })

  test('draws nothing for the defeaters of a node that has none', () => {
    // The page says so with `null`.
    expect(parent.local.defeaters).toBeNull()

    render(<LocalView node={parent} />)

    const contract = screen.getByRole('region', { name: 'Contract content' })
    expect(contract).not.toHaveTextContent('defeaters')
    expect(screen.queryByRole('list', { name: 'defeaters' })).toBeNull()
  })

  test('shows nothing deeper than the direct children', () => {
    render(<LocalView node={parent} />)

    expect(screen.queryByText('never shown from the parent')).toBeNull()
    expect(screen.queryByText('deep')).toBeNull()
  })

  test('shows a bind’s evidence reference under the comment on its own property', () => {
    const bound = snapshot([
      node('bound', {
        mode: 'bind',
        evidence: { kind: 'test', target: 'tests/hash.rs::golden' },
        comments: { test: 'the golden vectors' },
      }),
    ]).nodes[0]!

    render(<LocalView node={bound} />)

    const contract = screen.getByRole('region', { name: 'Contract content' }).textContent ?? ''
    expect(contract.indexOf('// the golden vectors')).toBeLessThan(contract.indexOf('test:'))
    expect(screen.getByText('"tests/hash.rs::golden"')).toBeInTheDocument()
  })

  test('shows the contract body of a test in full under its reference, as source', () => {
    // Arrange: a body with a blank line, indentation and a tab.
    const text = '#[test]\nfn holds() {\n\n    let margin = 3;\n\tassert!(margin > 0);\n}'
    const bound = snapshot([
      node('bound', {
        mode: 'bind',
        evidence: { kind: 'test', target: 'tests/margin.rs::holds', body: text },
      }),
    ]).nodes[0]!

    // Act
    render(<LocalView node={bound} />)

    // Assert: all of it, verbatim, inside the contract content and after the reference.
    const contract = screen.getByRole('region', { name: 'Contract content' })
    const body = within(contract).getByRole('figure', { name: 'Contract body' })
    expect(body.querySelector('code')?.textContent).toBe(text)
    expect(screen.queryByRole('button', { name: /body/i })).toBeNull()
    const order = contract.textContent ?? ''
    expect(order.indexOf('"tests/margin.rs::holds"')).toBeLessThan(order.indexOf('fn holds()'))
  })

  test('shows no body for a bind whose evidence is not there', () => {
    const bound = snapshot([
      node('bound', { mode: 'bind', evidence: { kind: 'test', target: 'tests/margin.rs::holds' } }),
    ]).nodes[0]!

    render(<LocalView node={bound} />)

    expect(screen.getByText('"tests/margin.rs::holds"')).toBeInTheDocument()
    expect(screen.queryByRole('figure', { name: 'Contract body' })).toBeNull()
  })

  test('puts the source of a description one control away from its rendering', async () => {
    const user = userEvent.setup()
    const spaced = snapshot([node('spaced', { description: 'one\ntwo   three' })]).nodes[0]!
    render(<LocalView node={spaced} />)
    expect(screen.getByText('one two three')).toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: 'Source' }))

    expect(document.querySelector('pre')?.textContent).toBe('one\ntwo   three')
    expect(screen.getByRole('button', { name: 'Rendered' })).toHaveAttribute('aria-pressed', 'true')
  })

  /** A bind every text of which carries a character that is not drawn as written. */
  function bindWithControls(override = '‮') {
    const built = snapshot([
      node('bound', {
        mode: 'bind',
        description: `the margin ${override}holds`,
        evidence: { kind: 'test', target: `t::${override}holds`, body: 'fn holds() {\r\n    clear("\u001b[2J");\rlone\n}' },
        comments: { block: `on the ⁦block`, test: 'the rig ‭test', children: 'what it ‪stands on' },
        deadline: { until: 'M‬1', promote: 'bind' },
      }),
      node('ground', { mode: 'fiat', description: 'a ⁧ground' }),
      edge('bound', 'ground', 'why ⁩this one'),
    ])
    return built.nodes[0]!
  }

  const NOT_DRAWN = /[\0-\x08\x0B-\x1F\x7F-\x9F‪-‮⁦-⁩]/

  test('draws every character that is not drawn as written as its code point, in every text of the local view', () => {
    const { container } = render(<LocalView node={bindWithControls()} />)

    // Assert: the description, the comments, the evidence target, the
    // contract body, the entry and its comment, and the phase.
    const contract = screen.getByRole('region', { name: 'Contract content' })
    expect(contract).toHaveTextContent('the margin <U+202E>holds')
    expect(contract).toHaveTextContent('// on the <U+2066>block')
    expect(contract).toHaveTextContent('// the rig <U+202D>test')
    expect(contract).toHaveTextContent('"t::<U+202E>holds"')
    expect(contract).toHaveTextContent('// what it <U+202A>stands on')
    expect(contract).toHaveTextContent('// why <U+2069>this one')
    expect(contract).toHaveTextContent('a <U+2067>ground')
    expect(contract).toHaveTextContent('until: M<U+202C>1')
    const body = within(contract).getByRole('figure', { name: 'Contract body' })
    expect(body.querySelector('code')?.textContent).toBe('fn holds() {\n    clear("<U+001B>[2J");<U+000D>lone\n}')
    // Each is an element of its own, named, and none is on the page as itself.
    expect(container.textContent).not.toMatch(NOT_DRAWN)
    const standIns = [...container.querySelectorAll('.stand-in')]
    expect(standIns).toHaveLength(10)
    for (const standIn of standIns) {
      expect(standIn).toHaveAttribute('role', 'img')
      expect(standIn.getAttribute('aria-label')).toBe(`control character ${standIn.textContent?.slice(1, -1)}`)
    }
    expectInert(container)
  })

  test('ends a line of a contract body at CRLF as at a line feed, as its hash does', () => {
    const bound = snapshot([
      node('bound', { mode: 'bind', evidence: { kind: 'test', target: 't::holds', body: 'one\r\ntwo\r\n' } }),
    ]).nodes[0]!

    const { container } = render(<LocalView node={bound} />)

    expect(container.querySelector('.local__body-text code')?.textContent).toBe('one\ntwo\n')
    expect(container.querySelector('.stand-in')).toBeNull()
  })

  test('shows the same stand-ins in the source of a description as in its rendering', async () => {
    const user = userEvent.setup()
    const text = 'first ‮line\u001b[2J\n\n- an item⁦'
    const shown = snapshot([node('shown', { description: text })]).nodes[0]!
    const { container } = render(<LocalView node={shown} />)
    const standIns = () => [...container.querySelectorAll('.description .stand-in')].map((standIn) => standIn.outerHTML)
    const rendered = standIns()
    expect(rendered).toHaveLength(3)
    expect(container.querySelector('.description li')).toHaveTextContent('an item<U+2066>')

    await user.click(screen.getByRole('button', { name: 'Source' }))

    expect(container.querySelector('pre.description__source')?.textContent).toBe(
      'first <U+202E>line<U+001B>[2J\n\n- an item<U+2066>',
    )
    expect(standIns()).toEqual(rendered)
    expect(container.textContent).not.toMatch(NOT_DRAWN)
  })

  test('shows two local views that differ only in such a character differently', () => {
    // What a reader gets of a view: its text, and its stand-ins as they are
    // drawn. The whole markup is no measure: two renders of one view differ
    // in the ids React gives their controls.
    const read = (override: string) => {
      const view = render(<LocalView node={bindWithControls(override)} />)
      const text = view.container.textContent
      const standIns = [...view.container.querySelectorAll('.stand-in')].map((standIn) => standIn.outerHTML)
      view.unmount()
      return { text, standIns }
    }

    expect(read('‮')).toEqual(read('‮'))
    expect(read('‮').text).not.toBe(read('').text)
    expect(read('‮').standIns).not.toEqual(read('').standIns)
    expect(read('‮').text).not.toBe(read('‭').text)
    expect(read('‮').standIns).not.toEqual(read('‭').standIns)
  })

  test('shows a character reference in the source of a description as it is written', async () => {
    const user = userEvent.setup()
    const shown = snapshot([node('shown', { description: 'abc&#x202E;def' })]).nodes[0]!
    const { container } = render(<LocalView node={shown} />)
    // Rendered, the reference is the character it names, drawn as its stand-in.
    expect(container.querySelector('.description .md')).toHaveTextContent('abc<U+202E>def')
    expect(container.querySelectorAll('.description .stand-in')).toHaveLength(1)

    await user.click(screen.getByRole('button', { name: 'Source' }))

    // The source is the text that was hashed: seven plain characters.
    expect(container.querySelector('pre.description__source')?.textContent).toBe('abc&#x202E;def')
    expect(container.querySelector('.description .stand-in')).toBeNull()
  })

  test('names a child whose id carries such a character by its code point, in the name of its status too', () => {
    const built = snapshot([node('top', { mode: 'structure' }), node('le‮af', { mode: 'fiat' }), edge('top', 'le‮af')])
    const nodes = new Map(built.nodes.map((candidate) => [candidate.id, candidate]))

    render(<LocalView node={nodes.get('top')!} nodes={nodes} />)

    expect(screen.getByRole('note', { name: 'Status of le<U+202E>af' })).toBeInTheDocument()
  })

  test('says where each child stands, and why a blamed one is blamed', () => {
    const nodes = new Map(page.nodes.map((candidate) => [candidate.id, candidate]))
    nodes.set('zeta', {
      ...nodes.get('zeta')!,
      status: { state: 'blamed', reasons: [{ cause: 'missing_evidence', target: 'tests/zeta.rs' }] },
    })
    nodes.set('alpha', { ...nodes.get('alpha')!, status: { state: 'unestablished' }, blamed_below: 2 })

    render(<LocalView node={parent} nodes={nodes} />)

    const [zeta, alpha] = within(screen.getByRole('region', { name: 'Contract content' })).getAllByRole('listitem')
    expect(within(zeta!).getByText('Not established')).toBeInTheDocument()
    expect(within(zeta!).getByText('no imported test evidence provides `tests/zeta.rs`')).toBeInTheDocument()
    // A child of a project that imports no test evidence is said to, in
    // other words.
    nodes.set('zeta', {
      ...nodes.get('zeta')!,
      status: { state: 'blamed', reasons: [{ cause: 'no_evidence_configured', target: 'tests/zeta.rs' }] },
    })
    render(<LocalView node={parent} nodes={nodes} />)
    expect(
      screen.getByText('the project imports no test evidence: nothing provides `tests/zeta.rs`'),
    ).toBeInTheDocument()
    expect(within(alpha!).getByText('Not established')).toBeInTheDocument()
    expect(within(alpha!).getByText('2 nodes below it are blamed')).toBeInTheDocument()
  })

  test('says who holds a structure child and not why, and quotes the comment on any other', () => {
    const declined: NodeData['status'] = {
      state: 'blamed',
      reasons: [{ cause: 'on_hold', by: unsigned('sato'), comment: 'the split is wrong', target: 'structure:zeta' }],
    }
    const nodes = new Map(page.nodes.map((candidate) => [candidate.id, candidate]))
    nodes.set('zeta', { ...nodes.get('zeta')!, mode: 'structure', status: declined })
    nodes.set('alpha', { ...nodes.get('alpha')!, mode: 'fiat', status: declined })

    render(<LocalView node={parent} nodes={nodes} />)

    const [zeta, alpha] = within(screen.getByRole('region', { name: 'Contract content' })).getAllByRole('listitem')
    expect(within(zeta!).getByText('on hold by ? sato in inka serve')).toBeInTheDocument()
    expect(
      within(alpha!).getByText('on hold by ? sato in inka serve, placed on structure:zeta: the split is wrong'),
    ).toBeInTheDocument()
  })

  test('gives an established child its status and nothing more', () => {
    const nodes = new Map(page.nodes.map((candidate) => [candidate.id, candidate]))
    nodes.set('zeta', { ...nodes.get('zeta')!, status: { state: 'established' } })

    render(<LocalView node={parent} nodes={nodes} />)

    const [zeta] = within(screen.getByRole('region', { name: 'Contract content' })).getAllByRole('listitem')
    expect(within(zeta!).getByText('Established')).toBeInTheDocument()
    expect(zeta!.querySelector('.local__child-status')).toBeNull()
  })

  test('draws a reference to a child the way the surface asks', () => {
    render(<LocalView node={parent} reference={(id) => <a href={`#${id}`}>{id}</a>} />)

    expect(screen.getByRole('link', { name: 'alpha' })).toHaveAttribute('href', '#alpha')
  })
})
