/** Loads the page, and reports how that went. */

import { useCallback, useEffect, useRef, useState } from 'react'

import type { Finding } from '../generated/Finding'
import type { Snapshot } from '../generated/Snapshot'
import { isFormat2Page } from '../model/format2'
import { loadPage } from '../model/source'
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
   * Why the last reading of a page of format 2 failed, while the page in
   * hand stays on screen; `null` once a reading succeeds, and always for a
   * page of format 1.
   */
  readonly readFailure: string | null
  /** How many readings of a page of format 2 have failed: each one counts. */
  readonly failedReads: number
}

export function usePage(url: string): PageHandle {
  const [state, setState] = useState<ViewState>({ status: 'loading' })
  const [request, setRequest] = useState(0)
  const [failure, setFailure] = useState<{ readonly count: number; readonly message: string | null }>({
    count: 0,
    message: null,
  })
  // The page in hand, which a failed reading of format 2 keeps.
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
        setFailure((last) => (last.message === null ? last : { count: last.count, message: null }))
      })
      .catch((error: unknown) => {
        if (!live || controller.signal.aborted) return
        const message = error instanceof Error ? error.message : String(error)
        // A page of format 2 read again — after a write, or when the window
        // comes back into focus — that cannot be read keeps the review on
        // screen, with whatever it holds, says why, and is read again on the
        // next focus. A page of format 1 is read as it always was.
        const last = inHand.current
        if (last.status === 'ready' && isFormat2Page(last.snapshot)) {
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
  // an edit — is read when the reviewer comes back to it, on a page of
  // format 2. A page of format 1 is read as it always was.
  const format2 = state.status === 'ready' && isFormat2Page(state.snapshot)
  useEffect(() => {
    if (!format2) return
    window.addEventListener('focus', reload)
    return () => window.removeEventListener('focus', reload)
  }, [format2, reload])

  return { state, reload, readFailure: failure.message, failedReads: failure.count }
}

/** The page's state alone, for callers that never reload. */
export function useView(url: string): ViewState {
  return usePage(url).state
}
