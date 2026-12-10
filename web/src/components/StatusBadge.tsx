/** A node's status and review state, spelled out; colour only repeats them. */

import type { ReviewState } from '../generated/ReviewState'
import type { Status } from '../generated/Status'
import { statusName } from '../model/format2'
import { reviewLabel, statusLabel } from '../model/wording'

/** The status; in a project of format 2, by the names of `web-ui.md`. */
export function StatusBadge({ status, format2 = false }: { status: Status; format2?: boolean }) {
  return (
    <span className={`pill pill--status-${status.state}`}>{format2 ? statusName(status) : statusLabel(status)}</span>
  )
}

export function ReviewBadge({ state, format2 = false }: { state: ReviewState; format2?: boolean }) {
  return <span className={`pill pill--review-${state.state}`}>{reviewLabel(state, format2)}</span>
}
