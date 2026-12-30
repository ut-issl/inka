/**
 * A node's local view: what an acceptance of the node binds to, and so what a
 * reviewer reads.
 *
 * The content and its order are the server's (`LocalContent`), the same that
 * `inka review` prints: the comment on the block, the description, the
 * evidence reference with the contract body of its test, the direct children and then the direct defeaters —
 * each with the comment on its entry — and the deadline, every property under
 * the comment attached to it.
 *
 * The defeaters are contract content like the children: the view hash covers
 * them, and an acceptance binds to their descriptions and to the comments on
 * their entries, so they are on screen wherever they are there. A node
 * without any shows nothing for them.
 *
 * Nothing deeper is shown and nothing expands in place: a child appears as its
 * description only, and reading below it means opening that child's own local
 * view. Everything here is on screen without a hover or a click; the one
 * exception is the exact spacing of a description, read in its source.
 *
 * The contract body of a test bind is contract content too: an acceptance
 * binds to it through the interface hash. It is shown in full, as source,
 * and never folded away behind a click, however long it is.
 *
 * A child's card also says where the child stands — its status, and when it
 * is blamed, why — as `inka review` does in the child's frame. A
 * defeater's card says the same of it: whether it stands, as
 * Defeater standing or Defeater resolved, with its symbol. The queue
 * offers a parent whatever state its children are in, and a blocked child is
 * never offered at all, so without this a reviewer could not tell why a
 * parent turned up before the claims under it. The status is not contract
 * content: no acceptance binds to it, and it is set apart inside the card.
 *
 * The terms, figures and tables the node refers to are contract content as
 * well: the view hash covers the display name, the body, the comment and
 * the image of each, whether the description refers to it or the body of
 * another item does. Each is shown in full, in the order the hash numbers
 * them, and a reference in the description leads to it. A reference in the
 * description of a listed node leads to the page that lists every item
 * unless this node reaches the item too: the items of a listed node are
 * not part of this local view.
 *
 * Below the contract content, and set apart from it, come the records the
 * filters of the policy leave out on the node, or of a hold in force on it,
 * each with the reason, as `inka eval --verbose` lists them: none is dropped
 * silently. Then what only helps to move around: the node's parents, and
 * whatever the surface adds.
 */

import { type ReactNode, useId, useMemo } from 'react'

import type { ChildrenContent } from '../generated/ChildrenContent'
import type { LeftOutRecord } from '../generated/LeftOutRecord'
import type { NodeData } from '../generated/NodeData'
import { EVIDENCE_NOT_THERE } from '../model/review'
import { itemsOn } from '../model/view'
import {
  blockedReason,
  childStatusDetail,
  leftOutCount,
  leftOutEntry,
  leftOutOn,
  reviewDetailLines,
  statusDetail,
} from '../model/wording'
import { shownText } from '../text/shown'
import { plain } from '../text/standIn'
import { Description } from './Description'
import { ItemCard } from './ItemCard'
import { type ItemsHere, ItemsHereContext } from './ItemReference'
import { ReviewBadge, StatusBadge } from './StatusBadge'

interface Props {
  readonly node: NodeData
  /** Every node by id, where a child's status is read; a child not found is shown without one. */
  readonly nodes?: ReadonlyMap<string, NodeData>
  /** Draws a reference to another node; a plain id unless the surface links it. */
  readonly reference?: (id: string) => ReactNode
  /** Further navigation the surface offers from this node, set apart with the parents. */
  readonly actions?: ReactNode
  /** Every record the filters of the policy leave out; those of this node are listed. */
  readonly leftOut?: readonly LeftOutRecord[]
}

export function LocalView({ node, nodes, reference = plainReference, actions, leftOut = [] }: Props) {
  const local = node.local
  const review = node.review
  // Each item of the view is an anchor the references on the view lead to.
  const anchors = useId()
  const items = itemsOn(local)
  const here = useMemo<ItemsHere>(
    () => new Map(items.map((item, index) => [item.id, { anchor: `${anchors}item-${index}`, item }])),
    [anchors, items],
  )
  return (
    <article
      // Each side has a background of its own; the word in the header says
      // the side, and the background repeats it.
      className={`local local--${review?.state ?? 'settled'} local--side-${node.side ?? 'none'}`}
      aria-labelledby={`local-${node.id}`}
    >
      <header className="local__header">
        <h2 id={`local-${node.id}`} className="local__target">
          <span className="local__mode">{node.mode}:</span>
          <span className="local__id">{shownText(node.id)}</span>
        </h2>
        {/* The side is a word; what Accept and a hold mean depends on it. */}
        <span className={`local__side local__side--${node.side ?? 'none'}`}>{node.side ?? 'no side'}</span>
        <StatusBadge status={node.status} />
        {review ? <ReviewBadge state={review} /> : null}
        {/* A bind whose evidence is not there says so as a state of its own. */}
        {node.without_evidence ? <span className="pill pill--without-evidence">{EVIDENCE_NOT_THERE}</span> : null}
        <span className="local__namespace">{shownText(node.namespace)}</span>
      </header>
      <ul className="local__details">
        {statusDetail(node.status).map((detail) => (
          <li key={detail}>{shownText(detail)}</li>
        ))}
        {review
          ? reviewDetailLines(review).map((line) => <li key={`review ${line}`}>{shownText(line)}</li>)
          : null}
        {node.without_evidence ? <li>{shownText(blockedReason(node.without_evidence))}</li> : null}
      </ul>

      <ItemsHereContext.Provider value={here}>
      <section className="local__contract" aria-label="Contract content">
        <Comment text={local.comment} />
        <div className="local__subject">
          <Description text={local.description} pieces={local.pieces} />
        </div>

        {local.evidence ? (
          <Property
            name={local.evidence.kind}
            comment={local.evidence.comment}
            value={<code>&quot;{shownText(local.evidence.target)}&quot;</code>}
          />
        ) : null}
        {/* Only a test whose evidence is imported has a body; a bind without its evidence says why above. */}
        {local.evidence?.body != null ? <Body text={local.evidence.body} /> : null}

        {local.children ? (
          <Listed
            name="supporters"
            list={local.children}
            nodes={nodes}
            reference={reference}
          />
        ) : null}
        {/* Nothing is drawn for a node that lists no defeater: the field is absent. */}
        {/* Each defeater says whether it still stands, as a supporter says where it stands. */}
        {local.defeaters ? (
          <Listed name="defeaters" list={local.defeaters} nodes={nodes} reference={reference} />
        ) : null}

        {local.deadline ? (
          <>
            <Property name="until" comment={local.deadline.until_comment} value={shownText(local.deadline.until)} />
            {local.deadline.promote ? (
              <Property name="promote" comment={local.deadline.promote.comment} value={local.deadline.promote.mode} />
            ) : null}
          </>
        ) : null}

        {/* Nothing is drawn for a node that refers to no item. */}
        {items.length > 0 ? (
          <div className="local__property">
            <span className="local__key">items:</span>
            <ul className="local__items" aria-label="items">
              {items.map((item) => (
                <li key={item.id}>
                  <ItemCard item={item} anchor={here.get(item.id)!.anchor} />
                </li>
              ))}
            </ul>
          </div>
        ) : null}
      </section>
      </ItemsHereContext.Provider>

      <LeftOut records={leftOutOn(node, leftOut)} />

      {/* Supplementary: not part of what an acceptance binds to, and drawn apart from it. */}
      {node.parents.length > 0 || actions ? (
        <aside className="local__context" aria-label="Supplementary navigation">
          {node.parents.length > 0 ? (
            <p className="local__parents">
              <span className="local__context-label">
                {node.parents.length === 1 ? 'Parent' : 'Parents'} (not part of this local view)
              </span>
              {node.parents.map((parent) => (
                <span key={parent} className="local__parent">
                  {reference(parent)}
                </span>
              ))}
            </p>
          ) : null}
          {actions ? <p className="local__actions">{actions}</p> : null}
        </aside>
      ) : null}
    </article>
  )
}

/**
 * One list property of the node — its children, or its defeaters — under the
 * comment attached to it: the property's name, which says in words which of
 * the two lists this is, then each listed node under the comment on its entry,
 * with its description.
 *
 * With `nodes`, each card also says where the listed node stands.
 */
function Listed({
  name,
  list,
  nodes,
  reference,
}: {
  name: 'supporters' | 'defeaters'
  list: ChildrenContent
  nodes?: ReadonlyMap<string, NodeData> | undefined
  reference: (id: string) => ReactNode
}) {
  return (
    <div className="local__property">
      <Comment text={list.comment} />
      <span className="local__key">{name}:</span>
      <ul className={`local__children local__children--${name}`} aria-label={name}>
        {list.entries.map((entry) => (
          <li key={entry.id} className="local__child">
            <Comment text={entry.comment} />
            <div className="local__child-card">
              <div className="local__child-id">
                {reference(entry.id)}
                <ChildStatus child={nodes?.get(entry.id)} />
              </div>
              {entry.description === null ? (
                <p className="local__missing">(not defined)</p>
              ) : (
                <Description text={entry.description} pieces={entry.pieces} />
              )}
              <ChildStatusDetail child={nodes?.get(entry.id)} />
            </div>
          </li>
        ))}
      </ul>
    </div>
  )
}

/**
 * The records the filters of the policy leave out on a node, or of a hold in
 * force on it: not contract content, and drawn apart from it.
 */
function LeftOut({ records }: { records: readonly LeftOutRecord[] }) {
  if (records.length === 0) return null
  return (
    <section className="local__left-out" aria-label="Records left out by the policy">
      <p>{leftOutCount(records.length)}</p>
      <ul>
        {records.map((record) => (
          <li key={`${record.id} ${record.node ?? record.hold ?? ''}`}>{shownText(leftOutEntry(record))}</li>
        ))}
      </ul>
    </section>
  )
}

function plainReference(id: string): ReactNode {
  return <span className="reference">{shownText(id)}</span>
}

/** A child's status beside its id, spelled out. */
function ChildStatus({ child }: { child: NodeData | undefined }) {
  return child ? <StatusBadge status={child.status} /> : null
}

/**
 * What a child's status says beyond its name, at the foot of its card and
 * under a rule: it is where the child stands, not what the child claims.
 *
 * It is labelled as a note rather than with visually hidden text: hidden text
 * is clipped, and nothing inside the contract content may be.
 */
function ChildStatusDetail({ child }: { child: NodeData | undefined }) {
  const details = child ? childStatusDetail(child) : []
  if (!child || details.length === 0) return null
  return (
    <div
      className={`local__child-status local__child-status--${child.status.state}`}
      role="note"
      aria-label={`Status of ${plain(child.id)}`}
    >
      {details.map((detail) => (
        <p key={detail}>{shownText(detail)}</p>
      ))}
    </div>
  )
}

/**
 * The contract body of a test, verbatim as source: its line breaks and
 * indentation are kept, and a line wider than the card wraps rather than
 * scrolls out of sight. A line that ends in CRLF ends as one in a line feed
 * does: the interface hash is taken of the body with exactly that
 * normalized, so the carriage return of a line ending is not a character
 * to draw, and any other is.
 */
function Body({ text }: { text: string }) {
  return (
    <figure className="local__body" aria-label="Contract body">
      <figcaption className="local__body-label">body</figcaption>
      <pre className="local__body-text">
        <code>{shownText(text.replaceAll('\r\n', '\n'))}</code>
      </pre>
    </figure>
  )
}

/** One `key: value` property under the comment attached to it. */
function Property({ name, comment, value }: { name: string; comment: string | null; value: ReactNode }) {
  return (
    <div className="local__property">
      <Comment text={comment} />
      <span className="local__key">{name}:</span> <span className="local__value">{value}</span>
    </div>
  )
}

/** A comment, written above what it is attached to as `//` lines. */
function Comment({ text }: { text: string | null }) {
  if (text === null) return null
  return (
    <p className="local__comment">
      <span className="visually-hidden">Comment: </span>
      {text.split('\n').map((line, index) => (
        <span key={index} className="local__comment-line">
          {line === '' ? '//' : <>// {shownText(line)}</>}
        </span>
      ))}
    </p>
  )
}
