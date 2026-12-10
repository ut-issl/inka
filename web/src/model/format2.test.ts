import { describe, expect, test } from 'vitest'

import type { HoldData } from '../generated/HoldData'
import type { NodeData } from '../generated/NodeData'
import { node, snapshot } from '../test/factory'
import { isFormat2Page, remainingAfter, remainingHolds, statusName } from './format2'
import { groupHeading, reviewLabel } from './wording'

function defeaterStanding(holds: HoldData[]): NodeData {
  const page = snapshot([node('doubt', { mode: 'fiat' })])
  const doubt = page.nodes[0]!
  doubt.side = 'con'
  doubt.status = { state: 'defeater_standing', reasons: [] }
  doubt.holds = holds
  return doubt
}

function hold(id: string, approver: string): HoldData {
  return {
    id,
    approver,
    comment: 'c',
    target: 'fiat:doubt',
    text: null,
    abstained: false,
    tags: [],
    without_target: false,
    same_as_now: false,
  }
}

describe('the words of format 2', () => {
  test('a status names every state that applies, in the order of web-ui.md', () => {
    const onHold = { cause: 'on_hold', by: 'b', comment: 'c', target: 'fiat:x' } as const
    expect(
      statusName({ state: 'blamed', reasons: [{ cause: 'missing_approval' }, onHold] }),
    ).toBe('On hold · Not established')
    expect(
      statusName({
        state: 'blamed',
        reasons: [{ cause: 'missing_approval' }, { cause: 'stale_approval', approvers: ['a'] }, onHold],
      }),
    ).toBe('On hold · Changed since accepted · Not established')
    expect(statusName({ state: 'defeater_standing', reasons: [onHold] })).toBe('Defeater standing · On hold')
  })

  test('a status is named as web-ui.md names it', () => {
    expect(statusName({ state: 'established' })).toBe('Established')
    expect(statusName({ state: 'unestablished' })).toBe('Not established')
    expect(statusName({ state: 'defeater_resolved' })).toBe('Defeater resolved')
    expect(statusName({ state: 'defeater_standing', reasons: [] })).toBe('Defeater standing')
    expect(statusName({ state: 'blamed', reasons: [{ cause: 'missing_approval' }] })).toBe('Not established')
    expect(statusName({ state: 'blamed', reasons: [{ cause: 'stale_approval', approvers: ['a'] }] })).toBe(
      'Changed since accepted',
    )
    expect(
      statusName({
        state: 'blamed',
        reasons: [
          { cause: 'stale_approval', approvers: ['a'] },
          { cause: 'on_hold', by: 'b', comment: 'c', target: 'fiat:x' },
        ],
      }),
    ).toBe('On hold · Changed since accepted')
  })

  test('an approval of an earlier text is Changed since accepted, in format 2 only', () => {
    expect(groupHeading('stale', true)).toBe('Changed since accepted')
    expect(groupHeading('stale')).toBe('Stale')
    expect(reviewLabel({ state: 'stale', approvers: [] }, true)).toBe('changed since accepted')
    expect(reviewLabel({ state: 'stale', approvers: [] })).toBe('stale')
  })

  test('says what a release leaves on a defeater that stands, before and after it', () => {
    const one = hold('sha256:a', 'sato')
    expect(remainingAfter(defeaterStanding([one]), one)).toBe(
      'released, no hold would remain on fiat:doubt: it could be removed',
    )
    expect(remainingAfter(defeaterStanding([one, hold('sha256:b', 'abe'), hold('sha256:c', 'abe')]), one)).toBe(
      'released, 2 holds would remain on fiat:doubt: by abe',
    )
    expect(remainingHolds(defeaterStanding([]))).toBe('no hold remains on fiat:doubt: it can be removed')
    expect(remainingHolds(defeaterStanding([one]))).toBe('1 hold remains on fiat:doubt: by sato')

    // Of anything but a defeater that stands, nothing is said.
    const settled = defeaterStanding([one])
    settled.status = { state: 'defeater_resolved' }
    expect(remainingHolds(settled)).toBeNull()
    expect(remainingAfter(settled, one)).toBeNull()
  })

  test('a page of format 1 is told by its nodes, which have no side', () => {
    const page = snapshot([node('a')])
    expect(isFormat2Page(page)).toBe(false)
    page.nodes[0]!.side = null
    expect(isFormat2Page(page)).toBe(true)
  })
})
