/**
 * What changed in a local view since the reviewer accepted it, item by item,
 * as `inka review` prints it under the local view: the description and the
 * comments line by line, the deadline and the interface hash as what was
 * there and what is there now, and the entries of each list that are gone
 * and that are new. An item that did not change is left out.
 *
 * The comparison is the core's; this draws it. It is not contract content and
 * is set apart from the local view.
 */

import type { ReactNode } from 'react'

import type { Deadline } from '../generated/Deadline'
import type { ItemsChange } from '../generated/ItemsChange'
import type { LineDifference } from '../generated/LineDifference'
import type { ListChange } from '../generated/ListChange'
import type { ViewDifference } from '../generated/ViewDifference'
import { shownText } from '../text/shown'

export function Difference({ changed }: { changed: ViewDifference }) {
  return (
    <section className="difference" aria-label="Changed since you accepted it">
      <h3 className="difference__heading">Changed since you accepted it</h3>
      {changed.description ? (
        <Item label="description:">
          <Lines difference={changed.description.lines} />
        </Item>
      ) : null}
      {changed.deadline ? <DeadlineLines before={changed.deadline.before} now={changed.deadline.now} /> : null}
      {changed.comments.map((comment) => (
        <Item
          key={comment.anchor}
          label={comment.anchor === 'block' ? 'comment on the block:' : `comment on \`${comment.anchor}:\`:`}
        >
          <Lines difference={comment.lines} />
        </Item>
      ))}
      <List name="supporters" list={changed.supporters} />
      <List name="defeaters" list={changed.defeaters} />
      {changed.interface_hash ? (
        <Item label="interface hash:">
          <p>
            was {shownText(changed.interface_hash.before ?? 'none')}, is now{' '}
            {shownText(changed.interface_hash.now ?? 'none')}
          </p>
        </Item>
      ) : null}
      {changed.items ? <Items changed={changed.items} /> : null}
    </section>
  )
}

/**
 * The items the node reaches that are gone and those that are new or read
 * differently, each by its kind and its display name; when none is either,
 * the places of the references changed. How an item reads now is in the
 * local view.
 */
function Items({ changed }: { changed: ItemsChange }) {
  return (
    <Item label="items:">
      {changed.removed.length === 0 && changed.added.length === 0 ? (
        <p>the references to them changed</p>
      ) : (
        <ul className="difference__entries">
          {changed.removed.map((item, index) => (
            <li key={`removed-${index}`} className="difference__line--removed">
              - {item.kind} &quot;{shownText(item.name)}&quot;
            </li>
          ))}
          {changed.added.map((item, index) => (
            <li key={`added-${index}`} className="difference__line--added">
              + {item.kind} &quot;{shownText(item.name)}&quot;
            </li>
          ))}
        </ul>
      )}
    </Item>
  )
}

function Item({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="difference__item">
      <p className="difference__label">{shownText(label)}</p>
      {children}
    </div>
  )
}

/** Two texts line by line: a line that is gone under `-`, a new one under `+`. */
export function Lines({ difference }: { difference: LineDifference }) {
  if (difference.kind === 'too_long') {
    return (
      <p>
        too long to compare line by line: {difference.before} lines before, {difference.now} now
      </p>
    )
  }
  return (
    <pre className="difference__lines">
      {difference.lines.map((line, index) => {
        const mark = line.change === 'removed' ? '-' : line.change === 'added' ? '+' : ' '
        return (
          <span key={index} className={`difference__line difference__line--${line.change}`}>
            {mark} {shownText(line.text)}
            {'\n'}
          </span>
        )
      })}
    </pre>
  )
}

/** A phase as a difference names it: none for no deadline, and a phase named `none` in quotes. */
function phase(until: string | undefined): string {
  if (until === undefined) return 'none'
  return until === 'none' ? '`none`' : until
}

function DeadlineLines({ before, now }: { before: Deadline | null; now: Deadline | null }) {
  const lines: string[] = []
  if (before?.until !== now?.until) lines.push(`until: was ${phase(before?.until)}, is now ${phase(now?.until)}`)
  const promote = (deadline: Deadline | null) => deadline?.promote ?? 'none'
  if (promote(before) !== promote(now)) lines.push(`promote: was ${promote(before)}, is now ${promote(now)}`)
  return (
    <div className="difference__item">
      {lines.map((line) => (
        <p key={line}>{shownText(line)}</p>
      ))}
    </div>
  )
}

/** The entries of a list that are gone and those that are new. */
function List({ name, list }: { name: string; list: ListChange }) {
  if (list.removed.length === 0 && list.added.length === 0) return null
  return (
    <Item label={`${name}:`}>
      <ul className="difference__entries">
        {list.removed.map((entry, index) => (
          <li key={`removed-${index}`} className="difference__line--removed">
            - &quot;{shownText(entry.description)}&quot;
            {entry.comment === null ? null : <> (comment: {shownText(entry.comment)})</>}
          </li>
        ))}
        {list.added.map((entry) => (
          <li key={`added-${entry.id}`} className="difference__line--added">
            + {entry.kind}:{shownText(entry.id)} &quot;{shownText(entry.description)}&quot;
            {entry.comment === null ? null : <> (comment: {shownText(entry.comment)})</>}
          </li>
        ))}
      </ul>
    </Item>
  )
}
