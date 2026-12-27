/** Replaces the address with another, for the address that asked. */

import { useEffect } from 'react'
import { useLocation, useNavigate } from 'react-router'

import { routeNow } from '../paths'

/**
 * Replaces the address with `to`, once the render that asked for it is on
 * screen; `null` asks for nothing.
 *
 * A redirect belongs to the address it was rendered at, and it is made
 * after that render: the reader may have followed a link meanwhile, and the
 * router shows an address as a transition, so a render under way for the
 * address before it is still put on screen first. A redirect made then
 * would replace the address the reader went to, and undo their link (#823).
 * So one whose address is no longer in force is dropped: the render of the
 * address that is in force asks for its own.
 */
export function useRedirect(to: string | null): void {
  const navigate = useNavigate()
  const { pathname, search, hash } = useLocation()
  const asked = `${pathname}${search}${hash}`
  useEffect(() => {
    if (to === null || routeNow() !== asked) return
    void navigate(to, { replace: true })
  }, [to, asked, navigate])
}

/** The element of a route that only redirects. */
export function Redirect({ to }: { to: string }): null {
  useRedirect(to)
  return null
}
