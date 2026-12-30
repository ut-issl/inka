import { describe, expect, test } from 'vitest'

import { STOOD_IN } from '../generated/standIns'
import { isStoodIn, plain, runs, standIn } from './standIn'

describe('the characters drawn as a stand-in', () => {
  test('are the controls but tab and line feed, and the bidirectional controls', () => {
    for (let codePoint = 0; codePoint <= 0xffff; codePoint += 1) {
      const character = String.fromCharCode(codePoint)
      const control = /\p{Cc}/u.test(character) && character !== '\t' && character !== '\n'
      const bidirectional = /[‪-‮⁦-⁩]/u.test(character)
      expect(isStoodIn(codePoint), standIn(codePoint)).toBe(control || bidirectional)
    }
  })

  test('are each one UTF-16 unit, so a text is read unit by unit', () => {
    for (const [, last] of STOOD_IN) expect(last).toBeLessThan(0xd800)
  })
})

describe('a stand-in', () => {
  test('is the code point in uppercase, of four digits at least', () => {
    expect(standIn(0x1b)).toBe('<U+001B>')
    expect(standIn(0x202e)).toBe('<U+202E>')
    expect(standIn(0x9f)).toBe('<U+009F>')
  })
})

describe('runs', () => {
  test('splits a text into what is drawn as written and the stand-ins', () => {
    expect(runs('a\u001b[31m‮⁦b')).toEqual([
      'a',
      { standIn: 0x1b },
      '[31m',
      { standIn: 0x202e },
      { standIn: 0x2066 },
      'b',
    ])
    expect(runs('')).toEqual([])
    expect(runs('\u007f')).toEqual([{ standIn: 0x7f }])
  })

  test('keeps tabs, line breaks and the joiners emoji are built from as text', () => {
    const text = 'a\tb\nc 👩‍🚀 ‎'
    expect(runs(text)).toEqual([text])
  })

  test('leaves no character of the text out', () => {
    const text = '\u0000one\r\ntwo‪‬three\u0085 👩‍🚀'
    const again = runs(text)
      .map((run) => (typeof run === 'string' ? run : String.fromCharCode(run.standIn)))
      .join('')
    expect(again).toBe(text)
  })
})

describe('plain', () => {
  test('writes each stand-in as bare text, for an attribute', () => {
    expect(plain('abc‮def\u001b')).toBe('abc<U+202E>def<U+001B>')
    expect(plain('as written')).toBe('as written')
  })

  test('tells two texts apart that differ only in such a character', () => {
    expect(plain('pay‮')).not.toBe(plain('pay'))
    expect(plain('pay‮')).not.toBe(plain('pay‭'))
  })
})
