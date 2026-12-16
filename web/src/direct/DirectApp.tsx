/**
 * The application opened directly in a browser, at `app.inka-project.org`:
 * a login with GitHub, a key made in the browser and its certificate, and a
 * way out. Reading a branch on GitHub comes with #449; until then a page
 * signed in says who it records as, and nothing more.
 *
 * A visitor who has not logged in gets a read-only page.
 */

import { useCallback, useEffect, useRef, useState } from 'react'

import { core } from '../model/core'
import type { DirectConfig } from './config'
import { CoreTooOld, LOGGED_IN, LOGIN_CHANGED, LoginChanged, LOGOUT_CHANNEL, logOut } from './identity'
import { beginLogin, finishLogin, isCallback, type LoginState, openingState, signedInAt } from './login'
import { browserStore, generationOf, type Store } from './store'
import { hasWebLocks, TokenKeeper } from './tokens'

interface Props {
  config: DirectConfig
  /** The browser's store; a test hands one in memory. */
  store?: Store
}

type Shown =
  | LoginState
  | { status: 'opening' }
  /** The browser lacks what the login needs (Web Locks): the page is read-only. */
  | { status: 'unsupported' }
  | { status: 'failed'; message: string }
  /** Logged out; when the key was to be stopped and could not be, why. */
  | { status: 'logged-out'; stopFailure?: string | undefined }

export function DirectApp({ config, store: given }: Props) {
  const [store] = useState(() => given ?? browserStore())
  const [tokens] = useState(() => new TokenKeeper(store, config.issuer))
  // What the page shows, with the generation of the login it shows: one
  // state, so that a button acts on the login of the view it is part of,
  // never on one an opening still under way has read since.
  const [view, setView] = useState<{ shown: Shown; generation?: number | undefined }>({
    shown: { status: 'opening' },
  })
  const shown = view.shown
  const setShown = (next: Shown) => setView((before) => ({ shown: next, generation: before.generation }))
  // Advanced by every logout, here or in another tab: an opening begun before
  // one does not replace what the logout showed.
  const logouts = useRef(0)
  // This page's channel of logouts: it announces this page's own logout too,
  // and a channel is not given what it sent itself, so that a logout here is
  // not taken for one in another tab, which would show nothing of how it went.
  const channel = useRef<BroadcastChannel | null>(null)
  // Whether this page is finishing the login GitHub sent it back with, from
  // before its core is loaded until that has settled.
  const callbackActive = useRef(false)
  // A login another tab finished while this page finished its own: the
  // count of logouts when it was told, so that it is opened once this page's
  // login has settled, unless a logout came after it.
  const deferred = useRef<number | undefined>(undefined)

  const open = useCallback(async () => {
    const epoch = logouts.current
    const current = () => logouts.current === epoch
    if (!hasWebLocks()) {
      setView({ shown: { status: 'unsupported' } })
      return
    }
    const onCallback = isCallback(new URL(window.location.href))
    // The generation of the login what follows is about: read before it
    // starts, and, for a callback, the new login's once its tokens are kept.
    // A failure shows that generation, never one read afterwards, which may
    // be another tab's newer login.
    let started: number | undefined
    if (onCallback) {
      // Before the core is awaited: a login told by another tab meanwhile
      // waits for this one.
      callbackActive.current = true
      deferred.current = undefined
    }
    // A login told by another tab while this page finished its own, and no
    // logout after it: what the browser holds is opened instead.
    const reopenDeferred = () => {
      if (deferred.current === undefined || deferred.current !== logouts.current) return false
      deferred.current = undefined
      logouts.current += 1
      void open()
      return true
    }
    try {
      started = await generationOf(store)
      const loaded = await core()
      if (onCallback) {
        const url = new URL(window.location.href)
        let finished: Awaited<ReturnType<typeof finishLogin>>
        try {
          finished = await finishLogin(url, config, loaded, store, tokens, undefined, undefined, (generation) => {
            started = generation
            // The other tabs stop showing the login before, whose certificate is gone.
            channel.current?.postMessage(LOGIN_CHANGED)
          })
        } finally {
          // The callback is used up, whether or not the login finished: a
          // reload, or a login in another tab, opens what the browser holds
          // instead of exchanging its code again.
          callbackActive.current = false
        }
        // The other tabs show what the browser holds now: this login's account.
        channel.current?.postMessage(LOGGED_IN)
        window.history.replaceState(null, '', current() ? finished.returnTo : '/')
        if (reopenDeferred()) return
        if (!current()) return
        setView({ shown: signedInAt(finished.held, Date.now() / 1000), generation: finished.generation })
        return
      }
      // The generation is read before what is shown: were a login to come
      // between, the page shows the newer one with an older generation, and
      // a logout asked for there is refused and the page opened again, never
      // the other way.
      const state = await openingState(config, loaded, store, tokens)
      if (current()) setView({ shown: state, generation: started })
    } catch (error) {
      if (onCallback) {
        callbackActive.current = false
        if (isCallback(new URL(window.location.href))) window.history.replaceState(null, '', '/')
        if (reopenDeferred()) return
      }
      if (!current()) return
      if (error instanceof CoreTooOld) {
        setView({ shown: { status: 'reload' }, generation: started })
        return
      }
      // The failure is shown with the login it is about; when another tab
      // has logged in or out since, that login is shown instead, and when the
      // login is not known, nothing is offered to clear.
      const now = await generationOf(store).catch(() => undefined)
      if (!current()) return
      if (started !== undefined && now !== undefined && now !== started) {
        logouts.current += 1
        void open()
        return
      }
      setView({
        shown: { status: 'failed', message: error instanceof Error ? error.message : String(error) },
        generation: now === undefined ? undefined : started,
      })
    }
  }, [config, store, tokens])

  useEffect(() => {
    void open()
  }, [open])

  // A logout in another tab of the origin ends the login in this one too; a
  // login there replaces this one's, which shows the new one.
  useEffect(() => {
    if (typeof BroadcastChannel === 'undefined') return
    const listening = new BroadcastChannel(LOGOUT_CHANNEL)
    listening.onmessage = (event: MessageEvent) => {
      if (event.data === LOGGED_IN || event.data === LOGIN_CHANGED) {
        // A tab finishing its own login opens what the browser holds once
        // that has settled; until then it shows how its own login goes.
        if (callbackActive.current) {
          deferred.current = logouts.current
          return
        }
        logouts.current += 1
        void open()
        return
      }
      logouts.current += 1
      setView({ shown: { status: 'logged-out' } })
    }
    channel.current = listening
    return () => {
      if (channel.current === listening) channel.current = null
      listening.close()
    }
  }, [open])

  const logIn = () => {
    beginLogin(config, store).catch((error: unknown) => {
      setShown({
        status: 'failed',
        message: `The login could not start: ${error instanceof Error ? error.message : String(error)}`,
      })
    })
  }

  /** A login button, offered only when the application has a review app to log in with. */
  const loginButton = config.githubClientId === '' ? null : (
    <button type="button" onClick={logIn}>
      Log in with GitHub
    </button>
  )

  const leave = async (stop: boolean) => {
    const current = shown.status === 'signed-in' ? shown.held : undefined
    // The login of the view the button is part of: unknown, nothing is ended.
    const generation = view.generation
    if (generation === undefined) {
      logouts.current += 1
      void open()
      return
    }
    try {
      const { stopFailure } = await logOut(
        config,
        store,
        tokens,
        stop,
        current,
        undefined,
        undefined,
        () => channel.current?.postMessage('logged-out'),
        generation,
      )
      logouts.current += 1
      // A callback already used is no page to stay on once the browser is cleared.
      if (isCallback(new URL(window.location.href))) window.history.replaceState(null, '', '/')
      setView({ shown: { status: 'logged-out', stopFailure } })
    } catch (error) {
      if (error instanceof LoginChanged) {
        // Another tab logged in or out since this page showed its login:
        // nothing was cleared; the page shows what the browser holds now.
        logouts.current += 1
        void open()
        return
      }
      setShown({
        status: 'failed',
        message: `Logging out failed: ${error instanceof Error ? error.message : String(error)}`,
      })
    }
  }

  /**
   * Clears what this browser holds of a login — tokens, key, certificate, work
   * not sent — without a login or a valid certificate: offered wherever the
   * page is not signed in but may still hold some of it.
   */
  const clearButton = (
    <button type="button" onClick={() => void leave(false)}>
      Clear this browser&apos;s login
    </button>
  )

  return (
    <main className="direct">
      <h1>inka</h1>
      {shown.status === 'opening' && <p className="notice">Opening…</p>}
      {shown.status === 'unsupported' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            This browser cannot hold a login: it lacks Web Locks, which keep a logout from being undone by another
            tab. This page is read-only; open it in a current browser to log in.
          </p>
        </section>
      )}
      {shown.status === 'unavailable' && (
        <section aria-label="Login">
          <p className="notice">Logging in from the browser is not set up yet. This page is read-only.</p>
          {clearButton}
        </section>
      )}
      {(shown.status === 'visitor' || shown.status === 'logged-out') && (
        <section aria-label="Login">
          {shown.status === 'logged-out' && shown.stopFailure !== undefined && (
            <p className="notice notice--error" role="alert">
              You are logged out, and this browser holds nothing of the login any more, but the key could not
              be stopped: {shown.stopFailure}. Stop it from another device with <code>inka auth --stop</code>.
            </p>
          )}
          <p className="notice">This page is read-only. Log in with GitHub to record your judgements.</p>
          {loginButton}
        </section>
      )}
      {shown.status === 'login-again' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            Your login is over ({shown.reason}). Log in with GitHub again to record.
          </p>
          {loginButton}
          {clearButton}
        </section>
      )}
      {shown.status === 'clock-behind' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            This browser&apos;s clock seems to be behind: the certificate it holds is valid only from{' '}
            {new Date(shown.validAfter * 1000).toISOString()}. Set the clock right and open the page again; nothing
            is signed until then.
          </p>
          {clearButton}
        </section>
      )}
      {shown.status === 'reload' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            The certificate this browser holds is signed with an issuer key newer than this page. Reload the page to
            use it; nothing was deleted.
          </p>
        </section>
      )}
      {shown.status === 'signed-in' && (
        <section aria-label="Session">
          <p>
            Recording as ✓ {shown.held.summary.display_name} &lt;{shown.held.summary.reviewer}&gt; in the browser
          </p>
          <p className="notice">
            Opening a branch on GitHub comes next. Until then, this page only says who you record as.
          </p>
          <button type="button" onClick={() => void leave(false)}>
            Log out
          </button>
          <button type="button" onClick={() => void leave(true)}>
            Log out and stop this device&apos;s key (not my device)
          </button>
        </section>
      )}
      {shown.status === 'failed' && (
        <div className="notice notice--error" role="alert">
          <p>{shown.message}</p>
          {loginButton}
          {view.generation !== undefined && clearButton}
        </div>
      )}
    </main>
  )
}
