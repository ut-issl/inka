/**
 * A description, rendered as CommonMark with one addition: a table written
 * in the syntax of GitHub Flavored Markdown is drawn as a table.
 *
 * Only the table is added ({@link tables}). The other extensions of that
 * dialect stay off: a bare URL is not made a link the text does not show
 * as one, and `~~text~~`, `- [ ]` and a footnote are the text they are.
 *
 * Rendering is for reading and must not hide or alter contract content:
 *
 * - raw HTML in a description is shown as the text it is, never interpreted;
 * - no remote resource is loaded — an image is shown as its alternative text
 *   and its destination;
 * - a link shows where it leads, beside its text — the destination as it was
 *   written, even one that is not safe to follow, which is then not a link;
 * - the title of a link or an image is shown as text, not left to a tooltip;
 * - a table is drawn whole, in a box of its own that scrolls sideways when
 *   the table is wider than the text around it, so that it widens nothing;
 * - a reference to an item is its display name, as text: Markdown in a
 *   display name is not interpreted, so every character of it is shown.
 *
 * A description that is handed over in pieces (`Piece`) has its references
 * drawn as links to their items ({@link ItemReference}). The pieces joined
 * are the text; a reference goes through the parser as a placeholder that
 * text cannot write (`text/references.ts`) and is put back here, as an
 * element where it stands by itself and as its display name alone inside
 * the text of a Markdown link, in a destination and wherever else text is
 * shown as text: the link written around it wins.
 *
 * A place that holds no link of its own — a preview, a card of the graph —
 * draws every reference as its display name alone (`references="names"`),
 * and a preview draws a Markdown link as its text and its destination
 * without making it one (`anchors={false}`).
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
 *
 * The two kinds of mark do not meet. The characters are replaced by their
 * marks first, in every piece and in every display name, and the
 * placeholder of a reference is chosen for the text as it then is, from
 * characters that neither that text nor the mark holds. In the tree the
 * references are put back first, each display name still carrying its
 * marks, and the stand-ins after, so a display name shows its stand-ins
 * wherever it is drawn: in a link, in a destination, in a title.
 */

import { type ReactNode, useMemo } from 'react'
import { gfmTableFromMarkdown } from 'mdast-util-gfm-table'
import { gfmTable } from 'micromark-extension-gfm-table'
import ReactMarkdown, { defaultUrlTransform, type Components } from 'react-markdown'

import type { Piece } from '../generated/Piece'
import { mark, type Placed } from '../text/references'
import { drawn, STAND_IN_CLASS, standInLabel } from '../text/shown'
import { isStoodIn, type Run, runs, standIn } from '../text/standIn'
import { ItemReference } from './ItemReference'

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

/**
 * Has the parser read the table syntax of GitHub Flavored Markdown, and
 * nothing else of that dialect: the two pieces the whole extension is made
 * of for tables, registered by themselves.
 *
 * A cell is read after the marks are in the text. Neither a mark of a
 * character (`marked`) nor the placeholder of a reference
 * (`text/references.ts`) holds a `|`, a backslash or a line ending, so
 * neither ends a cell, and a display name is put back into its cell after
 * the table is read: a `|` in a display name is text of that cell.
 *
 * No cell that is written is left out. The parser keeps every cell of a
 * row, but a row is drawn with as many cells as the table has columns by
 * its delimiter row (`align`), and a row that writes more would lose the
 * rest without a word. So the columns of a table are made as many as its
 * widest row has cells: the head and every shorter row are then drawn
 * with empty cells to that width, and the columns the delimiter row does
 * not name say nothing of their alignment.
 */
function tables(this: { data(): object }) {
  const data = this.data() as { micromarkExtensions?: unknown[]; fromMarkdownExtensions?: unknown[] }
  ;(data.micromarkExtensions ??= []).push(gfmTable())
  ;(data.fromMarkdownExtensions ??= []).push(gfmTableFromMarkdown())
  return (tree: ParsedNode) => widen(tree)
}

/** A node of the Markdown the parser read, as far as {@link widen} reads it. */
interface ParsedNode {
  type: string
  align?: Array<string | null> | null
  children?: ParsedNode[]
}

/** Gives every table of `node` as many columns as its widest row has cells. */
function widen(node: ParsedNode): void {
  if (node.type === 'table') {
    const widest = Math.max(0, ...(node.children ?? []).map((row) => row.children?.length ?? 0))
    const align = [...(node.align ?? [])]
    while (align.length < widest) align.push(null)
    node.align = align
  }
  node.children?.forEach(widen)
}

const remarkPlugins = [tables]

/** The class that lays a cell out as its column is aligned; none for a column that says nothing. */
function aligned(align: unknown): string | undefined {
  return align === 'left' || align === 'center' || align === 'right' ? `md-align-${align}` : undefined
}

const components: Components = {
  // A table wider than the text around it scrolls in its own box. The box
  // takes the keyboard, so that the columns out of sight are reached
  // without a pointer: a table holds nothing else that would.
  table({ children }) {
    return (
      <div className="md-table" role="region" aria-label="Table" tabIndex={0}>
        <table>{children}</table>
      </div>
    )
  },
  // The alignment is read from the parsed cell and written as a class: the
  // library would write it as a style of the element, and the page keeps
  // its styles in its style sheet.
  th({ children, node }) {
    return <th className={aligned(node?.properties.align)}>{children}</th>
  },
  td({ children, node }) {
    return <td className={aligned(node?.properties.align)}>{children}</td>
  },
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

/**
 * How a link is drawn where nothing may be followed, as in a preview: its
 * text, its title and where it leads, all as text.
 */
const unlinked: Components = {
  ...components,
  a({ href, title, children }) {
    return (
      <>
        <span className="md-unlinked">{children}</span>
        <Title title={title} />
        <Destination pieces={typeof href === 'string' ? unmarkedDestination(href) : []} />
      </>
    )
  },
}

/** The element a reference to an item is in the parsed tree. Text cannot write one: raw HTML is not parsed. */
const REFERENCE = 'inka-item-reference'

/**
 * Puts the references of a description back where their placeholders are
 * in the parsed tree: an element of its own in running text, and the
 * display name alone inside a link, in an attribute, and in anything else
 * that holds text. With `names`, every reference is its display name alone.
 *
 * A display name is put back as it was parsed around: with the marks of
 * the characters that are drawn as stand-ins, which {@link standInsParsed}
 * draws after, as it does for any other text.
 */
function placeReferences(placed: Placed, names: boolean) {
  const plain = (value: unknown): unknown =>
    typeof value === 'string' ? placed.plain(value) : Array.isArray(value) ? value.map(plain) : value
  const visit = (node: TreeNode, linked: boolean): void => {
    for (const [name, value] of Object.entries(node.properties ?? {})) {
      ;(node.properties as Record<string, unknown>)[name] = plain(value)
    }
    if (node.children === undefined) {
      node.value = plain(node.value)
      return
    }
    const inLink = linked || (node.type === 'element' && node.tagName === 'a')
    node.children = node.children.flatMap((child): TreeNode[] => {
      if (child.type !== 'text' || typeof child.value !== 'string' || inLink) {
        visit(child, inLink)
        return [child]
      }
      return placed.split(child.value).map((part) =>
        typeof part === 'string'
          ? { type: 'text', value: part }
          : {
              type: 'element',
              tagName: REFERENCE,
              properties: { item: part.item },
              children: [{ type: 'text', value: part.text }],
            },
      )
    })
  }
  // Where references are names only, the whole text is read as the text of a link is.
  return () => (tree: TreeNode) => visit(tree, names)
}

/** How a reference is drawn: the link to its item, around its display name. */
const withReferences = {
  ...components,
  [REFERENCE]: ({ item, children }: { item?: unknown; children?: unknown }) => (
    <ItemReference item={typeof item === 'string' ? item : ''}>{children as never}</ItemReference>
  ),
} as Components

/** Destinations reach the renderers as written; each decides what is safe. */
const asWritten = (url: string): string => url

interface Props {
  readonly text: string
  /** `text` cut where its references to items stand. */
  readonly pieces?: readonly Piece[] | null | undefined
  /**
   * What a reference is drawn as: a link to its item, or, with `names`, its
   * display name alone — for a place that holds no link of its own, such
   * as a preview or a card. Either way the display name is text, and
   * Markdown in it is not interpreted.
   */
  readonly references?: 'links' | 'names'
  /** Whether a Markdown link is followed; where not, it is its text and its destination. */
  readonly anchors?: boolean
}

export function Markdown({ text, pieces, references = 'links', anchors = true }: Props) {
  // The pieces are drawn only when they are the text: what is on screen is
  // then the text with links, and never another text.
  const placed = useMemo(() => {
    if (pieces == null || !pieces.some((piece) => piece.kind === 'reference')) return null
    if (pieces.map((piece) => piece.text).join('') !== text) return null
    // The characters drawn as stand-ins are marked first, and the
    // placeholders chosen for the text as it then is, with no character
    // of the mark.
    return mark(pieces, marked, MARK)
  }, [text, pieces])
  const names = references === 'names'
  // The references are put back first, their display names still marked;
  // the stand-ins are drawn after, in them as in the rest of the text.
  const plugins = useMemo(
    () => (placed === null ? [standInsParsed] : [placeReferences(placed, names), standInsParsed]),
    [placed, names],
  )
  return (
    <div className="md">
      <ReactMarkdown
        components={!anchors ? unlinked : placed === null || names ? components : withReferences}
        remarkPlugins={remarkPlugins}
        rehypePlugins={plugins}
        urlTransform={asWritten}
      >
        {placed === null ? marked(text) : placed.source}
      </ReactMarkdown>
    </div>
  )
}
