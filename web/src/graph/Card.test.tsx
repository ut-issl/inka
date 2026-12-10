import { render, screen } from '@testing-library/react'
import { ReactFlowProvider, type NodeProps } from '@xyflow/react'
import { describe, expect, test } from 'vitest'

import type { NodeData } from '../generated/NodeData'
import type { Status } from '../generated/Status'
import { viewOf } from '../model/view'
import { defeater, edge, node, snapshot } from '../test/factory'
import { Card, type CardNode } from './Card'
import { edgeLook } from './CardGraph'
import { hungAsDefeaters, visibleEdges } from './visibility'

/** The root rests on a ground and is argued against by a doubt. */
function argued() {
  const page = snapshot([
    node('root', { mode: 'objective', root: true }),
    node('ground', { mode: 'fiat' }),
    node('doubt', { mode: 'fiat' }),
    edge('root', 'ground'),
    defeater('root', 'doubt'),
  ])
  for (const each of page.nodes) each.side = each.id === 'doubt' ? 'con' : 'pro'
  return viewOf(page).nodes
}

/** One card, as the canvas draws it; the node lists and is listed by nothing, so it has no handle. */
function card(of: NodeData, status: Status, isDefeater: boolean) {
  const shown = { ...of, parents: [], children: [], status }
  const props = {
    data: {
      node: shown,
      expanded: false,
      unreachable: false,
      defeater: isDefeater,
      selected: false,
      onToggle: () => {},
      onSelect: () => {},
    },
  } as unknown as NodeProps<CardNode>
  const { container } = render(
    <ReactFlowProvider>
      <Card {...props} />
    </ReactFlowProvider>,
  )
  return container.querySelector('.card')!
}

describe('defeaters on the graph', () => {
  test('the edge to a defeater is told apart from one to a supporter, in words', () => {
    const nodes = argued()
    const edges = visibleEdges(nodes, ['root', 'ground', 'doubt'], new Set(['root']))
    expect(edges).toEqual([
      { source: 'root', target: 'ground', commented: false, defeater: false },
      { source: 'root', target: 'doubt', commented: false, defeater: true },
    ])

    expect(edgeLook('root', 'ground', false, false)).toEqual({})
    expect(edgeLook('root', 'doubt', false, true)).toEqual({
      label: 'defeater',
      ariaLabel: 'doubt argues against root as a defeater',
      className: 'edge--defeater',
    })
    expect(edgeLook('root', 'doubt', true, true)).toMatchObject({
      label: 'defeater //',
      className: 'edge--defeater edge--commented',
    })
  })

  test("a defeater's card says that it is one and its state, apart from a supporter's", () => {
    const nodes = argued()
    expect([...hungAsDefeaters(nodes)]).toEqual(['doubt'])

    const supporter = card(nodes.get('ground')!, { state: 'established' }, false)
    expect(supporter).not.toHaveClass('card--defeater')
    expect(supporter).not.toHaveTextContent('defeater')

    const standing = card(nodes.get('doubt')!, { state: 'defeater_standing', reasons: [] }, true)
    expect(standing).toHaveClass('card--defeater', 'card--defeater_standing')
    expect(standing).toHaveTextContent('defeater')
    expect(standing).toHaveTextContent('✕ Defeater standing')
  })

  test('a defeater that stands and one that is resolved differ in word, symbol and shading', () => {
    const nodes = argued()
    const standing = card(nodes.get('doubt')!, { state: 'defeater_standing', reasons: [] }, true)
    const resolved = card(nodes.get('doubt')!, { state: 'defeater_resolved' }, true)

    expect(standing).toHaveClass('card--defeater_standing')
    expect(resolved).toHaveClass('card--defeater_resolved')
    expect(resolved).toHaveTextContent('✓ Defeater resolved')
    // The symbol repeats the word, which is what is read out.
    expect(screen.getAllByText('✓', { exact: false })[0]).toHaveAttribute('aria-hidden', 'true')
  })
})
