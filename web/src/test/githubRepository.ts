// A repository on GitHub as its API serves it, in memory, for the tests of the
// application opened directly: branches, commits, trees and blobs, and pull
// requests. It answers the reads a branch is read with and the writes one
// commit is sent with — blobs, a tree on a base tree, a commit, a branch
// moved only from the tip it is at (GraphQL's `updateRefs`), a branch made
// only where there is none, one open pull request for a head and a base — and
// keeps every request it was asked. A test makes a request fail before it is
// applied (`refusing`), lose its answer after it was (`losing`), or be
// answered otherwise, in place of being applied (`instead`) or after it was
// (`after`).

import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

import { GITHUB_API, type Requesting } from '../direct/github'

interface Entry {
  path: string
  mode: string
  /** A file or a link (`blob`), a directory (`tree`), or a submodule (`commit`). */
  type: 'blob' | 'tree' | 'commit'
  sha: string
}

interface Commit {
  tree: string
  parents: string[]
  message: string
}

interface Pull {
  number: number
  head: string
  base: string
  title: string
  state: 'open' | 'closed'
  /** The repository the head branch was in is gone: GitHub names none. */
  headGone?: boolean
  /** The repository the head branch is in, when it is a fork's: `owner/repo`. */
  headRepo?: string
}

/** One request, as the repository was asked it. */
export interface Asked {
  method: string
  url: string
  body: unknown
}

/** Every file under `dir`, by its path relative to it. */
export function filesUnder(dir: string): Map<string, Uint8Array> {
  const files = new Map<string, Uint8Array>()
  const walk = (at: string) => {
    for (const name of readdirSync(at)) {
      const path = join(at, name)
      if (statSync(path).isDirectory()) walk(path)
      else files.set(relative(dir, path).split('\\').join('/'), new Uint8Array(readFileSync(path)))
    }
  }
  walk(dir)
  return files
}

export class Repository {
  readonly asked: Asked[] = []
  readonly blobs = new Map<string, Uint8Array>()
  readonly trees = new Map<string, Entry[]>()
  readonly commits = new Map<string, Commit>()
  readonly refs = new Map<string, string>()
  readonly pulls: Pull[] = []
  /** Whether the user may push to the repository. */
  push = true
  /** Whether GitHub cannot be reached: every request is refused. */
  failing = false
  /** The requests that fail before the repository sees them, as when GitHub cannot be reached. */
  refusing: (asked: Asked) => boolean = () => false
  /** The requests that are applied and whose answer is then lost. */
  losing: (asked: Asked) => boolean = () => false
  /** What a request is answered in place of being applied, when anything. */
  instead: (asked: Asked) => Response | undefined = () => undefined
  /** What a request is answered once it was applied, in place of its answer, when anything. */
  after: (asked: Asked) => Response | undefined = () => undefined
  /** What opening a pull request is refused with, when `refusePulls`. */
  pullRefusal: unknown = { message: 'Validation Failed' }
  /** The paths `commitFiles` makes executable (`100755`). */
  readonly executable = new Set<string>()
  /** Called as each request is answered: a test acts in the middle of a reading. */
  onRequest: () => void = () => {}
  /** The trees GitHub lists only in part, as it does a tree too large. */
  readonly truncated = new Set<string>()
  /** Whether opening a pull request is refused. */
  refusePulls = false
  /** Whether every update or creation of a branch is refused, as a rule of the repository can. */
  refuseRefs = false
  /**
   * How GitHub spells the repository's full name in what it answers, when
   * not as the page was opened: owners and names are read regardless of case.
   */
  spelledAs: string | undefined = undefined
  private next = 0

  constructor(
    readonly owner = 'owner',
    readonly repo = 'repo',
    /** The default branch, which a test may change, as an administrator can. */
    public defaultBranch = 'main',
  ) {}

  private id(kind: string): string {
    this.next += 1
    return `${kind}-${this.next}`
  }

  /**
   * Makes a commit on `branch` that turns `path` into a symbolic link to
   * `target`, its other files kept.
   */
  linkOn(branch: string, path: string, target: string): string {
    const tip = this.refs.get(branch) as string
    const kept = (this.trees.get(this.commits.get(tip)?.tree as string) ?? []).filter((entry) => entry.path !== path)
    const sha = this.id('blob')
    this.blobs.set(sha, new TextEncoder().encode(target))
    const tree = this.id('tree')
    this.trees.set(tree, [...kept, { path, mode: '120000', type: 'blob', sha }])
    const commit = this.id('commit')
    this.commits.set(commit, { tree, parents: [tip], message: `link ${path}` })
    this.refs.set(branch, commit)
    return commit
  }

  /**
   * Makes a commit on `branch` that puts at `path` what is no file — a
   * directory (`tree`) or a submodule (`commit`) — its other entries kept.
   */
  otherOn(branch: string, path: string, type: 'tree' | 'commit'): string {
    const tip = this.refs.get(branch) as string
    const kept = (this.trees.get(this.commits.get(tip)?.tree as string) ?? []).filter((entry) => entry.path !== path)
    const tree = this.id('tree')
    this.trees.set(tree, [...kept, { path, mode: type === 'tree' ? '040000' : '160000', type, sha: this.id(type) }])
    const commit = this.id('commit')
    this.commits.set(commit, { tree, parents: [tip], message: `${type} at ${path}` })
    this.refs.set(branch, commit)
    return commit
  }

  /** Makes a commit on `branch` of `files`, after its tip when it has one. */
  commitFiles(branch: string, files: Map<string, Uint8Array>, message = 'commit'): string {
    const entries: Entry[] = []
    for (const [path, bytes] of files) {
      const sha = this.id('blob')
      this.blobs.set(sha, bytes)
      entries.push({ path, mode: this.executable.has(path) ? '100755' : '100644', type: 'blob', sha })
    }
    const tree = this.id('tree')
    this.trees.set(tree, entries)
    const parent = this.refs.get(branch)
    const commit = this.id('commit')
    this.commits.set(commit, { tree, parents: parent === undefined ? [] : [parent], message })
    this.refs.set(branch, commit)
    return commit
  }

  /** The files of the tip of `branch`. */
  filesOf(branch: string): Map<string, Uint8Array> {
    const commit = this.commits.get(this.refs.get(branch) ?? '')
    const files = new Map<string, Uint8Array>()
    for (const entry of this.trees.get(commit?.tree ?? '') ?? []) {
      files.set(entry.path, this.blobs.get(entry.sha) as Uint8Array)
    }
    return files
  }

  /** How many commits `branch` has. */
  depthOf(branch: string): number {
    let depth = 0
    let at = this.refs.get(branch)
    while (at !== undefined) {
      depth += 1
      at = this.commits.get(at)?.parents[0]
    }
    return depth
  }

  /** Requests of the API, answered by this repository. */
  readonly request: Requesting = async (url, init) => {
    const method = init?.method ?? 'GET'
    const body = init?.body === undefined || init.body === null ? undefined : JSON.parse(String(init.body))
    const asked = { method, url, body }
    this.asked.push(asked)
    if (this.failing || this.refusing(asked)) throw new TypeError('Failed to fetch')
    this.onRequest()
    const instead = this.instead(asked)
    if (instead !== undefined) return instead
    const answer = this.answer(method, url, body)
    if (this.losing(asked)) throw new TypeError('Failed to fetch')
    return this.after(asked) ?? answer
  }

  private answer(method: string, url: string, body: unknown): Response {
    const ok = (value: unknown, status = 200) =>
      new Response(JSON.stringify(value), { status, headers: { 'Content-Type': 'application/json' } })
    const notFound = () => ok({ message: 'Not Found' }, 404)
    if (method === 'POST' && url === `${GITHUB_API}/graphql`) return this.graphql(body)
    const base = `${GITHUB_API}/repos/${this.owner}/${this.repo}`
    if (!url.startsWith(base)) return notFound()
    const path = url.slice(base.length)
    const given = (body ?? {}) as Record<string, unknown>

    if (method === 'GET' && path === '') {
      return ok({ default_branch: this.defaultBranch, node_id: this.nodeId, permissions: { push: this.push } })
    }
    if (method === 'GET' && path.startsWith('/git/matching-refs/heads/')) {
      const first = decodeURIComponent(path.slice('/git/matching-refs/heads/'.length))
      return ok(
        [...this.refs]
          .filter(([name]) => name.startsWith(first))
          .map(([name, sha]) => ({ ref: `refs/heads/${name}`, object: { sha } })),
      )
    }
    if (method === 'GET' && path.startsWith('/git/ref/heads/')) {
      const sha = this.refs.get(decodeURIComponent(path.slice('/git/ref/heads/'.length)))
      return sha === undefined ? notFound() : ok({ object: { sha } })
    }
    if (method === 'GET' && path.startsWith('/git/commits/')) {
      const sha = path.slice('/git/commits/'.length)
      const commit = this.commits.get(sha)
      if (commit === undefined) return notFound()
      return ok({ sha, tree: { sha: commit.tree }, parents: commit.parents.map((parent) => ({ sha: parent })) })
    }
    if (method === 'GET' && path.startsWith('/git/trees/')) {
      const sha = path.slice('/git/trees/'.length).replace(/\?recursive=1$/, '')
      const tree = this.trees.get(sha)
      if (tree === undefined) return notFound()
      return this.truncated.has(sha) ? ok({ tree: tree.slice(0, 1), truncated: true }) : ok({ tree, truncated: false })
    }
    if (method === 'GET' && path.startsWith('/git/blobs/')) {
      const bytes = this.blobs.get(path.slice('/git/blobs/'.length))
      if (bytes === undefined) return notFound()
      return ok({ content: Buffer.from(bytes).toString('base64'), encoding: 'base64' })
    }
    if (method === 'POST' && path === '/git/blobs') {
      if (!this.push) return ok({ message: 'Resource not accessible by integration' }, 403)
      const sha = this.id('blob')
      this.blobs.set(sha, new Uint8Array(Buffer.from(String(given.content), 'base64')))
      return ok({ sha }, 201)
    }
    if (method === 'POST' && path === '/git/trees') {
      const entries = new Map((this.trees.get(String(given.base_tree)) ?? []).map((entry) => [entry.path, entry]))
      for (const item of given.tree as { path: string; mode: string; sha: string }[]) {
        entries.set(item.path, { path: item.path, mode: item.mode, type: 'blob', sha: item.sha })
      }
      const sha = this.id('tree')
      this.trees.set(sha, [...entries.values()])
      return ok({ sha }, 201)
    }
    if (method === 'POST' && path === '/git/commits') {
      const sha = this.id('commit')
      this.commits.set(sha, {
        tree: String(given.tree),
        parents: given.parents as string[],
        message: String(given.message),
      })
      return ok({ sha }, 201)
    }
    if (method === 'PATCH' && path.startsWith('/git/refs/heads/')) {
      const name = decodeURIComponent(path.slice('/git/refs/heads/'.length))
      const at = this.refs.get(name)
      const to = String(given.sha)
      if (at === undefined) return ok({ message: 'Reference does not exist' }, 422)
      // Only forward, unless forced: the tip must be in the new commit's
      // history, wherever in it, as GitHub checks a fast forward.
      if (given.force !== true && !this.descends(to, at)) {
        return ok({ message: 'Update is not a fast forward' }, 422)
      }
      this.refs.set(name, to)
      return ok({ ref: `refs/heads/${name}`, object: { sha: to } })
    }
    if (method === 'POST' && path === '/git/refs') {
      if (this.refuseRefs) return ok({ message: 'Repository rule violations found' }, 422)
      const name = String(given.ref).replace(/^refs\/heads\//, '')
      if (this.refs.has(name)) return ok({ message: 'Reference already exists' }, 422)
      this.refs.set(name, String(given.sha))
      return ok({ ref: given.ref, object: { sha: given.sha } }, 201)
    }
    if (method === 'GET' && path.startsWith('/compare/')) {
      const [from, to] = path.slice('/compare/'.length).split('...').map(decodeURIComponent)
      const tip = this.refs.get(to ?? '') ?? (this.commits.has(to ?? '') ? to : undefined)
      if (!this.commits.has(from ?? '') || tip === undefined) return notFound()
      // How the head stands to the base, as GitHub says it.
      if (tip === from) return ok({ status: 'identical' })
      if (this.descends(tip, from as string)) return ok({ status: 'ahead' })
      if (this.descends(from as string, tip)) return ok({ status: 'behind' })
      return ok({ status: 'diverged' })
    }
    if (method === 'GET' && path.startsWith('/pulls?')) {
      const query = new URLSearchParams(path.slice('/pulls?'.length))
      const head = (query.get('head') ?? '').replace(`${this.owner}:`, '')
      const base = query.get('base') ?? ''
      const state = query.get('state') ?? 'open'
      const found = this.pulls.filter(
        (pull) =>
          (state === 'all' || pull.state === state) &&
          (head === '' || pull.head === head) &&
          (base === '' || pull.base === base),
      )
      return ok(found.map((pull) => this.pullJson(pull)))
    }
    if (method === 'GET' && path.startsWith('/pulls/')) {
      const pull = this.pulls.find((candidate) => candidate.number === Number(path.slice('/pulls/'.length)))
      return pull === undefined ? notFound() : ok(this.pullJson(pull))
    }
    if (method === 'POST' && path === '/pulls') {
      if (this.refusePulls) return ok(this.pullRefusal, 422)
      // One open pull request for a head and a base, and only from a branch that is there.
      const twice = this.pulls.some(
        (pull) =>
          pull.state === 'open' &&
          pull.headRepo === undefined &&
          pull.head === String(given.head) &&
          pull.base === String(given.base),
      )
      if (twice || !this.refs.has(String(given.head)) || !this.refs.has(String(given.base))) {
        return ok({ message: 'Validation Failed' }, 422)
      }
      const pull: Pull = {
        number: this.pulls.length + 1,
        head: String(given.head),
        base: String(given.base),
        title: String(given.title),
        state: 'open',
      }
      this.pulls.push(pull)
      return ok(this.pullJson(pull), 201)
    }
    return notFound()
  }

  /** The repository's node ID, as GitHub's GraphQL API names it. */
  readonly nodeId = 'R_repository'

  /**
   * GitHub's GraphQL API, of which the mutation `updateRefs` alone: each ref
   * moved only from its `beforeOid`, and only forward unless forced, all or
   * none. A refusal is an answer with `errors`, as GitHub gives it.
   */
  private graphql(body: unknown): Response {
    const ok = (value: unknown) =>
      new Response(JSON.stringify(value), { status: 200, headers: { 'Content-Type': 'application/json' } })
    const { query, variables } = body as {
      query: string
      variables: {
        input: {
          repositoryId: string
          refUpdates: { name: string; beforeOid?: string; afterOid: string; force?: boolean }[]
        }
      }
    }
    if (!query.includes('updateRefs')) return ok({ errors: [{ message: 'unknown query' }] })
    const { repositoryId, refUpdates } = variables.input
    if (repositoryId !== this.nodeId) return ok({ errors: [{ message: 'Could not resolve to a node' }] })
    if (this.refuseRefs) return ok({ errors: [{ message: 'Repository rule violations found' }] })
    for (const update of refUpdates) {
      const name = update.name.replace(/^refs\/heads\//, '')
      const at = this.refs.get(name)
      if (update.beforeOid !== undefined && at !== update.beforeOid) {
        return ok({ errors: [{ message: `A ref update was rejected: ${update.name} is not at ${update.beforeOid}` }] })
      }
      if (at !== undefined && update.force !== true && !this.descends(update.afterOid, at)) {
        return ok({ errors: [{ message: 'Update is not a fast forward' }] })
      }
    }
    for (const update of refUpdates) this.refs.set(update.name.replace(/^refs\/heads\//, ''), update.afterOid)
    return ok({ data: { updateRefs: { clientMutationId: null } } })
  }

  /** Whether the commit `from` is `ancestor`, or has it in its history. */
  private descends(from: string, ancestor: string): boolean {
    const seen = new Set<string>()
    const queue = [from]
    while (queue.length > 0) {
      const at = queue.pop() as string
      if (at === ancestor) return true
      if (seen.has(at)) continue
      seen.add(at)
      queue.push(...(this.commits.get(at)?.parents ?? []))
    }
    return false
  }

  private pullJson(pull: Pull) {
    return {
      number: pull.number,
      title: pull.title,
      state: pull.state,
      html_url: `https://github.com/${this.owner}/${this.repo}/pull/${pull.number}`,
      head: {
        sha: this.refs.get(pull.head),
        ref: pull.head,
        repo:
          pull.headGone === true
            ? null
            : { full_name: pull.headRepo ?? this.spelledAs ?? `${this.owner}/${this.repo}` },
      },
      base: { ref: pull.base },
    }
  }
}
