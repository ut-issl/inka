/**
 * What every place a decision is taken on shares: the review surface, and the
 * local view beside the graph (`web-ui.md`, Deciding from the graph).
 *
 * - {@link useRecord}: one decision sent to the server, as the steps send it;
 *   a recorded one forgets the draft of its comment.
 * - {@link useOutcome} and {@link OutcomeLine}: what came of the last step.
 * - {@link useLeftJudgement}: a judgement that waits for the holds on its
 *   node is dropped when the node is left, and that is said.
 *
 * The steps themselves are {@link Steps}, the one component both places draw.
 */

import { type Dispatch, type SetStateAction, useCallback, useEffect, useRef, useState } from 'react'

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'
import { remainingHolds } from '../model/format2'
import { forgetDraft } from '../model/remembered'
import { recordAboutHold, recordDecision } from '../model/session'
import { neutralize } from '../text/neutralize'

/** Where a decision is made: the node, the hash on screen and its side; `null` for one about a hold. */
export type On = { readonly id: string; readonly hash: string; readonly side: Side } | null

/**
 * Sends one decision, decided on `shown`, the page on screen that the
 * reviewer acted on: a page read meanwhile and not shown yet is never
 * decided on in its place.
 */
export function useRecord(shown: Snapshot, reviewer: ReviewerSession | null) {
  return useCallback(
    async (on: On, decision: DecisionData): Promise<DecisionResponse> => {
      if (!reviewer) return { outcome: 'refused', message: 'this server records nothing' }
      if (on === null) return recordAboutHold(reviewer, shown, decision)
      const response = await recordDecision(reviewer, shown, on.id, on.hash, decision, on.side)
      // The draft of a comment on this content has become a record.
      if (response.outcome === 'recorded') forgetDraft(shown.project, on.id, on.hash)
      return response
    },
    [shown, reviewer],
  )
}

export interface Outcome {
  readonly kind: 'recorded' | 'problem'
  readonly message: string
  /**
   * A further line about what came of it: how many holds a release left, or
   * what a write that failed part-way left behind and what to do, as the core
   * words it.
   */
  readonly note?: string | undefined
}

/** What came of the last step, and how a step says it. */
export function useOutcome() {
  const [outcome, setOutcome] = useState<Outcome | null>(null)
  const say = useCallback(
    (kind: Outcome['kind'], message: string, note?: string) => setOutcome({ kind, message, note }),
    [],
  )
  return { outcome, setOutcome, say }
}

export function OutcomeLine({ outcome }: { outcome: Outcome | null }) {
  if (!outcome) return null
  return (
    <div className={`outcome outcome--${outcome.kind}`} role={outcome.kind === 'problem' ? 'alert' : 'status'}>
      <p className="outcome__message">{neutralize(outcome.message)}</p>
      {outcome.note ? <p className="outcome__note">{neutralize(outcome.note)}</p> : null}
    </div>
  )
}

/**
 * A judgement left waiting on a node that is left is dropped, and said.
 * `shownKey` names what is on screen; the steps of the node `id` tell
 * `waiting` whether a judgement waits on it.
 */
export function useLeftJudgement(shownKey: string) {
  const waitingRef = useRef<{ key: string; target: string; judgement: string } | null>(null)
  const [left, setLeft] = useState<string | null>(null)
  useEffect(() => {
    const waited = waitingRef.current
    if (waited !== null && waited.key !== shownKey) {
      setLeft(
        `The ${waited.judgement} of ${waited.target} was not recorded: the target was left before every hold on it was dealt with.`,
      )
      waitingRef.current = null
    } else setLeft(null)
  }, [shownKey])
  // The steps of another node never clear what this one left waiting.
  const waiting = useCallback((id: string, target: string, judgement: string | null) => {
    const key = `node:${id}`
    if (judgement !== null) waitingRef.current = { key, target, judgement }
    else if (waitingRef.current?.key === key) waitingRef.current = null
  }, [])
  return { left, waiting }
}

/**
 * After a release, the page read after it says how many holds remain on the
 * defeater it was on, as `inka review` says it: `released` is what the steps
 * are told a release with, and the note joins the outcome of the release.
 */
export function useReleasedNote(
  snapshot: Snapshot,
  nodes: ReadonlyMap<string, NodeData>,
  setOutcome: Dispatch<SetStateAction<Outcome | null>>,
) {
  const releasedOn = useRef<{ id: string; before: Snapshot } | null>(null)
  const snapshotNow = useRef(snapshot)
  snapshotNow.current = snapshot
  const released = useCallback((id: string) => {
    releasedOn.current = { id, before: snapshotNow.current }
  }, [])
  useEffect(() => {
    const on = releasedOn.current
    if (on === null || on.before === snapshot) return
    releasedOn.current = null
    const node = nodes.get(on.id)
    const remaining = node ? remainingHolds(node) : null
    // The note belongs to the release: an outcome that replaced it since
    // says nothing about the holds left.
    if (remaining !== null) {
      setOutcome((last) =>
        last?.kind === 'recorded' && last.message.startsWith('Recorded release of ') ? { ...last, note: remaining } : last,
      )
    }
  }, [snapshot, nodes, setOutcome])
  return released
}

export function LeftLine({ left }: { left: string | null }) {
  if (!left) return null
  return (
    <p className="outcome outcome--problem" role="alert">
      {neutralize(left)}
    </p>
  )
}
