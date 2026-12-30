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

import { createContext, type ReactNode, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'

import type { FigureContent } from '../generated/FigureContent'
import type { NodeData } from '../generated/NodeData'
import { figureAddress, whyNotShown, type NotShown } from '../model/figures'
import { itemsOn } from '../model/view'
import { shownText } from '../text/shown'
import { plain } from '../text/standIn'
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

/** Why a target cannot be accepted for a figure that is not on screen, and whether only because it is still being fetched. */
export interface NotOnScreen {
  readonly reason: string
  readonly fetching: boolean
}

/**
 * The images on screen, as each last reported itself. They are kept in a
 * table that is written the moment an image reports, before anything
 * that runs after the screen was drawn reads it: a judgement sent from
 * such a place reads what is on screen now, and not what was when the
 * steps were last drawn.
 */
interface Gate {
  readonly reported: Map<string, Reported>
  readonly report: (instance: string, reported: Reported) => void
  readonly forget: (instance: string) => void
}

const GateContext = createContext<Gate | null>(null)
/** Counts the reports, so that what reads the table is drawn again when it changes. */
const ReportsContext = createContext(0)

/**
 * Keeps the state of every image of a figure drawn inside it, so that the
 * steps of a target know whether its figures are on screen.
 */
export function FigureGate({ children }: { children: ReactNode }) {
  const [reports, setReports] = useState(0)
  const gate = useMemo<Gate>(() => {
    const reported = new Map<string, Reported>()
    return {
      reported,
      report: (instance, next) => {
        const before = reported.get(instance)
        if (before?.item === next.item && before.key === next.key && before.state === next.state) return
        reported.set(instance, next)
        setReports((count) => count + 1)
      },
      forget: (instance) => {
        if (reported.delete(instance)) setReports((count) => count + 1)
      },
    }
  }, [])
  return (
    <GateContext.Provider value={gate}>
      <ReportsContext.Provider value={reports}>{children}</ReportsContext.Provider>
    </GateContext.Provider>
  )
}

const NOTHING_REPORTED: ReadonlyMap<string, Reported> = new Map()

/** Why `node` cannot be accepted for a figure of its local view, by what `reported` says is on screen. */
function notOnScreen(node: NodeData | undefined, reported: ReadonlyMap<string, Reported>): NotOnScreen | null {
  let fetching: string | null = null
  for (const item of node === undefined ? [] : itemsOn(node.local)) {
    if (item.figure === null) continue
    const key = keyOf(item.figure)
    const states = [...reported.values()].filter((one) => one.item === item.id && one.key === key)
    if (states.some((one) => one.state === 'shown')) continue
    // Said as text of the argument is: what shows the reason draws its stand-ins.
    const name = `“${item.name}”`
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
 * Why `node` cannot be accepted for a figure of its local view that is not
 * on screen, and `null` when each is: the first one whose image has changed
 * or could not be fetched, or else the first still being fetched. An image
 * nothing reports is not on screen.
 */
export function useFiguresNotShown(node: NodeData | undefined): NotOnScreen | null {
  return useFiguresCheck()(node)
}

/**
 * Answers as {@link useFiguresNotShown} does, at the moment it is asked:
 * for what sends a judgement after the screen was drawn, which must read
 * the images as they are then.
 */
export function useFiguresCheck(): (node: NodeData | undefined) => NotOnScreen | null {
  const gate = useContext(GateContext)
  // Drawn again on every report.
  useContext(ReportsContext)
  return (node) => notOnScreen(node, gate?.reported ?? NOTHING_REPORTED)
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
  // A page read again asks again for an image that is not on screen; one
  // that is on screen is the image of the digest, and stays. The asking
  // begins with the page: where the new page is drawn, the image of the
  // one before is no longer what is known.
  const shown = useRef<string | null>(null)
  const read = useRef({ page, attempt: 0 })
  if (read.current.page !== page) {
    read.current = { page, attempt: shown.current === key ? read.current.attempt : read.current.attempt + 1 }
  }
  const attempt = read.current.attempt
  /**
   * One asking for one image: what is known of the image belongs to the
   * asking it was learnt in, and says nothing of another image or of the
   * same image asked for again.
   */
  const asking = `${key}\n${attempt}`
  const [known, setKnown] = useState<{
    readonly asking: string
    readonly state: State
    readonly address: { readonly url: string; readonly served: boolean } | null
  } | null>(null)
  // Until something is known of this asking, the image is being fetched:
  // what an earlier one showed is not what this one shows.
  const state: State = known?.asking === asking ? known.state : { kind: 'fetching' }
  const address = known?.asking === asking ? known.address : null
  /** The asking under way, which an answer has to be of to be taken; none once it is over. */
  const underWay = useRef<string | null>(null)
  const latest = useRef({ page, figure })
  latest.current = { page, figure }

  /** Takes what was learnt in `asked`, unless another asking has begun since or this one is over. */
  const learn = (asked: string, next: State, at: { readonly url: string; readonly served: boolean } | null) => {
    if (underWay.current !== asked) return
    shown.current = next.kind === 'shown' ? key : null
    setKnown({ asking: asked, state: next, address: at })
  }

  useEffect(() => {
    let live = true
    let release = () => {}
    underWay.current = asking
    shown.current = null
    void figureAddress(latest.current.page, latest.current.figure).then((found) => {
      if (found.kind !== 'address') {
        if (live) learn(asking, found, null)
        return
      }
      if (!live) {
        found.release()
        return
      }
      release = found.release
      learn(asking, { kind: 'fetching' }, { url: found.url, served: found.served })
    })
    return () => {
      // What is still to be answered of this asking is answered to nobody.
      live = false
      if (underWay.current === asking) underWay.current = null
      release()
    }
    // One asking: the key and the attempt.
  }, [asking])

  // Reported before anything that runs after the screen is drawn.
  useLayoutEffect(() => {
    gate?.report(instance, { item, key, state: state.kind })
  }, [gate, instance, item, key, state.kind])
  useLayoutEffect(() => () => gate?.forget(instance), [gate, instance])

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
          key={asking}
          className="figure__image"
          src={address.url}
          alt={plain(name)}
          onLoad={() => learn(asking, { kind: 'shown' }, address)}
          onError={() => {
            if (!address.served) {
              learn(asking, { kind: 'failed', reason: 'the browser could not show the file as an image' }, null)
              return
            }
            // The answer is of this asking: one that comes after the image
            // was asked for again, or was let go of, is not taken.
            void whyNotShown(address.url).then((why) => learn(asking, why, null))
          }}
        />
      ) : null}
      {said === null ? null : (
        <p className="figure__state" role={state.kind === 'fetching' ? 'status' : 'alert'}>
          {shownText(said)}
        </p>
      )}
    </div>
  )
}
