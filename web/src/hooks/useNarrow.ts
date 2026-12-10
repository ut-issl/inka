/**
 * Whether the screen is narrow: narrower than 720 CSS pixels, the width at
 * which the review of format 2 is laid out in one column. The width alone
 * decides it, wherever the page is opened from; the style sheet draws the
 * same line (`styles/app.css`).
 */

import { useEffect, useState } from 'react'

export const NARROW = '(max-width: 719.98px)'

/** The query, where the browser answers one; never in a test without layout. */
function query(): MediaQueryList | null {
  return typeof window.matchMedia === 'function' ? window.matchMedia(NARROW) : null
}

export function useNarrow(): boolean {
  const [narrow, setNarrow] = useState(() => query()?.matches ?? false)
  useEffect(() => {
    const list = query()
    if (!list) return
    const changed = (event: MediaQueryListEvent) => setNarrow(event.matches)
    list.addEventListener('change', changed)
    setNarrow(list.matches)
    return () => list.removeEventListener('change', changed)
  }, [])
  return narrow
}
