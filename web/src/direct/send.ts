/**
 * Sending the work held in the browser: one commit of all of it, made with
 * the user's own token through GitHub's Git Data API.
 *
 * - The commit is made on the tip that was read: its tree is that tip's tree
 *   with the held files put in, its parent that tip. The branch is then moved
 *   to it only forward (`force: false`): if the branch has advanced past the
 *   commit that was read, GitHub refuses, nothing is committed, and the page
 *   reads the branch again and names the held judgements whose target
 *   changed ({@link BranchSource.read}).
 * - Only the head branch of a pull request that is open now takes the commit
 *   itself, whether it was opened as the pull request or as the branch.
 * - Any other branch — `main`, a branch no pull request is open from, the
 *   branch of a pull request since closed — is not committed to: the commit
 *   goes onto the reviewer's branch for it ({@link reviewBranch}), made from
 *   the branch read, and a pull request `review: <reviewer>` into the branch
 *   read is opened for it. While that pull request is open, a later sending
 *   from the same branch adds a commit to it: two would always conflict in
 *   the reviewer's record file.
 * - The default branch takes no commit directly, by any way: not as the
 *   branch read, and not as a reviewer's branch whose name it happens to hold.
 * - A branch is never replaced, nor taken up. A reviewer's name held by a
 *   branch with no open pull request into the branch read — left by a pull
 *   request merged or closed, made by someone else, or made by a sending
 *   whose pull request was not opened — is left as it is, and the next free
 *   name is taken (`…-2`, `…-3`); a reviewer's branch is made only if it is
 *   not there (`POST /git/refs`), so two devices of one reviewer cannot
 *   overwrite each other's commit. Two devices sending at the same moment
 *   can still open two pull requests: GitHub has no way to reserve a name
 *   and open its pull request in one step. Both carry valid judgements.
 * - When the commit is on the reviewer's branch but its pull request could
 *   not be opened, the sending ends there: the page names the branch and
 *   links to GitHub's page for opening the pull request, and never opens it
 *   later.
 * - Every write is made with the token of the login the sending began
 *   under, never with a successor's ({@link Sender}).
 * - What a sending may publish is kept in the browser before the branch is
 *   moved ({@link Publishing}): work the browser could not forget after it
 *   was sent is not sent again, also after a reload, until GitHub says where
 *   it is ({@link landed}).
 * - A record line already on the branch committed onto is not added again,
 *   and a sending that would change nothing makes no commit.
 * - The repository's checks run on the commit as on any push.
 */

import { type Bound, GITHUB_API, HEADERS, LINK, type Requesting } from './github'
import type { BranchRead } from './github'
import { digest, fromBase64, type HeldItem, type HeldWork, toBase64 } from './held'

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
   * The work is on `branch`, in the commit `commit`, and in the pull request
   * `pull` when one carries it. `already` when no commit was made: the
   * branch's tip `commit` already held all of it. `warning` when the browser
   * could not forget the work afterwards: it is not published again.
   */
  | { outcome: 'sent'; commit: string; branch: string; pull?: Pull; already?: true; warning?: string }
  /**
   * The commit is on the reviewer's branch `branch`, made for the branch
   * `base`, but its pull request could not be opened, for the reason given:
   * the reviewer opens it on GitHub, at `compare`. The page does not open it
   * later, and a later sending does not add to `branch` while no pull request
   * from it into `base` is open.
   */
  | { outcome: 'unopened'; commit: string; branch: string; base: string; compare: string; message: string }
  /** The branch advanced past the commit read: nothing was committed. */
  | { outcome: 'moved' }
  /**
   * Nothing was committed, for the reason given; or, when `uncertain`, GitHub
   * did not answer the update of a branch and the branch could not be read
   * again: the work may be on it.
   */
  | { outcome: 'failed'; message: string; uncertain?: boolean }

/**
 * A name as a reviewer's branch spells it: every character but ASCII letters,
 * digits and `_` percent-encoded, so that `-` never occurs in it and the
 * spelling is reversible.
 */
function spelled(text: string): string {
  return [...new TextEncoder().encode(text)]
    .map((byte) => {
      const char = String.fromCharCode(byte)
      return /[A-Za-z0-9_]/.test(char) ? char : `%${byte.toString(16).toUpperCase().padStart(2, '0')}`
    })
    .join('')
}

/**
 * The branch sending from `base` commits onto, for `reviewer`: `inka/<reviewer>`
 * for the default branch, `inka/<reviewer>-on-<base>` for another, each name
 * spelled so that it holds no `-` ({@link spelled}). Two different branches
 * read never give the same name, and `attempt` above 1 gives the next free
 * name, `…-<attempt>`, when the name is held by a branch left by a pull
 * request merged or closed.
 */
export function reviewBranch(reviewer: string, base?: string, attempt = 1): string {
  const stem = base === undefined ? `inka/${spelled(reviewer)}` : `inka/${spelled(reviewer)}-on-${spelled(base)}`
  return attempt === 1 ? stem : `${stem}-${attempt}`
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

class Refused extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message)
  }
}

/** GitHub gave no answer to a request, or none that could be read: a write may have been made. */
class Unanswered extends Error {}

/** The update of a branch GitHub did not answer, and the branch could not be read again. */
class Uncertain extends Error {}

/**
 * How long a request made under the lock of the login may take, its answer
 * read whole included: a logout waits for that lock.
 */
export const LOCKED_WITHIN_MS = 20_000

const reason = (error: unknown) => (error instanceof Error ? error.message : String(error))

/** A pull request as GitHub lists it. */
interface PullJson {
  number: number
  html_url: string
  state: string
  head: { ref: string; repo: { full_name: string } | null }
}

/** The part of GitHub's API one repository is written through. */
class Writer {
  constructor(
    private readonly owner: string,
    private readonly repo: string,
    private readonly request: Requesting,
    /** How long a request may take, its answer read whole included; unbounded when not given. */
    private readonly within?: number,
    /** How long a request of a writer {@link bound} to a token may take. */
    private readonly lockedWithin = LOCKED_WITHIN_MS,
  ) {}

  /**
   * This writer bound to the login's token now, renewed first when it is
   * `refused`, each request bounded by {@link LOCKED_WITHIN_MS}: what runs
   * under the lock of the login. A request without a login is bound as it is.
   */
  async bound(refused?: string): Promise<{ writer: Writer; token?: string }> {
    const bound: Bound | undefined = await this.request.bind?.(refused)
    const writer = new Writer(this.owner, this.repo, bound?.request ?? this.request, this.lockedWithin, this.lockedWithin)
    return bound === undefined ? { writer } : { writer, token: bound.token }
  }

  /** This writer with no bound on how long a request may take: what stages a commit. */
  unbounded(): Writer {
    return new Writer(this.owner, this.repo, this.request, undefined, this.lockedWithin)
  }

  /**
   * This writer with each request bounded by {@link LOCKED_WITHIN_MS}, the
   * token's renewal and the answer read whole included.
   */
  bounded(): Writer {
    return new Writer(this.owner, this.repo, this.request, this.lockedWithin, this.lockedWithin)
  }

  /**
   * GitHub's answer to `method` of `path`.
   *
   * @throws `Refused` when GitHub refused it, `Unanswered` when no answer
   *   came, or none that could be read, in time.
   */
  async call<T>(method: string, path: string, body?: unknown): Promise<T> {
    const within = this.within
    if (within === undefined) return this.answer<T>(method, path, body)
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout> | undefined
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        controller.abort()
        reject(new Unanswered(`GitHub did not answer within ${within / 1000} seconds`))
      }, within)
    })
    const answered = this.answer<T>(method, path, body, controller.signal)
    answered.catch(() => undefined)
    try {
      return await Promise.race([answered, late])
    } finally {
      clearTimeout(timer)
    }
  }

  private async answer<T>(method: string, path: string, body: unknown, signal?: AbortSignal): Promise<T> {
    const url = `${GITHUB_API}/repos/${this.owner}/${this.repo}${path}`
    const init: RequestInit =
      body === undefined
        ? { method, headers: HEADERS }
        : { method, headers: { ...HEADERS, 'Content-Type': 'application/json' }, body: JSON.stringify(body) }
    let response: Response
    try {
      response = await this.request(url, signal === undefined ? init : { ...init, signal })
    } catch (error) {
      throw new Unanswered(`GitHub could not be reached (${reason(error)})`)
    }
    if (!response.ok) {
      const said = (await response.json().catch(() => ({}))) as { message?: string }
      throw new Refused(response.status, said.message ?? `GitHub answered ${response.status}`)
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

  /** The pull requests from `head`, open or of every state, into `base` when given. */
  pullsFrom(head: string, state: 'open' | 'all', base?: string): Promise<PullJson[]> {
    const into = base === undefined ? '' : `&base=${encodeURIComponent(base)}`
    return this.call<PullJson[]>(
      'GET',
      `/pulls?state=${state}&head=${encodeURIComponent(`${this.owner}:${head}`)}${into}`,
    )
  }

  /**
   * The tree of the commit `sha`, and the blobs of its files by path.
   *
   * @throws An `Error` when GitHub listed the tree only in part: a file left
   *   out of it would be taken for absent, and replaced.
   */
  async treeOf(sha: string): Promise<{ tree: string; blobs: Map<string, string>; links: Set<string> }> {
    const commit = await this.call<{ tree: { sha: string } }>('GET', `/git/commits/${sha}`)
    const listed = await this.call<{
      tree: { path: string; mode: string; type: string; sha: string }[]
      truncated?: boolean
    }>('GET', `/git/trees/${commit.tree.sha}?recursive=1`)
    if (listed.truncated === true) {
      throw new Error(`the tree of ${sha} is too large for GitHub to list whole; nothing can be sent onto it`)
    }
    const blobs = new Map<string, string>()
    const links = new Set<string>()
    for (const entry of listed.tree) {
      if (entry.type !== 'blob') continue
      if (entry.mode === LINK) links.add(entry.path)
      else blobs.set(entry.path, entry.sha)
    }
    return { tree: commit.tree.sha, blobs, links }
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
}

/** The reviewer's branch a sending goes onto, and what it found there. */
interface Onto {
  readonly name: string
  /** Its tip, when the branch is there. */
  readonly tip?: string
  /** Its open pull request into the branch read, when one is open. */
  readonly open?: PullJson
}

/**
 * The reviewer's branch for sending from `base`. An open pull request into
 * `base` from any of the reviewer's names is looked for first, among all of
 * them: work added later goes into it, not into a second one. Without one,
 * the first name whose branch is not there. A name held by a branch without
 * such a pull request is passed over, never replaced nor taken up: nothing
 * shows that its history is this reviewer's.
 */
async function reviewerOnto(
  github: Writer,
  reviewer: string,
  base: string,
  isDefault: boolean,
  defaultBranch: string,
): Promise<Onto> {
  // The default branch is never a reviewer's branch, whatever name it has.
  const names = Array.from({ length: NAMES_TRIED }, (_, at) =>
    reviewBranch(reviewer, isDefault ? undefined : base, at + 1),
  ).filter((name) => name !== defaultBranch)
  for (const name of names) {
    // Looked up by its own head and base: no page of the pull requests into
    // `base` can leave it out.
    const pull = (await github.pullsFrom(name, 'open', base))[0]
    if (pull === undefined) continue
    const tip = await github.tipOf(name)
    if (tip !== undefined) return { name, tip, open: pull }
  }
  for (const name of names) {
    if ((await github.tipOf(name)) === undefined) return { name }
  }
  throw new Error(`the reviewer's branches for ${base} are all taken; delete those without an open pull request`)
}

/**
 * The files of `items` put in on `before`, what the commit's parent holds of
 * them: a record line the parent already holds is not appended again.
 *
 * @throws An `Error` when a file held whole is held otherwise than it was
 *   judged on — by the parent, or by an item held before it.
 */
async function filesOf(
  before: Map<string, Uint8Array>,
  items: readonly HeldItem[],
  onto: string,
): Promise<Map<string, Uint8Array>> {
  const decoder = new TextDecoder()
  const encoder = new TextEncoder()
  const merged = new Map(before)
  for (const item of items) {
    // An item whose whole files are already what it holds was published by
    // an earlier sending the browser could not forget: its basis is gone, and
    // its record lines are not added twice below.
    const files = Object.entries(item.files)
    const published =
      files.length > 0 && files.every(([path, content]) => sameBytes(merged.get(path), fromBase64(content)))
    for (const [path, was] of published ? [] : Object.entries(item.basis)) {
      // A stored view is named by its content: the same name holds the same view.
      if (path.startsWith('records/views/')) continue
      const now = merged.get(path)
      if ((now === undefined ? null : await digest(now)) !== was) {
        throw new Error(`\`${path}\` was changed on ${onto} since it was judged; read the branch again`)
      }
    }
    for (const [path, lines] of Object.entries(item.appends)) {
      const text = decoder.decode(merged.get(path) ?? new Uint8Array())
      const there = new Set(text.split('\n'))
      const added = lines.filter((line) => !there.has(line))
      if (added.length === 0) continue
      const separated = text === '' || text.endsWith('\n') ? text : `${text}\n`
      merged.set(path, encoder.encode(separated + added.map((line) => `${line}\n`).join('')))
    }
    for (const [path, content] of Object.entries(item.files)) merged.set(path, fromBase64(content))
  }
  return merged
}

function sameBytes(a: Uint8Array | undefined, b: Uint8Array): boolean {
  return a !== undefined && a.length === b.length && a.every((byte, at) => byte === b[at])
}

/** The pull request into `base` from the reviewer's branch `head`, as a `sent` outcome gives it. */
function pullOf(pull: PullJson, opened: boolean): Pull {
  return { number: pull.number, url: pull.html_url, opened }
}

/**
 * Runs the update of a branch that publishes a sending, or declines to run
 * it: `null` when the work being sent is no longer all held, as when another
 * tab undid an item after the sending's mark ran out. The check and the
 * update are one step, under the lock of the login, so nothing undone
 * meanwhile is published.
 */
export type Publishing = <T>(update: () => Promise<T>, what: Publication) => Promise<{ readonly done: T } | null>

/**
 * What an update of a branch publishes: the commit `commit` onto the branch
 * `onto`, for the branch read `base`. The browser keeps it before the update,
 * so that work it may have published is known for that after a reload too.
 */
export interface Publication {
  readonly onto: string
  readonly base: string
  readonly commit: string
}

const PUBLISH_FREELY: Publishing = async (update) => ({ done: await update() })

/**
 * Runs `act` as the login a sending began under, under the lock of the
 * login: refused, running nothing, when that login has ended — by a logout,
 * or a logout and another login. The pull request of a sending is opened
 * this way, with the token of that login, never with a successor's.
 */
export type AsLogin = <T>(act: () => Promise<T>) => Promise<T>

const AS_ANY_LOGIN: AsLogin = (act) => act()

/** What a sending is made with, besides the requests of GitHub's API. */
export interface Authority {
  readonly publishing?: Publishing
  readonly asLogin?: AsLogin
  /** How long a request under the lock of the login may take: {@link LOCKED_WITHIN_MS} when not given. */
  readonly within?: number
}

/** A writer bound to one token, for what runs under the lock of the login. */
type BoundWriter = { writer: Writer; token?: string }

/**
 * The login a sending began under, and its token: every write of the sending
 * — a blob, a tree, a commit, the move of a branch, a pull request — is made
 * with that token, never with the token of a login made since.
 */
class Sender {
  /** Requests with the login's token, each bounded: what runs under the lock of the login. */
  locked!: BoundWriter
  /** Requests with the same token, unbounded: what stages a commit. */
  writer!: Writer

  constructor(
    private readonly github: Writer,
    readonly asLogin: AsLogin,
    /** The repository's default branch, which takes no commit directly. */
    readonly defaultBranch: string,
  ) {}

  /**
   * Binds the login's token now, renewed first when `refused` is the token
   * GitHub refused: refused, binding nothing, when the login the sending
   * began under has ended since — the token taken is then a successor's.
   */
  async bind(refused?: string): Promise<void> {
    const locked = await this.github.bound(refused)
    await this.asLogin(async () => undefined)
    this.locked = locked
    this.writer = locked.writer.unbounded()
  }

  /** `act` with the login's token, its token renewed once when GitHub refuses it. */
  async staging<T>(act: (writer: Writer) => Promise<T>): Promise<T> {
    try {
      return await act(this.writer)
    } catch (error) {
      if (!(error instanceof Refused) || error.status !== 401) throw error
      await this.bind(this.locked.token)
      return act(this.writer)
    }
  }
}

/**
 * Makes the update `write` of the branch `onto` to `commit` through
 * `publishing`, with a token bound before the lock is taken: a token GitHub
 * refuses is renewed with the lock released, and the update made again under
 * it, its check made again. When GitHub does not answer, the branch is read
 * again: the update was made if it is at `commit`.
 *
 * @returns The writer it was made with, or `null` when `publishing` declined it.
 * @throws `Refused` when GitHub refused it otherwise; `Uncertain` when it is
 *   not known whether it was made.
 */
async function publish(
  github: Writer,
  sender: Sender,
  publishing: Publishing,
  what: Publication,
  write: (writer: Writer) => Promise<unknown>,
): Promise<BoundWriter | null> {
  const { onto, commit } = what
  // Whatever chose the branch, the default branch takes no commit directly.
  if (onto === sender.defaultBranch) {
    throw new Error(`${onto} is the default branch; nothing is committed to it directly`)
  }
  for (let attempt = 1; ; attempt += 1) {
    const using = sender.locked
    const published = await publishing(async () => {
      try {
        await write(using.writer)
        return { made: true } as const
      } catch (error) {
        if (error instanceof Refused && error.status === 401 && attempt === 1) return { renew: true } as const
        if (error instanceof Unanswered) return { unanswered: error } as const
        throw error
      }
    }, what)
    if (published === null) return null
    const done = published.done
    if ('made' in done) return using
    if ('renew' in done) {
      await sender.bind(using.token)
      continue
    }
    let there: boolean
    try {
      // Bounded too: a reading that never ends would leave the sending running.
      there = (await github.bounded().tipOf(onto)) === commit
    } catch (error) {
      throw new Uncertain(
        `GitHub did not answer the update of ${onto} (${done.unanswered.message}), and ${onto} could not be read ` +
          `again (${reason(error)}): the work may be on it; read the branch before undoing anything`,
      )
    }
    if (there) return using
    throw new Error(
      `GitHub did not answer the update of ${onto} (${done.unanswered.message}), and ${onto} does not hold the commit: it was not updated`,
    )
  }
}

/**
 * Opens the pull request `review: <reviewer>` from `head` into `base` as the
 * login the sending began under ({@link AsLogin}), with its token.
 */
async function openAsLogin(sender: Sender, head: string, base: string, reviewer: string): Promise<PullJson> {
  for (let attempt = 1; ; attempt += 1) {
    const writer = sender.locked.writer
    const opened = await sender.asLogin(async () => {
      try {
        return { pull: await writer.openPull(head, base, reviewer) }
      } catch (error) {
        if (error instanceof Refused && error.status === 401 && attempt === 1) return { renew: true } as const
        throw error
      }
    })
    if ('pull' in opened) return opened.pull
    await sender.bind(sender.locked.token)
  }
}

/**
 * Whether the commit of `published` is on GitHub: on the branch it was put
 * onto, or on the branch read, which a pull request from it was merged into.
 * `false` when GitHub knows neither the commit there nor the branch.
 *
 * @throws An `Error` when GitHub could not be asked, or did not answer in
 *   time: it is not known then.
 */
export async function landed(read: BranchRead, published: Publication, request: Requesting): Promise<boolean> {
  const { owner, repo } = read.branch
  const github = new Writer(owner, repo, request, LOCKED_WITHIN_MS)
  for (const branch of new Set([published.onto, published.base])) {
    try {
      const compared = await github.call<{ status: string }>(
        'GET',
        `/compare/${encodeURIComponent(published.commit)}...${encodeURIComponent(branch)}`,
      )
      if (compared.status === 'identical' || compared.status === 'ahead') return true
    } catch (error) {
      if (!(error instanceof Refused) || error.status !== 404) throw error
    }
  }
  return false
}

/** What a sending says when work it was sending was undone before it was published. */
export const UNDONE_WHILE_SENDING = 'some of the work was undone while it was being sent; nothing was published'

/**
 * Sends `work`, held on `read` — the latest reading of the branch alone — as
 * one commit, as `reviewer`. Never throws: what could not be done is a
 * `failed` outcome, and nothing is committed then. Every update of a branch
 * goes through `publishing`.
 */
export async function send(
  read: BranchRead,
  work: HeldWork,
  reviewer: string,
  request: Requesting,
  { publishing = PUBLISH_FREELY, asLogin = AS_ANY_LOGIN, within = LOCKED_WITHIN_MS }: Authority = {},
): Promise<Sent> {
  const { owner, repo, branch, pull, headRepo } = read.branch
  const github = new Writer(owner, repo, request, undefined, within)
  try {
    if (headRepo !== undefined) {
      return {
        outcome: 'failed',
        message: `the branch of this pull request is in ${headRepo}; send from a branch of ${owner}/${repo}`,
      }
    }
    const repository = await github.call<{ default_branch: string; permissions?: { push?: boolean } }>('GET', '')
    if (repository.permissions?.push === false) {
      return { outcome: 'failed', message: `this account cannot push to ${owner}/${repo}` }
    }
    // The branch read must still be at the commit read.
    if ((await github.tipOf(branch)) !== read.tip.commit) return { outcome: 'moved' }

    // Only a pull request open now takes the commit on its own branch, also
    // when it was opened as a branch; never the default branch, which takes
    // nothing directly even when a pull request is open from it.
    const isDefault = branch === repository.default_branch
    let own: PullJson | undefined
    if (isDefault) {
      own = undefined
    } else if (pull !== undefined) {
      const named = await github.call<PullJson>('GET', `/pulls/${pull}`)
      const ours = named.head.ref === branch && named.head.repo?.full_name === `${owner}/${repo}`
      if (named.state === 'open' && ours) own = named
    } else {
      own = (await github.pullsFrom(branch, 'open'))[0]
    }
    // Every write is made with the token of the login the sending began under.
    const sender = new Sender(github, asLogin, repository.default_branch)
    await sender.bind()
    if (own !== undefined) return await direct(github, sender, read, work, reviewer, own, publishing)
    return await viaReviewer(github, sender, read, work, reviewer, isDefault, false, publishing)
  } catch (error) {
    if (error instanceof Uncertain) return { outcome: 'failed', message: error.message, uncertain: true }
    return { outcome: 'failed', message: reason(error) }
  }
}

/** The commit of `items` on `parent`, or `undefined` when it would change nothing. */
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
    // A link is not written through, nor replaced by a file.
    if (base.links.has(`${prefix}${path}`)) {
      throw new Error(`\`${path}\` is a symbolic link on ${onto}; inka writes no record or view through one`)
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
    entries.push({ path: `${prefix}${path}`, mode: '100644', type: 'blob', sha: blob.sha })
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

/** Onto the branch of the open pull request `own`, the branch read. */
async function direct(
  github: Writer,
  sender: Sender,
  read: BranchRead,
  work: HeldWork,
  reviewer: string,
  own: PullJson,
  publishing: Publishing,
): Promise<Sent> {
  const { branch } = read.branch
  const commit = await sender.staging((writer) => commitOn(writer, read, work.items, reviewer, read.tip.commit, branch))
  const pull = pullOf(own, false)
  if (commit === undefined) {
    // Nothing to commit: the tip read holds it all, if the branch is still there.
    if ((await github.tipOf(branch)) !== read.tip.commit) return { outcome: 'moved' }
    return { outcome: 'sent', commit: read.tip.commit, branch, pull, already: true }
  }
  try {
    const published = await publish(github, sender, publishing, { onto: branch, base: branch, commit }, (writer) =>
      writer.call('PATCH', `/git/refs/heads/${encodeURIComponent(branch)}`, { sha: commit, force: false }),
    )
    if (published === null) return { outcome: 'failed', message: UNDONE_WHILE_SENDING }
  } catch (error) {
    if (error instanceof Refused && error.status === 422) return { outcome: 'moved' }
    throw error
  }
  return { outcome: 'sent', commit, branch, pull }
}

/** Onto the reviewer's branch for the branch read, and its pull request. */
async function viaReviewer(
  github: Writer,
  sender: Sender,
  read: BranchRead,
  work: HeldWork,
  reviewer: string,
  isDefault: boolean,
  retried: boolean,
  publishing: Publishing,
): Promise<Sent> {
  const { branch } = read.branch
  const onto = await reviewerOnto(github, reviewer, branch, isDefault, sender.defaultBranch)
  const parent = onto.tip ?? read.tip.commit
  const commit = await sender.staging((writer) => commitOn(writer, read, work.items, reviewer, parent, onto.name))
  // The branch read must not have moved while the commit was made: the
  // reviewer's branch is not the branch read, so its update would not tell.
  if ((await github.tipOf(branch)) !== read.tip.commit) return { outcome: 'moved' }
  if (commit !== undefined) {
    try {
      const published = await publish(
        github,
        sender,
        publishing,
        { onto: onto.name, base: branch, commit },
        (writer) =>
          onto.tip === undefined
            ? // Made only if it is not there: never over another sending's branch.
              writer.call('POST', '/git/refs', { ref: `refs/heads/${onto.name}`, sha: commit })
            : writer.call('PATCH', `/git/refs/heads/${encodeURIComponent(onto.name)}`, { sha: commit, force: false }),
      )
      if (published === null) return { outcome: 'failed', message: UNDONE_WHILE_SENDING }
    } catch (error) {
      if (!(error instanceof Refused) || error.status !== 422) throw error
      // Another sending made or moved the reviewer's branch meanwhile: look again, once.
      if (!retried) return await viaReviewer(github, sender, read, work, reviewer, isDefault, true, publishing)
      return { outcome: 'moved' }
    }
  }
  if (commit === undefined) {
    if (onto.open !== undefined) {
      // Nothing to commit: the reviewer's branch holds it all, if it is still at the tip looked at.
      if ((await github.tipOf(onto.name)) !== onto.tip) return { outcome: 'moved' }
      return {
        outcome: 'sent',
        commit: onto.tip ?? read.tip.commit,
        branch: onto.name,
        pull: pullOf(onto.open, false),
        already: true,
      }
    }
    // Everything held is already on the branch read: nothing to send.
    return { outcome: 'sent', commit: read.tip.commit, branch, already: true }
  }
  if (onto.open !== undefined) return { outcome: 'sent', commit, branch: onto.name, pull: pullOf(onto.open, false) }
  try {
    // As the login the sending began under, with its token.
    const made = await openAsLogin(sender, onto.name, branch, reviewer)
    return { outcome: 'sent', commit, branch: onto.name, pull: pullOf(made, true) }
  } catch (error) {
    const { owner, repo } = read.branch
    return {
      outcome: 'unopened',
      commit,
      branch: onto.name,
      base: branch,
      compare: compareUrl(owner, repo, branch, onto.name),
      message: reason(error),
    }
  }
}
