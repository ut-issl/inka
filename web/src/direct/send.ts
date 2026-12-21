/**
 * Sending the work held in the browser: one commit of all of it, made with
 * the user's own token through GitHub's Git Data API.
 *
 * What a sending holds to is what GitHub does in one step, and each is kept
 * in one place here (docs/en/design/web-ui.md, "Sending the work held"):
 *
 * - S1: the commit is made on the tip that was read, and the branch is moved
 *   to it only from that tip ({@link put}).
 * - S2: a reviewer's branch is only made, never replaced nor taken up
 *   ({@link put}, {@link reviewerOnto}).
 * - S3: a record line the branch committed onto already holds is not added
 *   again, and a sending that would change nothing makes no commit
 *   ({@link filesOf}).
 * - S4: the default branch is never chosen to commit onto ({@link destination}).
 *
 * Everything else is done as well as it can be, and said as it went: a
 * request GitHub did not answer, a pull request that could not be opened, a
 * login that changed meanwhile. Nothing here is kept in the browser, and no
 * lock is held: {@link BranchSource.send} holds the one lock of the work
 * being sent, and forgets the work once it is on the branch.
 */

import { GITHUB_API, HEADERS, LINK, type Requesting } from './github'
import type { BranchRead } from './github'
import { digest, fromBase64, type HeldItem, type HeldWork, toBase64 } from './held'
import { LoginChanged } from './store'

/** Where a commit went, in a pull request when one carries it. */
export interface Pull {
  readonly number: number
  readonly url: string
  /** Whether the sending opened it. */
  readonly opened: boolean
}

/** What became of a sending. */
export type Sent =
  /**
   * The work — `items` held items — is on `branch`, in the one commit
   * `commit`, and in the pull request `pull` when one carries it.
   */
  | { outcome: 'sent'; commit: string; branch: string; items: number; pull?: Pull | undefined }
  /** No commit was made: `branch` already holds all of the work. */
  | { outcome: 'already'; branch: string; pull?: Pull | undefined }
  /**
   * The commit is on the reviewer's branch `branch`, made for the branch
   * `base`, but its pull request was not opened, for the reason given: the
   * reviewer opens it on GitHub, at `compare`. The page does not open it later.
   */
  | {
      outcome: 'unopened'
      commit: string
      branch: string
      items: number
      base: string
      compare: string
      message: string
    }
  /**
   * Nothing was committed: the reviewer's pull request `pull`, open from
   * `branch`, already changes the file `path`, which a held item changes too.
   * That item was made on the branch read, which does not show what the pull
   * request holds: it is made on the pull request instead, opened in the
   * application at `page`, or after the pull request is merged or closed.
   */
  | { outcome: 'elsewhere'; path: string; branch: string; pull: Pull; page: string }
  /** The branch read is no longer at the commit read: nothing was committed. */
  | { outcome: 'moved' }
  /**
   * GitHub did not answer the update of `branch`, and the branch read again
   * does not hold the commit, or could not be read: the work may be on it, may
   * still arrive, or may not.
   */
  | { outcome: 'unknown'; branch: string; message: string }
  /** Nothing was committed, for the reason given. */
  | { outcome: 'failed'; message: string }

/** The outcomes that say the work is on GitHub: what the browser then forgets. */
export type Delivered = Extract<Sent, { outcome: 'sent' | 'already' | 'unopened' }>

/** Whether `sent` says the work is on GitHub. */
export function delivered(sent: Sent): sent is Delivered {
  return sent.outcome === 'sent' || sent.outcome === 'already' || sent.outcome === 'unopened'
}

/**
 * A name as a reviewer's branch spells it: ASCII letters and digits as they
 * are, and a `-` between two characters that are not `-`; every other byte as
 * `_` and its two hexadecimal digits, `_` itself among them. The spelling
 * therefore neither holds `--` nor begins or ends with `-`, two names never
 * share one, and it holds no character a URL spells otherwise: a `%` in a
 * branch's name is read back as what it escapes by whatever takes the name
 * from a URL.
 */
function spelled(text: string): string {
  const bytes = [...new TextEncoder().encode(text)]
  const hyphen = '-'.charCodeAt(0)
  return bytes
    .map((byte, at) => {
      const char = String.fromCharCode(byte)
      const before = bytes[at - 1]
      const after = bytes[at + 1]
      const between =
        byte === hyphen && before !== undefined && before !== hyphen && after !== undefined && after !== hyphen
      return /[A-Za-z0-9]/.test(char) || between ? char : `_${byte.toString(16).toUpperCase().padStart(2, '0')}`
    })
    .join('')
}

/**
 * The branch sending from `base` commits onto, for `reviewer`: `inka/<reviewer>`
 * for the default branch, `inka/<reviewer>--on--<base>` for another, each name
 * spelled so that it holds no `--` ({@link spelled}): an account's name with
 * single hyphens inside it stays as it is. Two different branches read never
 * give the same name, and `attempt` above 1 gives the next name,
 * `…--<attempt>`, when the one before is held by a branch without an open pull
 * request.
 */
export function reviewBranch(reviewer: string, base?: string, attempt = 1): string {
  const stem = base === undefined ? `inka/${spelled(reviewer)}` : `inka/${spelled(reviewer)}--on--${spelled(base)}`
  return attempt === 1 ? stem : `${stem}--${attempt}`
}

/** How many names {@link reviewBranch} tries before giving up. */
const NAMES_TRIED = 20

/** A branch's name as a path of GitHub's pages spells it: each part encoded, the `/` between them kept. */
function pathOf(branch: string): string {
  return branch.split('/').map(encodeURIComponent).join('/')
}

/** GitHub's page for opening a pull request from `head` into `base` of `owner`/`repo`. */
export function compareUrl(owner: string, repo: string, base: string, head: string): string {
  return `https://github.com/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/compare/${pathOf(base)}...${pathOf(head)}?expand=1`
}

/** The title of the pull request a sending from a branch without one opens. */
export function reviewTitle(reviewer: string): string {
  return `review: ${reviewer}`
}

/** The message of the commit of `items`, held by `reviewer`. */
export function messageOf(reviewer: string, items: readonly HeldItem[]): string {
  const judgements = items.filter((item) => item.what === 'decision')
  const lines = items.map(
    (item) => `- ${item.label}${item.target === null ? '' : ` on ${item.target}`}`,
  )
  const count = judgements.length === 1 ? '1 judgement' : `${judgements.length} judgements`
  return `review: ${count} by ${reviewer}, from the browser\n\n${lines.join('\n')}\n`
}

/** GitHub refused a request, with the HTTP status it answered. */
export class Refused extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message)
  }
}

/** GitHub gave no answer to a request, or none that could be read: a write may have been made. */
export class Unanswered extends Error {}

/** How long a request of a sending may take, its answer read whole included. */
export const WITHIN_MS = 20_000

const reason = (error: unknown) => (error instanceof Error ? error.message : String(error))

/** A pull request as GitHub lists it. */
interface PullJson {
  number: number
  html_url: string
  state: string
  head: { ref: string; repo: { full_name: string } | null }
  base: { ref: string }
}

/** Whether `a` and `b` name the same repository: GitHub reads owners and names regardless of case. */
function sameRepository(a: string | undefined, b: string): boolean {
  return a !== undefined && a.toLowerCase() === b.toLowerCase()
}

/** Whether the pull request `pull` is from the branch `head` of `repository` itself, not of a fork. */
function ours(pull: PullJson, head: string, repository: string): boolean {
  return pull.head.ref === head && sameRepository(pull.head.repo?.full_name, repository)
}

/** `promise`, or `Unanswered` once `within` milliseconds pass without it settling. */
async function inTime<T>(promise: Promise<T>, within: number, abort: () => void): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      abort()
      reject(new Unanswered(`GitHub did not answer within ${within / 1000} seconds`))
    }, within)
  })
  promise.catch(() => undefined)
  try {
    return await Promise.race([promise, late])
  } finally {
    clearTimeout(timer)
  }
}

/** The part of GitHub's API one repository is written through, every request bounded in time. */
class Writer {
  constructor(
    private readonly owner: string,
    private readonly repo: string,
    private readonly request: Requesting,
    private readonly within: number,
  ) {}

  /**
   * GitHub's answer to `method` of `path`.
   *
   * @throws `Refused` when GitHub refused it, `Unanswered` when no answer
   *   came, or none that could be read, in time.
   */
  call<T>(method: string, path: string, body?: unknown): Promise<T> {
    return this.at<T>(`${GITHUB_API}/repos/${this.owner}/${this.repo}${path}`, method, body)
  }

  /**
   * Moves the branch `name` from `from` to `to` in one step, never forced:
   * GitHub's `updateRefs`, which makes the move only while the branch is at
   * `from` (`beforeOid`). The REST API's update moves a branch to any commit
   * its tip is an ancestor of, wherever the tip is by then.
   *
   * @throws `Refused` when GitHub refused it — also when the branch is not at
   *   `from` — and `Unanswered` as {@link call} does.
   */
  async move(repositoryId: string, name: string, from: string, to: string): Promise<void> {
    const answered = await this.at<unknown>(`${GITHUB_API}/graphql`, 'POST', {
      query: 'mutation($input: UpdateRefsInput!) { updateRefs(input: $input) { clientMutationId } }',
      variables: {
        input: {
          repositoryId,
          refUpdates: [{ name: `refs/heads/${name}`, beforeOid: from, afterOid: to, force: false }],
        },
      },
    })
    // An answer that is no object says nothing, as one without a result does.
    const answer = (typeof answered === 'object' && answered !== null ? answered : {}) as {
      data?: { updateRefs?: unknown } | null
      errors?: { message?: string }[]
    }
    const errors = Array.isArray(answer.errors) ? answer.errors : []
    if (errors.length > 0) {
      throw new Refused(422, errors.map((error) => error.message ?? 'refused').join('; '))
    }
    // Moved only when GitHub says so: an answer that says neither is no answer.
    const moved = answer.data?.updateRefs
    if (typeof moved !== 'object' || moved === null) {
      throw new Unanswered('GitHub answered the update of the branch with neither a result nor an error')
    }
  }

  /** Makes the branch `name` at `commit`, only if it is not there: GitHub refuses a name that is taken. */
  async make(name: string, commit: string): Promise<void> {
    await this.call('POST', '/git/refs', { ref: `refs/heads/${name}`, sha: commit })
  }

  private at<T>(url: string, method: string, body: unknown): Promise<T> {
    const controller = new AbortController()
    return inTime(this.answer<T>(url, method, body, controller.signal), this.within, () => controller.abort())
  }

  private async answer<T>(url: string, method: string, body: unknown, signal: AbortSignal): Promise<T> {
    const init: RequestInit =
      body === undefined
        ? { method, headers: HEADERS, signal }
        : { method, headers: { ...HEADERS, 'Content-Type': 'application/json' }, body: JSON.stringify(body), signal }
    let response: Response
    try {
      response = await this.request(url, init)
    } catch (error) {
      // The login is another by now: said as it is, not as GitHub's silence.
      if (error instanceof LoginChanged) throw error
      throw new Unanswered(`GitHub could not be reached (${reason(error)})`)
    }
    if (!response.ok) {
      // Whatever the body is — JSON `null`, a string, nothing — the status is kept.
      const body: unknown = await response.json().catch(() => undefined)
      const said = (typeof body === 'object' && body !== null ? body : {}) as {
        message?: string
        errors?: ({ message?: string } | string)[]
      }
      // What GitHub says is wrong is often in `errors`, beside a general message.
      const details = (Array.isArray(said.errors) ? said.errors : [])
        .map((error) => (typeof error === 'string' ? error : error.message))
        .filter((detail): detail is string => typeof detail === 'string' && detail !== '')
      const message = [said.message ?? `GitHub answered ${response.status}`, ...details].join(': ')
      throw new Refused(response.status, message)
    }
    try {
      return (await response.json()) as T
    } catch (error) {
      throw new Unanswered(`GitHub's answer could not be read (${reason(error)})`)
    }
  }

  /** The tip of `branch`, or `undefined` when there is no such branch. */
  async tipOf(branch: string): Promise<string | undefined> {
    try {
      const ref = await this.call<{ object: { sha: string } }>('GET', `/git/ref/heads/${encodeURIComponent(branch)}`)
      return ref.object.sha
    } catch (error) {
      if (error instanceof Refused && error.status === 404) return undefined
      throw error
    }
  }

  /** The open pull requests from the branch `head` of this repository, into `base` when given. */
  async openFrom(head: string, base?: string): Promise<PullJson[]> {
    const into = base === undefined ? '' : `&base=${encodeURIComponent(base)}`
    const listed = await this.call<PullJson[]>(
      'GET',
      `/pulls?state=open&head=${encodeURIComponent(`${this.owner}:${head}`)}${into}`,
    )
    return listed.filter((pull) => ours(pull, head, `${this.owner}/${this.repo}`))
  }

  /**
   * The tree of the commit `sha`, the blobs of its files by path, the mode of
   * each, such as `100755` for an executable file, and the paths that are
   * no file to write: symbolic links, directories and submodules.
   *
   * @throws An `Error` when GitHub listed the tree only in part: a file left
   *   out of it would be taken for absent, and replaced.
   */
  async treeOf(
    sha: string,
  ): Promise<{ tree: string; blobs: Map<string, string>; modes: Map<string, string>; others: Map<string, string> }> {
    const commit = await this.call<{ tree: { sha: string } }>('GET', `/git/commits/${sha}`)
    const listed = await this.call<{
      tree: { path: string; mode: string; type: string; sha: string }[]
      truncated?: boolean
    }>('GET', `/git/trees/${commit.tree.sha}?recursive=1`)
    if (listed.truncated === true) {
      throw new Error(`the tree of ${sha} is too large for GitHub to list whole; nothing can be sent onto it`)
    }
    const blobs = new Map<string, string>()
    const modes = new Map<string, string>()
    // By path, what is there that is no file: a file written at the path would replace it.
    const others = new Map<string, string>()
    for (const entry of listed.tree) {
      if (entry.type !== 'blob') {
        others.set(entry.path, entry.type === 'commit' ? 'a submodule' : 'a directory')
      } else if (entry.mode === LINK) {
        others.set(entry.path, 'a symbolic link')
      } else {
        blobs.set(entry.path, entry.sha)
        modes.set(entry.path, entry.mode)
      }
    }
    return { tree: commit.tree.sha, blobs, modes, others }
  }

  async blob(sha: string): Promise<Uint8Array> {
    const blob = await this.call<{ content: string }>('GET', `/git/blobs/${sha}`)
    const binary = atob(blob.content.replace(/\s/g, ''))
    const bytes = new Uint8Array(binary.length)
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
    return bytes
  }

  /** Opens the pull request `review: <reviewer>` from `head` into `base`. */
  openPull(head: string, base: string, reviewer: string): Promise<PullJson> {
    return this.call<PullJson>('POST', '/pulls', {
      title: reviewTitle(reviewer),
      head,
      base,
      body: `Judgements recorded by ${reviewer} in inka's application opened in a browser, signed with the key of that browser.`,
    })
  }

  /**
   * Whether the commit `commit` is on the branch `branch`: its tip, or in
   * its history. `false` when the branch is not there.
   */
  async holds(branch: string, commit: string): Promise<boolean> {
    const tip = await this.tipOf(branch)
    if (tip === undefined) return false
    if (tip === commit) return true
    const compared = await this.call<{ status: string }>(
      'GET',
      `/compare/${encodeURIComponent(commit)}...${encodeURIComponent(tip)}`,
    )
    return compared.status === 'identical' || compared.status === 'ahead'
  }
}

/** The repository, as much of it as a sending asks. */
interface RepositoryJson {
  default_branch: string
  /** What GitHub's GraphQL API names the repository by. */
  node_id: string
  permissions?: { push?: boolean }
}

/** The branch a sending commits onto. */
interface Destination {
  readonly name: string
  /**
   * The tip the branch was at when it was chosen, which the commit is made
   * on and the branch moved from; none for a reviewer's branch not made yet,
   * whose commit is made on the tip read.
   */
  readonly from?: string | undefined
  /** The open pull request that carries what is committed onto it; none for a branch not made yet. */
  readonly pull?: PullJson | undefined
  /** The branch the work was read from, which the pull request is into. */
  readonly base: string
}

/**
 * The reviewer's branch for sending from `base`, among `names`. An open pull
 * request into `base` from one of the names is looked for first, each by its
 * own head and base: work added later goes into it, not into a second one.
 * Without one, the first name no branch holds. A name held by a branch
 * without such a pull request is passed over, never replaced nor taken up
 * (S2): nothing shows that its history is this reviewer's.
 */
async function reviewerOnto(github: Writer, names: readonly string[], base: string): Promise<Destination> {
  for (const name of names) {
    const pull = (await github.openFrom(name, base))[0]
    if (pull === undefined) continue
    const tip = await github.tipOf(name)
    if (tip !== undefined) return { name, from: tip, pull, base }
  }
  for (const name of names) {
    if ((await github.tipOf(name)) === undefined) return { name, base }
  }
  throw new Error(`the reviewer's branches for ${base} are all taken; delete those without an open pull request`)
}

/**
 * The branch the work read on `read` is committed onto (S4): the branch read
 * itself only while it is the head of a pull request open now and is not the
 * default branch; otherwise the reviewer's branch for it, which is never the
 * default branch either, whatever the default branch is named. The default
 * branch is the one the repository named when the sending began.
 */
async function destination(
  github: Writer,
  read: BranchRead,
  reviewer: string,
  repository: RepositoryJson,
): Promise<Destination> {
  const { owner, repo, branch, pull } = read.branch
  const taking = (name: string) => name !== repository.default_branch
  if (taking(branch)) {
    // Only a pull request open now takes the commit on its own branch, also
    // when the page was opened as the branch.
    let own: PullJson | undefined
    if (pull !== undefined) {
      const named = await github.call<PullJson>('GET', `/pulls/${pull}`)
      if (named.state === 'open' && ours(named, branch, `${owner}/${repo}`)) own = named
    }
    // The pull request the page was opened as may be closed while another is open from the branch.
    own ??= (await github.openFrom(branch))[0]
    if (own !== undefined) return { name: branch, from: read.tip.commit, pull: own, base: own.base.ref }
  }
  const names = Array.from({ length: NAMES_TRIED }, (_, at) =>
    reviewBranch(reviewer, taking(branch) ? branch : undefined, at + 1),
  ).filter(taking)
  return reviewerOnto(github, names, branch)
}

/**
 * The files of `items` put in on `before`, what the commit's parent holds of
 * them (S3): a record line the parent already holds is not appended again.
 *
 * @throws An `Error` when a file held whole is held otherwise than it was
 *   judged on — by the parent, or by an item held before it.
 */
export async function filesOf(
  before: Map<string, Uint8Array>,
  items: readonly HeldItem[],
  onto: string,
): Promise<Map<string, Uint8Array>> {
  const merged = new Map(before)
  // A record file is appended to as bytes: what the parent holds is kept as
  // it is, whatever its encoding or line ends, and its lines are told apart
  // byte for byte. It is split once, and put together once, when it is read
  // whole again or at the end: its new lines in item order.
  const appending = new Map<string, { bytes: Uint8Array; seen: Set<string>; added: Uint8Array[] }>()
  const flush = (path: string) => {
    const file = appending.get(path)
    if (file === undefined) return
    appending.delete(path)
    if (file.added.length === 0) return
    const parts = [file.bytes]
    if (file.bytes.length > 0 && file.bytes[file.bytes.length - 1] !== NEWLINE) parts.push(ENDING)
    for (const line of file.added) parts.push(line, ENDING)
    merged.set(path, joined(parts))
  }
  const now = (path: string) => {
    flush(path)
    return merged.get(path)
  }
  // By file held whole, what the items make of it, in the order they are held: a raise after another in one
  // argument file rests on what the first made of it.
  const chains = new Map<string, Uint8Array[]>()
  for (const item of items) {
    for (const [path, content] of Object.entries(item.files)) {
      chains.set(path, [...(chains.get(path) ?? []), fromBase64(content)])
    }
  }
  for (const item of items) {
    for (const [path, was] of Object.entries(item.basis)) {
      const bytes = now(path)
      if ((bytes === undefined ? null : await digest(bytes)) === was) continue
      // Not what it was judged on. It is on the branch from a sending before
      // when the branch holds what one of the held items made of the
      // file: the items then make of it what they made before, and
      // nothing committed is taken back. So is a stored view another
      // reviewer stored under the same name, which names its content.
      if ((chains.get(path) ?? []).some((content) => sameBytes(bytes, content))) continue
      throw new Changed(path, onto)
    }
    for (const [path, lines] of Object.entries(item.appends)) {
      let file = appending.get(path)
      if (file === undefined) {
        const bytes = merged.get(path) ?? new Uint8Array()
        file = { bytes, seen: new Set(linesOf(bytes).map(keyOf)), added: [] }
        appending.set(path, file)
      }
      for (const line of lines) {
        const encoded = encoder.encode(line)
        const key = keyOf(encoded)
        if (file.seen.has(key)) continue
        file.seen.add(key)
        file.added.push(encoded)
      }
    }
    for (const [path, content] of Object.entries(item.files)) {
      appending.delete(path)
      merged.set(path, fromBase64(content))
    }
  }
  for (const path of [...appending.keys()]) flush(path)
  return merged
}

/**
 * A file held whole is not, on the branch `onto`, what it was judged on, nor
 * what the held work made of it: writing it would take back what someone
 * committed.
 */
export class Changed extends Error {
  constructor(
    readonly path: string,
    onto: string,
  ) {
    super(`\`${path}\` was changed on ${onto} since it was judged; read the branch again`)
  }
}

const encoder = new TextEncoder()
const NEWLINE = 0x0a
const ENDING = new Uint8Array([NEWLINE])

/** The lines of `bytes`, each without the newline that ends it. */
function linesOf(bytes: Uint8Array): Uint8Array[] {
  const lines: Uint8Array[] = []
  let start = 0
  for (let at = 0; at < bytes.length; at += 1) {
    if (bytes[at] !== NEWLINE) continue
    lines.push(bytes.subarray(start, at))
    start = at + 1
  }
  if (start < bytes.length) lines.push(bytes.subarray(start))
  return lines
}

/** A line's bytes as a key of a set: the same key for the same bytes, and for no others. */
function keyOf(line: Uint8Array): string {
  let key = ''
  for (let start = 0; start < line.length; start += 0x8000) {
    key += String.fromCharCode(...line.subarray(start, start + 0x8000))
  }
  return key
}

function joined(parts: readonly Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(parts.reduce((length, part) => length + part.length, 0))
  let at = 0
  for (const part of parts) {
    whole.set(part, at)
    at += part.length
  }
  return whole
}

function sameBytes(a: Uint8Array | undefined, b: Uint8Array): boolean {
  return a !== undefined && a.length === b.length && a.every((byte, at) => byte === b[at])
}

/** The pull request `pull`, as an outcome gives it. */
function pullOf(pull: PullJson, opened: boolean): Pull {
  return { number: pull.number, url: pull.html_url, opened }
}

/** The mode a file written at `path` keeps: its own when the parent holds it, a plain file's when new. */
function modeOf(modes: Map<string, string>, path: string): string {
  const mode = modes.get(path)
  return mode === '100644' || mode === '100755' ? mode : '100644'
}

/**
 * The commit of `items` on `parent`, or `undefined` when it would change
 * nothing: every file `parent` holds already is as the items make it.
 */
async function commitOn(
  github: Writer,
  read: BranchRead,
  items: readonly HeldItem[],
  reviewer: string,
  parent: string,
  onto: string,
): Promise<string | undefined> {
  const prefix = read.branch.dir === '' ? '' : `${read.branch.dir}/`
  const base = await github.treeOf(parent)
  const touched = new Set(items.flatMap((item) => [...Object.keys(item.appends), ...Object.keys(item.files)]))
  const before = new Map<string, Uint8Array>()
  for (const item of items) {
    for (const path of Object.keys(item.basis)) touched.add(path)
  }
  for (const path of touched) {
    // A link is not written through, and neither it, a directory nor a
    // submodule is replaced by a file: refused before anything is uploaded.
    const other = base.others.get(`${prefix}${path}`)
    if (other !== undefined) {
      throw new Error(`\`${path}\` is ${other} on ${onto}; inka writes no record or view in its place`)
    }
    const sha = base.blobs.get(`${prefix}${path}`)
    if (sha !== undefined) before.set(path, await github.blob(sha))
  }
  const after = await filesOf(before, items, onto)
  const entries: { path: string; mode: string; type: string; sha: string }[] = []
  for (const [path, bytes] of after) {
    if (sameBytes(before.get(path), bytes)) continue
    const blob = await github.call<{ sha: string }>('POST', '/git/blobs', {
      content: toBase64(bytes),
      encoding: 'base64',
    })
    const at = `${prefix}${path}`
    entries.push({ path: at, mode: modeOf(base.modes, at), type: 'blob', sha: blob.sha })
  }
  if (entries.length === 0) return undefined
  const tree = await github.call<{ sha: string }>('POST', '/git/trees', { base_tree: base.tree, tree: entries })
  const commit = await github.call<{ sha: string }>('POST', '/git/commits', {
    message: messageOf(reviewer, items),
    tree: tree.sha,
    parents: [parent],
  })
  return commit.sha
}

/**
 * Puts `commit` on the branch `onto` (S1, S2): a branch that is there is
 * moved only from the tip the commit was made on, in one step, never forced;
 * a reviewer's branch that is not there is made, which GitHub refuses when
 * the name is taken. No branch is written any other way.
 */
async function put(github: Writer, repositoryId: string, onto: Destination, commit: string): Promise<void> {
  if (onto.from === undefined) await github.make(onto.name, commit)
  else await github.move(repositoryId, onto.name, onto.from, commit)
}

/** What a sending is made with, besides the requests of GitHub's API. */
export interface Sending {
  /**
   * Asked once, just before the branch is written: throws `LoginChanged`
   * when the login is no longer the one the sending began under. What was
   * uploaded before is not taken back.
   */
  readonly stillLoggedIn?: () => Promise<unknown>
  /** How long a request may take: {@link WITHIN_MS} when not given. */
  readonly within?: number
}

/**
 * Sends `work`, held on `read` — the reading of the branch alone the page
 * shows — as one commit, as `reviewer`, with `request`, which carries one
 * token throughout. What could not be done is a `failed` outcome, and nothing
 * is committed then.
 *
 * @throws `LoginChanged` when the login changed before the branch was written: nothing was committed.
 */
export async function send(
  read: BranchRead,
  work: HeldWork,
  reviewer: string,
  request: Requesting,
  { stillLoggedIn = async () => undefined, within = WITHIN_MS }: Sending = {},
): Promise<Sent> {
  const { owner, repo, branch, headRepo } = read.branch
  const github = new Writer(owner, repo, request, within)
  try {
    if (headRepo !== undefined) {
      return {
        outcome: 'failed',
        message: `the branch of this pull request is in ${headRepo}; send from a branch of ${owner}/${repo}`,
      }
    }
    const repository = await github.call<RepositoryJson>('GET', '')
    if (repository.permissions?.push === false) {
      return { outcome: 'failed', message: `this account cannot push to ${owner}/${repo}` }
    }
    // The branch read must still be at the commit read: asked once, here.
    const tip = await github.tipOf(branch)
    if (tip === undefined) {
      return { outcome: 'failed', message: `the branch ${branch} no longer exists on GitHub; the work is still held here` }
    }
    if (tip !== read.tip.commit) return { outcome: 'moved' }

    const onto = await destination(github, read, reviewer, repository)
    let commit: string | undefined
    try {
      commit = await commitOn(github, read, work.items, reviewer, onto.from ?? read.tip.commit, onto.name)
    } catch (error) {
      // The reviewer's pull request holds the file otherwise than the branch read, which the item was made on.
      if (!(error instanceof Changed) || onto.pull === undefined || onto.name === branch) throw error
      return {
        outcome: 'elsewhere',
        path: error.path,
        branch: onto.name,
        pull: pullOf(onto.pull, false),
        // The page of a pull request reads the repository's root: a project
        // in a directory is opened as the pull request's branch and the directory.
        page:
          read.branch.dir === ''
            ? `/${owner}/${repo}/pull/${onto.pull.number}`
            : `/${owner}/${repo}/tree/${pathOf(onto.name)}/${pathOf(read.branch.dir)}`,
      }
    }
    if (commit === undefined) {
      // Nothing to commit: the branch the commit would be made on holds it all.
      return { outcome: 'already', branch: onto.from === undefined ? branch : onto.name, pull: pulled(onto) }
    }
    await stillLoggedIn()
    try {
      await put(github, repository.node_id, onto, commit)
    } catch (error) {
      const unput = await notPut(github, onto, commit, branch, error)
      if (unput !== null) return unput
    }
    const items = work.items.length
    if (onto.pull !== undefined) return { outcome: 'sent', commit, branch: onto.name, items, pull: pulled(onto) }
    try {
      const opened = await github.openPull(onto.name, onto.base, reviewer)
      return { outcome: 'sent', commit, branch: onto.name, items, pull: pullOf(opened, true) }
    } catch (error) {
      return {
        outcome: 'unopened',
        commit,
        branch: onto.name,
        items,
        base: onto.base,
        compare: compareUrl(owner, repo, onto.base, onto.name),
        message: reason(error),
      }
    }
  } catch (error) {
    if (error instanceof LoginChanged) throw error
    return { outcome: 'failed', message: reason(error) }
  }
}

/** The pull request that carries what is committed onto `onto`, when one is open. */
function pulled(onto: Destination): Pull | undefined {
  return onto.pull === undefined ? undefined : pullOf(onto.pull, false)
}

/**
 * What a write of `commit` onto `onto` that did not answer well says: `null`
 * when the commit is on the branch all the same.
 *
 * - GitHub gave no answer, or answered that it failed (a status of 500 or
 *   more), which says nothing of whether the write was made, or will be:
 *   the branch is read again, once. The commit is on it, or it is not known:
 *   a branch still where it was does not say that the write will not land.
 * - GitHub refused: `moved` when the branch read is no longer at the commit
 *   read; that the reviewer's branch was made or moved meanwhile, when it
 *   was; and otherwise GitHub's own reason, as a rule of the repository gives.
 */
async function notPut(
  github: Writer,
  onto: Destination,
  commit: string,
  read: string,
  error: unknown,
): Promise<Sent | null> {
  if (error instanceof Unanswered || (error instanceof Refused && error.status >= 500)) {
    const seen = await github.holds(onto.name, commit).then(
      (there) => (there ? null : `${onto.name} does not hold the commit yet`),
      (again: unknown) => `${onto.name} could not be read again (${reason(again)})`,
    )
    if (seen === null) return null
    return {
      outcome: 'unknown',
      branch: onto.name,
      message: `GitHub did not answer the update of ${onto.name} (${error.message}), and ${seen}`,
    }
  }
  if (!(error instanceof Refused) || error.status !== 422) throw error
  if ((await github.tipOf(onto.name)) === onto.from) {
    return { outcome: 'failed', message: `GitHub refused to update ${onto.name}: ${error.message}` }
  }
  if (onto.name === read) return { outcome: 'moved' }
  return {
    outcome: 'failed',
    message: `the reviewer's branch ${onto.name} was made or moved by another sending meanwhile; send again`,
  }
}
