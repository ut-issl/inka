/**
 * A branch on GitHub, read through GitHub's API by the application opened
 * directly in a browser.
 *
 * The URL names what is opened in the form of GitHub's own:
 *
 * - `/<owner>/<repo>/tree/<branch>[/<project dir>]`, a branch, and the
 *   directory of the project in it when the project is not at the root;
 * - `/<owner>/<repo>/pull/<number>`, the branch of a pull request.
 *
 * What is read is one commit, the tip of the branch: its tree, listed once,
 * and the files the core computes with — those a page under `inka serve`
 * gets for the same project ({@link Core.wantedFiles}) — fetched blob by
 * blob. The commit is the state of the reading: a write made on it (#450)
 * is conditional on the branch still being at it.
 *
 * Nothing is sent anywhere but to `api.github.com`; the token, when there
 * is one, is the review app's, held in this browser.
 */

import type { Core } from '../model/core'
import type { ProjectRead } from '../model/project'
import { ReadError } from '../model/project'

/** GitHub's API. */
export const GITHUB_API = 'https://api.github.com'

/** What the URL opens. */
export type Opened =
  | {
      kind: 'tree'
      owner: string
      repo: string
      /** The branch and the project directory, not yet told apart: a branch name may hold `/`. */
      rest: string
    }
  | { kind: 'pull'; owner: string; repo: string; number: number }

/** What the path of the application's URL opens, or `null` for none. */
export function openedBy(pathname: string): Opened | null {
  let parts: string[]
  try {
    parts = pathname.split('/').filter((part) => part !== '').map(decodeURIComponent)
  } catch {
    // A malformed escape, such as `%zz`, names nothing.
    return null
  }
  const [owner, repo, kind, ...rest] = parts
  const name = /^[A-Za-z0-9._-]+$/
  if (owner === undefined || repo === undefined || !name.test(owner) || !name.test(repo)) return null
  if (kind === 'tree' && rest.length > 0) return { kind, owner, repo, rest: rest.join('/') }
  if (kind === 'pull' && rest.length === 1 && /^[1-9][0-9]*$/.test(rest[0] ?? '')) {
    return { kind, owner, repo, number: Number(rest[0]) }
  }
  return null
}

/**
 * Makes a request of GitHub's API: with the review app's token when someone
 * is logged in. A read is a GET of `url`; a write gives `init`, its method
 * and its JSON body.
 */
export type Requesting = (url: string, init?: RequestInit) => Promise<Response>

/**
 * A request of GitHub's API without a token: what a visitor can read, a
 * public repository. A reading made with it is known to be a visitor's, and
 * a repository it cannot read is said so ({@link unreadable}).
 */
export const anonymous: Requesting = (url, init) => fetch(url, { ...init, headers: HEADERS })

/** The headers every request of GitHub's API carries. */
export const HEADERS = { Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28' }

/** The branch a reading is of, and where in it the project is. */
export interface Branch {
  owner: string
  repo: string
  /** The branch's name: for a pull request, its head branch. */
  branch: string
  /** The directory of the project in the repository, `''` for the root. */
  dir: string
  /** The pull request, when one was opened. */
  pull?: number
  /** For a pull request from a fork, the repository its branch is in. */
  headRepo?: string
  /**
   * For a pull request, that GitHub does not say which repository its branch
   * is in (a fork that was deleted): the branch is then named by nothing
   * work could be held under.
   */
  headUnknown?: true
}

/** One entry of the tree of a commit. */
interface TreeEntry {
  path: string
  mode: string
  type: string
  sha: string
}

/** What the tip of a branch is, and what it holds. */
export interface Tip {
  /** The commit. */
  commit: string
  /** Its parents, in the order the commit names them. */
  parents: string[]
  /** Its tree, listed whole. */
  entries: TreeEntry[]
}

/** A reading of a branch: the project's files as of the tip, and the tip. */
export interface BranchRead extends ProjectRead {
  readonly branch: Branch
  readonly tip: Tip
}

/** Whether `a` and `b` name the same branch, the same way. */
function sameBranch(a: Branch, b: Branch): boolean {
  return (
    a.owner === b.owner &&
    a.repo === b.repo &&
    a.branch === b.branch &&
    a.dir === b.dir &&
    a.pull === b.pull &&
    a.headRepo === b.headRepo &&
    a.headUnknown === b.headUnknown
  )
}

/** How many blobs are fetched at once. */
const AT_ONCE = 8

/**
 * Reads the project the URL opens: the tip of its branch, and the files the
 * core computes with.
 *
 * `previous`, the reading before, is handed back when the branch is still
 * at the commit it read: only the branch is asked for then. Once `signal`
 * is aborted, nothing more is asked of GitHub and the reading rejects.
 *
 * @throws {ReadError} saying what could not be read: a repository that is not
 * there or that this account cannot read, a branch or pull request that is
 * not in the repository, a project directory without `inka.toml`, a tree too
 * large to list, or GitHub's limit on requests.
 */
export async function readBranch(
  opened: Opened,
  core: Core,
  request: Requesting,
  previous: BranchRead | null = null,
  signal?: AbortSignal,
): Promise<BranchRead> {
  const api = new Api(opened.owner, opened.repo, request, signal)
  signal?.throwIfAborted()
  const located = await locate(opened, api)
  // A commit does not change: what was read of the tip last time is handed
  // back. What names the branch can change meanwhile, though — the repository
  // a pull request is from can go — so the branch is the one located now.
  if (previous !== null && previous.tip.commit === located.commit && previous.branch.dir === located.branch.dir) {
    return sameBranch(previous.branch, located.branch) ? previous : { ...previous, branch: located.branch }
  }
  signal?.throwIfAborted()
  const tip = await api.tip(located.commit)
  const prefix = located.branch.dir === '' ? '' : `${located.branch.dir}/`
  const inProject = tip.entries
    .filter((entry) => entry.type === 'blob' && entry.mode !== LINK && entry.path.startsWith(prefix))
    .map((entry) => ({ ...entry, path: entry.path.slice(prefix.length) }))
  const byPath = new Map(inProject.map((entry) => [entry.path, entry]))
  const manifest = byPath.get('inka.toml')
  if (manifest === undefined) {
    const where = located.branch.dir === '' ? 'the root of the repository' : `\`${located.branch.dir}\``
    throw new ReadError(`there is no inka.toml at ${where} on \`${located.branch.branch}\``)
  }
  signal?.throwIfAborted()
  const manifestBytes = await api.blob(manifest.sha)
  let wanted: string[]
  try {
    wanted = core.wantedFiles(manifestBytes, [...byPath.keys()])
  } catch (error) {
    throw new ReadError(`inka.toml: ${error instanceof Error ? error.message : String(error)}`)
  }
  const files = new Map<string, Uint8Array>()
  for (let start = 0; start < wanted.length; start += AT_ONCE) {
    signal?.throwIfAborted()
    const batch = wanted.slice(start, start + AT_ONCE)
    const read = await Promise.all(
      batch.map(async (path) => {
        const entry = byPath.get(path)
        if (entry === undefined) throw new ReadError(`\`${path}\` is not in the tree`)
        return [path, path === 'inka.toml' ? manifestBytes : await api.blob(entry.sha)] as const
      }),
    )
    for (const [path, bytes] of read) files.set(path, bytes)
  }
  // The images of the figures, which the argument files name: the core
  // checks each and hashes the nodes that reach it. One the tree does not
  // have is left out, and the page says that it is missing.
  const images = core.figureFiles(files).filter((path) => byPath.has(path) && !files.has(path))
  for (let start = 0; start < images.length; start += AT_ONCE) {
    signal?.throwIfAborted()
    const batch = images.slice(start, start + AT_ONCE)
    const read = await Promise.all(
      batch.map(async (path) => [path, await api.blob(byPath.get(path)!.sha)] as const),
    )
    for (const [path, bytes] of read) files.set(path, bytes)
  }
  const { branch } = located
  const project = projectId(branch)
  return { project, files, state: tip.commit, branch, tip }
}

/**
 * What names the project a reading is of, for what the page remembers of
 * it: a pull request by its number, whichever branch or fork it is from;
 * a branch by its name, written apart from the directory of the project,
 * so that the branch `a/b` and the branch `a` with the directory `b` are
 * two projects. It stays the same from one reading of the source to the
 * next.
 */
export function projectId(branch: Branch): string {
  const repository = `github.com/${branch.owner}/${branch.repo}`
  if (branch.pull !== undefined) return `${repository}/pull/${branch.pull}`
  const dir = branch.dir === '' ? '' : `/${branch.dir}`
  return `${repository}/tree/${encodeURIComponent(branch.branch)}${dir}`
}

/**
 * What names the branch a reading is of, for the work held on it: the
 * repository the branch is in, the branch and the directory of the project.
 * A pull request and the branch it is from name the same, so that what is
 * held through one URL is held through the other.
 */
export function branchId(branch: Branch): string {
  const repository = `github.com/${(branch.headRepo ?? `${branch.owner}/${branch.repo}`).toLowerCase()}`
  const dir = branch.dir === '' ? '' : `/${branch.dir}`
  return `${repository}/tree/${encodeURIComponent(branch.branch)}${dir}`
}

/** The mode of a symbolic link in a git tree. */
export const LINK = '120000'

/** The commit the URL opens, and the branch it is the tip of. */
async function locate(opened: Opened, api: Api): Promise<{ commit: string; branch: Branch }> {
  const { owner, repo } = opened
  if (opened.kind === 'pull') {
    const pull = await api.json<{
      head: { sha: string; ref: string; repo: { full_name: string } | null }
    }>(`/pulls/${opened.number}`, `pull request #${opened.number}`)
    const headRepo = pull.head.repo?.full_name
    const fromFork = headRepo !== undefined && headRepo.toLowerCase() !== `${owner}/${repo}`.toLowerCase()
    // The head commit of a pull request is in the repository it is made
    // to, from a fork too: it is read there.
    return {
      commit: pull.head.sha,
      branch: {
        owner,
        repo,
        branch: pull.head.ref,
        dir: '',
        pull: opened.number,
        ...(fromFork ? { headRepo } : {}),
        ...(headRepo === undefined ? { headUnknown: true as const } : {}),
      },
    }
  }
  // A branch name may hold `/`: the longest branch the path begins with
  // is the branch, and what follows it is the project's directory.
  const first = opened.rest.split('/')[0] ?? ''
  const refs = await api.json<{ ref: string; object: { sha: string } }[]>(
    `/git/matching-refs/heads/${encodeURIComponent(first)}`,
    `the branch \`${opened.rest}\``,
  )
  const found = refs
    .map((ref) => ({ name: ref.ref.replace(/^refs\/heads\//, ''), sha: ref.object.sha }))
    .filter(({ name }) => opened.rest === name || opened.rest.startsWith(`${name}/`))
    .sort((a, b) => b.name.length - a.name.length)[0]
  if (found === undefined) {
    throw new ReadError(`there is no branch \`${opened.rest}\` in ${owner}/${repo}`)
  }
  return {
    commit: found.sha,
    branch: { owner, repo, branch: found.name, dir: opened.rest.slice(found.name.length + 1) },
  }
}

/** The part of GitHub's API one repository is read through. */
class Api {
  constructor(
    private readonly owner: string,
    private readonly repo: string,
    private readonly request: Requesting,
    /** The reading's signal: once it is aborted, the repository is not asked for after a 404. */
    private readonly signal?: AbortSignal,
  ) {}

  /** The answer to `path` under the repository, as JSON; `what` names it in a refusal. */
  async json<T>(path: string, what: string): Promise<T> {
    const response = await this.ask(path)
    if (response.ok) return (await response.json()) as T
    const repository = `${this.owner}/${this.repo}`
    if (response.status !== 404) throw new ReadError(refusal(response, repository, what))
    // GitHub answers 404 both for what is not in a repository and for a
    // repository the request cannot read: the repository itself is asked
    // for, to say which. A reading that was aborted asks nothing more.
    this.signal?.throwIfAborted()
    const whole = await this.ask('')
    if (whole.ok) throw new ReadError(`${what} is not in ${repository}`)
    if (whole.status !== 404) throw new ReadError(refusal(whole, repository, 'the repository'))
    throw new ReadError(unreadable(repository, this.request === anonymous))
  }

  /** GitHub's answer to `path` under the repository. */
  private async ask(path: string): Promise<Response> {
    try {
      return await this.request(`${GITHUB_API}/repos/${this.owner}/${this.repo}${path}`)
    } catch (error) {
      throw new ReadError(`GitHub could not be reached: ${error instanceof Error ? error.message : String(error)}`)
    }
  }

  /** The commit `sha` with its parents and its whole tree. */
  async tip(sha: string): Promise<Tip> {
    const commit = await this.json<{ sha: string; tree: { sha: string }; parents: { sha: string }[] }>(
      `/git/commits/${sha}`,
      `the commit ${sha.slice(0, 7)}`,
    )
    const entries = await this.tree(commit.tree.sha)
    return { commit: commit.sha, parents: commit.parents.map((parent) => parent.sha), entries }
  }

  /** The whole tree `sha`, listed at once. */
  async tree(sha: string): Promise<TreeEntry[]> {
    const tree = await this.json<{ tree: TreeEntry[]; truncated: boolean }>(
      `/git/trees/${sha}?recursive=1`,
      `the tree ${sha.slice(0, 7)}`,
    )
    if (tree.truncated) {
      throw new ReadError('the tree of the commit is too large for GitHub to list at once')
    }
    return tree.tree
  }

  /** The bytes of the blob `sha`. */
  async blob(sha: string): Promise<Uint8Array> {
    const blob = await this.json<{ content: string; encoding: string }>(`/git/blobs/${sha}`, `a file`)
    if (blob.encoding !== 'base64') throw new ReadError(`GitHub sent a file as ${blob.encoding}, not base64`)
    const binary = atob(blob.content.replace(/\s/g, ''))
    const bytes = new Uint8Array(binary.length)
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
    return bytes
  }
}

/**
 * What is said of a repository GitHub answers 404 for: it is not there, or
 * the request cannot read it, and GitHub does not say which. A visitor is
 * told of the login; someone logged in, whose token is the review app's and
 * reads only where the app is installed, of the account and the app.
 */
export function unreadable(repository: string, visitor: boolean): string {
  if (visitor) {
    return `${repository} cannot be read without a login: it is private, or it is not there. Log in to read a private repository`
  }
  return `${repository} cannot be read by this login: it is not there, this account cannot read it, or inka's review app is not installed on it. A private repository is read once its owner has installed the app on it`
}

/**
 * What a refused request of GitHub's API says, by its status; a 404 is
 * said by {@link Api.json}, which tells what is missing from a repository
 * that cannot be read.
 */
export function refusal(response: Response, repository: string, what: string): string {
  if (response.status === 401) return `GitHub refused the login while reading ${what}; log in again`
  if (response.status === 403 || response.status === 429) {
    const left = response.headers.get('x-ratelimit-remaining')
    if (left === '0') {
      return `GitHub's limit on requests is reached; ${what} can be read again later, or after a login, which has a higher limit`
    }
    return `GitHub refused to let this account read ${what} in ${repository}`
  }
  return `GitHub answered ${response.status} for ${what} in ${repository}`
}

/** What one commit holds under the store of records, for the check of one step. */
export interface StoreAt {
  /** The record files and stored views, by their path relative to the project. */
  files: Map<string, Uint8Array>
  /** The paths under the store the commit holds as symbolic links. */
  links: string[]
}

/** The store of records of the project, relative to it. */
const STORE = 'records/'

/** The directory of the stored views, under the store. */
const VIEWS = `${STORE}views/`

/**
 * Whether the check of one step looks at the file at `path`, relative to the
 * project: a record file directly in the store, named `*.jsonl`, or any file
 * under the directory of the views. The core's check passes over the rest.
 */
function checked(path: string): boolean {
  if (path.startsWith(VIEWS)) return true
  const name = path.slice(STORE.length)
  return path.startsWith(STORE) && !name.includes('/') && name.endsWith('.jsonl')
}

/**
 * What the entries of a tree hold under the store of the project in `dir`:
 * the blobs the check looks at, and every path held as a symbolic link,
 * which the check refuses wherever it is.
 */
function storeOf(entries: TreeEntry[], dir: string): { blobs: Map<string, string>; links: string[] } {
  const prefix = dir === '' ? STORE : `${dir}/${STORE}`
  const blobs = new Map<string, string>()
  const links: string[] = []
  const strip = dir === '' ? 0 : dir.length + 1
  for (const entry of entries) {
    if (!entry.path.startsWith(prefix) && `${entry.path}/` !== prefix) continue
    const path = entry.path.slice(strip)
    if (entry.mode === LINK) links.push(path)
    else if (entry.type === 'blob' && checked(path)) blobs.set(path, entry.sha)
  }
  return { blobs, links }
}

/**
 * What the record lines and stored views of the parent commits of the tip
 * of `read` that the tip lacks, and those of the tip the project as read
 * lacks, are: the check of one step `inka eval` makes, run in the browser on
 * the commits as GitHub holds them. Each thing missing is said as `inka eval`
 * says it; none when the check holds.
 *
 * @throws {ReadError} when a parent commit cannot be read.
 */
export async function checkHistory(read: BranchRead, core: Core, request: Requesting): Promise<string[]> {
  const api = new Api(read.branch.owner, read.branch.repo, request)
  const { dir } = read.branch
  // A blob is the same wherever it is: what the tip holds is not fetched again.
  const known = new Map<string, Uint8Array>()
  const tipStore = storeOf(read.tip.entries, dir)
  for (const [path, sha] of tipStore.blobs) {
    const bytes = read.files.get(path)
    if (bytes !== undefined) known.set(sha, bytes)
  }
  const filesOf = async (blobs: Map<string, string>) => {
    const files = new Map<string, Uint8Array>()
    for (const [path, sha] of blobs) {
      let bytes = known.get(sha)
      if (bytes === undefined) {
        bytes = await api.blob(sha)
        known.set(sha, bytes)
      }
      files.set(path, bytes)
    }
    return files
  }
  const head: StoreAt = { files: await filesOf(tipStore.blobs), links: tipStore.links }
  const parents: (StoreAt & { id: string })[] = []
  for (const parent of read.tip.parents) {
    const commit = await api.tip(parent)
    const store = storeOf(commit.entries, dir)
    parents.push({ id: parent.slice(0, 7), files: await filesOf(store.blobs), links: store.links })
  }
  // The check compares the tip with the project as read, and the reading
  // takes from the store only what a page needs. What else the tip holds
  // where the check looks, a stored view the page does not read among them,
  // is in the project as it is in the tip: both are the same commit.
  const project = new Map(read.files)
  for (const [path, bytes] of head.files) {
    if (!project.has(path)) project.set(path, bytes)
  }
  return core.historyCheck(project, head, parents)
}
