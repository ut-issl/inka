import { describe, expect, test } from 'vitest'

import type { HoldData } from '../generated/HoldData'
import type { Judge } from '../generated/Judge'
import type { NodeData } from '../generated/NodeData'
import { node, signed, snapshot, unsigned } from '../test/factory'
import { holdNotes, remainingAfter, remainingHolds, statusName } from './format2'
import { groupHeading, reviewLabel } from './wording'

/** A defeater that stands with `holds` in force on it, held, as the core says, by `holders`. */
function defeaterStanding(holds: HoldData[], holders: Judge[] = holds.map((each) => each.by)): NodeData {
  const page = snapshot([node('doubt', { mode: 'fiat' })])
  const doubt = page.nodes[0]!
  doubt.side = 'con'
  doubt.status = { state: 'defeater_standing', reasons: [] }
  doubt.holds = holds
  doubt.holders = holders
  return doubt
}

function hold(id: string, approver: string): HoldData {
  return {
    id,
    by: unsigned(approver),
    comment: 'c',
    target: 'fiat:doubt',
    text: null,
    abstained: false,
    released: false,
    tags: [],
    without_target: false,
    same_as_now: false,
    remaining_holders: [],
  }
}

describe('the words of a review', () => {
  test('a status names every state that applies, in the order of web-ui.md', () => {
    const onHold = { cause: 'on_hold', by: unsigned('b'), comment: 'c', target: 'fiat:x' } as const
    expect(
      statusName({ state: 'blamed', reasons: [{ cause: 'missing_acceptance' }, onHold] }),
    ).toBe('On hold · Not established')
    expect(
      statusName({
        state: 'blamed',
        reasons: [{ cause: 'missing_acceptance' }, { cause: 'changed_since_accepted', by: [unsigned('a')] }, onHold],
      }),
    ).toBe('On hold · Changed since accepted · Not established')
    expect(statusName({ state: 'defeater_standing', reasons: [onHold] })).toBe('Defeater standing · On hold')
  })

  test('a status is named as web-ui.md names it', () => {
    expect(statusName({ state: 'established' })).toBe('Established')
    expect(statusName({ state: 'unestablished' })).toBe('Not established')
    expect(statusName({ state: 'defeater_resolved' })).toBe('Defeater resolved')
    expect(statusName({ state: 'defeater_standing', reasons: [] })).toBe('Defeater standing')
    expect(statusName({ state: 'blamed', reasons: [{ cause: 'missing_acceptance' }] })).toBe('Not established')
    expect(statusName({ state: 'blamed', reasons: [{ cause: 'changed_since_accepted', by: [unsigned('a')] }] })).toBe(
      'Changed since accepted',
    )
    expect(
      statusName({
        state: 'blamed',
        reasons: [
          { cause: 'changed_since_accepted', by: [unsigned('a')] },
          { cause: 'on_hold', by: unsigned('b'), comment: 'c', target: 'fiat:x' },
        ],
      }),
    ).toBe('On hold · Changed since accepted')
  })

  test('an acceptance of an earlier text is Changed since accepted', () => {
    expect(groupHeading('changed_since_accepted')).toBe('Changed since accepted')
    expect(reviewLabel({ state: 'changed_since_accepted', by: [] })).toBe('changed since accepted')
  })

  test('says what a release leaves on a defeater that stands, before and after it', () => {
    const one = hold('sha256:a', 'sato')
    expect(remainingAfter(defeaterStanding([one]), one)).toBe(
      'released, no hold would remain on fiat:doubt: it could be removed',
    )
    // Who the others are is what the core says of the hold released.
    const leaving = { ...one, remaining_holders: [unsigned('abe')] }
    const abes = [hold('sha256:b', 'abe'), hold('sha256:c', 'abe')]
    expect(remainingAfter(defeaterStanding([leaving, ...abes], [unsigned('abe'), unsigned('sato')]), leaving)).toBe(
      'released, 2 holds would remain on fiat:doubt: by ? abe in inka serve',
    )
    // While the page in hand still lists a hold released on this visit, only
    // how many remain is said.
    expect(
      remainingAfter(defeaterStanding([leaving, ...abes]), leaving, new Set(['sha256:b'])),
    ).toBe('released, 1 hold would remain on fiat:doubt')
    // One of them that the page read since says was released, and stays in
    // force, remains.
    const stays = { ...hold('sha256:b', 'abe'), released: true, unmet: ['release *'] }
    expect(remainingAfter(defeaterStanding([leaving, stays]), leaving, new Set(['sha256:b']))).toBe(
      'released, 1 hold would remain on fiat:doubt: by ? abe in inka serve',
    )
    expect(remainingHolds(defeaterStanding([]))).toBe('no hold remains on fiat:doubt: it can be removed')
    expect(remainingHolds(defeaterStanding([one]))).toBe('1 hold remains on fiat:doubt: by ? sato in inka serve')

    // Of anything but a defeater that stands, nothing is said.
    const settled = defeaterStanding([one])
    settled.status = { state: 'defeater_resolved' }
    expect(remainingHolds(settled)).toBeNull()
    expect(remainingAfter(settled, one)).toBeNull()
  })

  test('a hold says the release rules it is held by and the hold rules that leave it out', () => {
    const kept = { ...hold('sha256:aa', 'sato'), unmet: ['release *'] }
    const leftOut = { ...hold('sha256:bb', 'kato'), left_out_by: ['hold * #power'] }

    expect(holdNotes(kept)).toEqual(['the releases do not meet the rule `release *` of the policy'])
    expect(holdNotes(leftOut)).toEqual([
      'left out by the rule `hold * #power` of the policy: it stops nothing here',
    ])
    // A hold left out holds nothing: it is not one that remains.
    expect(remainingHolds(defeaterStanding([leftOut], []))).toBe('no hold remains on fiat:doubt: it can be removed')
  })

  test('names the holders the core groups, and groups none itself', () => {
    // Arrange: one signed reviewer holds the defeater twice, under two
    // display names; the core lists them once, as their last hold has them.
    const first = { ...hold('sha256:a', 'iwata'), by: signed('iwata', 'Iwata Taro') }
    const second = { ...hold('sha256:b', 'iwata'), by: signed('iwata', 'Taro Iwata') }
    const firstReleased = { ...first, remaining_holders: [signed('iwata', 'Taro Iwata')] }
    const doubt = defeaterStanding([firstReleased, second], [signed('iwata', 'Taro Iwata')])

    // Act & Assert
    expect(remainingHolds(doubt)).toBe('2 holds remain on fiat:doubt: by ✓ Taro Iwata <iwata> in inka serve')
    expect(remainingAfter(doubt, firstReleased)).toBe(
      'released, 1 hold would remain on fiat:doubt: by ✓ Taro Iwata <iwata> in inka serve',
    )
  })
})
