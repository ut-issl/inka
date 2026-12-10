/**
 * A hold that fails the overall result, on a screen of its own at the head
 * of the walk (`web-ui.md`, Holds that fail the overall result come first).
 *
 * It is shown with who placed it, on what, why, where it is in force, why it
 * fails, and the text it was placed on; and it takes Release hold, Reattach
 * hold or Abstain. Reattaching places it on a node the core offers for it:
 * the nodes of its side that take a record. A hold the reviewer has abstained
 * on is not walked again; opened, it still takes the three.
 */

import { useEffect, useId, useRef, useState } from 'react'

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { FailingHold } from '../generated/FailingHold'
import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Side } from '../generated/Side'
import { failingHoldName } from '../model/format2'
import { whyAHoldFails } from '../model/wording'
import { neutralize } from '../text/neutralize'
import { HoldCard } from './HoldText'
import { Choices } from './Steps'

interface Props {
  readonly hold: FailingHold
  readonly nodes: ReadonlyMap<string, NodeData>
  /** Who records; `null` on a read-only server, which shows the hold and offers nothing. */
  readonly reviewer: ReviewerSession | null
  readonly record: (on: { id: string; hash: string; side: Side } | null, decision: DecisionData) => Promise<DecisionResponse>
  readonly reload: () => void
  readonly say: (kind: 'recorded' | 'problem', message: string) => void
  /** Moves on: to the next such hold, or to the first target. */
  readonly next: () => void
}

export function FailingHoldScreen({ hold, nodes, reviewer, record, reload, say, next }: Props) {
  const heading = useRef<HTMLHeadingElement>(null)
  const [reattaching, setReattaching] = useState(false)
  // One comment for the hold, whichever of its operations it goes with.
  const [comment, setComment] = useState('')
  useEffect(() => {
    heading.current?.focus()
  }, [hold.id])

  const answered = (response: DecisionResponse, what: string) => {
    switch (response.outcome) {
      case 'recorded':
        say('recorded', `Recorded ${what}.`)
        reload()
        next()
        return
      case 'changed':
        say('problem', 'The project has changed since the hold was shown, so nothing was recorded. What it says now is on screen.')
        reload()
        return
      case 'refused':
      case 'failed':
        say('problem', `Nothing was recorded: ${response.message}`)
    }
  }

  const place = hold.in_force_on.length === 0 ? 'in force on no node' : `in force on ${hold.in_force_on.join(', ')}`
  return (
    <section className="steps" aria-label={failingHoldName(hold)}>
      <h2 ref={heading} tabIndex={-1} className="steps__heading">
        {failingHoldName(hold)}
      </h2>
      <HoldCard hold={hold} />
      <p className="hold__place">{neutralize(place)}</p>
      <p className="hold__why">{neutralize(whyAHoldFails(hold))}</p>
      {hold.abstained ? <p className="steps__note">You abstained on it: it stays listed while it stands.</p> : null}
      {reviewer === null ? null : reattaching ? (
        <Destinations
          hold={hold}
          nodes={nodes}
          comment={comment}
          setComment={setComment}
          onCancel={() => setReattaching(false)}
          onReattach={async (node, comment) => {
            if (node.view_hash === null || !node.side) return
            answered(
              await record(
                { id: node.id, hash: node.view_hash, side: node.side },
                { label: 'reattach', hold: hold.id, comment },
              ),
              `reattach of ${hold.id} to ${node.mode}:${node.id}`,
            )
          }}
        />
      ) : (
        <Choices
          key={hold.id}
          reviewer={reviewer}
          shared={{ comment, setComment }}
          choices={[
            {
              name: 'Release hold',
              reason: 'required',
              act: async (comment) =>
                answered(await record(null, { label: 'release', hold: hold.id, comment: comment ?? '' }), `release of ${hold.id}`),
            },
            {
              name: 'Abstain',
              reason: 'optional',
              act: async (comment) =>
                answered(await record(null, { label: 'abstain', hold: hold.id, comment }), `abstain on ${hold.id}`),
            },
          ]}
          hint="A release must say why. Reattach hold places it on a node you choose. An abstain leaves it in force, and you are not asked about it again."
          more={[
            { name: 'Reattach hold', act: () => setReattaching(true) },
            { name: 'Skip', act: next },
          ]}
        />
      )}
    </section>
  )
}

/** The nodes a hold can be reattached to, found by id or description, and the one chosen. */
function Destinations({
  hold,
  nodes,
  comment,
  setComment,
  onCancel,
  onReattach,
}: {
  hold: FailingHold
  nodes: ReadonlyMap<string, NodeData>
  comment: string
  setComment: (comment: string) => void
  onCancel: () => void
  onReattach: (node: NodeData, comment: string | null) => Promise<void>
}) {
  const [query, setQuery] = useState('')
  const [chosen, setChosen] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const searchId = useId()
  const commentId = useId()
  const wanted = query.trim().toLowerCase()
  const offered = hold.destinations
    .map((id) => nodes.get(id))
    .filter((node): node is NodeData => node !== undefined)
    .filter(
      (node) =>
        wanted === '' || node.id.toLowerCase().includes(wanted) || node.local.description.toLowerCase().includes(wanted),
    )
  const target = chosen === null ? undefined : nodes.get(chosen)

  return (
    <div className="decision" role="group" aria-label="Reattach hold">
      <p className="decision__hint">
        {hold.destinations.length === 0
          ? `No node of the ${hold.side} side takes a hold.`
          : `Choose a node of the ${hold.side} side to place the hold on.`}
      </p>
      <label className="decision__label" htmlFor={searchId}>
        Find a node by id or description
      </label>
      <input id={searchId} type="search" value={query} onChange={(event) => setQuery(event.target.value)} />
      <ul className="destinations" aria-label="Nodes it can be reattached to">
        {offered.map((node) => (
          <li key={node.id}>
            <label>
              <input
                type="radio"
                name="destination"
                checked={chosen === node.id}
                onChange={() => setChosen(node.id)}
              />{' '}
              {node.mode}:{neutralize(node.id)} — {neutralize(node.local.description.split('\n')[0] ?? '')}
            </label>
          </li>
        ))}
      </ul>
      <label className="decision__label" htmlFor={commentId}>
        Comment
      </label>
      <textarea id={commentId} rows={2} value={comment} onChange={(event) => setComment(event.target.value)} />
      <div className="decision__actions">
        <button
          type="button"
          className="button"
          disabled={busy || target === undefined}
          onClick={() => {
            if (!target) return
            setBusy(true)
            const reason = comment.trim()
            void onReattach(target, reason === '' ? null : reason).finally(() => setBusy(false))
          }}
        >
          {target ? `Reattach hold to ${target.mode}:${neutralize(target.id)}` : 'Reattach hold'}
        </button>
        <button type="button" className="button" disabled={busy} onClick={onCancel}>
          Back
        </button>
      </div>
    </div>
  )
}
