/** A node's status and review state, spelled out; colour only repeats them. */

import type { ReviewState } from '../generated/ReviewState'
import type { Status } from '../generated/Status'
import { statusName } from '../model/format2'
import { reviewLabel } from '../model/wording'

/**
 * The status, by the names of `web-ui.md`. A defeater's state is also marked by a symbol and by its shading, so that a
 * standing one and a resolved one are told apart at a glance; the word says
 * it, and the symbol is not read out.
 */
export function StatusBadge({ status }: { status: Status }) {
  const symbol = DEFEATER_SYMBOLS[status.state]
  return (
    <span className={`pill pill--status-${status.state}`}>
      {symbol ? (
        <span className="pill__symbol" aria-hidden="true">
          {symbol}{' '}
        </span>
      ) : null}
      {statusName(status)}
    </span>
  )
}

/** The symbol of each state of a defeater. */
const DEFEATER_SYMBOLS: Partial<Record<Status['state'], string>> = {
  defeater_standing: '✕',
  defeater_resolved: '✓',
}

export function ReviewBadge({ state }: { state: ReviewState }) {
  return <span className={`pill pill--review-${state.state}`}>{reviewLabel(state)}</span>
}
