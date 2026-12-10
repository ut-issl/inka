/**
 * The sidebar as a drawer on a narrow screen, on the review and the graph
 * surface alike: it is opened by its control and takes the keyboard; Esc,
 * its Close, or an entry chosen in it — the one shown too — closes it and
 * gives the keyboard back to that control. What the entry opens then takes
 * the keyboard by its own rule, as a new target's step does.
 */

import { type MouseEvent, useCallback, useEffect, useRef, useState } from 'react'

export function useDrawer(shown: unknown) {
  const [open, setOpen] = useState(false)
  const opener = useRef<HTMLButtonElement>(null)
  const closer = useRef<HTMLButtonElement>(null)

  /** Closes it, and gives the keyboard back to the control that opened it. */
  const close = useCallback(() => {
    setOpen(false)
    opener.current?.focus()
  }, [])

  // Another target, or node, shown closes it.
  useEffect(() => setOpen(false), [shown])

  // Opened, it takes the keyboard.
  useEffect(() => {
    if (open) closer.current?.focus()
  }, [open])

  useEffect(() => {
    if (!open) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') close()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [open, close])

  /** On the drawer: a link followed in it closes it, the current entry's too, and the keyboard is not left on it. */
  const onChoose = useCallback(
    (event: MouseEvent) => {
      if (event.target instanceof Element && event.target.closest('a[href]')) close()
    },
    [close],
  )

  return { open, show: () => setOpen(true), close, opener, closer, onChoose }
}
