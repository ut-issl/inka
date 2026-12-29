/**
 * A term, a figure or a table, in full: its kind, its display name, the
 * comment on it, its body rendered as a description is — Markdown for a
 * term and a table, the caption for a figure — and the image of a figure.
 *
 * An item is contract content of every node that reaches it, so nothing of
 * it is folded away or left to a hover: the one exception is the exact
 * spacing of the body, read in its source, as for a description. The card
 * is an anchor: a reference to the item leads here.
 */

import type { ReactNode } from 'react'

import { neutralize } from '../text/neutralize'
import { Description } from './Description'
import { FigureImage } from './Figure'
import type { ItemShown } from './ItemReference'

export function ItemCard({
  item,
  anchor,
  children,
}: {
  item: ItemShown
  /** The id of the element, which a reference to the item goes to. */
  anchor: string
  /** What the surface adds under the item, which is not contract content. */
  children?: ReactNode
}) {
  return (
    <article
      id={anchor}
      tabIndex={-1}
      className={`item item--${item.kind}`}
      aria-label={`${item.kind} ${neutralize(item.name)}`}
    >
      {item.comment === null ? null : (
        <p className="local__comment">
          <span className="visually-hidden">Comment: </span>
          {neutralize(item.comment)
            .split('\n')
            .map((line, index) => (
              <span key={index} className="local__comment-line">
                {line === '' ? '//' : `// ${line}`}
              </span>
            ))}
        </p>
      )}
      <h3 className="item__heading">
        <span className="item__kind">{item.kind}:</span>
        <span className="item__name">{neutralize(item.name)}</span>
        <code className="item__id">{neutralize(item.id)}</code>
      </h3>
      {item.figure ? (
        <>
          <FigureImage item={item.id} name={item.name} figure={item.figure} />
          <p className="item__file">
            <span className="local__key">file:</span> <code>&quot;{neutralize(item.figure.path)}&quot;</code>
          </p>
        </>
      ) : null}
      <div className="item__body">
        <Description text={item.body} pieces={item.pieces} />
      </div>
      {children}
    </article>
  )
}
