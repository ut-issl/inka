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
 * Recording from the browser comes with #450: until then the session is
 * one that does not record, and the page is read-only.
 */

import type { Session } from '../generated/Session'
import type { Core } from '../model/core'
import type { ProjectSource } from '../model/project'
import { type BranchRead, type Opened, readBranch, type Requesting } from './github'

export class BranchSource implements ProjectSource {
  private last: BranchRead | null = null

  constructor(
    private readonly opened: Opened,
    private readonly core: () => Promise<Core>,
    private readonly request: Requesting,
  ) {}

  /** The branch as of its tip now. */
  async read(signal?: AbortSignal): Promise<BranchRead> {
    const read = await readBranch(this.opened, await this.core(), this.request, this.last, signal)
    this.last = read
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
