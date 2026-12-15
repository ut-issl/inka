/**
 * The source the page reads the project from when it is opened directly:
 * a branch on GitHub ({@link readBranch}), read again each time the page is.
 *
 * A reading of a tip already read is not fetched again: a commit does not
 * change, so the files of the last tip read are handed back while the
 * branch is still there. Only the branch is asked for each time, which
 * keeps a visitor, whose requests GitHub limits to a few an hour, able to
 * read a project more than once.
 *
 * Each new tip is checked as `inka eval` checks a checkout: the record
 * lines and stored views its parent commits hold must still be there
 * ({@link checkHistory}). What the check finds is told to the listener the
 * page gives; the page is shown all the same, as `inka serve` shows it.
 *
 * Recording from the browser comes with #450: until then the session is
 * one that does not record, and the page is read-only.
 */

import type { Session } from '../generated/Session'
import type { Core } from '../model/core'
import type { ProjectSource } from '../model/project'
import { type BranchRead, checkHistory, type Opened, readBranch, type Requesting } from './github'

/** What the check of one step found on a tip: the things missing, or why it could not be made. */
export type Checked = { missing: string[] } | { unchecked: string }

export class BranchSource implements ProjectSource {
  private last: BranchRead | null = null
  /** How many readings were started; the last one started decides. */
  private turns = 0

  constructor(
    private readonly opened: Opened,
    private readonly core: () => Promise<Core>,
    private readonly request: Requesting,
    /** Told what the check of the tip last read found; `null` while it is being made. */
    private readonly checked: (checked: Checked | null) => void = () => {},
  ) {}

  /** The branch as of its tip now. */
  async read(signal?: AbortSignal): Promise<BranchRead> {
    const turn = ++this.turns
    const core = await this.core()
    const read = await readBranch(this.opened, core, this.request, this.last, signal)
    // A reading started after this one decides what was read last: this
    // one's tip is not the one shown, and its check is not told.
    if (turn !== this.turns) return read
    if (read !== this.last) {
      this.last = read
      // What was found on the tip before is not said of this one.
      this.checked(null)
      // The page does not wait for the check: it is told when it is made,
      // unless another tip has been read since, whose check is the one
      // that counts.
      const current = () => this.last === read
      void checkHistory(read, core, this.request).then(
        (missing) => {
          if (current()) this.checked({ missing })
        },
        (error: unknown) => {
          if (current()) this.checked({ unchecked: error instanceof Error ? error.message : String(error) })
        },
      )
    }
    return read
  }

  /** No one records from the browser yet. */
  session(): Promise<Session> {
    return Promise.resolve({ reviewer: null })
  }

  /** The last reading, when there was one. */
  lastRead(): BranchRead | null {
    return this.last
  }
}
