/**
 * Builders for the terms, figures and tables of the small arguments the
 * tests reason about, as the core hands them to the page: a text cut into
 * pieces where its references stand (`crate/inka-core/src/local.rs`).
 */

import type { FigureContent } from '../generated/FigureContent'
import type { ItemContent } from '../generated/ItemContent'
import type { ItemData } from '../generated/ItemData'
import type { NodeData } from '../generated/NodeData'
import type { Piece } from '../generated/Piece'

/** A run of text. */
export function text(written: string): Piece {
  return { kind: 'text', text: written }
}

/** A reference to the item `item`, which reads as `name`. */
export function reference(item: string, name: string): Piece {
  return { kind: 'reference', item, text: name }
}

function joined(pieces: readonly Piece[]): string {
  return pieces.map((piece) => piece.text).join('')
}

/** The image of a figure whose file has the digest of `digit` repeated. */
export function image(path: string, digit = 'a', mediaType = 'image/svg+xml'): FigureContent {
  return { path, media_type: mediaType, digest: `sha256:${digit.repeat(64)}` }
}

/** An item as a local view holds it; its body is `body` joined. */
export function item(
  id: string,
  kind: ItemContent['kind'],
  name: string,
  body: readonly Piece[],
  more: Partial<Pick<ItemContent, 'comment' | 'figure' | 'references'>> = {},
): ItemContent {
  return { id, kind, name, body: joined(body), pieces: [...body], comment: null, figure: null, references: [], ...more }
}

/** `node` with `description` as its text and `items` as the items it reaches. */
export function referring(node: NodeData, description: readonly Piece[], items: readonly ItemContent[]): NodeData {
  const positions = description.flatMap((piece) =>
    piece.kind === 'reference' ? [items.findIndex((one) => one.id === piece.item)] : [],
  )
  return {
    ...node,
    local: { ...node.local, description: joined(description), pieces: [...description], items: [...items], references: positions },
  }
}

/** An item as the page that lists every item holds it. */
export function listed(
  shown: ItemContent,
  more: Partial<Pick<ItemData, 'tags' | 'referred_by' | 'reached_by'>> = {},
): ItemData {
  const { references: _positions, ...rest } = shown
  return { ...rest, tags: [], referred_by: [], reached_by: [], ...more }
}
