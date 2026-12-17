/**
 * The application opened directly in a browser, at `app.inka-project.org`:
 * a login with GitHub, a key made in the browser and its certificate, a
 * way out, and the branch on GitHub the URL names, read through GitHub's
 * API and shown as `inka serve` shows a checkout of it ({@link BranchSource}).
 *
 * A visitor who has not logged in reads public repositories, read-only. A
 * user who logged in records: each judgement is signed with the browser's
 * key and held in the browser until it is sent ({@link HeldPanel}), and can
 * be undone before.
 *
 * A page shows the login it loaded, and acts on that login only. When the
 * login changes in another tab, the page does not follow it: it says so and
 * asks for a reload.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'

import { App } from '../App'
import { core } from '../model/core'
import { projectChanged, readFrom } from '../model/project'
import { BranchSource, type Checked, type HeldState, type Recording } from './branchSource'
import type { DirectConfig } from './config'
import { anonymous, HEADERS, type Opened, openedBy, type Requesting } from './github'
import { type HeldItem, heldEverywhere } from './held'
import {
  browser,
  CoreTooOld,
  logOut,
  LogoutRefused,
  MoreHeld,
  network,
  seconds,
  SESSION_CHANNEL,
  type Stop,
} from './identity'
import { beginLogin, finishLogin, isCallback, type LoginState, openingState, signedInAt } from './login'
import { hasEd25519 } from './key'
import { browserStore, LoginChanged, SessionAt, type Store } from './store'
import { hasWebLocks, TokenKeeper } from './tokens'

interface Props {
  config: DirectConfig
  /** The browser's store; a test hands one in memory. */
  store?: Store
}

type Shown =
  | LoginState
  | { status: 'opening' }
  /** The browser lacks what the login needs (Web Locks, or ed25519 in WebCrypto): the page is read-only. */
  | { status: 'unsupported' }
  | { status: 'failed'; message: string }
  /** Logged out; when the key was to be stopped and could not be, why. */
  | { status: 'logged-out'; stopFailure?: string | undefined }
  /**
   * The login changed in another tab: nothing is offered but a reload. When
   * this page had asked the issuer to stop a key, how that went, and whether
   * this page's logout cleared the browser afterwards: the tab that asked
   * goes on saying so.
   */
  | { status: 'changed'; stop?: Stop | undefined; cleared?: boolean }

/** What the page shows, with the generation of the login it is about; none while that is not known. */
interface View {
  shown: Shown
  generation?: number | undefined
  /**
   * What the page is doing for the user, when it is: logging out, or sending
   * them to GitHub to log in. Nothing more is offered until it has ended.
   */
  busy?: 'leaving' | 'starting'
  /**
   * How a stop of the key of this login went, that the issuer was asked for
   * before the user gave the logout up: the page goes on saying so, and a
   * later logout of this login starts from it. It is of this view's
   * generation, and goes with the view.
   */
  stop?: Stop | undefined
}

const CHANGED: View = { shown: { status: 'changed' } }

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error))

/**
 * What a page shows once it is told of a newer login: a reload, and, when it
 * had logged out and could not stop the key, that warning still.
 */
function changedFrom(before: View): View {
  const { shown } = before
  if (shown.status === 'logged-out' && shown.stopFailure !== undefined) {
    return { shown: { status: 'changed', stop: { failure: shown.stopFailure }, cleared: true } }
  }
  // A stop asked for before a logout the user gave up: nothing was cleared.
  if (before.stop !== undefined) return { shown: { status: 'changed', stop: before.stop } }
  return CHANGED
}

/** Shows a failure of something done for the login `generation`: a changed login asks for a reload. */
const showFailure =
  (setView: (view: View) => void, generation: number | undefined, prefix = '') =>
  (error: unknown) => {
    if (error instanceof LogoutRefused) setView({ shown: { status: 'changed', stop: error.stop } })
    else if (error instanceof LoginChanged) setView(CHANGED)
    // A login whose certificate this page's core cannot read yet: nothing
    // was written, and a reload has the core that reads it.
    else if (error instanceof CoreTooOld) setView({ shown: { status: 'reload' }, generation })
    else setView({ shown: { status: 'failed', message: `${prefix}${messageOf(error)}` }, generation })
  }

export function DirectApp({ config, store: given }: Props) {
  const [store] = useState(() => given ?? browserStore())
  const [view, setView] = useState<View>({ shown: { status: 'opening' } })
  const shown = view.shown
  // The page's channel to the other tabs: it tells them of its own login and
  // logout, and a channel is not given what it sent itself.
  const channel = useRef<BroadcastChannel | null>(null)
  /**
   * Opens the page: finishes the login GitHub sent the user back with, or
   * shows what the browser holds. It goes on only while `live`: an opening
   * its effect has cleaned up does nothing, so a callback's code is
   * exchanged once though React runs an effect twice in development.
   */
  const open = useCallback(
    async (live: () => boolean) => {
      const show = (next: View) => {
        if (live()) setView(next)
      }
      let generation: number | undefined
      try {
        generation = (await store.session()).generation
        // Asked once, as the page opens, before any login is offered. What
        // the browser may hold from before can still be cleared: that needs
        // neither.
        if (!hasWebLocks() || !(await hasEd25519())) {
          show({ shown: { status: 'unsupported' }, generation })
          return
        }
        const of = browser(config, await core())
        if (!live()) return
        const url = new URL(window.location.href)
        if (!isCallback(url)) {
          show({ shown: await openingState(of, new SessionAt(store, generation)), generation })
          return
        }
        try {
          const finished = await finishLogin(url, of, store)
          window.history.replaceState(null, '', finished.returnTo)
          channel.current?.postMessage(finished.generation)
          show({ shown: signedInAt(finished.held, seconds(of)), generation: finished.generation })
        } catch (error) {
          // The callback is used up: a reload opens what the browser holds
          // instead of exchanging its code again.
          window.history.replaceState(null, '', '/')
          throw error
        }
      } catch (error) {
        showFailure(show, generation)(error)
      }
    },
    [config, store],
  )

  useEffect(() => {
    let live = true
    void open(() => live)
    return () => {
      live = false
    }
  }, [open])

  // A login or a logout in another tab: this page showed an older generation,
  // and says so. It reads nothing again; a reload does. A message of the
  // generation shown, or of one before it, is late and says nothing new. A
  // logout this page is running ends by itself, and says how it went: no
  // message replaces what it will show.
  useEffect(() => {
    if (typeof BroadcastChannel === 'undefined') return
    const listening = new BroadcastChannel(SESSION_CHANNEL)
    listening.onmessage = (event: MessageEvent) => {
      const told: unknown = event.data
      setView((before) =>
        before.busy !== 'leaving' &&
        before.generation !== undefined &&
        typeof told === 'number' &&
        told > before.generation
          ? changedFrom(before)
          : before,
      )
    }
    channel.current = listening
    return () => {
      if (channel.current === listening) channel.current = null
      listening.close()
    }
  }, [])

  /** Starts a login from the login this view shows: a page that shows an older one asks for a reload. */
  const logIn = () => {
    const generation = view.generation
    // One start at a time: a second click would replace what the first kept
    // to finish the login with. A start that fails shows why, and offers it again.
    if (generation === undefined || view.busy !== undefined) return
    setView({ ...view, busy: 'starting' })
    beginLogin(config, new SessionAt(store, generation)).catch(
      showFailure(setView, generation, 'The login could not start: '),
    )
  }

  /**
   * A login button, offered only when the application has a review app to log
   * in with, and the page knows which login it shows.
   */
  const loginButton = config.githubClientId === '' || view.generation === undefined ? null : (
    <button type="button" onClick={logIn} disabled={view.busy !== undefined}>
      Log in with GitHub
    </button>
  )

  /**
   * Logs out of the login this view shows, stopping its key first with
   * `stop`. It waits for no core: a browser whose page could not load it can
   * still be cleared.
   */
  const leave = async (stop: boolean) => {
    const generation = view.generation
    // One logout at a time: a second click while one runs does nothing.
    if (generation === undefined || view.busy !== undefined) return
    setView({ ...view, busy: 'leaving' })
    // How a stop went that the issuer was asked for before the logout was
    // refused for work held meanwhile, in this logout or in one of this
    // login the user gave up before: it is not asked for twice.
    let stopped: Stop | undefined = view.stop
    try {
      for (;;) {
        // What is held and not sent goes with the logout, for every branch
        // and user, in every tab: said first, and the logout deletes no more
        // than was said.
        const held = await heldEverywhere(store)
        if (held > 0 && !window.confirm(heldQuestion(held))) {
          // The user keeps the login. The page shows it again only if it is
          // still the browser's: a login that changed meanwhile asks for a reload.
          if ((await store.session()).generation !== generation) {
            setView({ shown: { status: 'changed', stop: stopped } })
          } else {
            setView({ shown, generation, stop: stopped })
          }
          return
        }
        try {
          const { generation: after, stopFailure } = await logOut(
            network(config),
            new SessionAt(store, generation),
            stop && stopped === undefined,
            held,
          )
          channel.current?.postMessage(after)
          setView({ shown: { status: 'logged-out', stopFailure: stopFailure ?? stopped?.failure }, generation: after })
          return
        } catch (error) {
          // Work was held after the question: asked again, with what is held now.
          if (!(error instanceof MoreHeld)) throw error
          stopped = error.stop ?? stopped
        }
      }
    } catch (error) {
      // What failed leaves how the stop went said: with the failure, of the
      // same login, or with the reload, when the login changed.
      const keeping = (next: View) =>
        setView(
          stopped === undefined
            ? next
            : next.shown.status === 'changed'
              ? { ...next, shown: { ...next.shown, stop: next.shown.stop ?? stopped } }
              : { ...next, stop: stopped },
        )
      showFailure(keeping, generation, 'Logging out failed: ')(error)
    }
  }

  /**
   * Clears what this browser holds of a login — tokens, key, certificate, work
   * not sent — without a login or a valid certificate: offered wherever the
   * page is not signed in but may still hold some of it.
   */
  const clearButton = view.generation === undefined ? null : (
    <button type="button" onClick={() => void leave(false)} disabled={view.busy !== undefined}>
      Clear this browser&apos;s login
    </button>
  )

  const opened = openedBy(window.location.pathname)
  // GitHub is asked with the token of the login this page shows, and of no other.
  const request = useMemo<Requesting>(
    () =>
      shown.status === 'signed-in' && view.generation !== undefined
        ? withToken(new TokenKeeper(new SessionAt(store, view.generation), config.issuer))
        : anonymous,
    [shown.status, view.generation, store, config.issuer],
  )
  // What a judgement is signed and held with: the login this page shows.
  const signedIn = shown.status === 'signed-in' ? shown.held : undefined
  const recording = useMemo<Recording | null>(
    () =>
      signedIn !== undefined && view.generation !== undefined
        ? {
            held: signedIn,
            session: new SessionAt(store, view.generation),
            // A logout this page is running, or has ended, says how it went: nothing replaces that.
            changed: () =>
              setView((before) =>
                before.busy === 'leaving' || before.shown.status !== 'signed-in' ? before : CHANGED,
              ),
          }
        : null,
    [signedIn, view.generation, store],
  )
  // A page whose login changed shows nothing but the reload, and a page
  // that is logging out offers nothing else: no judgement, no undo.
  const ready =
    shown.status !== 'opening' &&
    shown.status !== 'failed' &&
    shown.status !== 'changed' &&
    view.busy !== 'leaving'

  return (
    <main className="direct">
      {opened === null ? <h1>inka</h1> : null}
      {shown.status === 'opening' && <p className="notice">Opening…</p>}
      {view.busy === 'leaving' && (
        <p className="notice" role="status">
          Logging out…
        </p>
      )}
      {view.stop !== undefined && shown.status !== 'changed' && shown.status !== 'logged-out' && (
        <p className="notice notice--error" role="alert">
          {keptAfterStop(view.stop)}
        </p>
      )}
      {shown.status === 'unsupported' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            This browser cannot hold a login: it lacks Web Locks, which let one tab at a time renew the login, or
            ed25519 keys in WebCrypto, which sign what you record. This page is read-only; open it in a current
            browser to log in.
          </p>
          {clearButton}
        </section>
      )}
      {shown.status === 'changed' && (
        <section aria-label="Login">
          <p className="notice" role="alert">
            The login changed in another tab. Reload this page to go on.
          </p>
          {shown.stop !== undefined &&
            (shown.stop.failure === undefined ? (
              <p className="notice" role="status">
                Nothing was cleared from this browser, but the key was stopped at the issuer before the login
                changed: no certificate is given to it again.
              </p>
            ) : shown.cleared ? (
              <p className="notice notice--error" role="alert">
                You logged out here, and this browser was cleared of that login, but its key could not be stopped:{' '}
                {shown.stop.failure}. Stop it from another device with <code>inka auth --stop</code>.
              </p>
            ) : (
              <p className="notice notice--error" role="alert">
                Nothing was cleared from this browser, and the key could not be stopped: {shown.stop.failure}. Stop
                it from another device with <code>inka auth --stop</code>.
              </p>
            ))}
          <button type="button" onClick={() => window.location.reload()}>
            Reload
          </button>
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
            A certificate of your login is signed with an issuer key this page does not trust. Reload the page
            to go on; nothing was deleted. If this shows again after a reload, log in with GitHub again, which
            keeps what this browser holds; if that shows it too, the application has not been updated for the
            issuer&apos;s key yet, so try again later.
          </p>
          <button type="button" onClick={() => window.location.reload()}>
            Reload
          </button>
          {loginButton}
          {clearButton}
        </section>
      )}
      {shown.status === 'signed-in' && (
        <section aria-label="Session">
          <p>
            Recording as ✓ {shown.held.summary.display_name} &lt;{shown.held.summary.reviewer}&gt; in the browser
          </p>
          <button type="button" onClick={() => void leave(false)} disabled={view.busy !== undefined}>
            Log out
          </button>
          <button type="button" onClick={() => void leave(true)} disabled={view.busy !== undefined}>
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
        <Branch key={shown.status} opened={opened} request={request} recording={recording} />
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
 * What a logout asks before it deletes `held` items not sent: judgements, and
 * what sessions registered as they started.
 */
function heldQuestion(held: number): string {
  return (
    `${held} item${held === 1 ? ' is' : 's are'} held in this browser and not sent: judgements, and what a ` +
    'session registered as it started. Logging out deletes them. Log out?'
  )
}

/** What the page says when a logout was given up after the issuer had been asked to stop the key. */
function keptAfterStop(stop: Stop): string {
  return stop.failure === undefined
    ? 'You did not log out, and nothing was cleared from this browser, but the key was stopped at the issuer ' +
        'already: no certificate is given to it again. What is held can still be sent while the certificate lasts.'
    : `You did not log out, and nothing was cleared from this browser. The key could not be stopped: ${stop.failure}.`
}

/**
 * The branch `opened`, read through `request` and shown as `inka serve`
 * shows a checkout, with what the check of its record lines against its
 * parent commits found above it, and, for a user who records, what is held
 * in the browser and not sent.
 */
export function Branch({
  opened,
  request,
  recording,
}: {
  opened: Opened
  request: Requesting
  recording: Recording | null
}) {
  const [checked, setChecked] = useState<Checked | null>(null)
  const [held, setHeld] = useState<HeldState>({ work: undefined, affected: [] })
  const [undoFailure, setUndoFailure] = useState<string | null>(null)
  // Made without a side effect: React may call an initializer twice and keep
  // the first result, so the instance kept is the one registered below.
  const [source] = useState(() => new BranchSource(opened, core, request, setChecked, undefined, recording, setHeld))
  // The application asks for its first page only once the source it reads
  // through is the one kept here: it is not mounted before.
  const [registered, setRegistered] = useState<BranchSource | null>(null)
  useEffect(() => {
    readFrom(source)
    setRegistered(source)
  }, [source])
  const undo = async (item: HeldItem) => {
    const failure = await source.undo(item.id)
    setUndoFailure(failure)
    if (failure === null) projectChanged()
  }
  return (
    <>
      <HistoryNotice checked={checked} />
      {recording !== null && <HeldPanel state={held} onUndo={(item) => void undo(item)} />}
      {undoFailure !== null && <p role="alert">{undoFailure}</p>}
      {registered === source && <App />}
    </>
  )
}

/**
 * What is held in the browser and not sent: each judgement, which can be
 * undone with what was held after it, and those on targets whose content
 * changed on the branch since.
 */
export function HeldPanel({ state, onUndo }: { state: HeldState; onUndo: (item: HeldItem) => void }) {
  const items = state.work?.items ?? []
  if (items.length === 0) return null
  const affected = new Set(state.affected.map((item) => item.id))
  return (
    <section className="notice" aria-label="Held judgements">
      <p>
        {items.length} item{items.length === 1 ? ' is' : 's are'} held in this browser, not on the branch yet:
        judgements, and what the session registered as it started. Undoing one undoes those held after it too.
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
            <button type="button" onClick={() => onUndo(item)}>
              Undo
            </button>
          </li>
        ))}
      </ul>
    </section>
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
  return (url, init) =>
    tokens.authorized((token) =>
      fetch(url, {
        ...init,
        headers: {
          ...HEADERS,
          ...(init?.body === undefined ? {} : { 'Content-Type': 'application/json' }),
          Authorization: `Bearer ${token}`,
        },
      }),
    )
}
