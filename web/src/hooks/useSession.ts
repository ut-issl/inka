/**
 * Asks once who the server records as; `null` until it has answered, and when it records as nobody.
 *
 * While the core could not be loaded, whether this page records is not decided: it is asked again on each
 * page read, until the core says its version.
 */

import { useEffect, useState } from 'react'

import type { ReviewerSession } from '../generated/ReviewerSession'
import { loadSession, recordsNothing, sessionUndecided } from '../model/session'

/** Who the server records as, and whether it has answered yet. */
export interface SessionState {
  readonly reviewer: ReviewerSession | null
  /** `false` until the server has answered: until then `null` means nothing yet. */
  readonly known: boolean
  /**
   * Why this page records nothing on a server that records, when its core
   * is not of the server's version; `null` otherwise.
   */
  readonly recordsNothing: string | null
}

/**
 * Who the server at `url` records as. `read` is whatever changes with each page read, such as the state of
 * the page: it is looked at only while the session is not decided, to ask again.
 */
export function useSessionState(url: string, read?: unknown): SessionState {
  const [state, setState] = useState<SessionState>({ reviewer: null, known: false, recordsNothing: null })
  const [undecided, setUndecided] = useState(false)
  // A decided session is asked for once; an undecided one again with each page read.
  const again = undecided ? read : null

  useEffect(() => {
    const controller = new AbortController()
    let live = true
    void loadSession(url, controller.signal).then((session) => {
      if (!live) return
      setState({ reviewer: session.reviewer, known: true, recordsNothing: recordsNothing() })
      setUndecided(sessionUndecided())
    })
    return () => {
      live = false
      controller.abort()
    }
  }, [url, again])

  return state
}

export function useSession(url: string): ReviewerSession | null {
  return useSessionState(url).reviewer
}
