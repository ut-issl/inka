/**
 * Text from the argument, as the page draws it: written as text nodes, with
 * each character that is not drawn as written (`standIn.ts`) as its
 * stand-in, an element with a colour and a frame of its own so that it is
 * not read as text of the argument.
 */

import type { ReactNode } from 'react'

import { named, type Run, runs, standIn } from './standIn'

/** The class of a stand-in, by which the style sheet frames it. */
export const STAND_IN_CLASS = 'stand-in'

/** The accessible name of the stand-in of a character. */
export function standInLabel(codePoint: number): string {
  return `control character ${named(codePoint)}`
}

/** The stand-in of one character. */
export function StandIn({ codePoint }: { codePoint: number }) {
  return (
    <span className={STAND_IN_CLASS} role="img" aria-label={standInLabel(codePoint)}>
      {standIn(codePoint)}
    </span>
  )
}

/** The pieces of a text, drawn. */
export function drawn(pieces: readonly Run[]): ReactNode {
  if (pieces.every((piece) => typeof piece === 'string')) return pieces.join('')
  return pieces.map((piece, index) =>
    typeof piece === 'string' ? piece : <StandIn key={index} codePoint={piece.standIn} />,
  )
}

/** `text` as the page draws it. */
export function shownText(text: string): ReactNode {
  return drawn(runs(text))
}
