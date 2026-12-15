/**
 * The application opened directly in a browser, at `app.inka-project.org`:
 * a login with GitHub, a key made in the browser and its certificate, and a
 * way out. Reading a branch on GitHub comes with #449; until then a page
 * signed in says who it records as, and nothing more.
 *
 * A visitor who has not logged in gets a read-only page.
 */

import { useCallback, useEffect, useState } from 'react'

import { core } from '../model/core'
import type { DirectConfig } from './config'
import { logOut } from './identity'
import { beginLogin, finishLogin, isCallback, type LoginState, openingState } from './login'
import { browserStore, type Store } from './store'
import { TokenKeeper } from './tokens'

interface Props {
  config: DirectConfig
  /** The browser's store; a test hands one in memory. */
  store?: Store
}

type Shown = LoginState | { status: 'opening' } | { status: 'failed'; message: string }

export function DirectApp({ config, store: given }: Props) {
  const [store] = useState(() => given ?? browserStore())
  const [tokens] = useState(() => new TokenKeeper(store, config.issuer))
  const [shown, setShown] = useState<Shown>({ status: 'opening' })

  const open = useCallback(async () => {
    try {
      const loaded = await core()
      const url = new URL(window.location.href)
      if (isCallback(url)) {
        const { returnTo, held } = await finishLogin(url, config, loaded, store, tokens)
        window.history.replaceState(null, '', returnTo)
        setShown({ status: 'signed-in', held })
        return
      }
      setShown(await openingState(config, loaded, store, tokens))
    } catch (error) {
      setShown({ status: 'failed', message: error instanceof Error ? error.message : String(error) })
    }
  }, [config, store, tokens])

  useEffect(() => {
    void open()
  }, [open])

  const logIn = () => {
    void beginLogin(config)
  }

  const leave = async (stop: boolean) => {
    const current = shown.status === 'signed-in' ? shown.held : undefined
    try {
      await logOut(config, store, tokens, stop, current)
      setShown({ status: 'visitor' })
    } catch (error) {
      setShown({
        status: 'failed',
        message: `Logging out failed: ${error instanceof Error ? error.message : String(error)}`,
      })
    }
  }

  return (
    <main className="direct">
      <h1>inka</h1>
      {shown.status === 'opening' && <p className="notice">Opening…</p>}
      {shown.status === 'unavailable' && (
        <p className="notice">
          Logging in from the browser is not set up yet. This page is read-only.
        </p>
      )}
      {shown.status === 'visitor' && (
        <section aria-label="Login">
          <p className="notice">This page is read-only. Log in with GitHub to record your judgements.</p>
          <button type="button" onClick={logIn}>
            Log in with GitHub
          </button>
        </section>
      )}
      {shown.status === 'login-again' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            Your login is over ({shown.reason}). Log in with GitHub again to record.
          </p>
          <button type="button" onClick={logIn}>
            Log in with GitHub
          </button>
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
          <button type="button" onClick={logIn}>
            Log in with GitHub
          </button>
        </div>
      )}
    </main>
  )
}
