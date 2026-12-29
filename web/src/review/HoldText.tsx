/**
 * A hold as a review shows it: who placed it, on what, why, and the local
 * view as it was when it was placed.
 *
 * A hold is not contract content: no acceptance binds to it. It is drawn apart
 * from the local view, and what a record says is shown as the text it is —
 * the description of the stored view as a description is, through the one
 * renderer that turns text from the argument into markup.
 *
 * The stored view holds the terms, figures and tables the node reached
 * then, as its hash covers them: each is shown with its kind, its display
 * name, the comment on it and its body, and a figure with the digest of
 * the image it had. The stored view holds neither the ids of the items nor
 * where the references stood, so its text has no links, and it names no
 * file: the image is shown by the local view of the node as it is now.
 */

import type { FailingHold } from '../generated/FailingHold'
import type { HoldData } from '../generated/HoldData'
import type { StoredEntry } from '../generated/StoredEntry'
import type { StoredItem } from '../generated/StoredItem'
import type { StoredView } from '../generated/StoredView'
import { Description } from '../components/Description'
import { EVIDENCE_NOT_THERE, holdLine, holdNotes } from '../model/review'
import { neutralize } from '../text/neutralize'

/** Who placed `hold`, on what and why, and the text it was placed on. */
export function HoldCard({
  hold,
  heading,
  whole = false,
}: {
  hold: HoldData | FailingHold
  heading?: string
  /** Shows the text it was placed on even when it is the node's now, which is then out of sight. */
  whole?: boolean
}) {
  return (
    <section className="hold" aria-label={heading ?? `Hold ${neutralize(hold.id)}`}>
      {heading ? <h3 className="hold__name">{heading}</h3> : null}
      <p className="hold__id">{neutralize(hold.id)}</p>
      <p className="hold__line">{neutralize(holdLine(hold))}</p>
      {holdNotes(hold).map((note) => (
        <p key={note} className="hold__note">
          {neutralize(note)}
        </p>
      ))}
      <HoldText hold={hold} whole={whole} />
    </section>
  )
}

/**
 * The text a hold was placed on: the node's own text now, said once; the
 * stored view, whole; or that it is not stored.
 */
export function HoldText({ hold, whole = false }: { hold: HoldData | FailingHold; whole?: boolean }) {
  if (!whole && 'same_as_now' in hold && hold.same_as_now) {
    return <p className="hold__text-note">It was placed on the text the node has now, shown above.</p>
  }
  if (hold.text === null) {
    return <p className="hold__text-note">The text it was placed on is not stored.</p>
  }
  return (
    <div className="hold__text">
      <p className="hold__text-note">The text it was placed on:</p>
      <StoredText view={hold.text} />
    </div>
  )
}

/** A local view as it is stored beside the records: everything its hash covers. */
export function StoredText({ view }: { view: StoredView }) {
  const comment = (anchor: string) => view.comments[anchor] ?? null
  return (
    <div className="stored">
      <Comment text={comment('block')} />
      <p className="stored__kind">{view.kind}</p>
      <Description text={view.description} />
      <Entries name="supporters" comment={comment('supporters')} entries={view.supporters} />
      <Entries name="defeaters" comment={comment('defeaters')} entries={view.defeaters} />
      {view.deadline ? (
        <>
          <Comment text={comment('until')} />
          <p className="stored__property">until: {neutralize(view.deadline.until)}</p>
          {view.deadline.promote ? (
            <>
              <Comment text={comment('promote')} />
              <p className="stored__property">promote: {view.deadline.promote}</p>
            </>
          ) : null}
        </>
      ) : null}
      <Items items={view.items} />
      {Object.entries(view.comments)
        .filter(([anchor]) => !PLACED.includes(anchor))
        .map(([anchor, text]) => (
          <div key={anchor}>
            <p className="stored__property">comment on {neutralize(anchor)}:</p>
            <Comment text={text} />
          </div>
        ))}
      {view.interface_hash ? <p className="stored__property">interface hash: {neutralize(view.interface_hash)}</p> : null}
      {/* A bind whose evidence was not there: the reference its text was hashed with. */}
      {view.evidence ? (
        <p className="stored__property">
          {view.evidence.kind}: &quot;{neutralize(view.evidence.reference)}&quot; ({EVIDENCE_NOT_THERE.toLowerCase()})
        </p>
      ) : null}
    </div>
  )
}

/** The anchors whose comment is written above what it is attached to. */
const PLACED = ['block', 'supporters', 'defeaters', 'until', 'promote']

function Entries({ name, comment, entries }: { name: string; comment: string | null; entries: readonly StoredEntry[] }) {
  if (entries.length === 0) return null
  return (
    <div className="stored__list">
      <Comment text={comment} />
      <p className="stored__property">{name}:</p>
      <ul aria-label={name}>
        {entries.map((entry, index) => (
          <li key={index} className="stored__entry">
            <Comment text={entry.comment} />
            <Description text={entry.description} />
          </li>
        ))}
      </ul>
    </div>
  )
}

/** The items the stored view holds, in the order its hash numbers them. */
function Items({ items }: { items: readonly StoredItem[] }) {
  if (items.length === 0) return null
  return (
    <div className="stored__list">
      <p className="stored__property">items:</p>
      <ul aria-label="items">
        {items.map((item, index) => (
          <li key={index} className="stored__entry">
            <Comment text={item.comment} />
            <p className="stored__item">
              {item.kind}: {neutralize(item.name)}
            </p>
            <Description text={item.body} />
            {item.image_hash === null ? null : (
              <p className="stored__property">image: {neutralize(item.image_hash)}</p>
            )}
          </li>
        ))}
      </ul>
    </div>
  )
}

/** A comment, as `//` lines, as the local view writes one. */
function Comment({ text }: { text: string | null }) {
  if (text === null) return null
  return (
    <p className="stored__comment">
      {neutralize(text)
        .split('\n')
        .map((line, index) => (
          <span key={index} className="stored__comment-line">
            {line === '' ? '//' : `// ${line}`}
          </span>
        ))}
    </p>
  )
}
