import { describe, expect, test } from 'vitest'

/**
 * Text from the argument becomes markup in one place.
 *
 * A description is rendered by `Markdown` (`components/Markdown.tsx`) and by
 * nothing else; every other piece of text — a comment, an id, an evidence
 * target, the comment of a record — is handed to React as a string, which
 * React writes as a text node. The one element such text gets is the
 * stand-in of a character that is not drawn as written (`text/shown.tsx`),
 * which this code makes itself: its content is a code point, never text of
 * the argument. So there is one function to test with text
 * that tries to act, and these tests keep it that way: they read the sources
 * and fail when a second way from text to markup appears.
 */

const sources = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true })

/** The application's own sources: not the tests, and not what is generated from Rust. */
const application = Object.entries(sources).filter(
  ([path]) => !/\.test\.tsx?$/.test(path) && !path.startsWith('../test/') && !path.startsWith('../generated/'),
)

describe('the way from text to markup', () => {
  test('the sources are found', () => {
    expect(application.map(([path]) => path)).toContain('../components/Markdown.tsx')
    expect(application.length).toBeGreaterThan(10)
  })

  test('only the description renderer parses text into markup', () => {
    const parsing = /from '(react-markdown|remark[\w-]*|rehype[\w-]*|micromark[\w-]*|mdast[\w-]*|marked|markdown-it|dompurify)'/
    const importers = application.filter(([, source]) => parsing.test(source)).map(([path]) => path)

    expect(importers).toEqual(['../components/Markdown.tsx'])
  })

  test('the description renderer does not interpret raw HTML', () => {
    const [, renderer] = application.find(([path]) => path === '../components/Markdown.tsx')!

    expect(renderer).not.toMatch(/rehype-raw|allowDangerousHtml|skipHtml/)
  })

  test('nothing writes a string into the page as markup or runs one as script', () => {
    const escapes =
      /dangerouslySetInnerHTML|\.innerHTML|\.outerHTML|insertAdjacentHTML|document\.write|createContextualFragment|DOMParser|\beval\(|new Function\(|\.srcdoc|setAttribute\(/
    const offenders = application.filter(([, source]) => escapes.test(source)).map(([path]) => path)

    expect(offenders).toEqual([])
  })
})
