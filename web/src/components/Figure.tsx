/**
 * The image of a figure, and whether the figures of a target are on screen.
 *
 * The image is read by the digest the local view holds (`model/figures.ts`)
 * and shown only as an image element. While it is being fetched the page
 * says so; when it cannot be fetched it says why; when the file no longer
 * has the digest it says that the image has changed, and shows none. In
 * each of those states the target that refers to the figure is offered no
 * acceptance ({@link useFiguresNotShown}): no figure is accepted unseen.
 * A state that is not the image stays until the page is read again, which
 * asks for the image again.
 */

import { createContext, type ReactNode, useContext, useEffect, useId, useMemo, useRef, useState } from 'react'

import type { FigureContent } from '../generated/FigureContent'
import type { NodeData } from '../generated/NodeData'
import { figureAddress, whyNotShown, type NotShown } from '../model/figures'
import { itemsOn } from '../model/view'
import { neutralize } from '../text/neutralize'
import { PageItemsContext } from './ItemReference'

type State = { readonly kind: 'fetching' } | { readonly kind: 'shown' } | NotShown

/** What tells one image from another: the file, its bytes and its type. */
function keyOf(figure: FigureContent): string {
  return `${figure.path}\n${figure.digest}\n${figure.media_type}`
}

/** One image element on screen, as it reports itself: the item it is of, which image, and its state. */
interface Reported {
  readonly item: string
  readonly key: string
  readonly state: State['kind']
}

interface Gate {
  readonly report: (instance: string, reported: Reported) => void
  readonly forget: (instance: string) => void
}

const GateContext = createContext<Gate | null>(null)
const ReportedContext = createContext<ReadonlyMap<string, Reported>>(new Map())

/**
 * Keeps the state of every image of a figure drawn inside it, so that the
 * steps of a target know whether its figures are on screen.
 */
export function FigureGate({ children }: { children: ReactNode }) {
  const [reported, setReported] = useState<ReadonlyMap<string, Reported>>(new Map())
  const gate = useMemo<Gate>(
    () => ({
      report: (instance, next) =>
        setReported((last) => {
          const before = last.get(instance)
          if (before?.item === next.item && before.key === next.key && before.state === next.state) return last
          return new Map(last).set(instance, next)
        }),
      forget: (instance) =>
        setReported((last) => {
          if (!last.has(instance)) return last
          const rest = new Map(last)
          rest.delete(instance)
          return rest
        }),
    }),
    [],
  )
  return (
    <GateContext.Provider value={gate}>
      <ReportedContext.Provider value={reported}>{children}</ReportedContext.Provider>
    </GateContext.Provider>
  )
}

/**
 * Why `node` cannot be accepted for a figure of its local view that is not
 * on screen, and `null` when each is: the first one whose image has changed
 * or could not be fetched, or else the first still being fetched. An image
 * nothing reports is not on screen.
 */
export function useFiguresNotShown(node: NodeData | undefined): { readonly reason: string; readonly fetching: boolean } | null {
  const reported = useContext(ReportedContext)
  let fetching: string | null = null
  for (const item of node === undefined ? [] : itemsOn(node.local)) {
    if (item.figure === null) continue
    const key = keyOf(item.figure)
    const states = [...reported.values()].filter((one) => one.item === item.id && one.key === key)
    if (states.some((one) => one.state === 'shown')) continue
    const name = `“${neutralize(item.name)}”`
    if (states.some((one) => one.state === 'changed')) {
      return { reason: `The image of ${name} has changed since the page was read`, fetching: false }
    }
    if (states.some((one) => one.state === 'failed')) {
      return { reason: `The image of ${name} could not be fetched`, fetching: false }
    }
    fetching ??= `The image of ${name} is being fetched`
  }
  return fetching === null ? null : { reason: fetching, fetching: true }
}

/**
 * The image of `figure`, the figure `item` named `name`, or what the page
 * says in its place.
 */
export function FigureImage({ item, name, figure }: { item: string; name: string; figure: FigureContent }) {
  const { page } = useContext(PageItemsContext)
  const gate = useContext(GateContext)
  const instance = useId()
  const key = keyOf(figure)
  const [state, setState] = useState<State>({ kind: 'fetching' })
  const [address, setAddress] = useState<{ readonly url: string; readonly served: boolean } | null>(null)
  // A page read again asks again for an image that is not on screen; one
  // that is on screen is the image of the digest, and stays.
  const [attempt, setAttempt] = useState(0)
  const shown = useRef<string | null>(null)
  const lastPage = useRef(page)
  const latest = useRef({ page, figure })
  latest.current = { page, figure }
  useEffect(() => {
    if (lastPage.current === page) return
    lastPage.current = page
    if (shown.current !== key) setAttempt((count) => count + 1)
  }, [page, key])

  useEffect(() => {
    let live = true
    let release = () => {}
    shown.current = null
    setState({ kind: 'fetching' })
    setAddress(null)
    void figureAddress(latest.current.page, latest.current.figure).then((found) => {
      if (found.kind !== 'address') {
        if (live) setState(found)
        return
      }
      if (!live) {
        found.release()
        return
      }
      release = found.release
      setAddress({ url: found.url, served: found.served })
    })
    return () => {
      live = false
      release()
    }
  }, [key, attempt])

  useEffect(() => {
    gate?.report(instance, { item, key, state: state.kind })
  }, [gate, instance, item, key, state.kind])
  useEffect(() => () => gate?.forget(instance), [gate, instance])

  const said =
    state.kind === 'fetching'
      ? `The image is being fetched: ${figure.path}`
      : state.kind === 'changed'
        ? `The image has changed since the page was read, and is not shown: ${figure.path}. Reload the page to see it as it is now.`
        : state.kind === 'failed'
          ? `The image could not be fetched: ${state.reason.replace(/\.$/, '')}. Reload the page to ask for it again.`
          : null
  return (
    <div className={`figure figure--${state.kind}`}>
      {address !== null && (state.kind === 'fetching' || state.kind === 'shown') ? (
        <img
          key={`${key} ${attempt}`}
          className="figure__image"
          src={address.url}
          alt={neutralize(name)}
          onLoad={() => {
            shown.current = key
            setState({ kind: 'shown' })
          }}
          onError={() => {
            const url = address.url
            if (!address.served) {
              setState({ kind: 'failed', reason: 'the browser could not show the file as an image' })
              return
            }
            void whyNotShown(url).then((why) => {
              if (keyOf(latest.current.figure) === key) setState(why)
            })
          }}
        />
      ) : null}
      {said === null ? null : (
        <p className="figure__state" role={state.kind === 'fetching' ? 'status' : 'alert'}>
          {neutralize(said)}
        </p>
      )}
    </div>
  )
}
