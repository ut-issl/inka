/** Asks once who the server records as; `null` until it has answered, and when it records as nobody. */

import { useEffect, useState } from 'react'

import type { ReviewerSession } from '../generated/ReviewerSession'
import { loadSession } from '../model/session'

/** Who the server records as, and whether it has answered yet. */
export interface SessionState {
  readonly reviewer: ReviewerSession | null
  /** `false` until the server has answered: until then `null` means nothing yet. */
  readonly known: boolean
}

export function useSessionState(url: string): SessionState {
  const [state, setState] = useState<SessionState>({ reviewer: null, known: false })

  useEffect(() => {
    const controller = new AbortController()
    let live = true
    void loadSession(url, controller.signal).then((session) => {
      if (live) setState({ reviewer: session.reviewer, known: true })
    })
    return () => {
      live = false
      controller.abort()
    }
  }, [url])

  return state
}

export function useSession(url: string): ReviewerSession | null {
  return useSessionState(url).reviewer
}
