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
