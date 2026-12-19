/**
 * Who made a judgement, and where, worded as `inka eval` and `inka review`
 * word it. `fixtures/wording.json` is the one table of words: the Rust tests
 * hold the core and the command line to it, and these hold the Web UI.
 */

import { describe, expect, test } from 'vitest'

import wording from '../../fixtures/wording.json'
import type { Judge } from '../generated/Judge'
import type { LeftOutRecord } from '../generated/LeftOutRecord'
import type { NotFormal } from '../generated/NotFormal'
import { signed, unsigned } from '../test/factory'
import {
  askedLines,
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
    for (const each of [wording.policy_not_formal, wording.policy_not_formal_unnamed]) {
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
