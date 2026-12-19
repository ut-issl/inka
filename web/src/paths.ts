/** Where a node is found on each surface. The hash carries the route. */

export type Surface = 'review' | 'graph'

/** The page the parts of the policy are reviewed on. */
export const POLICY_PATH = '/policy'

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
