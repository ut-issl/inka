/**
 * The controls that choose how the review queue is narrowed and ordered:
 * by review state, tag and namespace, and in which order (`web-ui.md`,
 * Review surface). Choosing asks for the page again with the choice; the
 * core narrows and orders the queue. Nothing here filters or orders a target.
 *
 * While a filter is active the controls say so, and how large the whole
 * queue is: the verdict and the count are not narrowed.
 */

import { useId } from 'react'

import type { Snapshot } from '../generated/Snapshot'
import { useQueueChoice } from '../hooks/useQueueChoice'
import { DEFAULT_CHOICE, filters, offered, ORDERS, type QueueChoice, STATES } from '../model/queueChoice'
import { neutralize } from '../text/neutralize'

export function QueueControls({ snapshot }: { snapshot: Snapshot }) {
  const { choice, choose } = useQueueChoice()
  const orderId = useId()
  const { tags, namespaces } = offered(snapshot)
  const toggled = (list: readonly string[], value: string) =>
    list.includes(value) ? list.filter((item) => item !== value) : [...list, value]
  const set = (change: Partial<QueueChoice>) => choose({ ...choice, ...change })
  const active = filters(choice)

  return (
    <details className="queue-controls" open={active || undefined}>
      <summary>{active ? 'Filter and order (a filter is active)' : 'Filter and order'}</summary>
      <fieldset className="queue-controls__group">
        <legend>State</legend>
        {STATES.map((state) => (
          <label key={state.name} className="queue-controls__option">
            <input
              type="checkbox"
              checked={choice.states.includes(state.name)}
              onChange={() => set({ states: toggled(choice.states, state.name) })}
            />
            {state.label}
          </label>
        ))}
      </fieldset>
      {tags.length > 0 ? (
        <fieldset className="queue-controls__group">
          <legend>Tag (every one chosen)</legend>
          {tags.map((tag) => (
            <label key={tag} className="queue-controls__option">
              <input
                type="checkbox"
                checked={choice.tags.includes(tag)}
                onChange={() => set({ tags: toggled(choice.tags, tag) })}
              />
              #{neutralize(tag)}
            </label>
          ))}
        </fieldset>
      ) : null}
      {namespaces.length > 1 ? (
        <fieldset className="queue-controls__group">
          <legend>Namespace</legend>
          {namespaces.map((namespace) => (
            <label key={namespace} className="queue-controls__option">
              <input
                type="checkbox"
                checked={choice.namespaces.includes(namespace)}
                onChange={() => set({ namespaces: toggled(choice.namespaces, namespace) })}
              />
              {namespace === '::' ? ':: (the root)' : neutralize(namespace)}
            </label>
          ))}
        </fieldset>
      ) : null}
      <div className="queue-controls__group">
        <label htmlFor={orderId}>Order</label>{' '}
        <select id={orderId} value={choice.order} onChange={(event) => set({ order: event.target.value })}>
          {ORDERS.map((order) => (
            <option key={order.name} value={order.name}>
              {order.label}
            </option>
          ))}
        </select>
      </div>
      {active ? (
        <button
          type="button"
          className="button"
          onClick={() => choose({ ...DEFAULT_CHOICE, order: choice.order })}
        >
          Clear filters
        </button>
      ) : null}
    </details>
  )
}

/** That a filter is active, and how large the whole queue is, while one is. */
export function FilterNotice({ snapshot }: { snapshot: Snapshot }) {
  const listing = snapshot.listing
  if (!listing?.filters) return null
  const listed = snapshot.queue.groups.reduce((sum, group) => sum + group.targets.length, 0)
  return (
    <p className="queue__filtered" role="status">
      A filter is active: {listed} of {listing.whole_targets} target{listing.whole_targets === 1 ? '' : 's'} listed.
      The count and the verdict are of the whole argument.
    </p>
  )
}
