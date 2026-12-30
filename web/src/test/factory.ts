/**
 * Builders for the small arguments the tests reason about.
 *
 * A test lists nodes and entries; {@link snapshot} assembles the page the
 * server would send for them. What the server works out — parents and the
 * order — is filled in here in the simplest way that is right
 * for a list written parents-first, which is how the tests write theirs: the
 * order is the order of the list. The real derivations are Rust's and are
 * tested there; `fixtures/*.page.json` are their output.
 */

import type { Frontend } from '../generated/Frontend'
import type { Judge } from '../generated/Judge'
import type { NodeData } from '../generated/NodeData'
import type { Piece } from '../generated/Piece'
import type { Side } from '../generated/Side'
import type { Snapshot } from '../generated/Snapshot'
import { viewOf, type ArgumentView } from '../model/view'

type Mode = NodeData['mode']

/** Comments by the anchor they are attached to, as the DSL names them. */
interface CommentSpec {
  block?: string
  children?: string
  defeaters?: string
  test?: string
  veriq?: string
  until?: string
  promote?: string
}

interface NodeSpec {
  readonly kind: 'node'
  readonly id: string
  readonly mode: Mode
  readonly namespace: string
  readonly file: string
  readonly description: string
  readonly tags: string[]
  readonly root: boolean
  /** The evidence reference, with the contract body imported for a test; none unless given. */
  readonly evidence?: { kind: 'veriq' | 'test'; target: string; body?: string }
  readonly deadline?: { until: string; promote?: Mode }
  /** The side of the node; the pro side unless a test says otherwise. */
  readonly side?: Side | null
  readonly comments: CommentSpec
}

interface EdgeSpec {
  readonly kind: 'edge'
  readonly source: string
  readonly target: string
  readonly comment: string | null
}

/** An entry of a `defeaters:` list: `target` argues against `source`. */
interface DefeaterSpec {
  readonly kind: 'defeater'
  readonly source: string
  readonly target: string
  readonly comment: string | null
}

export type Spec = NodeSpec | EdgeSpec | DefeaterSpec

type NodeOverrides = Partial<Omit<NodeSpec, 'kind' | 'id'>>

export function node(id: string, overrides: NodeOverrides = {}): Spec {
  return {
    kind: 'node',
    id,
    mode: 'structure',
    namespace: 'root',
    file: 'root.inka',
    description: `${id} description`,
    tags: [],
    root: false,
    comments: {},
    ...overrides,
  }
}

export function edge(source: string, target: string, comment?: string): Spec {
  return { kind: 'edge', source, target, comment: comment ?? null }
}

export function defeater(source: string, target: string, comment?: string): Spec {
  return { kind: 'defeater', source, target, comment: comment ?? null }
}

/** A text without a reference, as the core cuts it: one piece, or none when it is empty. */
function piecesOf(text: string): Piece[]
function piecesOf(text: string | undefined): Piece[] | null
function piecesOf(text: string | undefined): Piece[] | null {
  if (text === undefined) return null
  return text === '' ? [] : [{ kind: 'text', text }]
}

/** The page for the listed nodes and entries; nodes are listed parents-first. */
export function snapshot(specs: readonly Spec[]): Snapshot {
  const nodeSpecs = specs.filter((spec) => spec.kind === 'node')
  const edgeSpecs = specs.filter((spec) => spec.kind === 'edge')
  const defeaterSpecs = specs.filter((spec) => spec.kind === 'defeater')
  // A node lists another under either list: both are edges of the page.
  const listed = [...edgeSpecs, ...defeaterSpecs]
  const byId = new Map(nodeSpecs.map((spec) => [spec.id, spec]))
  const sorted = [...byId.keys()].sort()

  const nodes: NodeData[] = sorted.map((id) => {
    const spec = byId.get(id) as NodeSpec
    const entries = edgeSpecs.filter((entry) => entry.source === id)
    const defeaters = defeaterSpecs.filter((entry) => entry.source === id)
    const evidence = spec.evidence
    return {
      id,
      mode: spec.mode,
      namespace: spec.namespace,
      file: spec.file,
      tags: spec.tags,
      root: spec.root,
      parents: sorted.filter((parent) => listed.some((entry) => entry.source === parent && entry.target === id)),
      // The supporters, then the defeaters, as the server lists them.
      children: [...entries, ...defeaters].map((entry) => entry.target),
      below: 0,
      blamed_below: 0,
      status: { state: 'blamed', reasons: [{ cause: 'missing_acceptance' }] },
      review: { state: 'not_accepted' },
      view_hash: `sha256:${'0'.repeat(64)}`,
      side: spec.side === undefined ? 'pro' : spec.side,
      holds: [],
      holders: [],
      local: {
        id,
        mode: spec.mode,
        comment: spec.comments.block ?? null,
        description: spec.description,
        pieces: piecesOf(spec.description),
        evidence: evidence
          ? { ...evidence, comment: spec.comments[evidence.kind] ?? null, body: evidence.body ?? null }
          : null,
        children:
          entries.length > 0
            ? {
                comment: spec.comments.children ?? null,
                entries: entries.map((entry) => ({
                  id: entry.target,
                  comment: entry.comment,
                  description: byId.get(entry.target)?.description ?? null,
                  pieces: piecesOf(byId.get(entry.target)?.description),
                })),
              }
            : null,
        defeaters:
          defeaters.length > 0
            ? {
                comment: spec.comments.defeaters ?? null,
                entries: defeaters.map((entry) => ({
                  id: entry.target,
                  comment: entry.comment,
                  description: byId.get(entry.target)?.description ?? null,
                  pieces: piecesOf(byId.get(entry.target)?.description),
                })),
              }
            : null,
        deadline: spec.deadline
          ? {
              until: spec.deadline.until,
              until_comment: spec.comments.until ?? null,
              promote: spec.deadline.promote
                ? { mode: spec.deadline.promote, comment: spec.comments.promote ?? null }
                : null,
            }
          : null,
        items: [],
        references: [],
      },
    }
  })

  const order = nodeSpecs.map((spec) => spec.id)
  return {
    established: 0,
    total: nodes.length,
    nodes,
    roots: sorted.filter((id) => byId.get(id)?.root),
    unreachable_roots: sorted.filter(
      (id) => !byId.get(id)?.root && !listed.some((entry) => entry.target === id),
    ),
    order,
    queue: { walk: [], groups: [] },
    unregistered: [],
    uncovered: [],
    failing_holds: [],
    items: [],
    left_out: [],
    policy_not_formal: null,
    warnings: [],
    deadlines: { offered: [], passed: [], unnamable: [], ahead: [] },
  }
}

/** The view over {@link snapshot}. */
export function view(specs: readonly Spec[]): ArgumentView {
  return viewOf(snapshot(specs))
}

/** An unsigned judgement's author, made in `frontend` (`inka serve` unless a test says otherwise). */
export function unsigned(reviewer: string, frontend: Frontend = 'serve'): Judge {
  return { reviewer, display_name: null, frontend }
}

/** A signed judgement's author, whose certificate holds `displayName`. */
export function signed(reviewer: string, displayName: string, frontend: Frontend = 'serve'): Judge {
  return { reviewer, display_name: displayName, frontend }
}
