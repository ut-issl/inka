/**
 * The review surface: the review queue, walked one local view at a time.
 *
 * The queue is the one `inka review --list` prints — the same targets, grouped
 * by state and ordered from the leaves up — and the walk is the interactive
 * session's: the targets that can take a decision, in queue order. Both arrive
 * from the server; nothing here decides what is queued or in what order.
 *
 * The walk starts with the holds that fail the overall result and that the
 * reviewer has neither abstained on nor released without ending them, each
 * on a screen of its own, every time the page is read; then come the targets of the queue, one local view at a
 * time, each taken in the five steps of {@link Steps}. Any target can be
 * opened directly; one the reviewer has judged offers Change decision.
 *
 * Above whatever is shown: that the server records nothing, when it was
 * started without `--as`; the defeaters no hold registers yet; and the holds
 * that fail the overall result, each linked to its screen.
 */

import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'

import { LocalView } from '../components/LocalView'
import { NodeReference } from '../components/NodeReference'
import { Sidebar } from '../components/Sidebar'
import { DECISIONS_URL } from '../config'
import type { DecisionData } from '../generated/DecisionData'
import type { FailingHold } from '../generated/FailingHold'
import type { LeftOutRecord } from '../generated/LeftOutRecord'
import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'
import type { UncoveredPlace } from '../generated/UncoveredPlace'
import { failingHoldName, holdLine, remainingHolds, targetOf } from '../model/format2'
import { useDrawer } from '../hooks/useDrawer'
import { useNarrow } from '../hooks/useNarrow'
import { forgetDraft } from '../model/remembered'
import { recordAboutHold, recordDecision } from '../model/session'
import { leftOutEntry, whyAHoldFails } from '../model/wording'
import { graphPath, holdPath, reviewPath } from '../paths'
import { neutralize } from '../text/neutralize'
import { Difference } from './Difference'
import { FailingHoldScreen } from './FailingHoldScreen'
import { HoldCard } from './HoldText'
import { Steps } from './Steps'

interface Props {
  readonly snapshot: Snapshot
  readonly nodes: ReadonlyMap<string, NodeData>
  /** Who the server records as; `null` on a read-only server. */
  readonly reviewer?: ReviewerSession | null
  /** Asks the server for the page again, after something was decided. */
  readonly onReload?: (() => void) | undefined
  /** How many readings of the page have failed, which step 5 waits on. */
  readonly failedReads?: number
  /**
   * Whether the server has said who it records as. Until it has, the walk
   * does not open: the holds that fail the overall result come first only
   * for a reviewer, and who that is is not known yet.
   */
  readonly sessionKnown?: boolean
}

interface Outcome {
  readonly kind: 'recorded' | 'problem'
  readonly message: string
  /**
   * A further line about what came of it: how many holds a release left, or
   * what a write that failed part-way left behind and what to do, as the core
   * words it.
   */
  readonly note?: string | undefined
}

export function ReviewSurface({
  snapshot,
  nodes,
  reviewer = null,
  onReload,
  failedReads = 0,
  sessionKnown = true,
}: Props) {
  const navigate = useNavigate()
  // The target asked for, by id, or the hold that fails the overall result
  // asked for, by its identifier.
  const { id: requestedId, hold: requestedHold } = useParams()
  const walk = snapshot.queue.walk
  const failing = snapshot.failing_holds
  // Every page read puts the holds that fail the overall result first. One
  // the reviewer has abstained on, or has released without ending it, is
  // not asked about again: it stays listed above.
  const toAsk = reviewer === null ? [] : failing.filter((hold) => !hold.abstained && !hold.released)
  const [outcome, setOutcome] = useState<Outcome | null>(null)
  const say = useCallback(
    (kind: Outcome['kind'], message: string, note?: string) => setOutcome({ kind, message, note }),
    [],
  )
  const reload = useCallback(() => onReload?.(), [onReload])

  const showingHold = requestedHold !== undefined
  const hold = showingHold ? failing.find((candidate) => candidate.id === requestedHold) : undefined
  const currentId = showingHold ? undefined : (requestedId ?? (toAsk.length > 0 ? undefined : walk[0]))
  const current = currentId === undefined ? undefined : nodes.get(currentId)

  // The walk opens on the first hold to ask about, or else on the first
  // target, at its own address: a target has one, and its steps are taken
  // on it, whatever a page read meanwhile puts first.
  const first = toAsk[0]
  const firstTarget = walk[0]
  useEffect(() => {
    if (showingHold || requestedId !== undefined || !sessionKnown) return
    if (first !== undefined) void navigate(holdPath(first.id), { replace: true })
    else if (firstTarget !== undefined) void navigate(reviewPath(firstTarget), { replace: true })
  }, [showingHold, requestedId, sessionKnown, first, firstTarget, navigate])

  // A judgement left waiting on a target that is left is dropped, and said.
  const waitingRef = useRef<{ key: string; target: string; judgement: string } | null>(null)
  const [left, setLeft] = useState<string | null>(null)
  const shownKey = showingHold ? `hold:${requestedHold}` : `node:${currentId ?? ''}`
  useEffect(() => {
    const waited = waitingRef.current
    if (waited !== null && waited.key !== shownKey) {
      setLeft(
        `The ${waited.judgement} of ${waited.target} was not recorded: the target was left before every hold on it was dealt with.`,
      )
      waitingRef.current = null
    } else setLeft(null)
  }, [shownKey])
  // Told by the steps of the target `id`; the steps of another target never
  // clear what this one left waiting.
  const waiting = useCallback((id: string, target: string, judgement: string | null) => {
    const key = `node:${id}`
    if (judgement !== null) waitingRef.current = { key, target, judgement }
    else if (waitingRef.current?.key === key) waitingRef.current = null
  }, [])

  const record = async (on: { id: string; hash: string; side: Side } | null, decision: DecisionData) => {
    if (!reviewer) return { outcome: 'refused' as const, message: 'this server records nothing' }
    if (on === null) return recordAboutHold(DECISIONS_URL, reviewer, decision)
    const response = await recordDecision(DECISIONS_URL, reviewer, on.id, on.hash, decision, on.side)
    // The draft of a comment on this content has become a record.
    if (response.outcome === 'recorded') forgetDraft(snapshot.project, on.id, on.hash)
    return response
  }

  /** The walk as it was when the target was shown: the next one is found in it. */
  const walkAtShow = useRef(walk)
  // Only a new target takes the walk afresh.
  const walkNow = useRef(walk)
  walkNow.current = walk
  useEffect(() => {
    walkAtShow.current = walkNow.current
  }, [shownKey])
  const nextTarget = useCallback(() => {
    const before = walkAtShow.current
    const index = currentId === undefined ? -1 : before.indexOf(currentId)
    const following = before.slice(index + 1).find((id) => id !== currentId)
    void navigate(following === undefined ? '/review' : reviewPath(following))
  }, [currentId, navigate])
  // The holds are gone through in their order, each once on a walk: the one
  // after the hold shown, and after the last of them, the first target. One
  // skipped stays listed above.
  const nextAfterHold = useCallback(() => {
    const index = toAsk.findIndex((candidate) => candidate.id === requestedHold)
    const following = toAsk[index + 1]
    void navigate(following ? holdPath(following.id) : walk[0] ? reviewPath(walk[0]) : '/review')
  }, [toAsk, requestedHold, walk, navigate])

  // After a release, the page read after it says how many holds remain on
  // the defeater it was on, as `inka review` says it; kept when the walk moves on.
  const releasedOn = useRef<{ id: string; before: Snapshot } | null>(null)
  const released = useCallback((id: string) => {
    releasedOn.current = { id, before: snapshotNow.current }
  }, [])
  const snapshotNow = useRef(snapshot)
  snapshotNow.current = snapshot
  useEffect(() => {
    const on = releasedOn.current
    if (on === null || on.before === snapshot) return
    releasedOn.current = null
    const node = nodes.get(on.id)
    const remaining = node ? remainingHolds(node) : null
    if (remaining !== null) setOutcome((last) => (last ? { ...last, note: remaining } : last))
  }, [snapshot, nodes])

  // A new target is read from its top.
  const main = useRef<HTMLElement>(null)
  useEffect(() => {
    if (main.current) main.current.scrollTop = 0
  }, [shownKey])

  // On a narrow screen a hold being taken has the screen: the local view is
  // folded away while it is on screen, and can be opened again.
  const narrow = useNarrow()
  const [holdOnScreen, setHoldOnScreen] = useState(false)
  useEffect(() => setHoldOnScreen(false), [shownKey])
  const folded = narrow && holdOnScreen
  // Opened, it stays open while the holds of the same target are taken.
  const [unfolded, setUnfolded] = useState(false)
  useEffect(() => setUnfolded(false), [shownKey])

  // On a narrow screen the sidebar is a drawer over the local view, there
  // only while it is open. Choosing something in it, or Esc, closes it.
  const drawer = useDrawer(shownKey)
  const drawerId = useId()

  return (
    <div className={`review${drawer.open ? ' is-drawer-open' : ''}`}>
      <div id={drawerId} className="review__drawer" onClick={drawer.onChoose}>
        <button ref={drawer.closer} type="button" className="button review__drawer-close" onClick={drawer.close}>
          Close
        </button>
        <Sidebar snapshot={snapshot} nodes={nodes} surface="review" currentId={current?.id} />
      </div>
      <section ref={main} className="review__main" aria-label="Review target">
        <button
          ref={drawer.opener}
          type="button"
          className="button review__drawer-open"
          aria-expanded={drawer.open}
          aria-controls={drawerId}
          onClick={drawer.show}
        >
          Queue and nodes
        </button>
        {/* Said once the server has said it records as nobody, not while it has yet to answer. */}
        {reviewer === null && sessionKnown ? (
          <p className="notice">This server was started without --as: it records nothing, and offers no operation.</p>
        ) : null}
        <Unregistered ids={snapshot.unregistered} />
        <Uncovered places={snapshot.uncovered} />
        <FailingHolds holds={failing} leftOut={snapshot.left_out} />
        {left ? (
          <p className="outcome outcome--problem" role="alert">
            {neutralize(left)}
          </p>
        ) : null}
        {outcome ? (
          <div className={`outcome outcome--${outcome.kind}`} role={outcome.kind === 'problem' ? 'alert' : 'status'}>
            <p className="outcome__message">{neutralize(outcome.message)}</p>
            {outcome.note ? <p className="outcome__note">{neutralize(outcome.note)}</p> : null}
          </div>
        ) : null}
        {showingHold ? (
          hold ? (
            <FailingHoldScreen
              key={hold.id}
              hold={hold}
              nodes={nodes}
              reviewer={reviewer}
              record={record}
              reload={reload}
              say={say}
              next={nextAfterHold}
            />
          ) : (
            <p className="notice">That hold no longer fails the overall result.</p>
          )
        ) : current ? (
          <>
            <Progress walk={walk} currentId={current.id} moveOn={reviewer === null || !current.situation} />
            <Folded
              when={folded}
              open={unfolded}
              onOpen={setUnfolded}
              target={`${current.mode}:${current.id}`}
            >
              <LocalView
                node={current}
                nodes={nodes}
                leftOut={snapshot.left_out}
                reference={(id) => <NodeReference node={nodes.get(id)} id={id} to={reviewPath(id)} />}
                actions={
                  <Link className="button" to={graphPath(current.id)}>
                    Show in graph
                  </Link>
                }
              />
              {current.changed_since_accepted ? <Difference changed={current.changed_since_accepted} /> : null}
            </Folded>
            {reviewer === null || !current.situation ? <HoldsInForce node={current} /> : null}
          </>
        ) : currentId !== undefined ? (
          <p className="notice" role="alert">
            The argument has no block named <code>{neutralize(currentId)}</code>.
          </p>
        ) : null}
        {/* Kept while the target is shown, also once it is gone or blocked: a judgement waiting on it is then said not to be recorded. */}
        {reviewer !== null && currentId !== undefined && !showingHold ? (
          <Steps
            key={currentId}
            snapshot={snapshot}
            node={current}
            id={currentId}
            reviewer={reviewer}
            record={record}
            reload={reload}
            say={say}
            next={nextTarget}
            waiting={waiting}
            released={released}
            failedReads={failedReads}
            holding={setHoldOnScreen}
          />
        ) : null}
        {showingHold || currentId !== undefined ? null : toAsk.length === 0 ? (
          <p className="notice">
            {failing.length === 0
              ? 'Nothing needs a decision.'
              : 'No target needs a decision; the argument does not pass while the holds above stand.'}
          </p>
        ) : null}
      </section>
    </div>
  )
}

/**
 * The local view, or, while a hold has a narrow screen, the local view folded
 * away under a line that opens it.
 */
function Folded({
  when,
  open,
  onOpen,
  target,
  children,
}: {
  when: boolean
  /** Whether the reader has opened it, which the surface keeps for the target. */
  open: boolean
  onOpen: (open: boolean) => void
  target: string
  children: ReactNode
}) {
  if (!when) return <>{children}</>
  return (
    <details className="local__folded" open={open} onToggle={(event) => onOpen(event.currentTarget.open)}>
      <summary>{neutralize(`The local view of ${target}, folded while a hold is taken: open it to read it`)}</summary>
      {children}
    </details>
  )
}

/** Where the target sits in the walk, what remains, and the way on. */
function Progress({ walk, currentId, moveOn }: { walk: readonly string[]; currentId: string; moveOn: boolean }) {
  const index = walk.indexOf(currentId)
  const previous = index > 0 ? walk[index - 1] : undefined
  // Where the steps are taken, Skip target moves on; elsewhere a link does.
  const next = moveOn ? (index >= 0 ? walk[index + 1] : walk[0]) : undefined
  return (
    <div className="progress">
      <p className="progress__position" aria-live="polite">
        {index >= 0
          ? `Target ${index + 1} of ${walk.length} · ${walk.length - index - 1} after this one`
          : `Not in the walk · ${walk.length} target${walk.length === 1 ? '' : 's'} can take a decision`}
      </p>
      <div className="progress__moves">
        {previous !== undefined ? (
          <Link className="button" to={reviewPath(previous)}>
            Previous
          </Link>
        ) : null}
        {next !== undefined ? (
          <Link className="button" to={reviewPath(next)}>
            {index >= 0 ? 'Next' : 'Start the walk'}
          </Link>
        ) : null}
      </div>
    </div>
  )
}

/** The holds in force on a node that takes no step here: shown whole, with nothing to choose. */
function HoldsInForce({ node }: { node: NodeData }) {
  const holds = node.holds
  if (holds.length === 0) return null
  return (
    <section className="holds" aria-label="Holds in force">
      <h3 className="holds__heading">
        {holds.length === 1 ? '1 hold in force' : `${holds.length} holds in force`} on {neutralize(targetOf(node))}
      </h3>
      {holds.map((hold) => (
        <HoldCard key={hold.id} hold={hold} />
      ))}
    </section>
  )
}

/** The defeaters no hold registers yet, which a review session registers when it starts. */
function Unregistered({ ids }: { ids: readonly string[] }) {
  if (ids.length === 0) return null
  return (
    <p className="notice" role="note">
      {ids.length === 1 ? 'A defeater is' : `${ids.length} defeaters are`} not registered: {neutralize(ids.join(', '))}.
      No hold names {ids.length === 1 ? 'it' : 'them'} yet; `inka review`, or `inka serve` with --as, registers{' '}
      {ids.length === 1 ? 'it' : 'them'} when it starts.
    </p>
  )
}

/**
 * The places a hold stands on by its text and does not reach: a node that
 * came to share its text later, under a node no record of the hold names
 * (`spec.md`, Recording). A session covers them when it starts.
 */
function Uncovered({ places }: { places: readonly UncoveredPlace[] }) {
  if (places.length === 0) return null
  const reach = places.length === 1 ? 'A hold does not reach a place' : `Holds do not reach ${places.length} places`
  const coverable = places.filter((place) => place.text_not_stored !== true).length
  const notStored = places.length - coverable
  return (
    <div className="notice" role="note" aria-label="Places a hold does not reach">
      <p>
        {coverable > 0
          ? `${reach} its text stands; \`inka review\`, or \`inka serve\` with --as, covers ${
              coverable === 1 ? 'it' : 'them'
            } with a hold of its own when it starts.`
          : `${reach} its text stands.`}
        {notStored > 0
          ? ' No session can cover a place marked “text not stored”: the text its hold was placed on is not in the ' +
            'store. Restore that stored view, or release the hold.'
          : null}
      </p>
      <ul>
        {places.map((place, index) => (
          <li key={`${index} ${place.hold} ${place.node}`}>
            {neutralize(
              `hold ${place.hold} does not cover ${place.node} under ${place.listers.join(', ')}${
                place.text_not_stored === true ? ' (text not stored)' : ''
              }`,
            )}
          </li>
        ))}
      </ul>
    </div>
  )
}

/** The holds that fail the overall result, each linked to its own screen. */
function FailingHolds({ holds, leftOut }: { holds: readonly FailingHold[]; leftOut: readonly LeftOutRecord[] }) {
  if (holds.length === 0) return null
  return (
    <section className="notice" role="alert" aria-label="Holds that fail the overall result">
      <p>
        {holds.length === 1 ? '1 hold fails the overall result' : `${holds.length} holds fail the overall result`};
        the argument does not pass while {holds.length === 1 ? 'it stands' : 'they stand'}.
      </p>
      <ul>
        {holds.map((hold) => (
          <li key={hold.id}>
            <Link to={holdPath(hold.id)}>{failingHoldName(hold)}</Link>{' '}
            <span>{neutralize(`${hold.id} ${holdLine(hold)}`)}</span>
            <br />
            <span>{neutralize(whyAHoldFails(hold))}</span>
            {hold.abstained ? <span> (you abstained on it)</span> : null}
            {hold.released ? <span> (you released it: it stays in force)</span> : null}
            {/* A release left out of a hold in force on no node is on no node's panel: it is said here. One
                left out of a hold still in force on a node, which fails through a lost branch, is on that
                node's panel, and is not said twice. */}
            {leftOut
              .filter((record) => hold.in_force_on.length === 0 && record.hold === hold.id)
              .map((record) => (
                <span key={record.id}>
                  <br />
                  {neutralize(leftOutEntry(record))}
                </span>
              ))}
          </li>
        ))}
      </ul>
    </section>
  )
}
