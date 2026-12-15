// What a branch source tells the page of the check of one step: only what
// was found on the tip read last, whatever order the checks end in.

import { describe, expect, test, vi } from 'vitest'

import type { Core } from '../model/core'
import { BranchSource, type Checked } from './branchSource'
import type { BranchRead } from './github'

const reads: BranchRead[] = []
const checks: { read: BranchRead; resolve: (missing: string[]) => void; reject: (error: Error) => void }[] = []

vi.mock('./github', () => ({
  readBranch: () => Promise.resolve(reads.shift()),
  checkHistory: (read: BranchRead) =>
    new Promise<string[]>((resolve, reject) => {
      checks.push({ read, resolve, reject })
    }),
}))

/** A reading standing for a tip; only its identity matters here. */
const tip = (name: string) => ({ name }) as unknown as BranchRead

const core = () => Promise.resolve({} as Core)

/** The two checks held open, of the tips read first and second. */
function twoChecks() {
  const [first, second] = checks.splice(0)
  if (first === undefined || second === undefined) throw new Error('two checks were not started')
  return [first, second] as const
}

/** Lets the callbacks of settled promises run. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('the check of one step, told to the page', () => {
  test('a check of an older tip that ends last does not replace the newer one', async () => {
    // Arrange: tip A is read, then tip B; each check is held open.
    const told: (Checked | null)[] = []
    const source = new BranchSource({} as never, core, (() => {}) as never, (checked) => told.push(checked))
    const a = tip('a')
    const b = tip('b')
    reads.push(a, b)
    await source.read()
    await source.read()
    const [ofA, ofB] = twoChecks()

    // Act: B's check finds a line missing; A's, clean, ends after it.
    ofB.resolve(['records/alice.jsonl: line 1 of parent commit 1a2b3c4 is missing from HEAD'])
    await settle()
    ofA.resolve([])
    await settle()

    // Assert: the page was told each new tip is being checked, then B's
    // finding, and never A's.
    expect(ofA.read).toBe(a)
    expect(ofB.read).toBe(b)
    expect(told).toEqual([
      null,
      null,
      { missing: ['records/alice.jsonl: line 1 of parent commit 1a2b3c4 is missing from HEAD'] },
    ])
  })

  test('a failed check of an older tip is not told either', async () => {
    const told: (Checked | null)[] = []
    const source = new BranchSource({} as never, core, (() => {}) as never, (checked) => told.push(checked))
    reads.push(tip('a'), tip('b'))
    await source.read()
    await source.read()
    const [ofA, ofB] = twoChecks()

    ofA.reject(new Error('GitHub answered 502'))
    await settle()
    ofB.resolve([])
    await settle()

    expect(told).toEqual([null, null, { missing: [] }])
  })

  test('a new tip clears what was found on the one before', async () => {
    const told: (Checked | null)[] = []
    const source = new BranchSource({} as never, core, (() => {}) as never, (checked) => told.push(checked))
    reads.push(tip('a'))
    await source.read()
    checks.splice(0)[0]?.resolve(['records/alice.jsonl: line 1 of parent commit 1a2b3c4 is missing from HEAD'])
    await settle()

    reads.push(tip('b'))
    await source.read()

    expect(told.at(-1)).toBeNull()
  })
})
