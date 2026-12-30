import { describe, expect, test } from 'vitest'

import type { Piece } from '../generated/Piece'
import { mark } from './references'

const text = (written: string): Piece => ({ kind: 'text', text: written })
const reference = (item: string, name: string): Piece => ({ kind: 'reference', item, text: name })

const same = (written: string) => written
/** A cleaning that takes characters out of the text, as one that drops controls would. */
const dropping = (written: string) => written.replace(/[\u0000-\u0008\u202A-\u202E]/g, '')

describe('mark', () => {
  test('writes each reference as a placeholder of private use characters, and the text as it is', () => {
    const marked = mark([text('Each '), reference('rw', 'reaction wheel'), text(' keeps its margin')], same)!

    expect(marked.source.startsWith('Each ')).toBe(true)
    expect(marked.source.endsWith(' keeps its margin')).toBe(true)
    const placeholder = marked.source.slice('Each '.length, -' keeps its margin'.length)
    expect(placeholder).toMatch(/^[\uE000-\uF8FF]{5}$/u)
    expect(marked.source).not.toContain('reaction wheel')
  })

  test('finds the references again in the text handed back, each with its item and its display name', () => {
    const pieces = [text('a '), reference('rw', 'wheel'), text(' and '), reference('aocs::layout', 'Figure 1')]
    const marked = mark(pieces, same)!

    expect(marked.split(marked.source)).toEqual(['a ', pieces[1], ' and ', pieces[3]])
    expect(marked.plain(marked.source)).toBe('a wheel and Figure 1')
  })

  test('hands back text without a placeholder as it is', () => {
    const marked = mark([text('plain '), reference('rw', 'wheel')], same)!

    expect(marked.split('nothing here')).toEqual(['nothing here'])
    expect(marked.split('')).toEqual([])
    expect(marked.plain('nothing here')).toBe('nothing here')
  })

  test('starts its placeholders with a character the text does not hold', () => {
    // The text holds the first candidates, and the digits a placeholder is numbered in.
    const hostile = '\uE100\uE000\uE000\uE000\uE000 and \uE101\uE000\uE000\uE000\uE001'
    const marked = mark([reference('rw', 'wheel'), text(hostile)], same)!

    // What the text wrote is handed back as text, and names no item.
    expect(marked.split(marked.source)).toEqual([reference('rw', 'wheel'), hostile])
    expect(marked.source.startsWith('\uE102')).toBe(true)
  })

  test('does not start its placeholders with a character the text names by a character reference', () => {
    // A parser decodes these to U+E100 and U+E101: the text could write a placeholder with them.
    const hostile = '&#xE100;&#57601; &#Xe102; &#x00E103;'
    const marked = mark([reference('rw', 'wheel'), text(hostile)], same)!

    expect(marked.source.startsWith('\uE104')).toBe(true)
  })

  test('chooses the character for the text as it is parsed, with what cleaning drops gone', () => {
    // The control character hides the reference until the text is cleaned.
    const marked = mark([reference('rw', 'wheel'), text('&#xE1\u000100;')], dropping)!

    expect(marked.source).toBe('\uE101\uE000\uE000\uE000\uE000&#xE100;')
  })

  test('a placeholder that numbers no reference names none', () => {
    const marked = mark([text('plain'), reference('rw', 'wheel')], same)!
    const first = marked.source.slice('plain'.length, 'plain'.length + 1)
    const forged = `${first}\uE000\uE000\uE000\uE001`

    expect(marked.split(forged)).toEqual([forged])
    expect(marked.plain(forged)).toBe(forged)
  })

  test('references that read the same and name the same item share one placeholder, and others do not', () => {
    const pieces = [
      reference('rw', 'wheel'),
      text(' '),
      reference('rw', 'wheel'),
      text(' '),
      reference('spare', 'wheel'),
      text(' '),
      reference('rw', 'reaction wheel'),
    ]
    const marked = mark(pieces, same)!
    const [first, again, other, renamed] = marked.source.split(' ')

    // The parser reads the two places as one text, as it does in the description.
    expect(again).toBe(first)
    expect(new Set([first, other, renamed]).size).toBe(3)
    expect(marked.split(marked.source)).toEqual(pieces.map((piece) => (piece.kind === 'text' ? piece.text : piece)))
  })

  test('cleans the display name it hands back', () => {
    const marked = mark([reference('rw', 'wh\u202Eeel')], dropping)!

    expect(marked.plain(marked.source)).toBe('wheel')
    expect(marked.split(marked.source)).toEqual([reference('rw', 'wheel')])
  })

  test('gives no placeholders when the text rules out every candidate', () => {
    let every = ''
    for (let code = 0xe100; code <= 0xf8ff; code += 1) every += String.fromCharCode(code)

    expect(mark([text(every), reference('rw', 'wheel')], same)).toBeNull()
  })

  test('finds a placeholder the parser percent-encoded in a destination, and writes the display name as a destination has it', () => {
    const marked = mark([text('[x](https://example.org/'), reference('rw', 'r\u00E9action wheel/1'), text(')')], same)!
    const placeholder = marked.source.slice('[x](https://example.org/'.length, -1)

    expect(marked.plain(`https://example.org/${encodeURIComponent(placeholder)}`)).toBe(
      'https://example.org/r%C3%A9action%20wheel/1',
    )
  })

  test('does not start its placeholders with a character the text holds percent-encoded', () => {
    // As the parser leaves them in a destination: the text could write an encoded placeholder with them.
    const marked = mark([reference('rw', 'wheel'), text('%EE%84%80 %ee%84%81')], same)!

    expect(marked.source.startsWith('\uE102')).toBe(true)
  })

  test('writes its placeholders with no character that is reserved for the marks of another', () => {
    // The first candidates are reserved, and are not in the text.
    const marked = mark([reference('rw', 'wheel'), text(' plain')], same, '\uE100\uE101\uE102')!

    expect(marked.source.startsWith('\uE103')).toBe(true)
  })
})
