/**
 * The page that lists every term, figure and table of the argument, each
 * with the nodes that refer to it (`web-ui.md`, Contract text).
 *
 * An item is no node: it is in no queue and takes no decision. It is
 * contract content of the nodes that reach it, and this page is where it is
 * found by itself — in full, as a local view shows it — and where a
 * reference leads when the item is not on the view being read. The nodes
 * are said in two lists: those whose description refers to the item, and
 * those that reach it only through the body of another item. Each node is
 * a link to its local view.
 *
 * The list and the nodes are the core's (`Snapshot.items`); this draws
 * them. Nothing is decided here, and the image of a figure shown here gates
 * no acceptance: a target is accepted on its own local view.
 */

import { useEffect, useMemo, useRef, useState } from 'react'
import { useParams } from 'react-router'

import { ItemCard } from '../components/ItemCard'
import { kindName } from '../components/ItemReference'
import { NodeReference } from '../components/NodeReference'
import type { ItemData } from '../generated/ItemData'
import type { ItemKind } from '../generated/ItemKind'
import type { NodeData } from '../generated/NodeData'
import type { Snapshot } from '../generated/Snapshot'
import { itemsOf } from '../model/view'
import { reviewPath } from '../paths'
import { shownText } from '../text/shown'
import { plain } from '../text/standIn'

const KINDS: readonly ItemKind[] = ['term', 'figure', 'table']

/** The id of the element of the item `id` on this page. */
export function itemAnchor(id: string): string {
  return `item:${id}`
}

interface Props {
  readonly snapshot: Snapshot
  readonly nodes: ReadonlyMap<string, NodeData>
}

export function ItemsSurface({ snapshot, nodes }: Props) {
  const { id: requested } = useParams()
  const items = itemsOf(snapshot)
  const [kind, setKind] = useState<ItemKind | null>(null)
  const counts = useMemo(
    () => new Map(KINDS.map((one) => [one, items.filter((item) => item.kind === one).length])),
    [items],
  )
  const asked = requested === undefined ? undefined : items.find((item) => item.id === requested)
  // A link followed to the address the page is already at changes no
  // address: it is counted, so that the item is gone to all the same.
  const [followed, setFollowed] = useState(0)
  /**
   * Whether an item is being gone to: from an address that came to name it,
   * or a link followed to it, until it has the keyboard. Narrowing the list
   * by hand goes to no item, and leaves the keyboard on the control used.
   */
  const going = useRef(false)
  // An item asked for by its address is shown whatever kind is chosen.
  useEffect(() => {
    going.current = asked !== undefined
    if (asked !== undefined) setKind((chosen) => (chosen === null || chosen === asked.kind ? chosen : null))
  }, [asked, followed])
  const listed = kind === null ? items : items.filter((item) => item.kind === kind)
  // The item being gone to is scrolled to and takes the keyboard: at once,
  // or once the list shows it, when its kind was narrowed away.
  useEffect(() => {
    if (!going.current || asked === undefined) return
    const shown = document.getElementById(itemAnchor(asked.id))
    if (shown === null) return
    going.current = false
    shown.scrollIntoView?.({ block: 'start' })
    shown.focus({ preventScroll: true })
  }, [asked, listed.length, followed])

  return (
    <main
      className="items"
      aria-labelledby="items-heading"
      onClick={(event) => {
        // Only a plain click is followed here: one with a modifier, or of
        // another button, is the browser's, which opens the link elsewhere
        // and leaves this page as it is (`ItemReference`).
        if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
        const link = event.target instanceof Element ? event.target.closest('a') : null
        if (link !== null && link.getAttribute('href') === window.location.hash) setFollowed((count) => count + 1)
      }}
    >
      <h2 id="items-heading" className="items__heading">
        Terms, figures and tables
      </h2>
      {items.length === 0 ? (
        <p className="notice">The argument defines no term, figure or table.</p>
      ) : (
        <>
          <div className="items__kinds" role="group" aria-label="Kind">
            <button type="button" className="button" aria-pressed={kind === null} onClick={() => setKind(null)}>
              All ({items.length})
            </button>
            {KINDS.map((one) => (
              <button
                key={one}
                type="button"
                className="button"
                aria-pressed={kind === one}
                onClick={() => setKind(one)}
              >
                {kindName(one)}s ({counts.get(one)})
              </button>
            ))}
          </div>
          {requested !== undefined && asked === undefined ? (
            <p className="notice" role="alert">
              The argument has no item named <code>{shownText(requested)}</code>.
            </p>
          ) : null}
          <ul className="items__list" aria-label="Items">
            {listed.map((item) => (
              <li key={item.id}>
                <ItemCard item={item} anchor={itemAnchor(item.id)}>
                  <Uses item={item} nodes={nodes} />
                </ItemCard>
              </li>
            ))}
          </ul>
        </>
      )}
    </main>
  )
}

/** The tags of an item and the nodes that refer to it: where it is used, apart from what it says. */
function Uses({ item, nodes }: { item: ItemData; nodes: ReadonlyMap<string, NodeData> }) {
  const unused = item.referred_by.length === 0 && item.reached_by.length === 0
  return (
    <aside className="item__uses" aria-label={`Where ${plain(item.name)} is used`}>
      {item.tags.length > 0 ? (
        <p className="item__tags">{shownText(item.tags.map((tag) => `#${tag}`).join(' '))}</p>
      ) : null}
      {unused ? <p className="item__unused">No node refers to it.</p> : null}
      <Nodes label="Referred to by" ids={item.referred_by} nodes={nodes} />
      <Nodes label="Reached through other items by" ids={item.reached_by} nodes={nodes} />
    </aside>
  )
}

function Nodes({ label, ids, nodes }: { label: string; ids: readonly string[]; nodes: ReadonlyMap<string, NodeData> }) {
  if (ids.length === 0) return null
  return (
    <div className="item__nodes">
      <span className="local__context-label">{label}</span>
      <ul aria-label={label}>
        {ids.map((id) => (
          <li key={id}>
            <NodeReference node={nodes.get(id)} id={id} to={reviewPath(id)} />
          </li>
        ))}
      </ul>
    </div>
  )
}
