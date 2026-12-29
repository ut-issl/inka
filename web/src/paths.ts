/** Where a node is found on each surface. The hash carries the route. */

export type Surface = 'review' | 'graph'

/**
 * The route the address names now, as the router reads it from the hash.
 * What is on screen may still be of the route before it: the router shows
 * a new one as a transition.
 */
export function routeNow(): string {
  const route = window.location.hash.slice(1)
  return route.startsWith('/') ? route : `/${route}`
}

/** The page the parts of the policy are reviewed on. */
export const POLICY_PATH = '/policy'

/** The page that lists every term, figure and table. */
export const ITEMS_PATH = '/items'

/** An item on the page that lists them. */
export function itemPath(id: string): string {
  return `${ITEMS_PATH}/${encodeURIComponent(id)}`
}

/** A target on the review surface. */
export function reviewPath(id: string): string {
  return `/review/${encodeURIComponent(id)}`
}

/** A hold that fails the overall result, on a screen of its own on the review surface. */
export function holdPath(id: string): string {
  return `/review/hold/${encodeURIComponent(id)}`
}

/** A node selected on the graph surface. */
export function graphPath(id: string): string {
  return `/graph/${encodeURIComponent(id)}`
}

export function nodePath(surface: Surface, id: string): string {
  return surface === 'review' ? reviewPath(id) : graphPath(id)
}
