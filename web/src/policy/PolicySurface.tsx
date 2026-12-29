/**
 * The policy page: the parts of the policy reviewed apart from the argument
 * (`web-ui.md`, The policy page).
 *
 * It shows what `inka review --policy` shows, in its words, and writes the
 * records it writes: what the policy in the file replaces, the parts that
 * changed against that version — each with what its acceptances lack, the
 * reviewer's own judgement, the difference of the canonical forms and what a
 * rule changes on the nodes — and the holds in force on parts. All of it is
 * computed by the core; this draws it, and holds only what the reviewer
 * stated as the version replaced, which it sends back to the core.
 *
 * Nothing is recorded before the reviewer has confirmed the version the
 * records put forward, or stated another. A page that records nothing on a
 * part — a read-only server, or the application opened directly, which
 * holds no record on a part to be sent — shows everything and offers no
 * operation. Under `inka serve` a session records on a part whether it
 * signs or not: the record of one that signs is signed by the server
 * before it is written.
 *
 * Beside the review, the page of a server that records offers the conversion
 * of `inka policy accounts`: the names in the roles rewritten as accounts, by
 * the server, which writes the policy file and no record. What became of
 * each member is said in the words of the terminal, and the page is read
 * again, so that a role that changed shows as a part to accept.
 */

import { useCallback, useEffect, useId, useState } from 'react'

import type { Choice } from '../generated/Choice'
import type { ConversionReport } from '../generated/ConversionReport'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { PartDecisionData } from '../generated/PartDecisionData'
import type { PartHold } from '../generated/PartHold'
import type { PartReview } from '../generated/PartReview'
import type { PolicyData } from '../generated/PolicyData'
import type { PolicyPage } from '../generated/PolicyPage'
import type { PolicyReview } from '../generated/PolicyReview'
import type { Proposal } from '../generated/Proposal'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { RuleEffect } from '../generated/RuleEffect'
import type { Snapshot } from '../generated/Snapshot'
import { convertNames, loadPolicy, offersAccounts, recordOnPart } from '../model/policy'
import {
  askedLines,
  consideredParts,
  conversionDisagrees,
  conversionSummary,
  effectLine,
  effectNode,
  memberAccount,
  memberSaid,
  MISMATCH,
  missingPart,
  partHeader,
  partHold,
  policyAccepted,
  replacedWords,
  replacesLine,
} from '../model/wording'
import { OutcomeLine, useOutcome } from '../review/deciding'
import { Lines } from '../review/Difference'
import { Choices } from '../review/Steps'
import { shownText } from '../text/shown'
import { plain } from '../text/standIn'

interface Props {
  /** The page on screen: the policy is reviewed on the project it was computed from. */
  readonly snapshot: Snapshot
  /** Who the server records as; `null` on a read-only server. */
  readonly reviewer?: ReviewerSession | null
  /** Asks for the page again, after something was recorded. */
  readonly onReload?: (() => void) | undefined
}

/** Sends one decision; resolves with what came of it. */
type Record = (decision: PartDecisionData, what: string) => Promise<DecisionResponse>

const NO_VERSION: Choice = { kind: 'no_version' }

function sameChoice(one: Choice | null, other: Choice | null): boolean {
  if (one === null || other === null) return one === other
  if (one.kind === 'version' && other.kind === 'version') return one.version === other.version
  return one.kind === other.kind
}

export function PolicySurface({ snapshot, reviewer = null, onReload }: Props) {
  const version = snapshot.policy_version
  // What the reviewer stated as the version replaced, for the version of the
  // policy it was stated for: another policy in the file is another change,
  // and nothing is stated of it yet.
  const [statement, setStatement] = useState<{ readonly of: string | undefined; readonly choice: Choice } | null>(null)
  const stated = statement !== null && statement.of === version ? statement.choice : null
  // The review on screen, with the page and the statement it was computed
  // from: a decision is made on that page, and on no page read since.
  const [read, setRead] = useState<{
    readonly of: Snapshot
    readonly stated: Choice | null
    readonly page: PolicyPage
  } | null>(null)
  const [changing, setChanging] = useState(false)
  const { outcome, setOutcome, say } = useOutcome()

  // The review is computed again for every page read, and for every version
  // stated. The one on screen stays until the next has arrived.
  const statedKey = stated === null ? '' : JSON.stringify(stated)
  useEffect(() => {
    let live = true
    void loadPolicy(snapshot, stated).then((page) => {
      if (live) setRead({ of: snapshot, stated, page })
    })
    return () => {
      live = false
    }
    // `stated` is compared by what it says, not by identity.
  }, [snapshot, statedKey])

  const state = useCallback(
    (choice: Choice) => {
      setStatement({ of: version, choice })
      setChanging(false)
      setOutcome(null)
    },
    [version, setOutcome],
  )

  if (read === null) {
    return (
      <section className="policy" aria-label="Policy review">
        <p className="policy__note">Reading the policy…</p>
      </section>
    )
  }
  if (read.page.kind === 'unavailable') {
    return (
      <section className="policy" aria-label="Policy review">
        <h2 className="policy__title">Policy</h2>
        <p className="policy__note" role="alert">
          {shownText(read.page.message)}
        </p>
      </section>
    )
  }

  const data: PolicyData = read.page
  const { proposal, review } = data
  // The review on screen is against the version stated only once it has
  // been computed for it: until then no operation names that version.
  const current = sameChoice(read.stated, stated)
  // And it is of the page in hand only once it has been computed from it:
  // while a page read since is being reviewed, the one on screen stays, and
  // takes no decision, which would be made on a project it does not show.
  const fresh = read.of === snapshot
  const shown = read.of
  const recording = reviewer !== null && data.records_nothing === null
  // Before the first record: the version replaced is confirmed or changed.
  const settled = review !== null && current && fresh && (review.formal || stated !== null)

  const record: Record = async (decision, what) => {
    if (reviewer === null || review === null) return { outcome: 'refused', message: 'this page records nothing' }
    // Once the version in the file is formal nothing is replaced, and what
    // is stated is not read.
    const replaced = review.formal ? NO_VERSION : stated
    if (replaced === null) return { outcome: 'refused', message: 'the version replaced is not stated yet' }
    // What the record names follows from what is sent, on the page it is
    // decided on: said of the request, not of a review shown afterwards.
    const names = review.formal
      ? `on version ${review.version} of the policy, which is formal`
      : replaced.kind === 'version'
        ? `replacing version ${replaced.version}`
        : 'replacing no version'
    const response = await recordOnPart(reviewer, shown, review.version, replaced, decision)
    switch (response.outcome) {
      case 'recorded':
        say('recorded', `Recorded ${what}, ${names}.`)
        onReload?.()
        break
      case 'changed':
        say(
          'problem',
          'The project has changed since the policy was shown, so nothing was recorded. What it says now is on screen.',
        )
        onReload?.()
        break
      case 'refused':
        // A further record that gave no reason is asked for one where it
        // was given, and is not said here as well.
        if (response.comment_required === true && decision.comment === null) setOutcome(null)
        else say('problem', `Nothing was recorded: ${response.message}`)
        break
      case 'failed':
        // A write that failed part-way may have left part of itself, and
        // one whose answer was lost may have been made whole: neither is
        // said to have recorded nothing, and the page is read again, so
        // that what the project holds now is on screen.
        if (response.note) {
          say('problem', `The write did not end: ${response.message}`, response.note)
          onReload?.()
        } else say('problem', `Nothing was recorded: ${response.message}`)
        break
    }
    return response
  }

  return (
    <section className="policy" aria-label="Policy review">
      <h2 className="policy__title">Policy</h2>
      {reviewer === null ? (
        <p className="policy__note">This page records nothing: every part is shown, and no operation is offered.</p>
      ) : data.records_nothing !== null ? (
        <p className="policy__note" role="status" aria-label="This session records nothing on a part">
          {shownText(data.records_nothing)}
        </p>
      ) : null}
      <Replaced
        proposal={proposal}
        review={current ? review : null}
        refused={current ? data.refused : null}
        stated={stated}
        recording={recording}
        changing={changing}
        onChange={() => setChanging(true)}
        onCancel={() => setChanging(false)}
        onState={state}
      />
      <OutcomeLine outcome={outcome} />
      {review === null || !current ? null : (
        <>
          {review.formal ? (
            <p className="policy__line">no part of the policy has changed</p>
          ) : (
            <p className="policy__line">parts that changed: {review.parts.length}</p>
          )}
          {recording && !fresh ? (
            <p className="policy__note" role="status">
              Reading the project again: nothing is recorded until the policy is shown as it reads now.
            </p>
          ) : recording && !settled ? (
            <p className="policy__note">
              Confirm the version this change replaces, or change it, before recording on a part.
            </p>
          ) : null}
          {review.parts.map((part, index) => (
            <Part
              // A part that reads otherwise starts afresh: a comment typed
              // for one text is not offered under another.
              key={`${part.part}\n${part.after}`}
              part={part}
              place={`[${index + 1}/${review.parts.length}]`}
              reviewer={recording && settled ? reviewer : null}
              record={record}
            />
          ))}
          {review.holds.length === 0 ? null : (
            <section className="policy__holds" aria-label="Holds in force on parts">
              <h3 className="policy__heading">holds in force on parts: {review.holds.length}</h3>
              {review.holds.map((hold) => (
                <Hold
                  key={hold.id}
                  hold={hold}
                  abstained={review.abstained.includes(hold.id)}
                  reviewer={recording && settled ? reviewer : null}
                  record={record}
                />
              ))}
            </section>
          )}
        </>
      )}
      {reviewer !== null && offersAccounts() ? (
        <Accounts
          roles={data.named_roles ?? []}
          reviewer={reviewer}
          shown={shown}
          fresh={fresh}
          onReload={onReload}
        />
      ) : null}
    </section>
  )
}

/**
 * The conversion of the names in the roles to accounts, as `inka policy
 * accounts` makes it: the roles to convert, whether GitHub is asked, which
 * sends it the names and is off until the reviewer says so, and, once made,
 * what became of each member. The server converts and writes the policy
 * file; this holds what the reviewer chose and what the server answered.
 */
function Accounts({
  roles,
  reviewer,
  shown,
  fresh,
  onReload,
}: {
  /** The roles that name a member by name, in the order of the file. */
  roles: readonly string[]
  reviewer: ReviewerSession
  /** The page the policy on screen was computed from: what is converted is the policy it read. */
  shown: Snapshot
  /** Whether the policy on screen is of the page in hand. */
  fresh: boolean
  onReload: (() => void) | undefined
}) {
  const headingId = useId()
  // The roles the reviewer left out: every role is converted until one is.
  const [leftOut, setLeftOut] = useState<readonly string[]>([])
  const [online, setOnline] = useState(false)
  const [converting, setConverting] = useState(false)
  const [report, setReport] = useState<ConversionReport | null>(null)
  const { outcome, setOutcome, say } = useOutcome()
  const chosen = roles.filter((role) => !leftOut.includes(role))

  const convert = async () => {
    setConverting(true)
    setOutcome(null)
    const came = await convertNames(reviewer, shown, chosen, online)
    setConverting(false)
    switch (came.outcome) {
      case 'converted':
        setReport(came.report)
        // The policy file changed: the page is read again, and the roles
        // converted show as parts to accept.
        if (came.report.written) onReload?.()
        break
      case 'changed':
        setReport(null)
        say(
          'problem',
          'The project has changed since the policy was shown, so nothing was converted. What it says now is on screen.',
        )
        onReload?.()
        break
      case 'failed':
        setReport(null)
        if (came.partial === true) {
          // The file was replaced and could not be put back, or the answer
          // was lost: it is not said that nothing was converted, and the
          // page is read again.
          say(
            'problem',
            `The conversion did not end: ${came.message}`,
            'The policy file may have been changed. What it holds now is on screen: look at it before converting again.',
          )
          onReload?.()
        } else say('problem', `Nothing was converted: ${came.message}`)
        break
    }
  }

  const disagrees = report === null ? null : conversionDisagrees(report)
  return (
    <section className="policy__accounts" aria-labelledby={headingId}>
      <h3 id={headingId} className="policy__heading">
        Names and accounts
      </h3>
      {roles.length === 0 ? (
        <p className="policy__note">No role names a member by name: there is nothing to convert.</p>
      ) : (
        <>
          <p className="policy__note">
            A member written as a name is rewritten as the account that signed under it,{' '}
            <span className="reference">id(…)</span>, in the policy file, as `inka policy accounts` does. No record is
            written: a role that changes is accepted again before the version in the file is formal.
          </p>
          <fieldset className="policy__chooser">
            <legend>roles to convert:</legend>
            {roles.map((role) => (
              <label key={role} className="policy__choice">
                <input
                  type="checkbox"
                  checked={!leftOut.includes(role)}
                  onChange={(event) =>
                    setLeftOut((left) =>
                      event.target.checked ? left.filter((other) => other !== role) : [...left, role],
                    )
                  }
                />{' '}
                <span className="reference">{shownText(role)}</span>
              </label>
            ))}
          </fieldset>
          <label className="policy__choice">
            <input type="checkbox" checked={online} onChange={(event) => setOnline(event.target.checked)} /> Ask
            GitHub for the account of each name: this sends the login names in the roles chosen to GitHub
          </label>
          <div className="decision__actions">
            <button
              type="button"
              className="button"
              disabled={converting || !fresh || chosen.length === 0}
              onClick={() => void convert()}
            >
              Convert names to accounts
            </button>
          </div>
        </>
      )}
      <OutcomeLine outcome={outcome} />
      {report === null ? null : (
        <div role="status" aria-label="What the conversion did">
          <ul className="policy__members" aria-label="What became of each member">
            {report.members.map((member, index) => {
              const { before, marked, after } = consideredParts(member)
              return (
                <li key={index} className="policy__line">
                  {shownText(before)}
                  {marked === null ? null : <strong>{marked}</strong>}
                  {shownText(after)}
                </li>
              )
            })}
          </ul>
          {conversionSummary(report).map((line, index) => (
            <p key={index} className="policy__line">
              {shownText(line)}
            </p>
          ))}
          {disagrees === null ? null : (
            <p className="policy__line" role="alert">
              {shownText(disagrees)}
            </p>
          )}
        </div>
      )}
    </section>
  )
}

/**
 * A further record of the reviewer on a part must say why: the core's
 * refusal of one that gave no reason, kept until the record is made with
 * one. `after` is told what came of each decision.
 */
function useReasonNeeded() {
  const [reason, setReason] = useState<string | null>(null)
  // How many records were made here: the comment of one is not offered for
  // the next.
  const [recorded, setRecorded] = useState(0)
  const after = (response: DecisionResponse, comment: string | null) => {
    if (response.outcome === 'refused' && response.comment_required === true && comment === null) {
      setReason(response.message)
    } else if (response.outcome === 'recorded') {
      setReason(null)
      setRecorded((count) => count + 1)
    }
  }
  return { reason, recorded, after }
}

/**
 * What the policy in the file replaces, and the choice of it: confirmed or
 * changed before the first record on a part is written.
 */
function Replaced({
  proposal,
  review,
  refused,
  stated,
  recording,
  changing,
  onChange,
  onCancel,
  onState,
}: {
  proposal: Proposal
  review: PolicyReview | null
  refused: string | null
  stated: Choice | null
  recording: boolean
  changing: boolean
  onChange: () => void
  onCancel: () => void
  onState: (choice: Choice) => void
}) {
  if (proposal.formal) {
    return <p className="policy__line">{shownText(policyAccepted(proposal.version))}</p>
  }
  // With nothing to review against, the choice is asked for at once.
  const undecided = review === null
  const proposed = proposal.proposed
  return (
    <section className="policy__replaced" aria-label="The version replaced">
      {review !== null ? <p className="policy__line">{shownText(replacesLine(review, proposal))}</p> : null}
      {refused !== null ? (
        <p className="policy__note" role="alert">
          {shownText(refused)}
        </p>
      ) : null}
      {undecided && refused === null ? (
        <p className="policy__line">the records do not say which version this change replaces</p>
      ) : null}
      {review !== null && stated === null && proposed !== null ? (
        <p className="policy__note">
          The records put this version forward.
          {recording ? ' Nothing is recorded on a part until you confirm it or change it.' : null}
        </p>
      ) : null}
      {review !== null && stated !== null ? <p className="policy__note">You stated this version.</p> : null}
      {undecided || changing ? (
        <Chooser
          proposal={proposal}
          recording={recording}
          onState={onState}
          onCancel={undecided ? undefined : onCancel}
        />
      ) : (
        <div className="decision__actions">
          {recording && stated === null && proposed !== null ? (
            <button type="button" className="button" onClick={() => onState(proposed)}>
              Confirm
            </button>
          ) : null}
          <button type="button" className="button" onClick={onChange}>
            Change
          </button>
        </div>
      )}
    </section>
  )
}

/**
 * The choices of the version replaced: each formal version that has not been
 * replaced, then no version, then any other version by its hash, which the
 * core holds to being formal.
 */
function Chooser({
  proposal,
  recording,
  onState,
  onCancel,
}: {
  proposal: Proposal
  recording: boolean
  onState: (choice: Choice) => void
  onCancel: (() => void) | undefined
}) {
  const name = useId()
  const otherId = useId()
  const [chosen, setChosen] = useState<string | null>(null)
  const [other, setOther] = useState('')
  const choice: Choice | null =
    chosen === null
      ? null
      : chosen === 'none'
        ? NO_VERSION
        : chosen === 'other'
          ? other.trim() === ''
            ? null
            : { kind: 'version', version: other.trim() }
          : { kind: 'version', version: chosen }
  return (
    <fieldset className="policy__chooser">
      <legend>the version this change replaces:</legend>
      {proposal.candidates.map((candidate) => (
        <label key={candidate} className="policy__choice">
          <input
            type="radio"
            name={name}
            checked={chosen === candidate}
            onChange={() => setChosen(candidate)}
          />{' '}
          {shownText(replacedWords({ kind: 'version', version: candidate }, proposal))}
        </label>
      ))}
      <label className="policy__choice">
        <input type="radio" name={name} checked={chosen === 'none'} onChange={() => setChosen('none')} />{' '}
        {replacedWords(NO_VERSION, proposal)}
      </label>
      <label className="policy__choice">
        <input type="radio" name={name} checked={chosen === 'other'} onChange={() => setChosen('other')} /> another
        formal version, by its hash
      </label>
      {chosen === 'other' ? (
        <>
          <label className="decision__label" htmlFor={otherId}>
            Hash of the version
          </label>
          <input
            id={otherId}
            className="decision__comment"
            type="text"
            value={other}
            placeholder="sha256:…"
            onChange={(event) => setOther(event.target.value)}
          />
        </>
      ) : null}
      {chosen === 'none' && proposal.any_formal ? (
        <p className="policy__note">
          A restart replaces no version while a version is formal: the check against the history fails the pull
          request that contains it.
        </p>
      ) : null}
      <div className="decision__actions">
        <button
          type="button"
          className="button"
          disabled={choice === null}
          onClick={() => choice !== null && onState(choice)}
        >
          {recording ? 'State this version' : 'Show against this version'}
        </button>
        {onCancel ? (
          <button type="button" className="button" onClick={onCancel}>
            Cancel
          </button>
        ) : null}
      </div>
    </fieldset>
  )
}

/**
 * One part that changed, as the list of `inka review --policy` shows it, with
 * the judgement on it. A role says who each member written as `id(...)` is,
 * from the signed records, and marks in words a comment that names someone
 * else.
 */
function Part({
  part,
  place,
  reviewer,
  record,
}: {
  part: PartReview
  place: string
  /** Who records, when a judgement is offered on the part. */
  reviewer: ReviewerSession | null
  record: Record
}) {
  const headingId = useId()
  const { reason, recorded, after } = useReasonNeeded()
  const judge = (label: 'accept' | 'hold' | 'abstain') => async (comment: string | null) => {
    const decision: PartDecisionData =
      label === 'hold'
        ? { label, part: part.part, comment: comment ?? '' }
        : label === 'accept'
          ? { label, part: part.part, comment }
          : { label, part: part.part, hold: null, comment }
    after(await record(decision, `${label} of ${part.part}`), comment)
  }
  const needed = reason !== null
  // A project may be computed by the core of an earlier version of inka,
  // whose parts carry no members: nothing is said of the accounts then.
  const members = (part.members as PartReview['members'] | undefined) ?? []
  return (
    <section className="policy__part" aria-labelledby={headingId}>
      <h3 id={headingId} className="policy__heading">
        <span className="policy__place">{place}</span> <span className="reference">{shownText(part.part)}</span>{' '}
        <span className="policy__state">{partHeader(part)}</span>
      </h3>
      {part.missing !== null ? <p className="policy__line">{shownText(missingPart(part.missing))}</p> : null}
      {part.own !== null ? <p className="policy__line">your last judgement on it: {part.own}</p> : null}
      <Lines difference={part.difference} />
      {members.length > 0 ? (
        <ul className="policy__members" aria-label="Who each account is">
          {members.map((member, index) => (
            <li key={index} className="policy__line">
              <span className="reference">{shownText(memberAccount(member))}</span>:{' '}
              {member.verdict === 'mismatch' ? (
                <>
                  <strong>{MISMATCH}</strong>:{' '}
                </>
              ) : null}
              {shownText(memberSaid(member))}
            </li>
          ))}
        </ul>
      ) : null}
      {part.effects.map((effect) => (
        <Effect key={`${effect.change}:${effect.part}`} effect={effect} />
      ))}
      {reviewer === null ? null : (
        <>
          {needed ? <p role="alert">{shownText(reason)}</p> : null}
          <Choices
            key={recorded}
            reviewer={reviewer}
            choices={[
              { name: 'Accept', reason: needed ? 'required' : 'optional', act: judge('accept') },
              { name: 'Place hold', reason: 'required', act: judge('hold') },
              { name: 'Abstain', reason: needed ? 'required' : 'optional', act: judge('abstain') },
            ]}
            hint={
              needed
                ? 'A further record of yours on this part must say why.'
                : 'A hold must say why. An acceptance is recorded whether or not it will count.'
            }
          />
        </>
      )}
    </section>
  )
}

/**
 * What a rule changes: the nodes it selects and those whose requirement
 * changes, which open to each node's id, its mode, the opening of its
 * description, and what was asked of it before and what is asked after.
 */
function Effect({ effect }: { effect: RuleEffect }) {
  const line = shownText(effectLine(effect))
  // With no node whose requirement changes there is nothing to open.
  if (effect.changed.length === 0) return <p className="policy__line">{line}</p>
  return (
    <details className="policy__effect">
      <summary>{line}</summary>
      <ul className="policy__nodes">
        {effect.changed.map((node) => (
          <li key={node.id} className="policy__node">
            <p className="policy__line">{shownText(effectNode(node))}</p>
            {[...askedLines('before', node.before), ...askedLines('after', node.after)].map((asked, index) => (
              <p key={index} className="policy__asked">
                {shownText(asked)}
              </p>
            ))}
          </li>
        ))}
      </ul>
    </details>
  )
}

/** A hold in force on a part, with its release and the abstain on it. */
function Hold({
  hold,
  abstained,
  reviewer,
  record,
}: {
  hold: PartHold
  abstained: boolean
  reviewer: ReviewerSession | null
  record: Record
}) {
  const about = `${hold.id} (on ${hold.part})`
  const { reason, recorded, after } = useReasonNeeded()
  const needed = reason !== null
  return (
    <div className="hold" role="group" aria-label={`Hold on ${plain(hold.part)}`}>
      <p className="hold__line">{shownText(partHold(hold))}</p>
      <p className="hold__id">hold {shownText(hold.id)}</p>
      {abstained ? <p className="policy__note">You have abstained on it.</p> : null}
      {reviewer === null ? null : (
        <>
          {needed ? <p role="alert">{shownText(reason)}</p> : null}
          <Choices
            key={recorded}
            reviewer={reviewer}
            choices={[
              {
                name: 'Release hold',
                reason: 'required',
                act: async (comment) => {
                  const decision: PartDecisionData = { label: 'release', hold: hold.id, comment: comment ?? '' }
                  after(await record(decision, `release of ${about}`), comment)
                },
              },
              {
                name: 'Abstain',
                reason: needed ? 'required' : 'optional',
                act: async (comment) => {
                  const decision: PartDecisionData = { label: 'abstain', part: null, hold: hold.id, comment }
                  after(await record(decision, `abstain of ${about}`), comment)
                },
              },
            ]}
            hint={
              needed
                ? 'A further record of yours on this part must say why.'
                : 'A release must say why. An abstain leaves the hold in force.'
            }
          />
        </>
      )}
    </div>
  )
}
