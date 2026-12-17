/**
 * The graph surface: the whole argument as cards, explored from its roots
 * down by expanding and collapsing.
 *
 * It opens collapsed — the roots and their direct children — and the whole
 * graph can be expanded, and collapsed again, in one action.
 *
 * Selecting a card opens that node's local view beside the graph, which stays
 * in place: the local view is the node's close-up, and there is no separate
 * graph of a node's neighbours. A node opened from elsewhere — the sidebar, a
 * link in a local view — is revealed by expanding a path from a root down to
 * it. Esc, or a tap on the empty background, clears the selection.
 *
 * The sidebar, the graph and the local view share the width, and the
 * dividers between them can be dragged — or moved with the arrow keys — to
 * give each the room the reader wants; the widths are remembered. Resizing
 * and remembering are the panel library's.
 *
 * What is expanded, and where the canvas is panned and zoomed to, are
 * remembered in the browser for the project, so that coming back from the
 * review surface, or reloading the page, finds the graph as it was left. A
 * node the page no longer has is dropped from what is remembered; a new one
 * is collapsed, as on a fresh graph.
 *
 * On a page that records, the local view beside the graph takes the same
 * steps as the review surface, under it, drawn by the same component
 * ({@link Steps}). After a decision the page is read again and the node stays
 * selected: the graph has no walk, and does not move on. A card records
 * nothing. Open in review stays, for the walk from that node on.
 */

import { type KeyboardEvent as KeyEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { Group, Panel, Separator, useDefaultLayout } from 'react-resizable-panels'
import { Link, useNavigate, useParams } from 'react-router'

import { LocalView } from '../components/LocalView'
import { NodeReference } from '../components/NodeReference'
import { Sidebar } from '../components/Sidebar'
import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Snapshot } from '../generated/Snapshot'
import { useDrawer } from '../hooks/useDrawer'
import { useNarrow } from '../hooks/useNarrow'
import { DISCHARGE_MODES } from '../model/modes'
import { rememberedExpanded, rememberExpanded } from '../model/remembered'
import { graphPath, reviewPath } from '../paths'
import { LeftLine, OutcomeLine, useLeftJudgement, useOutcome, useRecord, useReleasedNote } from '../review/deciding'
import { Steps } from '../review/Steps'
import { CardGraph } from './CardGraph'
import { allExpanded, graphRoots, revealing, toggled, visibleNodes } from './visibility'

interface Props {
  readonly snapshot: Snapshot
  readonly nodes: ReadonlyMap<string, NodeData>
  /** Who the page records as; `null` on a page that records nothing. */
  readonly reviewer?: ReviewerSession | null
  /** Asks for the page again, after something was decided. */
  readonly onReload?: (() => void) | undefined
  /** How many readings of the page have failed, which the steps wait on. */
  readonly failedReads?: number
}

export function GraphSurface({ snapshot, nodes, reviewer = null, onReload, failedReads = 0 }: Props) {
  const params = useParams()
  const navigate = useNavigate()
  const roots = useMemo(() => graphRoots(snapshot), [snapshot])
  const unreachable = useMemo(() => new Set(snapshot.unreachable_roots), [snapshot])
  const project = snapshot.project
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(
    () => rememberedExpanded(project, nodes) ?? new Set(roots),
  )
  useEffect(() => rememberExpanded(project, expanded), [project, expanded])

  const selected = params.id === undefined ? undefined : nodes.get(params.id)
  const selectedId = selected?.id

  // A selected node is on screen: open a path down to it, closing nothing.
  useEffect(() => {
    if (selectedId !== undefined) setExpanded((current) => revealing(nodes, current, selectedId))
  }, [nodes, selectedId])

  const visible = useMemo(() => visibleNodes(nodes, roots, expanded), [nodes, roots, expanded])
  const toggle = useCallback((id: string) => setExpanded((current) => toggled(current, id)), [])
  const select = useCallback((id: string) => void navigate(graphPath(id)), [navigate])
  const clear = useCallback(() => void navigate('/graph'), [navigate])

  // Deciding beside the graph: what came of a step, and a judgement dropped
  // when its node is left, are said as on the review surface. The steps are
  // drawn in another tree on a narrow screen, so a change of layout leaves
  // them too, and a judgement waiting there is said to be dropped.
  const layout = useNarrow() ? 'narrow' : 'wide'
  const { outcome, setOutcome, say } = useOutcome()
  const { left, waiting: waitingOn } = useLeftJudgement(`node:${selectedId ?? ''} ${layout}`)
  const waiting = useCallback(
    (id: string, target: string, judgement: string | null) => waitingOn(`${id} ${layout}`, target, judgement),
    [waitingOn, layout],
  )
  useEffect(() => setOutcome(null), [selectedId, setOutcome])
  const record = useRecord(snapshot, reviewer)
  const released = useReleasedNote(snapshot, nodes, setOutcome)
  // A step that wrote asks for the page again; the steps start again on the
  // page that replaces it, so they offer what the node takes now, and wait
  // for it, showing nothing to choose, while it is read.
  // What is read when a reading is asked for is the page in hand then, and
  // the count of readings that failed: a callback made on an earlier page
  // still names the page on screen.
  const snapshotNow = useRef(snapshot)
  snapshotNow.current = snapshot
  const failedNow = useRef(failedReads)
  failedNow.current = failedReads
  const readAgainFrom = useRef<{ readonly before: Snapshot; readonly failures: number } | null>(null)
  const reload = useCallback(() => {
    readAgainFrom.current = { before: snapshotNow.current, failures: failedNow.current }
    onReload?.()
  }, [onReload])
  const [visit, setVisit] = useState<{ readonly id: string | undefined; readonly count: number }>({
    id: undefined,
    count: 0,
  })
  const [waitingFor, setWaitingFor] = useState<{ readonly before: Snapshot; readonly failures: number } | null>(
    null,
  )
  const again = useCallback(() => {
    const asked = readAgainFrom.current
    readAgainFrom.current = null
    // Only a reading still to come is waited for: one asked on the page in
    // hand, with no reading failed since. A step that asked for none, or
    // whose reading has already been answered either way, starts again now.
    const pending =
      asked !== null && asked.before === snapshotNow.current && asked.failures === failedNow.current
    if (pending) setWaitingFor(asked)
    else setVisit((last) => ({ id: selectedId, count: last.id === selectedId ? last.count + 1 : 1 }))
  }, [selectedId])
  useEffect(() => {
    if (waitingFor === null || waitingFor.before === snapshot) return
    setWaitingFor(null)
    setVisit((last) => ({ id: selectedId, count: last.id === selectedId ? last.count + 1 : 1 }))
  }, [waitingFor, snapshot, selectedId])
  useEffect(() => setWaitingFor(null), [selectedId])
  // The steps take the keyboard when they start again on the same node, not
  // when another card is chosen.
  const restarted = visit.id === selectedId ? visit.count : 0

  // The widths are kept per arrangement: with and without a local view open.
  const panelIds = selected ? ['sidebar', 'graph', 'local'] : ['sidebar', 'graph']
  // They are the project's, as everything else the graph remembers is.
  // A page that names no project remembers nothing, the widths included.
  const { defaultLayout, onLayoutChanged } = useDefaultLayout({
    id: `inka-graph:${project ?? ''}`,
    panelIds,
    ...(project === undefined ? { storage: FORGETFUL } : {}),
  })
  // Counts the times the panes were resized, so the canvas frames its view again.
  const [resized, setResized] = useState(0)

  const narrow = useNarrow()
  // Choosing a node closes the drawer.
  const drawer = useDrawer(selectedId)
  const drawerId = useId()

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // Esc closes the drawer first, which the drawer does, and then clears
      // the selection.
      if (event.key === 'Escape' && !drawer.open) clear()
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [clear, drawer.open])

  // On a narrow screen the local view of a selected node covers the graph:
  // it takes the keyboard while it is open, keeps it, and gives it back to
  // where it was when it closes.
  const overlay = useRef<HTMLDivElement>(null)
  const before = useRef<HTMLElement | null>(null)
  const covering = narrow && selectedId !== undefined
  useEffect(() => {
    if (!covering) return
    if (document.activeElement instanceof HTMLElement && !overlay.current?.contains(document.activeElement)) {
      before.current = document.activeElement
    }
    overlay.current?.focus()
    return () => {
      const back = before.current
      before.current = null
      if (back?.isConnected) back.focus()
    }
  }, [covering, selectedId])

  const bar = (
    <div className="graph-surface__bar">
      {narrow ? (
        <button
          ref={drawer.opener}
          type="button"
          className="button"
          aria-expanded={drawer.open}
          aria-controls={drawerId}
          onClick={drawer.show}
        >
          Queue and nodes
        </button>
      ) : null}
      <button type="button" className="button" onClick={() => setExpanded(allExpanded(nodes))}>
        Expand all
      </button>
      <button
        type="button"
        className="button"
        onClick={() => setExpanded(selectedId === undefined ? new Set(roots) : revealing(nodes, new Set(roots), selectedId))}
      >
        Collapse all
      </button>
      <span className="graph-surface__count">
        {visible.length} of {nodes.size} nodes shown
      </span>
      <ul className="legend" aria-label="Discharge modes">
        {DISCHARGE_MODES.map((mode) => (
          <li key={mode} className={`legend__mode legend__mode--${mode}`}>
            {mode}
          </li>
        ))}
      </ul>
    </div>
  )
  const graph = (
    <CardGraph
      nodes={nodes}
      visible={visible}
      expanded={expanded}
      unreachable={unreachable}
      selectedId={selectedId}
      onToggle={toggle}
      onSelect={select}
      onClear={clear}
      frame={resized}
      project={project}
    />
  )
  const local = selected ? (
    <section className="graph-surface__local" aria-label="Selected node">
      <LocalView
        node={selected}
        nodes={nodes}
        leftOut={snapshot.left_out}
        reference={(id) => <NodeReference node={nodes.get(id)} id={id} to={graphPath(id)} />}
        actions={
          <>
            <Link className="button" to={reviewPath(selected.id)}>
              Open in review
            </Link>
            <button type="button" className="button" onClick={clear}>
              Close
            </button>
          </>
        }
      />
      <OutcomeLine outcome={outcome} />
      {/* While a dialog covers the graph, a dropped judgement is said in it. */}
      {narrow ? <LeftLine left={left} /> : null}
      {reviewer !== null && waitingFor !== null ? (
        <p className="notice" role="status">
          {failedReads !== waitingFor.failures
            ? 'The project could not be read again: it is read again when the window comes back.'
            : 'Reading the project again…'}
        </p>
      ) : null}
      {reviewer !== null && waitingFor === null ? (
        <Steps
          key={`${selected.id}:${restarted}`}
          snapshot={snapshot}
          node={selected}
          id={selected.id}
          reviewer={reviewer}
          record={record}
          reload={reload}
          say={say}
          next={again}
          waiting={waiting}
          released={released}
          failedReads={failedReads}
          // A card chosen keeps the keyboard; the steps started again after a decision take it.
          focusFirst={restarted > 0}
        />
      ) : null}
    </section>
  ) : null

  // On a narrow screen, the sidebar is the drawer
  // the review surface has, the graph takes the whole width, and a selected
  // node's local view lies over it. The graph itself is drawn as on a wide
  // one, and is reached by pinching and dragging.
  if (narrow) {
    return (
      <div className={`graph-surface graph-surface--narrow${drawer.open ? ' is-drawer-open' : ''}`}>
        <div id={drawerId} className="graph-surface__drawer" onClick={drawer.onChoose} inert={covering}>
          <button ref={drawer.closer} type="button" className="button" onClick={drawer.close}>
            Close
          </button>
          <Sidebar snapshot={snapshot} nodes={nodes} surface="graph" currentId={selectedId} />
        </div>
        <div className="graph-surface__main" inert={covering}>
          <div className="graph-surface__head">
            {bar}
            {covering ? null : <LeftLine left={left} />}
          </div>
          {graph}
        </div>
        {local && selected ? (
          <div
            ref={overlay}
            className="graph-surface__overlay"
            role="dialog"
            aria-modal="true"
            aria-labelledby={`local-${selected.id}`}
            tabIndex={-1}
            onKeyDown={keepFocusIn}
          >
            {local}
          </div>
        ) : null}
      </div>
    )
  }

  return (
    <Group
      className="graph-surface"
      orientation="horizontal"
      defaultLayout={defaultLayout}
      onLayoutChanged={(layout, meta) => {
        onLayoutChanged(layout, meta)
        setResized((count) => count + 1)
      }}
    >
      <Panel id="sidebar" className="graph-surface__side" defaultSize={300} minSize={180}>
        <Sidebar snapshot={snapshot} nodes={nodes} surface="graph" currentId={selectedId} />
      </Panel>
      <Separator className="divider" aria-label="Resize the sidebar" />
      <Panel id="graph" className="graph-surface__main" minSize={280}>
        {/* The bar and a dropped judgement share the first row: the canvas keeps the rest. */}
        <div className="graph-surface__head">
          {bar}
          <LeftLine left={left} />
        </div>
        {graph}
      </Panel>
      {local ? (
        <>
          <Separator className="divider" aria-label="Resize the local view" />
          <Panel id="local" className="graph-surface__panel" defaultSize={460} minSize={300}>
            {local}
          </Panel>
        </>
      ) : null}
    </Group>
  )
}

/** Storage that keeps nothing: the pane widths of a page that names no project. */
const FORGETFUL = { getItem: () => null, setItem: () => {} }

/** What a Tab can land on. */
const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

/** Keeps Tab and Shift+Tab inside the element that has the key: from its last control to its first, and back. */
function keepFocusIn(event: KeyEvent<HTMLElement>) {
  if (event.key !== 'Tab') return
  const inside = [...event.currentTarget.querySelectorAll<HTMLElement>(FOCUSABLE)]
  const first = inside[0]
  const last = inside.at(-1)
  if (!first || !last) {
    event.preventDefault()
    return
  }
  const at = document.activeElement
  if (event.shiftKey && (at === first || at === event.currentTarget)) {
    event.preventDefault()
    last.focus()
  } else if (!event.shiftKey && at === last) {
    event.preventDefault()
    first.focus()
  }
}
