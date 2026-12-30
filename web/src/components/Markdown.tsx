/**
 * A description, rendered as CommonMark.
 *
 * Rendering is for reading and must not hide or alter contract content:
 *
 * - raw HTML in a description is shown as the text it is, never interpreted;
 * - no remote resource is loaded — an image is shown as its alternative text
 *   and its destination;
 * - a link shows where it leads, beside its text — the destination as it was
 *   written, even one that is not safe to follow, which is then not a link;
 * - the title of a link or an image is shown as text, not left to a tooltip.
 *
 * This is the one function through which text from the argument becomes
 * markup. Everything else — a comment, an id, an evidence target, the comment
 * of a record — is written as a text node (`text/markup.test.ts` holds the
 * sources to that), so text that tries to run script or load a resource has
 * this one place to be tested against (`test/hostile.ts`).
 *
 * The parsing and the safe rendering are the library's; this file only says
 * how those cases are drawn, and keeps the characters that are not drawn as
 * written (`text/standIn.ts`) out of the parser's hands: each is drawn as its
 * stand-in, the same element the source of the description shows for it.
 *
 * - Before the text is parsed, each such character is replaced by a mark the
 *   parser reads as an ordinary letter, so none is folded as white space,
 *   replaced, or taken for a line ending, and none is lost.
 * - After, every mark in the tree becomes the stand-in, and so does every
 *   such character that parsing itself produced, from a character reference
 *   such as `&#x202E;`.
 *
 * The stand-in is put into the tree as an element, never into the text that
 * is parsed, so no description can write one: `<U+202E>` typed in a
 * description is the text it is.
 */

import type { ReactNode } from 'react'
import ReactMarkdown, { defaultUrlTransform, type Components } from 'react-markdown'

import { drawn, STAND_IN_CLASS, standInLabel } from '../text/shown'
import { isStoodIn, type Run, runs, standIn } from '../text/standIn'

/** A node of the tree the description is parsed into, as far as this file reads it. */
interface TreeNode {
  type: string
  value?: unknown
  tagName?: string
  properties?: Record<string, unknown>
  children?: TreeNode[]
}

/**
 * What marks a character taken out before parsing: private-use characters
 * drawn anew for each load of the page, so no description can be written to
 * hold the mark. The character after it names the one taken out.
 */
const MARK = Array.from(crypto.getRandomValues(new Uint16Array(8)), (unit) =>
  String.fromCharCode(0xe000 + (unit % 0x1900)),
).join('')

/** A destination is percent-encoded by the parser, and the mark with it. */
const MARK_IN_DESTINATION = encodeURIComponent(MARK)

/** Where the character that names the one taken out is: its code point above this, in a private-use plane. */
const NAMING = 0xf0000

/** The length of a naming character, percent-encoded: four bytes. */
const NAMING_IN_DESTINATION = 12

/** `text` with each character that is not drawn as written replaced by the mark and its name. */
function marked(text: string): string {
  return runs(text)
    .map((run) => (typeof run === 'string' ? run : MARK + String.fromCodePoint(NAMING + run.standIn)))
    .join('')
}

/**
 * The pieces of a text out of the parsed tree: each mark is the character it
 * was put for, and a character parsing produced is found as in any text.
 */
function unmarked(text: string): Run[] {
  return text.split(MARK).flatMap((piece, index) => {
    if (index === 0) return runs(piece)
    const naming = piece.codePointAt(0)
    if (naming !== undefined && isStoodIn(naming - NAMING)) {
      return [{ standIn: naming - NAMING }, ...runs(piece.slice(String.fromCodePoint(naming).length))]
    }
    // Not a mark of this file's: text, shown as what it is.
    return runs(MARK + piece)
  })
}

/** The pieces of a destination, in which the parser has percent-encoded the marks. */
function unmarkedDestination(destination: string): Run[] {
  const decoded = destination
    .split(MARK_IN_DESTINATION)
    .map((piece, index) => {
      if (index === 0) return piece
      try {
        return MARK + decodeURIComponent(piece.slice(0, NAMING_IN_DESTINATION)) + piece.slice(NAMING_IN_DESTINATION)
      } catch {
        return MARK_IN_DESTINATION + piece
      }
    })
    .join('')
  return unmarked(decoded)
}

/** The attributes the renderers below draw themselves, from the pieces. */
const DRAWN_BELOW = new Set(['href', 'src', 'title', 'alt'])

/** A stand-in as a node of the tree: the element `StandIn` renders. */
function standInNode(codePoint: number): TreeNode {
  return {
    type: 'element',
    tagName: 'span',
    properties: { className: [STAND_IN_CLASS], role: 'img', ariaLabel: standInLabel(codePoint) },
    children: [{ type: 'text', value: standIn(codePoint) }],
  }
}

/**
 * Puts the stand-ins into the parsed description: every piece of text — raw
 * HTML among it, which is shown as the text it is — becomes its pieces, and
 * every attribute that is not drawn below carries its stand-ins as text.
 */
function standInsParsed() {
  const visit = (node: TreeNode): void => {
    const properties = node.properties ?? {}
    for (const [name, value] of Object.entries(properties)) {
      if (DRAWN_BELOW.has(name)) continue
      if (typeof value === 'string') properties[name] = unmarked(value).map(text).join('')
      else if (Array.isArray(value)) {
        properties[name] = value.map((item: unknown) =>
          typeof item === 'string' ? unmarked(item).map(text).join('') : item,
        )
      }
    }
    if (node.children === undefined) return
    node.children = node.children.flatMap((child) => {
      if (typeof child.value !== 'string') {
        visit(child)
        return [child]
      }
      return unmarked(child.value).map(
        (run): TreeNode => (typeof run === 'string' ? { type: 'text', value: run } : standInNode(run.standIn)),
      )
    })
  }
  return visit
}

/** A piece as bare text. */
function text(run: Run): string {
  return typeof run === 'string' ? run : standIn(run.standIn)
}

/** An attribute of the parsed description, drawn. */
function attribute(value: string): ReactNode {
  return drawn(unmarked(value))
}

/** The title a link or an image carries, shown as the text it is. */
function Title({ title }: { title: unknown }) {
  if (typeof title !== 'string' || title === '') return null
  return <span className="md-title">“{attribute(title)}”</span>
}

/** Where a link or an image points, shown as it was written. */
function Destination({ pieces }: { pieces: readonly Run[] }) {
  if (pieces.length === 0) return null
  return <code className="md-destination">{drawn(pieces)}</code>
}

const components: Components = {
  img({ alt, src, title }) {
    return (
      <span className="md-image">
        <span className="md-image__label">image</span>
        {alt ? <span className="md-image__alt">{attribute(alt)}</span> : null}
        <Title title={title} />
        <Destination pieces={typeof src === 'string' ? unmarkedDestination(src) : []} />
      </span>
    )
  },
  a({ href, title, children }) {
    const pieces = typeof href === 'string' ? unmarkedDestination(href) : []
    // The destination is shown as written. It is followed only when it is
    // safe to, and only when it is drawn whole as written: what the library
    // would have refused becomes plain text, and so does a destination that
    // holds a stand-in, which would lead somewhere other than where it reads.
    const safe =
      typeof href === 'string' &&
      href !== '' &&
      pieces.every((piece) => typeof piece === 'string') &&
      defaultUrlTransform(href) !== ''
    return (
      <>
        {safe ? (
          <a href={href} target="_blank" rel="noreferrer noopener">
            {children}
          </a>
        ) : (
          <span className="md-unlinked">{children}</span>
        )}
        <Title title={title} />
        <Destination pieces={pieces} />
      </>
    )
  },
}

/** Destinations reach the renderers as written; each decides what is safe. */
const asWritten = (url: string): string => url

export function Markdown({ text }: { text: string }) {
  return (
    <div className="md">
      <ReactMarkdown components={components} rehypePlugins={[standInsParsed]} urlTransform={asWritten}>
        {marked(text)}
      </ReactMarkdown>
    </div>
  )
}
