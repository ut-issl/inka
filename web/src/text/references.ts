/**
 * A description handed over in pieces (`Piece`), made into one text a
 * Markdown parser reads, with a placeholder where each reference to an item
 * stands, and the placeholders found again in what the parser made of it.
 *
 * The pieces joined are the text the view hash is computed from. A display
 * name is text like any other in it, so the text alone does not say where a
 * reference stands; the pieces do. A reference has to come out of the
 * parser as one thing to link, wherever the author wrote it — inside
 * emphasis, a list, the text of a link — so it goes in as a placeholder the
 * parser reads as a plain word: a character of the private use area, then
 * the number of the reference in four more such characters. References that
 * read the same and name the same item share one placeholder.
 *
 * Text from the argument cannot write a placeholder. The first character is
 * one the text cannot make the parser produce, chosen for the text at hand:
 * no piece holds it, and no piece holds a numeric character reference
 * (`&#xE100;`) that names it — the parser decodes those, and no named
 * reference names a character of the private use area. Wherever the
 * character turns up in what the parser made, it was put there here. A text
 * that rules out every candidate has no placeholders, and its references are
 * shown as the text they are.
 *
 * The parser writes a destination as a URI, with the characters of a
 * placeholder percent-encoded: that form is found again too, and replaced by
 * the display name written as the parser writes a URI. So the character is
 * also one whose percent-encoded form the text does not hold.
 */

import type { Piece } from '../generated/Piece'

/** The characters a placeholder can start with: U+E100 to U+F8FF. */
const FIRST = 0xe100
const LAST = 0xf8ff
/** The sixteen characters the number of a piece is written in: U+E000 to U+E00F. */
const DIGIT = 0xe000
const DIGITS = 4

/** A description as the parser is handed it, and the way back from what it made of it. */
export interface Placed {
  /** The text to parse: the pieces joined, each reference as its placeholder. */
  readonly source: string
  /**
   * `text` as the parser handed it back, cut at the placeholders: the runs
   * between them as they are, and each reference as its piece.
   */
  split(text: string): Array<string | Extract<Piece, { kind: 'reference' }>>
  /**
   * `text` with each placeholder replaced by the display name it stands for,
   * and each placeholder the parser percent-encoded in a destination by the
   * display name as a destination writes it.
   */
  plain(text: string): string
}

/** Every numeric character reference of a text, decimal or hexadecimal. */
const NUMERIC = /&#(?:[xX]([0-9a-fA-F]+)|([0-9]+));/g

/**
 * A candidate character the parser cannot be made to produce from `texts`:
 * one that none holds and none names by a numeric character reference.
 * `null` when every candidate is ruled out.
 */
function unused(texts: readonly string[]): string | null {
  const named = new Set<number>()
  for (const text of texts) {
    for (const [, hexadecimal, decimal] of text.matchAll(NUMERIC)) {
      named.add(hexadecimal === undefined ? Number.parseInt(decimal!, 10) : Number.parseInt(hexadecimal, 16))
    }
  }
  const upper = texts.map((text) => text.toUpperCase())
  for (let code = FIRST; code <= LAST; code += 1) {
    const candidate = String.fromCharCode(code)
    const encoded = encodeURIComponent(candidate)
    const written = texts.some((text) => text.includes(candidate)) || upper.some((text) => text.includes(encoded))
    if (!named.has(code) && !written) return candidate
  }
  return null
}

/** The characters a destination keeps as they are, as the parser writes a URI. */
const KEPT_IN_URI = /^[\w\-!#$&()*+,./:;=?@~']$/

/**
 * `text` as the parser writes it in a destination: a percent-encoded octet
 * and the characters of a URI stay, and every other character is
 * percent-encoded.
 */
function inUri(text: string): string {
  let written = ''
  const characters = [...text]
  characters.forEach((character, index) => {
    const octet = character === '%' && /^[0-9a-fA-F]{2}$/.test(characters.slice(index + 1, index + 3).join(''))
    if (octet || KEPT_IN_URI.test(character)) written += character
    else {
      try {
        written += encodeURIComponent(character)
      } catch {
        // Half of a surrogate pair, which no encoding has.
        written += '%EF%BF%BD'
      }
    }
  })
  return written
}

function numbered(index: number): string {
  let written = ''
  for (let place = DIGITS - 1; place >= 0; place -= 1) {
    written += String.fromCharCode(DIGIT + ((index >> (4 * place)) & 0xf))
  }
  return written
}

function numberOf(written: string): number {
  let index = 0
  for (const digit of written) index = index * 16 + (digit.charCodeAt(0) - DIGIT)
  return index
}

/**
 * `pieces` as one text to parse, `clean` applied to the text of each.
 *
 * `clean` is whatever is done to the text before it is parsed — the page
 * replaces the characters it draws as stand-ins by marks of its own
 * (`components/Markdown.tsx`) — and `reserved` holds the characters such
 * marks are made of: the placeholders are written with none of them, so
 * the two never read as one another.
 *
 * `null` when the references cannot be given placeholders — there are more
 * distinct references than a placeholder numbers, or every candidate character
 * is in the text: the caller then parses the text as it is, without links.
 */
export function mark(pieces: readonly Piece[], clean: (text: string) => string, reserved = ''): Placed | null {
  // The text is cleaned before the character is chosen: what cleaning
  // drops could otherwise stand inside a character reference and hide it.
  // Whatever else is done to the text before it is parsed belongs in
  // `clean`, for the same reason: the character is chosen for the text as
  // the parser gets it.
  const cleaned = pieces.map((piece) => clean(piece.text))
  // One placeholder for each reference that reads the same and names the
  // same item, wherever it stands: two places that are one text in the
  // description are one text for the parser, which matches the label of
  // a link to its definition by their text.
  const distinct: Array<Extract<Piece, { kind: 'reference' }>> = []
  const numbers = new Map<string, number>()
  const numberAt = pieces.map((piece, index) => {
    if (piece.kind !== 'reference') return -1
    const key = `${piece.item}\n${cleaned[index]!}`
    let number = numbers.get(key)
    if (number === undefined) {
      number = distinct.length
      numbers.set(key, number)
      distinct.push({ ...piece, text: cleaned[index]! })
    }
    return number
  })
  if (distinct.length > 16 ** DIGITS) return null
  const first = unused([...cleaned, reserved])
  if (first === null) return null
  const source = pieces
    .map((piece, index) => (piece.kind === 'text' ? cleaned[index]! : first + numbered(numberAt[index]!)))
    .join('')
  const placeholder = () => new RegExp(`${first}([\\uE000-\\uE00F]{${DIGITS}})`, 'gu')
  // U+E000 to U+E00F percent-encoded: `%EE%80%80` to `%EE%80%8F`.
  const encodedPlaceholder = () => new RegExp(`${encodeURIComponent(first)}((?:%EE%80%8[0-9A-F]){${DIGITS}})`, 'g')
  const referenceAt = (written: string) => distinct[numberOf(written)]
  return {
    source,
    split(text) {
      const parts: Array<string | Extract<Piece, { kind: 'reference' }>> = []
      let at = 0
      for (const found of text.matchAll(placeholder())) {
        const reference = referenceAt(found[1]!)
        // Only a placeholder written here names a reference.
        if (reference === undefined) continue
        if (found.index > at) parts.push(text.slice(at, found.index))
        parts.push(reference)
        at = found.index + found[0].length
      }
      if (at < text.length) parts.push(text.slice(at))
      return parts
    },
    plain(text) {
      return text
        .replace(placeholder(), (whole, written: string) => referenceAt(written)?.text ?? whole)
        .replace(encodedPlaceholder(), (whole, encoded: string) => {
          const reference = referenceAt(decodeURIComponent(encoded))
          return reference === undefined ? whole : inUri(reference.text)
        })
    },
  }
}
