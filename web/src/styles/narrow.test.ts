/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

import { describe, expect, test } from 'vitest'

// The test runner hands a style sheet to a test empty, so it is read as a
// file, from `web/`, where the tests run.
const css = readFileSync(join(process.cwd(), 'src', 'styles', 'app.css'), 'utf8')

/** The rules of the narrow screen: selectors and declarations. */
function narrowRules(): Array<{ selectors: string[]; body: string }> {
  const start = css.indexOf('@media (max-width: 719.98px)')
  expect(start).toBeGreaterThanOrEqual(0)
  // The block runs to the brace that closes it.
  let depth = 0
  let end = css.indexOf('{', start)
  for (let at = end; at < css.length; at += 1) {
    if (css[at] === '{') depth += 1
    if (css[at] === '}') depth -= 1
    if (depth === 0) {
      end = at
      break
    }
  }
  const block = css.slice(css.indexOf('{', start) + 1, end).replace(/\/\*[\s\S]*?\*\//g, '')
  return [...block.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((rule) => ({
    selectors: rule[1]!.split(',').map((selector) => selector.trim()),
    body: rule[2]!,
  }))
}

describe('the narrow screen', () => {
  test('keeps the whitespace of every part of a local view as the part has it', () => {
    // A rule over every element of a local view sets no `white-space`: a
    // description's source and a comment's lines keep theirs.
    for (const rule of narrowRules()) {
      if (rule.selectors.some((selector) => /\.local \*$/.test(selector))) {
        expect(rule.body, rule.selectors.join(', ')).not.toMatch(/white-space/)
      }
    }
  })

  test('breaks a long word of a hold shown whole, its stored text included', () => {
    const wraps = narrowRules().find(
      (rule) => rule.selectors.includes('.review--format-2 .hold *') && /overflow-wrap:\s*anywhere/.test(rule.body),
    )
    expect(wraps).toBeDefined()
  })
})
