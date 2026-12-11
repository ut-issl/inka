/**
 * The review surface: the review queue, walked one local view at a time.
 *
 * The queue is the one `inka review --list` prints — the same targets, grouped
 * by state and ordered from the leaves up — and the walk is the interactive
 * session's: the targets that can take a decision, in queue order. Both arrive
 * from the server; nothing here decides what is queued or in what order.
 *
 * The order is a recommendation, not a gate: any target can be opened
 * directly. Declined and blocked targets are listed with what resolves them.
 *
 * A hold that fails the overall result with no target to show it on — it is
 * in force on no node, or a path of its climb was lost — is said above the
 * target, as text: nothing here releases a hold or places it elsewhere.
 *
 * On a server that records, a target that can take a decision gets the
 * controls to take it, under its local view and nowhere else.
 */

import { useEffect, useRef, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'

import { LocalView } from '../components/LocalView'
import { NodeReference } from '../components/NodeReference'
import { Sidebar } from '../components/Sidebar'
import { DECISIONS_URL } from '../config'
import type { DecisionData } from '../generated/DecisionData'
import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Snapshot } from '../generated/Snapshot'
import { forgetDraft } from '../model/remembered'
import { recordDecision } from '../model/session'
import type { FailingHold } from '../generated/FailingHold'
import { isFormat2Page } from '../model/format2'
import { failingHold, offersApproval, takesDecision, whyAHoldFails } from '../model/wording'
import { graphPath, reviewPath } from '../paths'
import { neutralize } from '../text/neutralize'
import { DecisionBar } from './DecisionBar'
import { Review2 } from './Review2'

interface Props {
  readonly snapshot: Snapshot
  readonly nodes: ReadonlyMap<string, NodeData>
  /** Who the server records as; `null` on a read-only server. */
  readonly reviewer?: ReviewerSession | null
  /** Asks the server for the page again, after something was decided. */
  readonly onReload?: () => void
  /** How many readings of a page of format 2 have failed, which step 5 waits on. */
  readonly failedReads?: number
  /** Whether the server has said who it records as; until then the walk of format 2 waits to open. */
  readonly sessionKnown?: boolean
}

/** What the last decision came to, when it is worth saying. */
interface Outcome {
  readonly kind: 'recorded' | 'problem'
  readonly message: string
}

export function ReviewSurface(props: Props) {
  const params = useParams()
  // A project of format 2 is reviewed in its own order and words; the page
  // of a project of format 1 stays as it was.
  if (isFormat2Page(props.snapshot)) {
    return (
      <Review2
        snapshot={props.snapshot}
        nodes={props.nodes}
        reviewer={props.reviewer ?? null}
        onReload={props.onReload}
        failedReads={props.failedReads ?? 0}
        sessionKnown={props.sessionKnown ?? true}
        requestedId={params.id}
        requestedHold={params.hold}
      />
    )
  }
  return <ReviewSurface1 {...props} />
}

function ReviewSurface1({ snapshot, nodes, reviewer = null, onReload }: Props) {
  const params = useParams()
  const navigate = useNavigate()
  const walk = snapshot.queue.walk
  const failing = snapshot.failing_holds ?? []
  const currentId = params.id ?? walk[0]
  const current = currentId === undefined ? undefined : nodes.get(currentId)
  const [outcome, setOutcome] = useState<Outcome | null>(null)
  /**
   * The decisions this page has had recorded, and the page they were taken
   * on. Until the server's next answer replaces that page, their targets are
   * still on screen as if undecided; they take no second decision meanwhile.
   */
  const [recorded, setRecorded] = useState<{ on: Snapshot; keys: ReadonlySet<string> } | null>(null)

  // What was said about one target is not said about the next.
  const shownId = current?.id
  /** The target on screen now, for a decision that completes later to compare with. */
  const shownRef = useRef(shownId)
  useEffect(() => {
    shownRef.current = shownId
    setOutcome((last) => (last?.kind === 'problem' ? null : last))
  }, [shownId])

  const hash = current?.view_hash ?? null
  const key = current === undefined || hash === null ? null : `${current.id}@${hash}`
  const alreadyRecorded = recorded !== null && recorded.on === snapshot && key !== null && recorded.keys.has(key)
  const decidable =
    reviewer !== null &&
    current !== undefined &&
    hash !== null &&
    takesDecision(current.review) &&
    !alreadyRecorded

  const decide = async (decision: DecisionData) => {
    if (!reviewer || !current || hash === null || key === null) return
    const target = `${current.mode}:${current.id}`
    const response = await recordDecision(DECISIONS_URL, reviewer, current.id, hash, decision, current.side ?? null)
    // The reviewer may have opened another target while the server answered.
    const stillShown = shownRef.current === current.id
    switch (response.outcome) {
      case 'recorded': {
        // The draft of a comment on this content has become a record.
        forgetDraft(snapshot.project, current.id, hash)
        setRecorded((last) => ({
          on: snapshot,
          keys: new Set([...(last?.on === snapshot ? last.keys : []), key]),
        }))
        setOutcome({ kind: 'recorded', message: `Recorded ${decision.label} of ${target}.` })
        onReload?.()
        // The target leaves the walk; move on to the one that followed it —
        // unless the reviewer has already gone somewhere of their own choosing.
        if (stillShown) {
          const index = walk.indexOf(current.id)
          const next = walk[index + 1] ?? walk.find((id) => id !== current.id)
          void navigate(next === undefined ? '/review' : reviewPath(next))
        }
        return
      }
      case 'changed':
        setOutcome({
          kind: 'problem',
          message: stillShown
            ? `The project has changed since ${target} was shown, so nothing was recorded. What it says now is on screen.`
            : `The project has changed since ${target} was shown, so nothing was recorded.`,
        })
        onReload?.()
        return
      case 'refused':
      case 'failed':
        setOutcome({ kind: 'problem', message: `Nothing was recorded for ${target}: ${response.message}` })
    }
  }

  // A new target is read from its top: the pane does not keep the place the
  // previous one was scrolled to.
  const main = useRef<HTMLElement>(null)
  const shownTarget = current?.id
  useEffect(() => {
    if (main.current) main.current.scrollTop = 0
  }, [shownTarget])

  return (
    <div className="review">
      <Sidebar snapshot={snapshot} nodes={nodes} surface="review" currentId={current?.id} />
      <section ref={main} className="review__main" aria-label="Review target">
        <FailingHolds holds={failing} />
        {outcome ? (
          <p className={`outcome outcome--${outcome.kind}`} role={outcome.kind === 'problem' ? 'alert' : 'status'}>
            {neutralize(outcome.message)}
          </p>
        ) : null}
        {current ? (
          <>
            <Progress walk={walk} currentId={current.id} />
            <LocalView
              node={current}
              nodes={nodes}
              reference={(id) => <NodeReference node={nodes.get(id)} id={id} to={reviewPath(id)} />}
              actions={
                <Link className="button" to={graphPath(current.id)}>
                  Show in graph
                </Link>
              }
            />
            {decidable ? (
              <DecisionBar
                key={`${current.id}@${hash}`}
                reviewer={reviewer}
                approval={offersApproval(current.review)}
                onDecide={decide}
                project={snapshot.project}
                target={current.id}
                hash={hash}
              />
            ) : null}
          </>
        ) : (
          <Empty requested={params.id} queued={walk.length} failing={failing.length} />
        )}
      </section>
    </div>
  )
}

/** Where the target sits in the walk, what remains, and the way on. */
function Progress({ walk, currentId }: { walk: readonly string[]; currentId: string }) {
  const index = walk.indexOf(currentId)
  const previous = index > 0 ? walk[index - 1] : undefined
  const next = index >= 0 ? walk[index + 1] : walk[0]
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
            {index >= 0 ? 'Skip' : 'Start the walk'}
          </Link>
        ) : null}
      </div>
    </div>
  )
}

/**
 * The holds that fail the overall result, each as one line of text and the
 * reason under it. What a record says is shown as the text it is.
 */
function FailingHolds({ holds }: { holds: readonly FailingHold[] }) {
  if (holds.length === 0) return null
  return (
    <section className="notice" role="alert" aria-label="Holds that fail the overall result">
      <p>
        {holds.length === 1
          ? '1 hold fails the overall result'
          : `${holds.length} holds fail the overall result`}
      </p>
      <ul>
        {holds.map((hold) => (
          <li key={hold.id}>
            <span>{neutralize(failingHold(hold))}</span>
            <br />
            <span>{neutralize(whyAHoldFails(hold))}</span>
          </li>
        ))}
      </ul>
    </section>
  )
}

function Empty({
  requested,
  queued,
  failing,
}: {
  requested: string | undefined
  queued: number
  failing: number
}) {
  if (requested !== undefined) {
    return (
      <p className="notice" role="alert">
        The argument has no block named <code>{neutralize(requested)}</code>.
      </p>
    )
  }
  if (queued !== 0) return <p className="notice" />
  // Not "nothing": the argument does not pass while a hold fails it.
  return (
    <p className="notice">
      {failing === 0
        ? 'Nothing needs a decision.'
        : 'No target needs a decision; the argument does not pass while the holds above stand.'}
    </p>
  )
}
