/**
 * A reference to a term, a figure or a table: its display name as a link to
 * the item, with a preview on hover or focus.
 *
 * The link leads to the item where it is in full: on the local view being
 * read, when the item is among those it shows, and otherwise on the page
 * that lists every item. The preview is supplementary — the kind, the
 * display name, the body and the comment — and is never the only way to
 * read anything: the image of a figure is shown where the item is, not in
 * a preview. Opening, closing and placing it are the library's.
 */

import * as HoverCard from '@radix-ui/react-hover-card'
import { createContext, type ReactNode, useContext, useEffect, useRef, useState } from 'react'

import type { FigureContent } from '../generated/FigureContent'
import type { ItemKind } from '../generated/ItemKind'
import type { Piece } from '../generated/Piece'
import { itemPath } from '../paths'
import { shownText } from '../text/shown'
import { plain } from '../text/standIn'
import { Markdown } from './Markdown'

/** What every surface shows of an item, wherever it read it. */
export interface ItemShown {
  readonly id: string
  readonly kind: ItemKind
  readonly name: string
  readonly body: string
  readonly pieces: readonly Piece[]
  readonly comment: string | null
  readonly figure: FigureContent | null
}

/** Every item of the page by its id, and the page they were read from. */
export interface PageItems {
  /** The page in hand, which the image of a figure is read for. */
  readonly page: object | null
  readonly items: ReadonlyMap<string, ItemShown>
}

export const PageItemsContext = createContext<PageItems>({ page: null, items: new Map() })

/** The items shown in full where the reference is drawn, by id: each with the id of its element. */
export type ItemsHere = ReadonlyMap<string, { readonly anchor: string; readonly item: ItemShown }>

export const ItemsHereContext = createContext<ItemsHere>(new Map())

/** The kind of an item as a heading writes it. */
export function kindName(kind: ItemKind): string {
  return kind === 'term' ? 'Term' : kind === 'figure' ? 'Figure' : 'Table'
}

export function ItemReference({ item: id, children }: { item: string; children?: ReactNode }) {
  const here = useContext(ItemsHereContext).get(id)
  const listed = useContext(PageItemsContext).items.get(id)
  const item = here?.item ?? listed
  const [open, setOpen] = useState(false)
  // A request to open is taken only while the pointer is on the link or
  // the link has the focus, as for a reference to a node (`NodeReference`).
  const hovered = useRef(false)
  const focused = useRef(false)
  useEffect(
    () => () => {
      hovered.current = false
      focused.current = false
    },
    [],
  )
  const link = (
    <a
      className="item-reference"
      href={`#${itemPath(id)}`}
      onClick={(event) => {
        // Only a plain click is taken: one with a modifier, or of another
        // button, opens the link as the browser opens any link.
        if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
        // An item shown in full on this view is gone to where it is, and
        // the address stays the target's.
        const shown = here === undefined ? null : document.getElementById(here.anchor)
        if (shown === null) return
        event.preventDefault()
        shown.scrollIntoView?.({ block: 'nearest' })
        shown.focus({ preventScroll: true })
      }}
      onPointerEnter={() => {
        hovered.current = true
      }}
      onPointerLeave={() => {
        hovered.current = false
      }}
      onFocus={() => {
        focused.current = true
      }}
      onBlur={() => {
        focused.current = false
      }}
    >
      {children}
    </a>
  )
  if (item === undefined) return link
  return (
    <HoverCard.Root
      open={open}
      onOpenChange={(next) => {
        if (next && !hovered.current && !focused.current) return
        setOpen(next)
      }}
      openDelay={300}
      closeDelay={80}
    >
      <HoverCard.Trigger asChild>{link}</HoverCard.Trigger>
      <HoverCard.Portal>
        <HoverCard.Content className="preview" side="bottom" align="start" sideOffset={6} collisionPadding={12}>
          <ItemPreview item={item} />
        </HoverCard.Content>
      </HoverCard.Portal>
    </HoverCard.Root>
  )
}

/** What a preview shows of an item. */
export function ItemPreview({ item }: { item: ItemShown }) {
  return (
    <div className="preview__body" role="note" aria-label={`Preview of ${plain(item.name)}`}>
      <p className="preview__target">
        <span className="preview__mode">{item.kind}:</span>
        <span className="preview__id">{shownText(item.name)}</span>
      </p>
      <p className="preview__namespace">{shownText(item.id)}</p>
      {item.comment === null ? null : <p className="preview__comment">{shownText(`// ${item.comment}`)}</p>}
      {/* A preview holds no link and no preview of its own: a reference is its display name, and a link its text. */}
      <Markdown text={item.body} pieces={item.pieces} references="names" anchors={false} />
      {item.figure ? (
        <p className="preview__namespace">{shownText(`image: ${item.figure.path}, shown with the item`)}</p>
      ) : null}
    </div>
  )
}
