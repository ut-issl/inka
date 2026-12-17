// Web Locks as the tabs of one origin share them, in memory, for the tests:
// one holder of a name at a time, the others waiting in the order they asked,
// or told at once that it is held when they asked not to wait. A lock is
// given up when what holds it has ended — or when its tab is closed, as the
// browser gives up the locks of a tab that is gone.

import type { Trying } from '../direct/held'
import type { Locking } from '../direct/tokens'

/** What a holder is given in place of a `Lock`. */
interface Granted {
  readonly name: string
}

type Act<T> = (lock: Granted | null) => Promise<T> | T

export class Locks {
  /** By name, who holds the lock. */
  private readonly held = new Map<string, symbol>()
  /** By name, those waiting for it, in order. */
  private readonly waiting = new Map<string, (() => void)[]>()

  /** Whether someone holds `name`. */
  isHeld(name: string): boolean {
    return this.held.has(name)
  }

  /** `navigator.locks.request`: with `{ ifAvailable: true }`, `act` is given `null` at once when the lock is held. */
  request<T>(name: string, optionsOrAct: { ifAvailable?: boolean } | Act<T>, maybeAct?: Act<T>): Promise<T> {
    const act = (typeof optionsOrAct === 'function' ? optionsOrAct : maybeAct) as Act<T>
    const ifAvailable = typeof optionsOrAct === 'function' ? false : optionsOrAct.ifAvailable === true
    return this.holding(name, ifAvailable, act, Symbol(name))
  }

  private async holding<T>(name: string, ifAvailable: boolean, act: Act<T>, holder: symbol, gone?: Promise<never>): Promise<T> {
    if (ifAvailable && this.held.has(name)) return act(null)
    // Asked again after each wait: another may have taken it between the giving up and the waking.
    while (this.held.has(name)) {
      await new Promise<void>((resolve) => {
        const queue = this.waiting.get(name) ?? []
        queue.push(resolve)
        this.waiting.set(name, queue)
      })
    }
    this.held.set(name, holder)
    try {
      return await (gone === undefined ? act({ name }) : Promise.race([act({ name }), gone]))
    } finally {
      if (this.held.get(name) === holder) this.held.delete(name)
      this.waiting.get(name)?.shift()?.()
    }
  }

  /**
   * The locks as one tab asks for them: what `closed` settles, by rejecting,
   * gives up every lock the tab holds, and nothing it was doing goes on.
   */
  tab(closed: Promise<never>): { locking: Locking; trying: Trying } {
    closed.catch(() => undefined)
    return {
      locking: <T>(name: string, act: () => Promise<T>) => this.holding(name, false, () => act(), Symbol(name), closed),
      trying: <T>(name: string, act: () => Promise<T>) =>
        this.holding<{ done: T } | null>(
          name,
          true,
          async (lock) => (lock === null ? null : { done: await act() }),
          Symbol(name),
          closed,
        ),
    }
  }
}
