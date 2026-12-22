/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

import { describe, expect, test } from 'vitest'

// The test runner hands a style sheet to a test empty, so it is read as a
// file, from `web/`, where the tests run.
const css = readFileSync(join(process.cwd(), 'src', 'styles', 'app.css'), 'utf8')

/** The value a custom property gets in the first rule whose selector starts with `selector`. */
function token(selector: string, name: string): string {
  const start = css.indexOf(`${selector}`)
  expect(start, selector).toBeGreaterThanOrEqual(0)
  const body = css.slice(css.indexOf('{', start), css.indexOf('}', start))
  const found = new RegExp(`${name}:\\s*(#[0-9a-f]{6})`).exec(body)
  expect(found, `${selector} ${name}`).not.toBeNull()
  return found![1]!
}

/** The contrast ratio of two colours, as WCAG 2 defines it. */
function contrast(one: string, other: string): number {
  const luminance = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((at) => {
      const channel = parseInt(hex.slice(at, at + 2), 16) / 255
      return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4
    })
    return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
  }
  const [light, dark] = [luminance(one), luminance(other)].sort((a, b) => b - a)
  return (light! + 0.05) / (dark! + 0.05)
}

describe('the backgrounds of the sides and of a defeater', () => {
  const backgrounds = ['--pro-surface', '--con-surface', '--standing-surface', '--resolved-surface'].map((name) => [
    name,
    token(':root', name),
  ])
  // Every ink a text on them is drawn in: the darkened ones as these
  // backgrounds redefine them, the others as the page defines them.
  const tinted = '.local--side-pro,'
  const inks = [
    ['ink', token(':root', '--ink')],
    ['id', token(':root', '--id')],
    ['changed_since_accepted', token(':root', '--state-changed')],
    ['held', token(':root', '--state-held')],
    ['pro ink', token(':root', '--pro-ink')],
    ['con ink', token(':root', '--con-ink')],
    ['muted', token(tinted, '--muted')],
    ['blocked', token(tinted, '--state-blocked')],
    ['not_accepted', token(tinted, '--state-not-accepted')],
    ['established', token(tinted, '--state-established')],
  ]

  test.each(backgrounds)('every ink reads at 4.5:1 or more on %s', (_name, background) => {
    for (const [name, ink] of inks) expect(contrast(ink!, background!), name).toBeGreaterThanOrEqual(4.5)
  })

  test.each([
    ['objective', '.card--defeater_standing.card--objective'],
    ['bind', '.card--defeater_standing.card--bind'],
    ['fiat', '.card--defeater_standing.card--fiat'],
    ['structure', '.card--structure'],
  ])('the word of the mode %s reads at 4.5:1 or more on a defeater card', (_mode, selector) => {
    const ink = token(selector, '--mode')
    for (const name of ['--standing-surface', '--resolved-surface']) {
      expect(contrast(ink, token(':root', name)), name).toBeGreaterThanOrEqual(4.5)
    }
  })

  test('the key of a comment reads at 4.5:1 or more on either side', () => {
    const key = /\.local__key\s*\{[^}]*color:\s*(#[0-9a-f]{6})/.exec(css)![1]!
    for (const name of ['--pro-surface', '--con-surface']) {
      expect(contrast(key, token(':root', name)), name).toBeGreaterThanOrEqual(4.5)
    }
  })
})
