/**
 * The graph surface's canvas: the visible cards, laid out top-down, with an
 * edge from each parent to each of its visible children.
 *
 * The canvas itself — pan, zoom, edges with arrowheads, cards as DOM elements
 * — is React Flow's. What is on it is decided in two pure steps this component
 * only connects: `visibility` says which nodes are shown, and `layout` says
 * where, from the sizes the cards turn out to have once drawn.
 *
 * The pan and zoom are remembered for the project whenever the view comes to
 * rest. The first layout after the canvas is drawn again puts the view back
 * where it was left instead of framing it, unless the selected card would be
 * out of sight there.
 */

import {
  Background,
  Controls,
  MarkerType,
  ReactFlow,
  ReactFlowProvider,
  useNodesInitialized,
  useNodesState,
  useReactFlow,
  useViewportStore,
  type Edge,
} from '@xyflow/react'
import { useCallback, useEffect, useMemo, useRef } from 'react'

import '@xyflow/react/dist/style.css'

import type { NodeData } from '../generated/NodeData'
import { rememberedViewport, rememberViewport, type Viewport } from '../model/remembered'
import { Card, type CardNode } from './Card'
import { layoutCards } from './layout'
import { hungAsDefeaters, visibleEdges } from './visibility'

const nodeTypes = { card: Card }

interface Props {
  readonly nodes: ReadonlyMap<string, NodeData>
  /** The visible node ids, parents before children. */
  readonly visible: readonly string[]
  readonly expanded: ReadonlySet<string>
  readonly unreachable: ReadonlySet<string>
  /** The node whose local view is open beside the graph, if any. */
  readonly selectedId: string | undefined
  readonly onToggle: (id: string) => void
  readonly onSelect: (id: string) => void
  /** A tap on the empty background. */
  readonly onClear: () => void
  /** Changes whenever the room the canvas has changes, so the view is framed again. */
  readonly frame?: unknown
  /** The project the viewport is remembered for; none remembers nothing. */
  readonly project?: string | undefined
}

/** What sets an edge apart: a comment on its entry, and its being one to a defeater. */
export function edgeLook(source: string, target: string, commented: boolean, defeater: boolean) {
  if (!commented && !defeater) return {}
  const label = [defeater ? 'defeater' : '', commented ? '//' : ''].filter((part) => part !== '').join(' ')
  const said = [
    defeater ? `${target} argues against ${source} as a defeater` : `${source} to ${target}`,
    commented ? 'the entry carries a comment' : '',
  ]
    .filter((part) => part !== '')
    .join(': ')
  const className = [defeater ? 'edge--defeater' : '', commented ? 'edge--commented' : ''].filter((part) => part !== '').join(' ')
  return { label, ariaLabel: said, className }
}

export function CardGraph(props: Props) {
  return (
    <ReactFlowProvider>
      <Canvas {...props} />
    </ReactFlowProvider>
  )
}

function Canvas({ nodes, visible, expanded, unreachable, selectedId, onToggle, onSelect, onClear, frame, project }: Props) {
  const flow = useReactFlow<CardNode>()
  const [cards, setCards, onCardsChange] = useNodesState<CardNode>([])
  const measured = useNodesInitialized()
  const defeaters = useMemo(() => hungAsDefeaters(nodes), [nodes])
  /** The set of cards the positions on screen were computed for. */
  const laidOut = useRef('')
  const selectedRef = useRef(selectedId)
  selectedRef.current = selectedId
  /** The view as it was left, put back by the first layout and then not again. */
  const restore = useRef<Viewport | undefined>(rememberedViewport(project))
  const width = useViewportStore((state) => state.width)
  const height = useViewportStore((state) => state.height)
  const size = useRef({ width, height })
  size.current = { width, height }

  // The cards on the canvas follow the visible set. A card keeps the position
  // it has; a new one waits, unseen, until the layout has placed it.
  useEffect(() => {
    setCards((current) => {
      const placed = new Map(current.map((card) => [card.id, card]))
      return visible.flatMap((id) => {
        const node = nodes.get(id)
        if (!node) return []
        const before = placed.get(id)
        return [
          {
            id,
            type: 'card' as const,
            position: before?.position ?? { x: 0, y: 0 },
            draggable: false,
            connectable: false,
            style: { opacity: before ? 1 : 0 },
            data: {
              node,
              expanded: expanded.has(id),
              unreachable: unreachable.has(id),
              defeater: defeaters.has(id),
              selected: id === selectedId,
              onToggle,
              onSelect,
            },
          },
        ]
      })
    })
  }, [nodes, visible, expanded, unreachable, defeaters, selectedId, onToggle, onSelect, setCards])

  const edges = useMemo<Edge[]>(
    () =>
      visibleEdges(nodes, visible, expanded).map(({ source, target, commented, defeater }) => ({
        id: `${source}->${target}`,
        source,
        target,
        type: 'smoothstep',
        selectable: false,
        focusable: false,
        markerEnd: { type: MarkerType.ArrowClosed },
        // An entry that carries a comment says so on its edge; the comment
        // itself is read in the parent's local view. An edge to a defeater
        // is dashed and says that it is one: the dash does not say it alone.
        ...edgeLook(source, target, commented, defeater),
      })),
    [nodes, visible, expanded],
  )

  /**
   * Frames the view: the whole graph, or, with a node selected, that node
   * and what surrounds it.
   */
  const reframe = useCallback(() => {
    const focus = selectedRef.current
    if (focus !== undefined && flow.getNode(focus)) {
      void flow.fitView({ nodes: [{ id: focus }], padding: 3.5, duration: 200, maxZoom: 1 })
    } else {
      void flow.fitView({ padding: 0.1, duration: 200, maxZoom: 1 })
    }
  }, [flow])

  // A selection made elsewhere — the sidebar, a link in a local view — may be
  // of a card that is already placed but out of sight, and the room the
  // canvas has may change under it. Neither moves a card, so no layout runs;
  // the view is framed again all the same. A card still waiting for its
  // layout is framed when that layout lands.
  useEffect(() => {
    if (selectedId === undefined) return
    const card = flow.getNode(selectedId)
    if (card && card.style?.opacity !== 0) reframe()
  }, [selectedId, frame, flow, reframe])

  // Once every card on the canvas has been measured, place them.
  useEffect(() => {
    if (!measured || cards.length === 0) return
    // Everything the layout is a function of: the cards, their sizes, and the
    // edges between them. An edge can appear between two cards that were both
    // already shown, and it constrains where they may go.
    const key = [
      ...cards.map((card) => `${card.id}:${card.measured?.width}x${card.measured?.height}`),
      ...edges.map((edge) => edge.id),
    ].join('|')
    // A card that has not been placed yet is waiting, unseen, for a layout —
    // even when the set of cards has come back to one already laid out.
    const unplaced = cards.some((card) => card.style?.opacity === 0)
    if (key === laidOut.current && !unplaced) return
    let live = true
    void layoutCards(
      cards.map((card) => ({ id: card.id, width: card.measured?.width ?? 0, height: card.measured?.height ?? 0 })),
      edges,
    ).then((positions) => {
      if (!live) return
      laidOut.current = key
      setCards((current) =>
        current.map((card) => ({
          ...card,
          position: positions.get(card.id) ?? card.position,
          style: { opacity: 1 },
        })),
      )
      // Once the new positions are on the canvas.
      const at = restore.current
      restore.current = undefined
      const focus = selectedRef.current
      const box = focus === undefined ? undefined : cards.find((card) => card.id === focus)
      const position = focus === undefined ? undefined : positions.get(focus)
      const hidden =
        at !== undefined &&
        box !== undefined &&
        position !== undefined &&
        !inSight(at, size.current, position, box.measured?.width ?? 0, box.measured?.height ?? 0)
      window.setTimeout(() => (at !== undefined && !hidden ? void flow.setViewport(at) : reframe()), 50)
    })
    return () => {
      live = false
    }
  }, [measured, cards, edges, setCards, flow, reframe])

  return (
    <ReactFlow
      className="graph"
      nodes={cards}
      edges={edges}
      nodeTypes={nodeTypes}
      onNodesChange={onCardsChange}
      onNodeClick={(_event, card) => onSelect(card.id)}
      onPaneClick={onClear}
      onMoveEnd={(_event, viewport) => rememberViewport(project, viewport)}
      nodesDraggable={false}
      nodesFocusable={false}
      nodesConnectable={false}
      edgesFocusable={false}
      minZoom={0.1}
      maxZoom={1.5}
      proOptions={{ hideAttribution: false }}
      aria-label="Argument graph"
    >
      <Background />
      <Controls showInteractive={false} />
    </ReactFlow>
  )
}

/** Whether a card at `position`, of the given size, lies wholly inside the canvas of `size` under `viewport`. */
export function inSight(
  viewport: Viewport,
  size: { readonly width: number; readonly height: number },
  position: { readonly x: number; readonly y: number },
  width: number,
  height: number,
): boolean {
  const left = position.x * viewport.zoom + viewport.x
  const top = position.y * viewport.zoom + viewport.y
  return left >= 0 && top >= 0 && left + width * viewport.zoom <= size.width && top + height * viewport.zoom <= size.height
}
