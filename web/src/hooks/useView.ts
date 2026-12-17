/** Loads the page, and reports how that went. */

import { useCallback, useEffect, useRef, useState } from 'react'

import type { Finding } from '../generated/Finding'
import type { Snapshot } from '../generated/Snapshot'
import { PROJECT_CHANGED } from '../model/project'
import { loadPage, startFailure } from '../model/source'
import { viewOf, type ArgumentView } from '../model/view'

export type ViewState =
  | { readonly status: 'loading' }
  | {
      readonly status: 'ready'
      /** The page as the server sent it. */
      readonly snapshot: Snapshot
      /** The same page, indexed for the surfaces that draw it. */
      readonly view: ArgumentView
    }
  /** The project does not check; these are the findings `inka check` reports. */
  | { readonly status: 'rejected'; readonly findings: readonly Finding[] }
  /** The server could not be asked at all. */
  | { readonly status: 'error'; readonly message: string }

export interface PageHandle {
  readonly state: ViewState
  /**
   * Asks the server again. The page on screen stays until the new one
   * arrives, so a reload does not flash through the loading state.
   */
  readonly reload: () => void
  /**
   * Why the last reading of a page failed, while the page in hand stays on
   * screen; `null` once a reading succeeds.
   */
  readonly readFailure: string | null
  /**
   * Why the session of a recording page did not start (its registrations or
   * the holds that cover a place), while the page read stays fresh on screen;
   * `null` once a start succeeds. It is tried again when the page is read
   * again.
   */
  readonly startFailure: string | null
  /** How many readings of a page have failed: each one counts. */
  readonly failedReads: number
}

export function usePage(url: string): PageHandle {
  const [state, setState] = useState<ViewState>({ status: 'loading' })
  const [request, setRequest] = useState(0)
  const [failure, setFailure] = useState<{ readonly count: number; readonly message: string | null }>({
    count: 0,
    message: null,
  })
  const [notStarted, setNotStarted] = useState<string | null>(null)
  // The page in hand, which a failed reading keeps.
  const inHand = useRef(state)
  inHand.current = state

  useEffect(() => {
    const controller = new AbortController()
    let live = true

    loadPage(url, controller.signal)
      .then((page) => {
        if (!live) return
        if (page.kind === 'rejected') setState({ status: 'rejected', findings: page.findings })
        else setState({ status: 'ready', snapshot: page, view: viewOf(page) })
        // The page was read: a reading that failed before is over. A session
        // that did not start is said apart from it, and is started again when
        // the page is read again.
        setFailure((last) => (last.message === null ? last : { count: last.count, message: null }))
        setNotStarted(startFailure())
      })
      .catch((error: unknown) => {
        if (!live || controller.signal.aborted) return
        const message = error instanceof Error ? error.message : String(error)
        // A page read again — after a write, or when the window comes back
        // into focus — that cannot be read keeps the review on screen, with
        // whatever it holds, says why, and is read again on the next focus.
        const last = inHand.current
        if (last.status === 'ready') {
          setFailure((before) => ({ count: before.count + 1, message }))
        } else setState({ status: 'error', message })
      })

    return () => {
      live = false
      controller.abort()
    }
  }, [url, request])

  const reload = useCallback(() => setRequest((count) => count + 1), [])

  // What changed while the window was elsewhere — another reviewer's record,
  // an edit — is read when the reviewer comes back to a page.
  const ready = state.status === 'ready'
  useEffect(() => {
    if (!ready) return
    window.addEventListener('focus', reload)
    return () => window.removeEventListener('focus', reload)
  }, [ready, reload])
  // So is what the page's own source changed — work held in the browser
  // undone, or sent (#450) — also while the page could not be read: the
  // work held is still shown, and what was done to it is read then.
  useEffect(() => {
    window.addEventListener(PROJECT_CHANGED, reload)
    return () => window.removeEventListener(PROJECT_CHANGED, reload)
  }, [reload])

  return { state, reload, readFailure: failure.message, startFailure: notStarted, failedReads: failure.count }
}

/** The page's state alone, for callers that never reload. */
export function useView(url: string): ViewState {
  return usePage(url).state
}
