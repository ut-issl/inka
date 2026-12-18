/**
 * A hold that fails the overall result, on a screen of its own at the head
 * of the walk (`web-ui.md`, Holds that fail the overall result come first).
 *
 * It is shown with who placed it, on what, why, where it is in force, why it
 * fails, and the text it was placed on; and it takes Release hold, Reattach
 * hold or Abstain. Reattaching places it on a node the core offers for it:
 * the nodes of its side that take a record. A hold the reviewer has abstained
 * on, or has released without ending it, is not walked again; opened, it
 * still takes the three.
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
import { Choices, ReasonNeeded, useReason } from './Steps'

interface Props {
  readonly hold: FailingHold
  readonly nodes: ReadonlyMap<string, NodeData>
  /** Who records; `null` on a read-only server, which shows the hold and offers nothing. */
  readonly reviewer: ReviewerSession | null
  readonly record: (on: { id: string; hash: string; side: Side } | null, decision: DecisionData) => Promise<DecisionResponse>
  readonly reload: () => void
  readonly say: (kind: 'recorded' | 'problem', message: string, note?: string) => void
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
  // A further record of the reviewer's on the hold's target says why: an
  // operation sent without a reason and refused for it waits for one.
  const { asked, send } = useReason(record)
  // Whether this visit of the hold is still on screen: a write that finishes
  // after the reviewer has left moves nobody on.
  const visiting = useRef(true)
  useEffect(() => {
    visiting.current = true
    return () => {
      visiting.current = false
    }
  }, [])

  const answered = (response: DecisionResponse, what: string) => {
    switch (response.outcome) {
      case 'recorded':
        say('recorded', `Recorded ${what}.`)
        reload()
        if (visiting.current) next()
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
      {hold.released ? (
        <p className="steps__note">You released it, and it stays in force: it stays listed while it stands.</p>
      ) : null}
      {reviewer === null ? null : asked ? (
        <ReasonNeeded asked={asked} reviewer={reviewer} />
      ) : reattaching ? (
        <Destinations
          hold={hold}
          nodes={nodes}
          comment={comment}
          setComment={setComment}
          onCancel={() => setReattaching(false)}
          onReattach={async (chosen, comment) => {
            answered(
              await send(
                { id: chosen.id, hash: chosen.hash, side: chosen.side },
                { label: 'reattach', hold: hold.id, comment },
                'Reattach hold',
              ),
              `reattach of ${hold.id} to ${chosen.name}`,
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
                answered(await send(null, { label: 'abstain', hold: hold.id, comment }, 'Abstain'), `abstain on ${hold.id}`),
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

/**
 * A node chosen to reattach a hold to, as it read when it was chosen: the
 * reattachment is recorded on that reading, so that one edited since is
 * answered as changed rather than recorded on text the reviewer did not see.
 */
interface Chosen {
  readonly id: string
  readonly hash: string
  readonly side: Side
  /** The node as it is named, `mode:id`. */
  readonly name: string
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
  onReattach: (chosen: Chosen, comment: string | null) => Promise<void>
}) {
  const [query, setQuery] = useState('')
  const [choice, setChoice] = useState<Chosen | null>(null)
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
  // A choice stands while the node is still offered and reads as it did,
  // on the side it was on: otherwise a new one is to be made. Finding
  // another node by the search does not undo it.
  const now = choice === null ? undefined : nodes.get(choice.id)
  const target =
    choice !== null &&
    now !== undefined &&
    hold.destinations.includes(choice.id) &&
    now.view_hash === choice.hash &&
    now.side === choice.side
      ? choice
      : undefined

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
      {choice !== null && target === undefined ? (
        <p className="decision__hint" role="status">
          {neutralize(`${choice.name} reads differently now, or is no longer offered: choose again.`)}
        </p>
      ) : null}
      <ul className="destinations" aria-label="Nodes it can be reattached to">
        {offered.map((node) => (
          <li key={node.id}>
            <label>
              <input
                type="radio"
                name="destination"
                checked={target?.id === node.id}
                onChange={() => {
                  if (node.view_hash === null || !node.side) return
                  setChoice({ id: node.id, hash: node.view_hash, side: node.side, name: `${node.mode}:${node.id}` })
                }}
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
      {/* On a narrow screen, the row of the step that stays at the bottom edge. */}
      <div className="decision__actions decision__actions--step">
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
          {target ? `Reattach hold to ${neutralize(target.name)}` : 'Reattach hold'}
        </button>
        <button type="button" className="button" disabled={busy} onClick={onCancel}>
          Back
        </button>
      </div>
    </div>
  )
}
