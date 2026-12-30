/**
 * The characters no surface draws as written, and what is drawn in their
 * place.
 *
 * A control character other than a tab or a line feed, and a bidirectional
 * embedding, override or isolate control, could show text in an order other
 * than the one that was hashed, or act on what shows it. The hashes keep
 * these characters, so none is dropped: each is drawn as its *stand-in*, its
 * code point as in `<U+202E>`, in an element of its own (`shown.tsx`). Two
 * texts that differ only in such characters therefore read differently, as
 * they are accepted differently.
 *
 * The characters are listed once, in the core
 * (`crate/inka-core/src/stand_in.rs`), which `inka review` splits a text
 * with; the list here is generated from that one (`generated/standIns.ts`).
 * Tabs and line breaks are ordinary content, as are the other format
 * characters, such as the joiners emoji are built from.
 */

import { STOOD_IN } from '../generated/standIns'

/** A piece of a text as the page draws it: text as written, or the code point of a character drawn as its stand-in. */
export type Run = string | { readonly standIn: number }

/** Whether the character of `codePoint` is drawn as a stand-in instead of as written. */
export function isStoodIn(codePoint: number): boolean {
  return STOOD_IN.some(([first, last]) => first <= codePoint && codePoint <= last)
}

/** What is drawn in place of the character: its code point in uppercase hexadecimal, of four digits at least. */
export function standIn(codePoint: number): string {
  return `<${named(codePoint)}>`
}

/** The character as a code point is named: `U+202E`. */
export function named(codePoint: number): string {
  return `U+${codePoint.toString(16).toUpperCase().padStart(4, '0')}`
}

/** `text` as the pieces the page draws, in order: no piece of text is empty, and no character is left out. */
export function runs(text: string): Run[] {
  const pieces: Run[] = []
  let written = ''
  // Every character of the list is one UTF-16 unit, and no half of a
  // surrogate pair is in it, so the text is read unit by unit.
  for (let index = 0; index < text.length; index += 1) {
    const unit = text.charCodeAt(index)
    if (isStoodIn(unit)) {
      if (written !== '') pieces.push(written)
      written = ''
      pieces.push({ standIn: unit })
    } else {
      written += text[index]
    }
  }
  if (written !== '') pieces.push(written)
  return pieces
}

/**
 * `text` with each stand-in as bare text, for where no element can be: the
 * accessible name of a region, which is an attribute.
 */
export function plain(text: string): string {
  return runs(text)
    .map((run) => (typeof run === 'string' ? run : standIn(run.standIn)))
    .join('')
}
