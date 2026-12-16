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
import { LOGGED_IN, LOGOUT_CHANNEL, logOut } from './identity'
import { beginLogin, finishLogin, isCallback, type LoginState, openingState, signedInAt } from './login'
import { browserStore, type Store } from './store'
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
  const [shown, setShown] = useState<Shown>({ status: 'opening' })
  // Advanced by every logout, here or in another tab: an opening begun before
  // one does not replace what the logout showed.
  const logouts = useRef(0)
  // This page's channel of logouts: it announces this page's own logout too,
  // and a channel is not given what it sent itself, so that a logout here is
  // not taken for one in another tab, which would show nothing of how it went.
  const channel = useRef<BroadcastChannel | null>(null)
  // Whether this page is finishing the login GitHub sent it back with.
  const callbackActive = useRef(false)

  const open = useCallback(async () => {
    const epoch = logouts.current
    const current = () => logouts.current === epoch
    if (!hasWebLocks()) {
      setShown({ status: 'unsupported' })
      return
    }
    try {
      const loaded = await core()
      const url = new URL(window.location.href)
      if (isCallback(url)) {
        callbackActive.current = true
        let finished: Awaited<ReturnType<typeof finishLogin>>
        try {
          finished = await finishLogin(url, config, loaded, store, tokens)
        } catch (error) {
          // The callback is used up, whether or not the login finished: a
          // reload, or a login in another tab, opens what the browser holds
          // instead of exchanging its code again.
          window.history.replaceState(null, '', '/')
          throw error
        } finally {
          callbackActive.current = false
        }
        // The other tabs show what the browser holds now: this login's account.
        channel.current?.postMessage(LOGGED_IN)
        if (!current()) return
        window.history.replaceState(null, '', finished.returnTo)
        setShown(signedInAt(finished.held, Date.now() / 1000))
        return
      }
      const state = await openingState(config, loaded, store, tokens)
      if (current()) setShown(state)
    } catch (error) {
      if (current()) {
        setShown({ status: 'failed', message: error instanceof Error ? error.message : String(error) })
      }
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
      if (event.data === LOGGED_IN) {
        // A tab finishing its own login shows how that went instead; once it
        // has finished, or failed, a login elsewhere is opened as in any tab.
        if (callbackActive.current) return
        logouts.current += 1
        void open()
        return
      }
      logouts.current += 1
      setShown({ status: 'logged-out' })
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
    try {
      const { stopFailure } = await logOut(config, store, tokens, stop, current, undefined, undefined, () =>
        channel.current?.postMessage('logged-out'),
      )
      logouts.current += 1
      // A callback already used is no page to stay on once the browser is cleared.
      if (isCallback(new URL(window.location.href))) window.history.replaceState(null, '', '/')
      setShown({ status: 'logged-out', stopFailure })
    } catch (error) {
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
          {clearButton}
        </div>
      )}
    </main>
  )
}
