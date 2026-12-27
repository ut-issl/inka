/**
 * Who made a judgement, and where, worded as `inka eval` and `inka review`
 * word it. `fixtures/wording.json` is the one table of words: the Rust tests
 * hold the core and the command line to it, and these hold the Web UI.
 */

import { describe, expect, test } from 'vitest'

import wording from '../../fixtures/wording.json'
import type { AccountMember } from '../generated/AccountMember'
import type { ConsideredMember } from '../generated/ConsideredMember'
import type { ConversionReport } from '../generated/ConversionReport'
import type { Judge } from '../generated/Judge'
import type { LeftOutRecord } from '../generated/LeftOutRecord'
import type { NotFormal } from '../generated/NotFormal'
import { signed, unsigned } from '../test/factory'
import {
  askedLines,
  consideredLine,
  consideredParts,
  conversionDisagrees,
  conversionSummary,
  memberLine,
  NUMBERS_DISAGREE,
  blameReason,
  judge,
  judges,
  leftOutBy,
  leftOutCount,
  leftOutEntry,
  notFormalLines,
  person,
  reviewDetailLines,
} from './wording'

/** The judges of the table, typed; JSON modules lose the literal types. */
const by = wording.judges.map((each) => each.judge as Judge)

describe('who made a judgement, and where', () => {
  test('each judge reads as the command line words it', () => {
    for (const [index, each] of wording.judges.entries()) expect(judge(by[index]!)).toBe(each.text)
    expect(judges(by)).toBe(wording.list)
  })

  test('the reasons of a status name them as inka eval does', () => {
    expect(blameReason({ cause: 'changed_since_accepted', by })).toBe(wording.blame.changed_since_accepted)
    expect(blameReason({ cause: 'on_hold', by: by[2]!, comment: 'not given', target: 'fiat:leaf' })).toBe(
      wording.blame.on_hold,
    )
    expect(
      blameReason({
        cause: 'on_hold',
        by: by[2]!,
        comment: 'not given',
        target: 'fiat:leaf',
        unmet: ['release * held #power'],
      }),
    ).toBe(wording.blame.on_hold_unmet)
    expect(leftOutBy('hold * #power')).toBe(wording.hold.left_out)
    expect(blameReason({ cause: 'rule_not_met', rule: 'accept structure * #power except heritage_bus' })).toBe(
      wording.blame.rule_not_met,
    )
  })

  test('the review states name them as inka review lists them', () => {
    expect(reviewDetailLines({ state: 'changed_since_accepted', by })).toEqual([wording.review.changed_since_accepted])
    expect(reviewDetailLines({ state: 'accepted_by_others', by })).toEqual([wording.review.accepted_by_others])
    expect(reviewDetailLines({ state: 'on_hold', by, undecided: true })).toEqual([wording.review.on_hold])
    expect(reviewDetailLines({ state: 'blocked', reasons: [{ cause: 'veriq_not_evaluated' }], held_by: by })).toEqual([
      `veriq evidence is not evaluated yet; ${wording.review.held_by}`,
    ])
  })

  test('the records the policy leaves out are counted and worded as inka eval words them', () => {
    const entries = wording.left_out.entries
    expect(leftOutCount(entries.length)).toBe(wording.left_out.count)
    for (const each of entries) expect(leftOutEntry(each.record as LeftOutRecord)).toBe(each.text)
  })

  test('a policy that is not formal is worded as inka eval words it', () => {
    for (const each of [
      wording.policy_not_formal,
      wording.policy_not_formal_unnamed,
      wording.policy_not_formal_eval_clean,
    ]) {
      expect(notFormalLines(each.not_formal as NotFormal)).toEqual(each.lines)
    }
  })

  test('a session that records is named by the person alone', () => {
    expect(person(by[0]!.reviewer, by[0]!.display_name)).toBe(wording.recording_as.signed)
    expect(person(by[2]!.reviewer, by[2]!.display_name)).toBe(wording.recording_as.unsigned)
  })

  test('two reviewers who share a display name are told apart by the reviewer name beside it', () => {
    const one = signed('iwata', 'Iwata Taro', 'review')
    const other = signed('iwata2', 'Iwata Taro', 'review')

    expect(judge(one)).toBe('✓ Iwata Taro <iwata> in inka review')
    expect(judge(other)).toBe('✓ Iwata Taro <iwata2> in inka review')
  })

  test('an unsigned judgement is marked as not verified', () => {
    expect(judge(unsigned('sato', 'review-args'))).toBe('? sato on the command line')
  })
})

describe('who each account of a role is', () => {
  const member = (overrides: Partial<AccountMember>): AccountMember => ({
    provider: 'github',
    number: '583231',
    comment: 'alice',
    recorded: ['alice'],
    answer: { kind: 'not_asked' },
    verdict: 'agrees',
    ...overrides,
  })

  test('an account whose records carry the name of the comment is said plainly', () => {
    expect(memberLine(member({}))).toBe('id(github:583231): `alice`, from a signed record')
    expect(memberLine(member({ recorded: ['alice', 'alice2', 'al'] }))).toBe(
      'id(github:583231): `alice`, `alice2` and `al`, from signed records',
    )
  })

  test('a comment that names someone else is marked in words', () => {
    expect(memberLine(member({ comment: 'erin', verdict: 'mismatch' }))).toBe(
      'id(github:583231): MISMATCH: the comment says `erin`, the signed records name `alice`',
    )
    expect(
      memberLine(member({ comment: 'erin', verdict: 'mismatch', answer: { kind: 'named', name: 'alice2' } })),
    ).toBe('id(github:583231): MISMATCH: the comment says `erin`, the signed records name `alice`, and GitHub names `alice2`')
  })

  test('an account no record is signed by is said to be unknown, with what would ask', () => {
    expect(memberLine(member({ recorded: [], verdict: 'unknown' }))).toBe(
      'id(github:583231): nothing is known of this account: no record is signed by it; `inka review --policy --online` asks GitHub',
    )
    expect(memberLine(member({ provider: 'google', recorded: [], verdict: 'unknown' }))).toBe(
      'id(google:583231): nothing is known of this account: no record is signed by it, and its provider is not asked',
    )
    expect(memberLine(member({ recorded: [], verdict: 'unknown', answer: { kind: 'no_such_account' } }))).toBe(
      'id(github:583231): nothing is known of this account: no record is signed by it, and GitHub knows no such account',
    )
  })

  test('the answer of the provider is said beside the records', () => {
    expect(memberLine(member({ recorded: [], answer: { kind: 'named', name: 'alice' } }))).toBe(
      'id(github:583231): `alice`, from GitHub',
    )
    expect(memberLine(member({ answer: { kind: 'no_such_account' } }))).toBe(
      'id(github:583231): `alice`, from a signed record; GitHub knows no such account',
    )
  })
})

describe('what a conversion of names to accounts did', () => {
  const considered = (name: string, outcome: ConsideredMember['outcome']): ConsideredMember => ({
    role: 'lead',
    name,
    outcome,
  })
  const members: ConsideredMember[] = [
    considered('alice', { kind: 'converted', account: 'id(github:583231)', source: 'records' }),
    considered('bob', { kind: 'converted', account: 'id(github:42)', source: 'provider' }),
    considered('carol', { kind: 'no_record' }),
    considered('dana@example.com', { kind: 'no_record_and_not_asked' }),
    considered('erin', { kind: 'unknown' }),
    considered('frank', { kind: 'disagree', records: ['id(github:7)'], provider: 'id(github:9)' }),
    considered('grace', { kind: 'disagree', records: ['id(github:7)', 'id(github:8)'], provider: null }),
  ]
  const report = (overrides: Partial<ConversionReport>): ConversionReport => ({
    file: 'project.inkapolicy',
    written: true,
    members,
    changed_roles: ['lead'],
    ...overrides,
  })

  test('each member is said as `inka policy accounts` says it, but for the box that asks GitHub', () => {
    // The lines of `cli.md`, Converting names to accounts.
    expect(members.map(consideredLine)).toEqual([
      'role `lead`: `alice` becomes `id(github:583231)`, from a signed record',
      'role `lead`: `bob` becomes `id(github:42)`, from GitHub',
      'role `lead`: `carol` is left: no record is signed under it; ticking the box asks GitHub',
      'role `lead`: `dana@example.com` is left: no record is signed under it, and Google gives no number for an address',
      'role `lead`: `erin` is left: no record is signed under it, and GitHub knows no such login',
      'role `lead`: `frank` is left: the numbers disagree: the signed records name `id(github:7)`, and GitHub names `id(github:9)`',
      'role `lead`: `grace` is left: the numbers disagree: the signed records name `id(github:7)` and `id(github:8)`',
    ])
  })

  test('only a member whose numbers disagree carries the words that mark it', () => {
    expect(members.map((member) => consideredParts(member).marked)).toEqual([
      null,
      null,
      null,
      null,
      null,
      NUMBERS_DISAGREE,
      NUMBERS_DISAGREE,
    ])
  })

  test('the last lines say what was written and which roles are to be accepted again', () => {
    expect(conversionSummary(report({}))).toEqual([
      'wrote `project.inkapolicy`: 2 converted, 5 left',
      'the version in the file is not formal until `role:lead` is accepted again: on this page, or with `inka review --policy`',
    ])
    expect(conversionSummary(report({ changed_roles: ['chief', 'lead'] }))[1]).toBe(
      'the version in the file is not formal until `role:chief`, `role:lead` are accepted again: on this page, or with `inka review --policy`',
    )
    expect(conversionSummary(report({ written: false, members: [members[2]!], changed_roles: [] }))).toEqual([
      'nothing was converted: `project.inkapolicy` is not written',
    ])
  })

  test('the names whose numbers disagree are named as the error of the terminal names them', () => {
    expect(conversionDisagrees(report({}))).toBe(
      'the numbers disagree for `frank`, `grace`: a name that passed to another account is not converted',
    )
    expect(conversionDisagrees(report({ members: members.slice(0, 5) }))).toBeNull()
  })
})

describe('what the rules of a version ask of a node', () => {
  test('no rule is the built-in requirement', () => {
    expect(askedLines('before', [])).toEqual(['before: the built-in requirement'])
  })

  test('a rule with the filter fresh ends with the phase whose records it keeps', () => {
    const asked = [{ rule: 'accept cell', require: 'any(1)', only: ['fresh'], fresh_in: 'cdr' }]
    expect(askedLines('after', asked)).toEqual([
      'after: `accept cell`: any(1); only: fresh (fresh: of phase cdr)',
    ])
  })
})
