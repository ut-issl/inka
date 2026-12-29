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
 * - the title of a link or an image is shown as text, not left to a tooltip;
 * - a reference to an item is its display name, as text: Markdown in a
 *   display name is not interpreted, so every character of it is shown.
 *
 * A description that is handed over in pieces (`Piece`) has its references
 * drawn as links to their items ({@link ItemReference}). The pieces joined
 * are the text; a reference goes through the parser as a stand-in that text
 * cannot write (`text/references.ts`) and is put back here, as an element
 * where it stands by itself and as its display name alone inside the text
 * of a Markdown link, in a destination and wherever else text is shown as
 * text: the link written around it wins.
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
 * how those cases are drawn. Text is neutralized twice: the source before it
 * is parsed, and every piece of text and every shown attribute after — where
 * a character reference such as `&#x202E;` has become the character it names.
 */

import { useMemo } from 'react'
import ReactMarkdown, { defaultUrlTransform, type Components } from 'react-markdown'

import type { Piece } from '../generated/Piece'
import { neutralize } from '../text/neutralize'
import { mark, type Marked } from '../text/references'
import { ItemReference } from './ItemReference'

/** A node of the tree the description is parsed into, as far as this file reads it. */
interface TreeNode {
  type: string
  tagName?: string
  value?: unknown
  properties?: Record<string, unknown>
  children?: TreeNode[]
}

/**
 * Neutralizes the parsed description: every text node, and every string
 * attribute, after character references have been decoded.
 */
function neutralizeParsed() {
  const visit = (node: TreeNode): void => {
    if (typeof node.value === 'string') node.value = neutralize(node.value)
    for (const [name, value] of Object.entries(node.properties ?? {})) {
      if (typeof value === 'string') (node.properties as Record<string, unknown>)[name] = neutralize(value)
    }
    node.children?.forEach(visit)
  }
  return visit
}

/** The title a link or an image carries, shown as the text it is. */
function Title({ title }: { title: unknown }) {
  if (typeof title !== 'string' || title === '') return null
  return <span className="md-title">“{title}”</span>
}

const components: Components = {
  img({ alt, src, title }) {
    return (
      <span className="md-image">
        <span className="md-image__label">image</span>
        {alt ? <span className="md-image__alt">{alt}</span> : null}
        <Title title={title} />
        {typeof src === 'string' && src ? <code className="md-destination">{src}</code> : null}
      </span>
    )
  },
  a({ href, title, children }) {
    // The destination is shown as written. It is followed only when it is
    // safe to: what the library would have refused becomes plain text.
    const safe = typeof href === 'string' && href !== '' && defaultUrlTransform(href) !== ''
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
        {href ? <code className="md-destination">{href}</code> : null}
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
        {href ? <code className="md-destination">{href}</code> : null}
      </>
    )
  },
}

/** The element a reference to an item is in the parsed tree. Text cannot write one: raw HTML is not parsed. */
const REFERENCE = 'inka-item-reference'

/**
 * Puts the references of a description back where their stand-ins are in
 * the parsed tree: an element of its own in running text, and the display
 * name alone inside a link, in an attribute, and in anything else that
 * holds text. With `names`, every reference is its display name alone.
 */
function placeReferences(marked: Marked, names: boolean) {
  const plain = (value: unknown): unknown =>
    typeof value === 'string' ? marked.plain(value) : Array.isArray(value) ? value.map(plain) : value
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
      return marked.split(child.value).map((part) =>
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
  const marked = useMemo(() => {
    if (pieces == null || !pieces.some((piece) => piece.kind === 'reference')) return null
    if (pieces.map((piece) => piece.text).join('') !== text) return null
    return mark(pieces, neutralize)
  }, [text, pieces])
  const names = references === 'names'
  const plugins = useMemo(
    () => (marked === null ? [neutralizeParsed] : [neutralizeParsed, placeReferences(marked, names)]),
    [marked, names],
  )
  return (
    <div className="md">
      <ReactMarkdown
        components={!anchors ? unlinked : marked === null || names ? components : withReferences}
        rehypePlugins={plugins}
        urlTransform={asWritten}
      >
        {marked === null ? neutralize(text) : marked.source}
      </ReactMarkdown>
    </div>
  )
}
