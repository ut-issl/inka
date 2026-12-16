/**
 * The application opened directly in a browser, at `app.inka-project.org`:
 * a login with GitHub, a key made in the browser and its certificate, a
 * way out, and the branch on GitHub the URL names, read through GitHub's
 * API and shown as `inka serve` shows a checkout of it ({@link BranchSource}).
 *
 * A visitor who has not logged in reads public repositories, read-only. A
 * user who logged in records: each judgement is signed with the browser's
 * key and held in the browser until it is sent ({@link HeldPanel}), and can
 * be undone before. Sending makes one commit of it on GitHub ({@link send}).
 */

import { useCallback, useEffect, useRef, useState } from 'react'

import { App } from '../App'
import { core } from '../model/core'
import { projectChanged, readFrom } from '../model/project'
import { BranchSource, type Checked, type HeldState, type Recording } from './branchSource'
import type { DirectConfig } from './config'
import { anonymous, HEADERS, type Opened, openedBy, type Requesting } from './github'
import { type HeldItem, type HeldWork, heldEverywhere } from './held'
import type { Sent } from './send'
import { type Held, LOGGED_IN, LOGIN_CHANGED, LoginChanged, LOGOUT_CHANNEL, logOut } from './identity'
import { keptKey } from './key'
import { beginLogin, finishLogin, isCallback, type LoginState, openingState, signedInAt } from './login'
import { browserStore, generationOf, type Store } from './store'
import { hasWebLocks, TokenKeeper } from './tokens'

interface Props {
  config: DirectConfig
  /** The browser's store; a test hands one in memory. */
  store?: Store
  /** How many judgements are held, before the page has read them: for a test. */
  heldCount?: number
}

type Shown =
  | LoginState
  | { status: 'opening' }
  /** The browser lacks what the login needs (Web Locks): the page is read-only. */
  | { status: 'unsupported' }
  | { status: 'failed'; message: string }
  /** Logged out; when the key was to be stopped and could not be, why. */
  | { status: 'logged-out'; stopFailure?: string | undefined }

export function DirectApp({ config, store: given, heldCount: initialHeld = 0 }: Props) {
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
  // Whether another tab logged in while this page finished its own login:
  // what the browser holds is opened once that has settled.
  const deferred = useRef(false)
  // The generation of the login the page shows: a logout asked for here ends
  // that login only, not one another tab has started since.
  const shownGeneration = useRef<number | undefined>(undefined)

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
        deferred.current = false
        // A login another tab finished meanwhile, told to this page while it
        // finished its own: what the browser holds is opened instead, once
        // the callback is used up, unless a logout came since.
        const reopenDeferred = () => {
          if (!deferred.current || !current()) return false
          logouts.current += 1
          void open()
          return true
        }
        let finished: Awaited<ReturnType<typeof finishLogin>>
        try {
          finished = await finishLogin(url, config, loaded, store, tokens, undefined, undefined, () =>
            // The other tabs stop showing the login before, whose certificate is gone.
            channel.current?.postMessage(LOGIN_CHANGED),
          )
        } catch (error) {
          // The callback is used up, whether or not the login finished: a
          // reload, or a login in another tab, opens what the browser holds
          // instead of exchanging its code again.
          window.history.replaceState(null, '', '/')
          callbackActive.current = false
          if (reopenDeferred()) return
          throw error
        } finally {
          callbackActive.current = false
        }
        // The other tabs show what the browser holds now: this login's account.
        channel.current?.postMessage(LOGGED_IN)
        if (!current()) return
        window.history.replaceState(null, '', finished.returnTo)
        if (reopenDeferred()) return
        shownGeneration.current = finished.generation
        setShown(signedInAt(finished.held, Date.now() / 1000, finished.generation))
        return
      }
      // Read before what is shown: were a login to come between, the page
      // shows the newer one with an older generation, and a logout asked for
      // there is refused and the page opened again, never the other way.
      const generation = await generationOf(store)
      const state = await openingState(config, loaded, store, tokens)
      if (current()) {
        shownGeneration.current = generation
        setShown(state)
      }
    } catch (error) {
      if (current()) {
        shownGeneration.current = await generationOf(store).catch(() => undefined)
        if (current()) setShown({ status: 'failed', message: error instanceof Error ? error.message : String(error) })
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
      if (event.data === LOGGED_IN || event.data === LOGIN_CHANGED) {
        // A tab finishing its own login opens what the browser holds once
        // that has settled; until then it shows how its own login goes.
        if (callbackActive.current) {
          deferred.current = true
          return
        }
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

  const [heldCount, setHeldCount] = useState(initialHeld)

  const leave = async (stop: boolean) => {
    const current = shown.status === 'signed-in' ? shown.held : undefined
    // What is held and not sent goes with the logout, for every branch and
    // in every tab: said first. What this page counted is the least there
    // is; the store says the rest. A store that cannot be counted is asked
    // about all the same.
    let count: number | null
    try {
      count = Math.max(heldCount, await heldEverywhere(store))
    } catch {
      count = null
    }
    const question =
      count === null
        ? 'Work held in this browser and not sent may be lost: logging out deletes it. Log out?'
        : `${count} judgement${count === 1 ? ' is' : 's are'} held in this browser and not sent. ` +
          'Logging out deletes them. Log out?'
    if (count !== 0 && !window.confirm(question)) return
    try {
      // What the user agreed to delete: a count the store could not give
      // was agreed to whatever it is.
      const { stopFailure, moreHeld } = await logOut(
        config,
        store,
        tokens,
        stop,
        current,
        count,
        undefined,
        undefined,
        () => channel.current?.postMessage('logged-out'),
        shownGeneration.current,
      )
      if (moreHeld !== undefined) {
        // Another tab held work after the question: asked again, with what
        // is held now. Stopping the key again is harmless.
        setHeldCount(moreHeld)
        await leave(stop)
        return
      }
      logouts.current += 1
      // A callback already used is no page to stay on once the browser is cleared.
      if (isCallback(new URL(window.location.href))) window.history.replaceState(null, '', '/')
      setShown({ status: 'logged-out', stopFailure })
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

  const opened = openedBy(window.location.pathname)
  const ready = shown.status !== 'opening' && shown.status !== 'failed'

  return (
    <main className="direct">
      {opened === null ? <h1>inka</h1> : null}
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
          <button type="button" onClick={() => void leave(false)}>
            Log out
          </button>
          <button type="button" onClick={() => void leave(true)}>
            Log out and stop this device&apos;s key (not my device)
          </button>
        </section>
      )}
      {opened === null && ready ? (
        <p className="notice">
          Open a branch on GitHub by its path here, as on GitHub:{' '}
          <code>/&lt;owner&gt;/&lt;repo&gt;/tree/&lt;branch&gt;</code>, or{' '}
          <code>/&lt;owner&gt;/&lt;repo&gt;/pull/&lt;number&gt;</code>.
        </p>
      ) : null}
      {opened !== null && ready ? (
        <Branch
          // A source records for one login: another login, or the same
          // account logged in again, makes a new one, so that no source
          // sends the work of a login the page no longer shows.
          key={shown.status === 'signed-in' ? `signed-in:${shown.generation ?? ''}:${shown.held.certificate}` : shown.status}
          opened={opened}
          request={shown.status === 'signed-in' ? withToken(tokens) : anonymous}
          recording={shown.status === 'signed-in' ? recordingOf(shown.held, store, shown.generation) : null}
          onHeld={setHeldCount}
        />
      ) : null}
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

/**
 * The branch `opened`, read through `request` and shown as `inka serve`
 * shows a checkout, with what the check of its record lines against its
 * parent commits found above it.
 */
export function Branch({
  opened,
  request,
  recording,
  onHeld,
}: {
  opened: Opened
  request: Requesting
  recording: Recording | null
  onHeld: (count: number) => void
}) {
  const [checked, setChecked] = useState<Checked | null>(null)
  const [held, setHeld] = useState<HeldState>({ work: undefined, affected: [] })
  // Why the undo of an item failed, shown while that item is still held:
  // once it is no longer held — sent meanwhile — there is nothing to undo.
  const [undoFailure, setUndoFailure] = useState<{ id: string; message: string } | null>(null)
  const undoAlert = undoFailureShown(undoFailure, held.work)
  // Made without a side effect: React may call an initializer twice and keep
  // the first result, so the instance kept is the one registered below.
  const [source] = useState(
    () =>
      new BranchSource(opened, core, request, setChecked, undefined, recording, (state) => {
        setHeld(state)
        onHeld(state.work?.items.length ?? 0)
      }),
  )
  // The application asks for its first page only once the source it reads
  // through is the one kept here: it is not mounted before.
  const [registered, setRegistered] = useState<BranchSource | null>(null)
  useEffect(() => {
    readFrom(source)
    setRegistered(source)
  }, [source])
  const [sent, setSent] = useState<Sent | null>(null)
  const [sending, setSending] = useState(false)
  const undo = async (item: HeldItem) => {
    const failure = await source.undo(item.id)
    setUndoFailure(failure === null ? null : { id: item.id, message: failure })
    if (failure === null) projectChanged()
  }
  const sendHeld = async () => {
    setSending(true)
    try {
      setSent(await source.send())
    } finally {
      setSending(false)
      // Sent, the work is on GitHub; moved, the branch is read again and the
      // judgements whose target changed are named.
      projectChanged()
    }
  }
  return (
    <>
      <HistoryNotice checked={checked} />
      {sent !== null && (
        <SentNotice sent={sent} />
      )}
      {recording !== null && (
        <HeldPanel
          state={held}
          onUndo={(item) => void undo(item)}
          onSend={() => void sendHeld()}
          sending={sending}
        />
      )}
      {undoAlert !== null && <p role="alert">{undoAlert}</p>}
      {registered === source && <App />}
    </>
  )
}

/**
 * Why the undo of an item failed, while that item is still held in `work`:
 * `null` once it is not — sent since, by another tab's sending or this one's
 * — when there is nothing left to undo.
 */
export function undoFailureShown(
  failure: { id: string; message: string } | null,
  work: HeldWork | undefined,
): string | null {
  if (failure === null) return null
  return work?.items.some((item) => item.id === failure.id) === true ? failure.message : null
}

/** The certificate and the store a signed-in user records with. */
function recordingOf(held: Held, store: Store, generation: number | undefined): Recording {
  return { held, store, key: () => keptKey(store), generation }
}

/**
 * What is held in the browser and not sent: each judgement, which can be
 * undone with what was held after it, and those on targets whose content
 * changed on the branch since.
 */
export function HeldPanel({
  state,
  onUndo,
  onSend = () => {},
  sending = false,
}: {
  state: HeldState
  onUndo: (item: HeldItem) => void
  onSend?: () => void
  sending?: boolean
}) {
  const items = state.work?.items ?? []
  if (items.length === 0) return null
  const affected = new Set(state.affected.map((item) => item.id))
  return (
    <section className="notice" aria-label="Held judgements">
      <p>
        {items.length} judgement{items.length === 1 ? ' is' : 's are'} held in this browser, not on the branch yet.
        Undoing one undoes those held after it too.
      </p>
      {affected.size > 0 && (
        <p role="alert">
          The branch moved since: the content of the targets marked changed is not what was judged.
        </p>
      )}
      <ul>
        {items.map((item) => (
          <li key={item.id}>
            <span>
              {item.label}
              {item.target === null ? '' : ` on ${item.target}`}
              {affected.has(item.id) ? ' (changed on the branch)' : ''}
            </span>{' '}
            {/* What is being sent cannot be taken back from GitHub by undoing it. */}
            <button type="button" onClick={() => onUndo(item)} disabled={sending}>
              Undo
            </button>
          </li>
        ))}
      </ul>
      <button type="button" onClick={onSend} disabled={sending}>
        {sending ? 'Sending…' : 'Send as one commit'}
      </button>
    </section>
  )
}

/** What became of the last sending. */
export function SentNotice({ sent }: { sent: Sent }) {
  if (sent.outcome === 'sent') {
    return (
      <>
        <p className="notice" role="status">
          {sent.already === true ? (
            <>
              Nothing new to commit: <code>{sent.branch}</code> already holds the work
            </>
          ) : (
            <>
              Sent as one commit onto <code>{sent.branch}</code>
            </>
          )}
          {sent.pull === undefined ? (
            '.'
          ) : (
            <>
              {sent.pull.opened ? ', and a pull request was opened: ' : ', in its pull request: '}
              <a href={sent.pull.url}>#{sent.pull.number}</a>.
            </>
          )}
        </p>
        {sent.warning !== undefined && (
          <p className="notice notice--stale" role="alert">
            Sent, but {sent.warning}.
          </p>
        )}
      </>
    )
  }
  if (sent.outcome === 'unopened' && sent.unconfirmed === true) {
    return (
      <p className="notice notice--stale" role="alert">
        The commit is on <code>{sent.branch}</code>, but it is not known whether its pull request into{' '}
        <code>{sent.base}</code> was opened: {sent.message}. Look on GitHub for a pull request from{' '}
        <code>{sent.branch}</code>; if there is none,{' '}
        <a href={sent.compare}>
          open one from <code>{sent.branch}</code>
        </a>
        .
      </p>
    )
  }
  if (sent.outcome === 'unopened') {
    return (
      <p className="notice notice--stale" role="alert">
        The commit is on <code>{sent.branch}</code>, but its pull request into <code>{sent.base}</code> could not be
        opened: {sent.message}. Open it on GitHub:{' '}
        <a href={sent.compare}>
          open a pull request from <code>{sent.branch}</code>
        </a>
        . A later sending does not add to that branch while no pull request from it into <code>{sent.base}</code> is
        open.
      </p>
    )
  }
  if (sent.outcome === 'moved') {
    return (
      <p className="notice notice--stale" role="alert">
        The branch moved since it was read: nothing was committed. It is read again; the held judgements on targets
        whose content changed are marked.
      </p>
    )
  }
  if (sent.uncertain === true) {
    return (
      <p className="notice notice--error" role="alert">
        It is not known whether the work was sent: {sent.message}.
      </p>
    )
  }
  return (
    <p className="notice notice--error" role="alert">
      Nothing was sent: {sent.message}.
    </p>
  )
}

/** What the check of one step found, when it found something or could not be made. */
function HistoryNotice({ checked }: { checked: Checked | null }) {
  if (checked === null) return null
  if ('unchecked' in checked) {
    return (
      <p className="notice notice--stale" role="status">
        The records were not checked against the parent commits: {checked.unchecked.replace(/\.$/, '')}.
      </p>
    )
  }
  if (checked.missing.length === 0) return null
  return (
    <div className="notice notice--error" role="alert" aria-label="Records missing">
      <p>
        The branch lacks records its parent commits hold, as <code>inka eval</code> says of a checkout of it:
      </p>
      <ul>
        {checked.missing.map((line) => (
          <li key={line}>
            <code>{line}</code>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** Requests of GitHub's API made with the review app's token held in this browser. */
function withToken(tokens: TokenKeeper): Requesting {
  const made = (token: string): Requesting => (url, init) =>
    fetch(url, {
      ...init,
      headers: {
        ...HEADERS,
        ...(init?.body === undefined ? {} : { 'Content-Type': 'application/json' }),
        Authorization: `Bearer ${token}`,
      },
    })
  const request: Requesting = (url, init) => tokens.authorized((token) => made(token)(url, init))
  // Bound to one token, renewed only here, before the lock of the login is taken.
  return Object.assign(request, {
    bind: async (refused?: string) => {
      const token = await tokens.access(refused)
      return { request: made(token), token }
    },
  })
}
