/**
 * A reference to a node: its id as a link, with a preview on hover or focus.
 *
 * The preview is supplementary — the node's mode, id, namespace, status and
 * description — and is never the only way to read anything: the link leads to
 * the node's own local view, which shows all of it and more. A preview offers
 * no decision. Opening, closing and placing it are the library's.
 */

import * as HoverCard from '@radix-ui/react-hover-card'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { Link } from 'react-router'

import type { NodeData } from '../generated/NodeData'
import { neutralize } from '../text/neutralize'
import { Markdown } from './Markdown'
import { StatusBadge } from './StatusBadge'

interface Props {
  /** The node referred to; `undefined` when the argument does not define it. */
  readonly node: NodeData | undefined
  readonly id: string
  /** Where the reference leads. */
  readonly to: string
  readonly className?: string
  /** What the link shows; the id when not given. */
  readonly children?: ReactNode
  readonly current?: boolean
}

export function NodeReference({ node, id, to, className = 'reference', children, current = false }: Props) {
  if (!node) {
    return (
      <Link className={className} to={to} aria-current={current ? 'true' : undefined}>
        {children ?? neutralize(id)}
      </Link>
    )
  }
  return (
    <Previewed node={node} id={id} to={to} className={className} current={current}>
      {children}
    </Previewed>
  )
}

/**
 * The link with its preview.
 *
 * Whether the preview is open is kept here, and the library only asks for
 * it to change. The library starts a timer each time the link is entered or
 * focused and remembers the last one alone: a click, which enters and then
 * focuses, leaves a timer that nothing cancels. Left to itself it opens the
 * preview after the pointer and the focus have gone, and it outlives the
 * link. So a request to open is taken only while the pointer is on the link
 * or the link has the focus, and none is taken once the link is gone.
 */
function Previewed({ node, id, to, className, children, current }: Required<Omit<Props, 'node' | 'children'>> & {
  readonly node: NodeData
  readonly children?: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const hovered = useRef(false)
  const focused = useRef(false)
  useEffect(
    () => () => {
      hovered.current = false
      focused.current = false
    },
    [],
  )
  return (
    <HoverCard.Root
      open={open}
      onOpenChange={(next) => {
        if (next && !hovered.current && !focused.current) return
        setOpen(next)
      }}
      openDelay={300}
      closeDelay={80}
    >
      <HoverCard.Trigger asChild>
        <Link
          className={className}
          to={to}
          aria-current={current ? 'true' : undefined}
          onPointerEnter={() => {
            hovered.current = true
          }}
          onPointerLeave={() => {
            hovered.current = false
          }}
          onFocus={() => {
            focused.current = true
          }}
          onBlur={() => {
            focused.current = false
          }}
        >
          {children ?? neutralize(id)}
        </Link>
      </HoverCard.Trigger>
      <HoverCard.Portal>
        <HoverCard.Content className="preview" side="right" align="start" sideOffset={10} collisionPadding={12}>
          <NodePreview node={node} />
        </HoverCard.Content>
      </HoverCard.Portal>
    </HoverCard.Root>
  )
}

/** What a preview shows of a node. */
export function NodePreview({ node }: { node: NodeData }) {
  return (
    <div className="preview__body" role="note" aria-label={`Preview of ${node.id}`}>
      <p className="preview__target">
        <span className="preview__mode">{node.mode}:</span>
        <span className="preview__id">{neutralize(node.id)}</span>
        <StatusBadge status={node.status} />
      </p>
      <p className="preview__namespace">{neutralize(node.namespace)}</p>
      {/* A reference to an item is its display name here: the local view of the node links it. */}
      <Markdown text={node.local.description} pieces={node.local.pieces} references="names" />
    </div>
  )
}
