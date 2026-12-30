/**
 * One target, taken in the order of `web-ui.md`
 * (The order of one target), as `inka review` takes it:
 *
 * 1. the local view, and the judgement the node's situation offers;
 * 2. a hold or an abstain is recorded at once;
 * 3. each hold already in force on the node, one at a time, with Release
 *    hold and Abstain;
 * 4. what is chosen for a hold is recorded before the next is shown;
 * 5. an accept or a resolved is recorded when no hold is left in force on
 *    the node — the page is read again first — and otherwise nothing is
 *    recorded, which is said.
 *
 * A target that refers to a figure is offered an accept or a resolved only
 * once the image of each figure of its local view is on screen: while one
 * is being fetched, has changed or could not be fetched, the step says so
 * and offers the other judgements alone (`web-ui.md`, Contract text). The
 * same holds wherever an accept or a resolved is sent — the judgement that
 * waited for the holds in step 5, and the same sent again with a reason:
 * every decision of the steps is sent through one place, which makes an
 * acceptance wait for an image that is being fetched and refuses it, which
 * is said, for one that has changed or could not be fetched.
 *
 * The judgement waits in this page until step 5, and is dropped if the
 * reviewer leaves the target before then: the surface says so. What may be
 * recorded is the server's to decide; a refusal is shown as it comes.
 *
 * In a project with phases, step 1 also takes the reviewer's `until`: a
 * phase, none by default, that an accept, a resolved or a dismissal is given
 * until. Past it the record no longer counts.
 */

import { type ReactNode, type RefObject, useEffect, useId, useRef, useState } from 'react'

import type { DecisionData } from '../generated/DecisionData'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { HoldData } from '../generated/HoldData'
import type { NodeData } from '../generated/NodeData'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'
import {
  isAcceptance,
  JUDGEMENTS,
  judgementName,
  needsReason,
  ownJudgement,
  phasesAhead,
  remainingAfter,
  remainingHolds,
  stoppingHolds,
  takesUntil,
  targetOf,
  type Judgement,
} from '../model/review'
import { previewText } from '../model/session'
import { person, reviewDetail } from '../model/wording'
import { shownText } from '../text/shown'
import { plain } from '../text/standIn'
import { type NotOnScreen, useFiguresCheck } from '../components/Figure'
import { useDraft } from '../hooks/useDraft'
import { useNarrow } from '../hooks/useNarrow'
import { DefeaterForm } from './DefeaterForm'
import { HoldCard } from './HoldText'

/** What one target's steps report to the surface. */
export interface StepsProps {
  readonly snapshot: Snapshot
  /** The node as the page in hand reads it; `undefined` once it is gone. */
  readonly node: NodeData | undefined
  /** The target's id, which stays when the node is gone. */
  readonly id: string
  readonly reviewer: ReviewerSession
  /** Records a decision on a node, or about a hold when `on` is `null`. */
  readonly record: (on: { id: string; hash: string; side: Side } | null, decision: DecisionData) => Promise<DecisionResponse>
  /** Asks for the page again; the steps go on when it arrives. */
  readonly reload: () => void
  /** Says something about what came of a step, with a note when the core adds one. */
  readonly say: (kind: 'recorded' | 'problem', message: string, note?: string) => void
  /** Moves on to the next target. */
  readonly next: () => void
  /** Tells the surface whether a hold is on screen, which a narrow screen gives the screen to. */
  readonly holding?: (showing: boolean) => void
  /** Tells the surface whether a judgement waits for the holds, so that leaving says it was dropped. */
  readonly waiting: (id: string, target: string, judgement: string | null) => void
  /**
   * Tells the surface that a hold on the node `id` was released, so that it
   * says, from the page read after it, how many holds remain there.
   */
  readonly released?: (id: string) => void
  /** How many readings of the page have failed: step 5 gives up on one that fails. */
  readonly failedReads?: number
  /**
   * Whether the first step takes the keyboard when the steps are shown. The
   * review surface's do: a target opened is read from its steps. Beside the
   * graph a card chosen keeps the keyboard where it was, and the steps take
   * it from their next step on.
   */
  readonly focusFirst?: boolean
}

/** An acceptance that waits for the holds on the node, with the view it was given on. */
interface Pending {
  readonly judgement: Judgement
  readonly comment: string | null
  /** The phase it is given until, when the reviewer named one. */
  readonly until: string | null
  readonly hash: string
  readonly side: Side
}

type Step = 'judge' | 'holds' | 'confirm'

export function Steps({
  snapshot,
  node,
  id,
  reviewer,
  // Used by `guarded` alone, through which every decision of the steps is sent.
  record: unguarded,
  reload,
  say,
  next,
  waiting,
  released,
  failedReads = 0,
  holding,
  focusFirst = true,
}: StepsProps) {
  const narrow = useNarrow()
  // No figure is accepted unseen: why the target cannot be accepted now, if a figure of it is not on screen.
  const figures = useFiguresCheck()
  const unseen = figures(node)
  const [step, setStep] = useState<Step>('judge')
  const [pending, setPending] = useState<Pending | null>(null)
  /** The holds gone through on this visit. */
  const [passed, setPassed] = useState<ReadonlySet<string>>(new Set())
  /** The holds the reviewer placed in step 2, by the identifiers the server answered with: none was there before. */
  const [placed, setPlaced] = useState<ReadonlySet<string>>(new Set())
  /** The holds released on this visit, which the page in hand may still list until it is read again. */
  const [releasedHere, setReleasedHere] = useState<ReadonlySet<string>>(new Set())
  /**
   * A decision the server refused only for want of a reason — the reviewer
   * already has a record on the target as it reads now — waiting for one,
   * as `inka review` asks for it.
   */
  /** The node as it reads now, for what is sent after the steps were drawn. */
  const nodeNow = useRef(node)
  nodeNow.current = node
  /** The image an acceptance waits for before it is sent, while it waits. */
  const [imageAwaited, setImageAwaited] = useState<NotOnScreen | null>(null)
  /** What goes on once no image of the target is being fetched any more, or the steps are gone. */
  const onImages = useRef<Array<() => void>>([])
  const gone = useRef(false)
  useEffect(() => {
    if (!figures(nodeNow.current)?.fetching) onImages.current.splice(0).forEach((go) => go())
  })
  useEffect(() => {
    // Set here and not only where the ref is made: in development React
    // takes an effect down and sets it up again, and the steps are then
    // not gone.
    gone.current = false
    return () => {
      gone.current = true
      onImages.current.splice(0).forEach((go) => go())
    }
  }, [])
  /**
   * Sends a decision, and holds an accept or a resolved to the figures of
   * the target at the moment it is sent, whoever sends it: the judgement
   * that waited for the holds, the same judgement sent again with the
   * reason the server asked for, or any other. No figure is accepted
   * unseen. While an image is being fetched the acceptance waits, which
   * is said, and what the reviewer entered stays; once an image has
   * changed or could not be fetched, nothing is sent, and the answer is a
   * refusal that says why. Every decision of these steps goes through
   * here, and one that is no acceptance goes on as it is.
   */
  const guarded: typeof unguarded = async (on, decision) => {
    if (decision.label !== 'accept' && decision.label !== 'resolved') return unguarded(on, decision)
    for (;;) {
      // Read as the images are at this moment, not as they were when the steps were last drawn.
      const unseen = figures(nodeNow.current)
      if (unseen === null) {
        setImageAwaited(null)
        return unguarded(on, decision)
      }
      if (!unseen.fetching || gone.current) {
        setImageAwaited(null)
        const why = unseen.reason.charAt(0).toLowerCase() + unseen.reason.slice(1)
        return {
          outcome: 'refused',
          message: `${why}. The ${decision.label} is dropped: give it again once the image is shown.`,
        }
      }
      setImageAwaited(unseen)
      await new Promise<void>((go) => onImages.current.push(go))
    }
  }
  const { asked, send } = useReason(guarded)
  /**
   * Whether this visit of the target is still on screen. A write that
   * finishes after the reviewer has left moves nobody on: the steps it was
   * started from are gone, and so is the target it would move on from.
   */
  const visiting = useRef(true)
  useEffect(() => {
    visiting.current = true
    return () => {
      visiting.current = false
    }
  }, [])
  const moveOn = () => {
    if (visiting.current) next()
  }
  /** The page step 5 waits to be replaced, after asking for it again. */
  const [awaiting, setAwaiting] = useState<Snapshot | null>(null)
  /** The failed readings counted when step 5 asked for the page again. */
  const failedBefore = useRef(failedReads)
  /**
   * A defeater being written on the node: from step 1, or from a hold of
   * step 3 (Turn into defeater).
   */
  const [writing, setWriting] = useState<{ readonly from: HoldData | null; readonly hash: string | null } | null>(
    null,
  )
  /**
   * The page in hand when a defeater was written, read again for it: no
   * judgement is offered until the page with the defeater arrives, since
   * one made before would be on the view without it.
   */
  const [rereading, setRereading] = useState<{ readonly before: Snapshot; readonly failures: number } | null>(null)
  useEffect(() => {
    if (rereading !== null && snapshot !== rereading.before) setRereading(null)
  }, [rereading, snapshot])
  const heading = useRef<HTMLHeadingElement>(null)
  const writingHeading = useRef<HTMLHeadingElement>(null)
  /** The target as it was named when shown, which stays when the node is gone. */
  const [named] = useState(() => (node ? targetOf(node) : id))

  // The form of a defeater, opened, is announced where the keyboard is.
  useEffect(() => {
    if (writing) writingHeading.current?.focus()
  }, [writing])

  useEffect(() => {
    waiting(id, named, pending ? judgementName(pending.judgement).toLowerCase() : null)
  }, [id, named, pending, waiting])

  const failing = new Set(snapshot.failing_holds.map((hold) => hold.id))
  const toGoThrough = (node?.holds ?? []).filter(
    (hold) =>
      !hold.abstained &&
      !hold.released &&
      !failing.has(hold.id) &&
      !passed.has(hold.id) &&
      !placed.has(hold.id),
  )
  const hold = toGoThrough[0]
  // A hold placed on the text the node has now, whose stored text did not
  // load, has only the local view to show it by: that is then not folded.
  const byTheLocalView = hold !== undefined && hold.same_as_now && hold.text === null
  const showingHold =
    step === 'holds' && hold !== undefined && !byTheLocalView && writing === null && asked === null
  useEffect(() => {
    holding?.(showingHold)
  }, [holding, showingHold])

  // A new step, and each hold of step 3, is announced where the keyboard is:
  // the controls of the hold before are gone.
  const shownHold = step === 'holds' ? hold?.id : undefined
  const shownStep = `${step} ${shownHold ?? ''}`
  /** The step the keyboard was last brought to; the first one already, where it does not take it. */
  const focused = useRef(focusFirst ? null : shownStep)
  useEffect(() => {
    if (focused.current === shownStep) return
    focused.current = shownStep
    heading.current?.focus()
  }, [shownStep])

  const toHolds = () => {
    setStep('holds')
  }

  /**
   * Writes a defeater on the node as it is shown now, with the reviewer's
   * hold on it, and, from a hold, the release of that hold. The local view
   * then has the defeater in it, so the judgement is offered again on it:
   * one made before is dropped, and the holds left follow it.
   */
  const raise = async (written: { id: string; description: string; until: string | null }, from: HoldData | null) => {
    if (!node || node.view_hash === null || !node.side) return
    const response = await send(
      { id: node.id, hash: node.view_hash, side: node.side },
      { label: 'raise', id: written.id, description: written.description, until: written.until, from_hold: from?.id ?? null },
      from ? 'Turn into defeater' : node.side === 'pro' ? 'Raise defeater' : 'Answer defeater',
    )
    if (response.outcome !== 'recorded') {
      // A project that changed is shown again as it reads now; a refusal
      // keeps the form, and what was typed, for another try, on the
      // project read again.
      if (response.outcome === 'changed') setWriting(null)
      answered(response, '')
      if (response.outcome !== 'changed') reload()
      return
    }
    const raised = (response.defeaters ?? [`fiat:${written.id}`]).join(', ')
    say('recorded', `Wrote defeater ${raised} on ${named}.`)
    setRereading({ before: snapshot, failures: failedReads })
    reload()
    setWriting(null)
    if (from) pass(from)
    // The view is not the one any judgement was made on.
    waiting(id, named, null)
    setPending(null)
    setStep('judge')
  }

  /** Back to the judgement, with nothing waiting and no hold gone through. */
  const reset = () => {
    // Said at once: the steps may be left before an effect would say it.
    waiting(id, id, null)
    setPending(null)
    setPassed(new Set())
    setStep('judge')
  }

  const judge = async (judgement: Judgement, comment: string | null, until: string | null) => {
    if (!node || node.view_hash === null || !node.side) return
    const on = { id: node.id, hash: node.view_hash, side: node.side }
    // Not offered while a figure is not on screen, and not taken either.
    if (isAcceptance(judgement) && figures(node) !== null) return
    if (isAcceptance(judgement)) {
      setPending({ judgement, comment, until, hash: on.hash, side: on.side })
      toHolds()
      return
    }
    const decision: DecisionData =
      judgement === 'abstain'
        ? { label: 'abstain', comment, hold: null }
        : judgement === 'dismiss'
          ? { label: 'dismiss', comment: comment ?? '', ...given(until) }
          : { label: 'hold', comment: comment ?? '' }
    const response = await send(on, decision, judgementName(judgement))
    if (response.outcome === 'recorded') {
      const written = response.records
      setPlaced((last) => new Set([...last, ...written]))
    }
    const reserved = judgement === 'dismiss' ? untilWords(until) : ''
    if (answered(response, `${judgementName(judgement).toLowerCase()} of ${targetOf(node)}${reserved}`)) toHolds()
  }

  /** Says what came of a request; `true` when it was recorded. */
  const answered = (response: DecisionResponse, what: string): boolean => {
    switch (response.outcome) {
      case 'recorded':
        say('recorded', `Recorded ${what}.`)
        reload()
        return true
      case 'changed':
        say(
          'problem',
          `The project has changed since ${named} was shown, so nothing was recorded. What it says now is on screen.`,
        )
        reload()
        reset()
        return false
      case 'refused':
        say('problem', `Nothing was recorded: ${response.message}`)
        return false
      case 'failed':
        // A write that failed part-way did not put everything back, and one
        // whose answer was lost may have been made: the note says what may
        // be in the project, and what to do.
        if (response.note) say('problem', `The write did not end: ${response.message}`, response.note)
        else say('problem', `Nothing was recorded: ${response.message}`)
        return false
    }
  }

  const release = async (held: HoldData, comment: string) => {
    const response = await guarded(null, { label: 'release', hold: held.id, comment })
    if (answered(response, `release of ${held.id} (on ${held.target})`)) {
      setReleasedHere((last) => new Set([...last, held.id]))
      released?.(id)
      pass(held)
    }
  }

  const abstainOn = async (held: HoldData, comment: string | null) => {
    const response = await send(null, { label: 'abstain', hold: held.id, comment }, 'Abstain')
    if (answered(response, `abstain on ${held.id} (on ${held.target})`)) pass(held)
  }

  const pass = (held: HoldData) => setPassed((last) => new Set([...last, held.id]))

  // Step 5 follows the last hold, on the page read again for it.
  useEffect(() => {
    // A defeater being written keeps the steps where they are: a hold that
    // went meanwhile moves nobody on until the form is closed.
    if (writing !== null || step !== 'holds' || hold !== undefined) return
    if (pending === null) {
      reset()
      moveOn()
      return
    }
    setAwaiting(snapshot)
    failedBefore.current = failedReads
    setStep('confirm')
    reload()
  }, [step, hold, pending, next, reload, snapshot, failedReads, writing])

  useEffect(() => {
    if (step !== 'confirm' || awaiting === null) return
    // The page could not be read again: nothing is recorded, and the
    // judgement is offered again.
    if (failedReads !== failedBefore.current) {
      setAwaiting(null)
      say('problem', `no ${pending?.judgement === 'resolved' ? 'resolved' : 'accept'} recorded: the project could not be read again`)
      reset()
      return
    }
    if (awaiting === snapshot) return
    setAwaiting(null)
    void acceptNow()
  })

  const acceptNow = async () => {
    if (!pending) return
    const name = pending.judgement === 'accept' ? 'accept' : 'resolved'
    const target = named
    const notRecorded = (why: string) => {
      say('problem', `no ${name} recorded: ${why}`)
      reset()
      moveOn()
    }
    if (!node) return notRecorded(`${target} is no longer in the argument`)
    if (!node.situation) return notRecorded(`${target} takes no decision now`)
    const left = stoppingHolds(node).length
    if (left > 0) return notRecorded(`${left === 1 ? '1 hold remains' : `${left} holds remain`} on ${target}`)
    // The phase the judgement was given until is no longer one a record may
    // name: it is neither recorded without the `until` the reviewer chose
    // nor sent to be refused. It is dropped, which is said, and the
    // judgement is offered again on the phases there are now.
    if (pending.until !== null && !phasesAhead(snapshot.deadlines).includes(pending.until)) {
      say(
        'problem',
        `no ${name} recorded: it was given until ${pending.until}, which is no longer a phase a record of this project can be given until`,
      )
      reset()
      return
    }
    // Sent through the one place that holds an acceptance to the figures
    // of the target: it waits for an image that is being fetched, and is
    // refused, which is said, for one that is not on screen.
    const response = await send(
      { id: node.id, hash: pending.hash, side: pending.side },
      {
        label: pending.judgement === 'resolved' ? 'resolved' : 'accept',
        comment: pending.comment,
        ...given(pending.until),
      },
      judgementName(pending.judgement),
    )
    // Recorded, the walk moves on. Otherwise what was said stays on screen,
    // and the judgement is offered again: nothing is sent again by itself.
    const recorded = answered(response, `${name} of ${target}${untilWords(pending.until)}`)
    reset()
    if (recorded) moveOn()
  }

  if (writing && node) {
    const from = writing.from
    // Whether the comment of the hold can be the text is the core's to say.
    const notText = from?.comment_not_text
    // The node read again since the form was opened may say something else.
    const changed = writing.hash !== node.view_hash
    return (
      <section className="steps" aria-label="Writing a defeater">
        <h3 ref={writingHeading} tabIndex={-1} className="steps__heading">
          {from ? 'Turn into defeater' : node.side === 'pro' ? 'Raise defeater' : 'Answer defeater'}
        </h3>
        {from ? <HoldCard hold={from} /> : null}
        {changed ? (
          <p className="steps__note" role="alert">
            {shownText(`${named} reads differently now than when this form was opened: what it says now is shown above.`)}
          </p>
        ) : null}
        <DefeaterForm
          name={from ? 'Turn into defeater' : node.side === 'pro' ? 'Raise defeater' : 'Answer defeater'}
          on={named}
          {...(from && !notText ? { initial: from.comment } : {})}
          {...(notText ? { note: notText } : {})}
          deadlines={snapshot.deadlines}
          onWrite={(written) => raise(written, from)}
          onCancel={() => setWriting(null)}
          resolve={(text) => previewText(reviewer, snapshot, text, node.namespace)}
          reading={snapshot}
          {...(node.view_hash === null
            ? {
                // The node takes no record as the project reads now: the
                // form keeps what was typed until it takes one again.
                blocked: `${named} takes no decision now${node.review?.state === 'blocked' ? `: ${reviewDetail(node.review)}` : ''}`,
              }
            : {})}
        />
      </section>
    )
  }

  if (rereading !== null) {
    // A reading that failed is said here too; the next one that succeeds
    // offers the judgement on the view with the defeater.
    return (
      <section className="steps" aria-label="Reading the project again">
        {failedReads === rereading.failures ? (
          <p role="status">Reading the project again…</p>
        ) : (
          <p role="alert">
            The defeater was written, but the project could not be read again: it is read again when the window comes
            back.
          </p>
        )}
      </section>
    )
  }

  if (asked) {
    return (
      <ReasonNeeded
        asked={asked}
        reviewer={reviewer}
        {...(imageAwaited
          ? { waiting: `${imageAwaited.reason}: the ${asked.name.toLowerCase()} is recorded once it is shown.` }
          : {})}
      />
    )
  }

  // From the last hold to step 5 nothing but the reading is drawn: with a
  // judgement waiting, the reading; without one, nothing, as the walk moves on.
  const toConfirm = step === 'holds' && hold === undefined
  if (toConfirm && pending === null) return null
  if (step === 'confirm' || toConfirm) {
    return (
      <section className="steps" aria-label="Recording the judgement">
        <h3 ref={heading} tabIndex={-1} className="steps__heading">
          Recording the judgement
        </h3>
        {imageAwaited ? (
          <p role="status">
            {shownText(
              `${imageAwaited.reason}: the ${pending?.judgement === 'resolved' ? 'resolved' : 'accept'} is recorded once it is shown.`,
            )}
          </p>
        ) : (
          <p role="status">Reading the project again before the {pending?.judgement === 'resolved' ? 'resolved' : 'accept'} is recorded…</p>
        )}
      </section>
    )
  }

  if (step === 'holds' && hold && node) {
    // What the release would leave, without the holds released on this visit.
    const after = remainingAfter(node, hold, releasedHere)
    return (
      <section className="steps" aria-label="A hold in force on the node">
        <h3 ref={heading} tabIndex={-1} className="steps__heading">
          Hold {toGoThrough.length === 1 ? '' : `1 of ${toGoThrough.length} `}in force on {shownText(targetOf(node))}
        </h3>
        {pending ? (
          <p className="steps__note">
            Your {judgementName(pending.judgement).toLowerCase()}
            {shownText(untilWords(pending.until))} is recorded once every hold on the node is released.
          </p>
        ) : null}
        {/* On a narrow screen the local view is folded away: the hold shows its text whole. */}
        <HoldCard hold={hold} whole={narrow && !byTheLocalView} />
        {after ? <p className="steps__note">{shownText(after)}</p> : null}
        <Choices
          key={hold.id}
          reviewer={reviewer}
          choices={[
            { name: 'Release hold', reason: 'required', act: (comment) => release(hold, comment ?? '') },
            { name: 'Abstain', reason: 'optional', act: (comment) => abstainOn(hold, comment) },
          ]}
          writes={[{ name: 'Turn into defeater', act: () => setWriting({ from: hold, hash: node.view_hash }) }]}
          hint="A release must say why. An abstain leaves the hold in force, and you are not asked about it again."
          more={[{ name: 'Skip hold', act: () => pass(hold) }]}
        />
      </section>
    )
  }

  if (!node || !node.situation || node.view_hash === null) return null
  const situation = node.situation
  return (
    <Judging
      node={node}
      hash={node.view_hash}
      project={snapshot.project}
      reviewer={reviewer}
      judgements={JUDGEMENTS[situation]}
      phases={phasesAhead(snapshot.deadlines)}
      onJudge={judge}
      onSkipJudgement={toHolds}
      onSkipTarget={moveOn}
      onWrite={() => setWriting({ from: null, hash: node.view_hash })}
      heading={heading}
      remaining={remainingHolds(node)}
      unseen={unseen}
      onReload={reload}
    />
  )
}

/** The `until` of a decision as it is sent: left out when the reviewer named no phase. */
function given(until: string | null): { until?: string } {
  return until === null ? {} : { until }
}

/** The phase a judgement is given until, as it is said after the judgement; nothing when there is none. */
function untilWords(until: string | null): string {
  return until === null ? '' : ` until ${until}`
}

/** Step 1: the judgement, or the change of one already recorded. */
function Judging({
  node,
  hash,
  project,
  reviewer,
  judgements,
  phases,
  onJudge,
  onSkipJudgement,
  onSkipTarget,
  onWrite,
  heading,
  remaining,
  unseen,
  onReload,
}: {
  node: NodeData
  /** The view hash of the local view on screen, which the comment's draft is kept under. */
  hash: string
  project: string | undefined
  reviewer: ReviewerSession
  judgements: readonly Judgement[]
  /** The phases the reviewer's `until` may name; none in a project without phases. */
  phases: readonly string[]
  onJudge: (judgement: Judgement, comment: string | null, until: string | null) => Promise<void>
  onSkipJudgement: () => void
  onSkipTarget: () => void
  /** Opens the form a defeater is written in. */
  onWrite: () => void
  heading: RefObject<HTMLHeadingElement | null>
  remaining: string | null
  /** Why no acceptance is offered: a figure of the local view is not on screen. */
  unseen: { readonly reason: string; readonly fetching: boolean } | null
  /** Asks for the page again, which asks for the images again. */
  onReload: () => void
}) {
  const own = node.own
  const [changing, setChanging] = useState(false)
  // The reviewer's `until`: none unless they name a phase.
  const [chosenUntil, setUntil] = useState('')
  const untilId = useId()
  const untilHintId = useId()
  const reserving = phases.length > 0 && judgements.some(takesUntil)
  // A phase chosen that a page read since no longer offers is not chosen:
  // nothing is sent that the reviewer cannot see, and it does not come back
  // with the phase.
  const until = reserving && phases.includes(chosenUntil) ? chosenUntil : ''
  useEffect(() => {
    if (chosenUntil !== until) setUntil(until)
  }, [chosenUntil, until])
  // The comment is a draft, kept for this content until a decision on it is recorded.
  const draft = useDraft(project, node.id, hash)
  // A defeater is raised on the pro side and answers on the con side.
  const writes = [{ name: node.side === 'pro' ? 'Raise defeater' : 'Answer defeater', act: onWrite }]
  const holds = stoppingHolds(node)
  return (
    <section className="steps" aria-label="Judgement">
      <h3 ref={heading} tabIndex={-1} className="steps__heading">
        {own && !changing ? 'Your judgement' : 'Judgement'}
      </h3>
      {own ? (
        <p className="steps__own">
          your judgement: {shownText(ownJudgement(own))}
          {own.comment === null ? '' : <> — {shownText(own.comment)}</>}
        </p>
      ) : null}
      {holds.length > 0 ? (
        <p className="steps__note">
          {holds.length === 1 ? '1 hold is' : `${holds.length} holds are`} in force on this node; each is taken after
          the judgement.
          {remaining ? <> {shownText(remaining)}</> : ''}
        </p>
      ) : null}
      {unseen ? (
        <div className="steps__note steps__unseen" role="status" aria-label="A figure is not shown">
          <p>
            {shownText(
              unseen.fetching
                ? `${unseen.reason}: the target can be accepted once it is shown.`
                : `${unseen.reason}: the target cannot be accepted until the page is reloaded.`,
            )}
          </p>
          {unseen.fetching ? null : (
            <button type="button" className="button" onClick={onReload}>
              Reload
            </button>
          )}
        </div>
      ) : null}
      {own && !changing ? (
        <div className="decision__actions decision__actions--step">
          <button type="button" className="button" onClick={() => setChanging(true)}>
            Change decision
          </button>
          <button type="button" className="button" onClick={onWrite}>
            {writes[0]!.name}
          </button>
          <button type="button" className="button" onClick={onSkipJudgement}>
            Skip judgement
          </button>
          <button type="button" className="button" onClick={onSkipTarget}>
            Skip target
          </button>
        </div>
      ) : (
        <Choices
          reviewer={reviewer}
          choices={judgements
            // An acceptance is not offered of a figure that is not on screen.
            .filter((judgement) => unseen === null || !isAcceptance(judgement))
            .map((judgement) => ({
              name: judgementName(judgement),
              // Changing a decision always says why.
              reason: own || needsReason(judgement) ? 'required' : 'optional',
              act: (comment) => onJudge(judgement, comment, takesUntil(judgement) && until !== '' ? until : null),
            }))}
          hint={
            own
              ? 'A change of a decision must say why.'
              : 'A hold must say why. An accept or a resolved is recorded once every hold on the node is released.'
          }
          writes={writes}
          shared={draft}
          {...(reserving
            ? {
                extra: (
                  <>
                    <label className="decision__label" htmlFor={untilId}>
                      Until (optional)
                    </label>
                    <select
                      id={untilId}
                      value={until}
                      aria-describedby={untilHintId}
                      onChange={(event) => setUntil(event.target.value)}
                    >
                      <option value="">no until</option>
                      {phases.map((phase) => (
                        <option key={phase} value={phase}>
                          {plain(phase)}
                        </option>
                      ))}
                    </select>
                    <p id={untilHintId} className="decision__hint">
                      {untilHint(judgements)}
                    </p>
                  </>
                ),
              }
            : {})}
          more={[
            { name: 'Skip judgement', act: onSkipJudgement },
            { name: 'Skip target', act: onSkipTarget },
          ]}
        />
      )}
    </section>
  )
}

/** What the `until` of the judgement a situation offers does, said under where it is chosen. */
function untilHint(judgements: readonly Judgement[]): string {
  const what = judgements.includes('accept') ? 'An accept' : judgements.includes('resolved') ? 'A resolved' : 'A dismissal'
  return `${what} given until a phase no longer counts once the project is past that phase.`
}

/** A decision that waits for the reason the server asked for. */
export interface Asked {
  readonly message: string
  /** The name of the operation, as its button says it. */
  readonly name: string
  readonly give: (comment: string) => Promise<void>
  readonly drop: () => void
}

type Record = (on: { id: string; hash: string; side: Side } | null, decision: DecisionData) => Promise<DecisionResponse>

/**
 * Sends a decision; when it is refused only for want of a reason and gave
 * none, asks for one (`asked`, shown by {@link ReasonNeeded}) and sends it
 * again with it, with nothing else changed. Resolves with what came of it in
 * the end: a decision whose reason is not given is the refusal. A target's
 * steps and the screen of a hold that fails the overall result both use it.
 */
export function useReason(record: Record) {
  const [asked, setAsked] = useState<Asked | null>(null)
  const send = async (
    on: { id: string; hash: string; side: Side } | null,
    decision: DecisionData,
    name: string,
  ): Promise<DecisionResponse> => {
    const response = await record(on, decision)
    const unsaid = 'comment' in decision && decision.comment === null
    if (response.outcome !== 'refused' || response.comment_required !== true || !unsaid) return response
    return new Promise((settle) => {
      setAsked({
        message: response.message,
        name,
        // The prompt stays, its controls held, until the decision sent
        // again with the reason is answered: nothing else is sent meanwhile.
        give: async (comment) => {
          const answer = await send(on, { ...decision, comment } as DecisionData, name)
          setAsked(null)
          settle(answer)
        },
        drop: () => {
          setAsked(null)
          settle(response)
        },
      })
    })
  }
  return { asked, send }
}

/** The prompt for the reason, which takes the keyboard when it opens. */
export function ReasonNeeded({
  asked,
  reviewer,
  waiting,
}: {
  asked: Asked
  reviewer: ReviewerSession
  /** What the decision, given its reason, waits for before it is sent. */
  waiting?: string
}) {
  const heading = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    heading.current?.focus()
  }, [asked])
  return (
    <section className="steps" aria-label="A reason is needed">
      <h3 ref={heading} tabIndex={-1} className="steps__heading">
        A reason is needed
      </h3>
      <p role="alert">{shownText(asked.message)}</p>
      {waiting === undefined ? null : <p role="status">{shownText(waiting)}</p>}
      <Choices
        reviewer={reviewer}
        choices={[{ name: asked.name, reason: 'required', act: (comment) => asked.give(comment ?? '') }]}
        hint="A further record of yours on this target must say why."
        more={[{ name: 'Record nothing', act: asked.drop }]}
      />
    </section>
  )
}

interface Choice {
  readonly name: string
  readonly reason: 'required' | 'optional'
  readonly act: (comment: string | null) => Promise<void>
}

/** A comment and the operations offered with it; one whose reason is missing cannot be chosen. */
export function Choices({
  reviewer,
  choices,
  hint,
  more = [],
  writes = [],
  shared,
  extra,
}: {
  reviewer: ReviewerSession
  choices: readonly Choice[]
  hint: string
  /** Operations that open a form of their own, after the ones the comment goes with. */
  writes?: ReadonlyArray<{ name: string; act: () => void }>
  /** Moves that record nothing, after the operations. */
  more?: ReadonlyArray<{ name: string; act: () => void }>
  /** The comment, when the surface keeps it for more than these choices. */
  shared?: { readonly comment: string; readonly setComment: (comment: string) => void }
  /** What else the step takes, after the comment and before the operations. */
  extra?: ReactNode
}) {
  const [own, setOwn] = useState('')
  const comment = shared ? shared.comment : own
  const setComment = shared ? shared.setComment : setOwn
  const [busy, setBusy] = useState(false)
  const commentId = useId()
  const hintId = useId()
  const reason = comment.trim()

  const choose = async (choice: Choice) => {
    setBusy(true)
    try {
      await choice.act(reason === '' ? null : reason)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="decision" role="group" aria-label="Decision">
      <p className="decision__reviewer">
        Recording as <strong>{shownText(person(reviewer.approver, reviewer.display_name))}</strong>
      </p>
      <label className="decision__label" htmlFor={commentId}>
        Comment
      </label>
      <textarea
        id={commentId}
        className="decision__comment"
        rows={2}
        value={comment}
        aria-describedby={hintId}
        onChange={(event) => setComment(event.target.value)}
      />
      <p id={hintId} className="decision__hint">
        {hint}
      </p>
      {extra}
      {/* The operations of the step: on a narrow screen, the row that stays at the bottom edge. */}
      <div className="decision__actions decision__actions--step">
        {choices.map((choice) => (
          <button
            key={choice.name}
            type="button"
            className="button"
            disabled={busy || (choice.reason === 'required' && reason === '')}
            onClick={() => void choose(choice)}
          >
            {choice.name}
          </button>
        ))}
        {writes.map((write) => (
          <button key={write.name} type="button" className="button" disabled={busy} onClick={write.act}>
            {write.name}
          </button>
        ))}
        {more.map((move) => (
          <button key={move.name} type="button" className="button" disabled={busy} onClick={move.act}>
            {move.name}
          </button>
        ))}
      </div>
    </div>
  )
}
