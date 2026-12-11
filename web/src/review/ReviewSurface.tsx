/**
 * The review surface: the review queue, walked one local view at a time.
 *
 * The queue is the one `inka review --list` prints — the same targets, grouped
 * by state and ordered from the leaves up — and the walk is the interactive
 * session's: the targets that can take a decision, in queue order. Both arrive
 * from the server; nothing here decides what is queued or in what order. The
 * walk itself is {@link Review2}'s; this reads the route it is opened on.
 */

import { useParams } from 'react-router'

import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Snapshot } from '../generated/Snapshot'
import { Review2 } from './Review2'

interface Props {
  readonly snapshot: Snapshot
  readonly nodes: ReadonlyMap<string, NodeData>
  /** Who the server records as; `null` on a read-only server. */
  readonly reviewer?: ReviewerSession | null
  /** Asks the server for the page again, after something was decided. */
  readonly onReload?: () => void
  /** How many readings of the page have failed, which step 5 waits on. */
  readonly failedReads?: number
  /** Whether the server has said who it records as; until then the walk waits to open. */
  readonly sessionKnown?: boolean
}

export function ReviewSurface(props: Props) {
  const params = useParams()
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
