/**
 * Sending the work held in the browser: one commit of all of it, made with
 * the user's own token through GitHub's Git Data API.
 *
 * - The commit is made on the tip that was read: its tree is that tip's tree
 *   with the held files put in, its parent that tip. The branch is then moved
 *   to it only from that tip, in one step: GitHub's `updateRefs` with the tip
 *   as the branch's value before (`beforeOid`), never forced. If the branch
 *   is anywhere else by then — advanced, or moved back — GitHub refuses,
 *   nothing is committed, and the page reads the branch again and names the
 *   held judgements whose target changed ({@link BranchSource.read}).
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
 *   under, never with a successor's, each under the lock of the login once
 *   it is checked that the login has not ended ({@link Sender}). Every
 *   request is bounded in time, taking the token included.
 * - A pull request opened is taken as carrying the work only when its head
 *   is the commit, or holds it ({@link carrying}); one GitHub did not answer
 *   the opening of is looked up, never opened twice ({@link opening}).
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
import { LoggedOut } from './store'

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
   * The commit is on `branch` — the reviewer's branch made for the branch
   * `base`, or the branch of a pull request into `base` closed meanwhile —
   * but no pull request known to be open carries it, for the reason given:
   * the reviewer opens one on GitHub, at `compare`. The page does not open it
   * later, and a later sending does not add to `branch` while no pull request
   * from it into `base` is open.
   */
  | {
      outcome: 'unopened'
      commit: string
      branch: string
      base: string
      compare: string
      message: string
      /**
       * GitHub did not say whether the pull request was opened, and the pull
       * requests from `branch` could not be listed to find out: it may be open.
       */
      unconfirmed?: true
    }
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
class Unanswered extends Error {}

/** What stops a sending before the update of a branch: nothing was published. */
class NotSent extends Error {}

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
  head: { ref: string; sha: string; repo: { full_name: string } | null }
  base: { ref: string }
}

/** Whether `a` and `b` name the same repository: GitHub reads owners and names regardless of case. */
function sameRepository(a: string | undefined, b: string): boolean {
  return a !== undefined && a.toLowerCase() === b.toLowerCase()
}

/**
 * Whether the pull request `pull`, as GitHub has it now, is open from the
 * branch `head` of `repository` into `base`: what a sending onto an existing
 * branch goes into.
 */
function stillOpen(pull: PullJson, head: string, base: string, repository: string): boolean {
  return (
    pull.state === 'open' &&
    pull.head.ref === head &&
    pull.base.ref === base &&
    sameRepository(pull.head.repo?.full_name, repository)
  )
}

/** `promise`, or `Unanswered` once `within` milliseconds pass without it settling. */
async function inTime<T>(promise: Promise<T>, within: number, what: string, abort?: () => void): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      abort?.()
      reject(new Unanswered(`${what} did not answer within ${within / 1000} seconds`))
    }, within)
  })
  promise.catch(() => undefined)
  try {
    return await Promise.race([promise, late])
  } finally {
    clearTimeout(timer)
  }
}


/** The part of GitHub's API one repository is written through. */
class Writer {
  constructor(
    private readonly owner: string,
    private readonly repo: string,
    private readonly request: Requesting,
    /** How long a request may take, its answer read whole included. */
    private readonly within = LOCKED_WITHIN_MS,
  ) {}

  /**
   * This writer bound to the login's token now, renewed first when it is
   * `refused`: what a sending writes with. A request without a login is bound
   * as it is. Taking the token is bounded too, by the same time.
   */
  async bound(refused?: string): Promise<{ writer: Writer; token?: string }> {
    const binding = this.request.bind?.(refused)
    const bound: Bound | undefined =
      binding === undefined ? undefined : await inTime(Promise.resolve(binding), this.within, 'the login')
    const writer = new Writer(this.owner, this.repo, bound?.request ?? this.request, this.within)
    return bound === undefined ? { writer } : { writer, token: bound.token }
  }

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
    const answer = await this.at<{ errors?: { message?: string }[] }>(`${GITHUB_API}/graphql`, 'POST', {
      query: 'mutation($input: UpdateRefsInput!) { updateRefs(input: $input) { clientMutationId } }',
      variables: {
        input: {
          repositoryId,
          refUpdates: [{ name: `refs/heads/${name}`, beforeOid: from, afterOid: to, force: false }],
        },
      },
    })
    const errors = answer.errors ?? []
    if (errors.length > 0) {
      throw new Refused(422, errors.map((error) => error.message ?? 'refused').join('; '))
    }
  }

  private at<T>(url: string, method: string, body: unknown): Promise<T> {
    const controller = new AbortController()
    return inTime(this.answer<T>(url, method, body, controller.signal), this.within, 'GitHub', () =>
      controller.abort(),
    )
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
   * The tree of the commit `sha`, the blobs of its files by path, and the
   * mode of each, such as `100755` for an executable file.
   *
   * @throws An `Error` when GitHub listed the tree only in part: a file left
   *   out of it would be taken for absent, and replaced.
   */
  async treeOf(
    sha: string,
  ): Promise<{ tree: string; blobs: Map<string, string>; modes: Map<string, string>; links: Set<string> }> {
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
    const links = new Set<string>()
    for (const entry of listed.tree) {
      if (entry.type !== 'blob') continue
      if (entry.mode === LINK) {
        links.add(entry.path)
        continue
      }
      blobs.set(entry.path, entry.sha)
      modes.set(entry.path, entry.mode)
    }
    return { tree: commit.tree.sha, blobs, modes, links }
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
  // A record file appended to is decoded and split once, and encoded once,
  // when it is read whole again or at the end: its lines in item order.
  const appending = new Map<string, { text: string; seen: Set<string>; added: string[] }>()
  const flush = (path: string) => {
    const file = appending.get(path)
    if (file === undefined) return
    appending.delete(path)
    if (file.added.length === 0) return
    const separated = file.text === '' || file.text.endsWith('\n') ? file.text : `${file.text}\n`
    merged.set(path, encoder.encode(separated + file.added.map((line) => `${line}\n`).join('')))
  }
  const now = (path: string) => {
    flush(path)
    return merged.get(path)
  }
  for (const item of items) {
    // An item whose whole files are already what it holds was published by
    // an earlier sending the browser could not forget: its basis is gone, and
    // its record lines are not added twice below.
    const files = Object.entries(item.files)
    const published = files.length > 0 && files.every(([path, content]) => sameBytes(now(path), fromBase64(content)))
    for (const [path, was] of published ? [] : Object.entries(item.basis)) {
      // A stored view is named by its content: the same name holds the same view.
      if (path.startsWith('records/views/')) continue
      const bytes = now(path)
      if ((bytes === undefined ? null : await digest(bytes)) !== was) {
        throw new Error(`\`${path}\` was changed on ${onto} since it was judged; read the branch again`)
      }
    }
    for (const [path, lines] of Object.entries(item.appends)) {
      let file = appending.get(path)
      if (file === undefined) {
        const text = decoder.decode(merged.get(path) ?? new Uint8Array())
        file = { text, seen: new Set(text.split('\n')), added: [] }
        appending.set(path, file)
      }
      for (const line of lines) {
        if (file.seen.has(line)) continue
        file.seen.add(line)
        file.added.push(line)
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
 * with that token, never with the token of a login made since, and each under
 * the lock of the login, after checking that the login has not ended.
 */
class Sender {
  /** Requests with the login's token, each bounded. */
  locked!: BoundWriter

  constructor(
    private readonly github: Writer,
    readonly asLogin: AsLogin,
    /** The repository's default branch, which takes no commit directly. */
    readonly defaultBranch: string,
    /** The repository's node ID, which GitHub's GraphQL API names it by. */
    readonly repositoryId: string,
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
  }

  /**
   * `write` with the login's token, under the lock of the login while the
   * login has not ended: `LoggedOut`, writing nothing, once it has. A token
   * GitHub refuses is renewed with the lock released, and `write` made again
   * under it, its check made again.
   */
  async writing<T>(write: (writer: Writer) => Promise<T>): Promise<T> {
    for (let attempt = 1; ; attempt += 1) {
      const using = this.locked
      const done = await this.asLogin(async () => {
        try {
          return { made: await write(using.writer) }
        } catch (error) {
          if (error instanceof Refused && error.status === 401 && attempt === 1) return { renew: true } as const
          throw error
        }
      })
      if ('made' in done) return done.made
      await this.bind(using.token)
    }
  }
}

/**
 * Whether the commit `commit` is on the branch `branch`: its tip, or an
 * ancestor of it. `false` when the branch is not there, or its history does
 * not hold the commit.
 *
 * @throws An `Error` when GitHub could not say: not answering, or not
 *   knowing the commit or the branch, which it says also of a repository the
 *   token can no longer read.
 */
async function holds(github: Writer, branch: string, commit: string): Promise<boolean> {
  const tip = await github.tipOf(branch)
  if (tip === undefined) {
    // A "not found" says the branch is not there only while the repository
    // can be read: GitHub says the same of what it hides.
    await github.call('GET', '')
    return false
  }
  if (tip === commit) return true
  const compared = await github.call<{ status: string }>(
    'GET',
    `/compare/${encodeURIComponent(commit)}...${encodeURIComponent(tip)}`,
  )
  return compared.status === 'identical' || compared.status === 'ahead'
}

/**
 * Makes the update `write` of the branch `onto` to `commit` through
 * `publishing`, with a token bound before the lock is taken: a token GitHub
 * refuses is renewed with the lock released, and the update made again under
 * it, its check made again. When GitHub does not answer, the branch is read
 * again: the update was made if the branch holds `commit`, at its tip or
 * under commits added on it since. Just before the update, under the same
 * lock, the repository's default branch is read again — it may have been
 * changed since the sending began — and `onto` refused if it is the default
 * branch now; and `still`, when given, checks what else must hold.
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
  still?: (writer: Writer) => Promise<void>,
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
        const now = await using.writer.call<{ default_branch: string }>('GET', '')
        if (onto === now.default_branch) {
          throw new NotSent(`${onto} is the default branch now; nothing is committed to it directly, and nothing was sent`)
        }
        await still?.(using.writer)
      } catch (error) {
        if (error instanceof Refused && error.status === 401 && attempt === 1) return { renew: true } as const
        if (error instanceof Unanswered) {
          throw new NotSent(`${onto} could not be checked before it was updated (${error.message}); nothing was sent`)
        }
        throw error
      }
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
      // The branch may have moved on past the commit since: it is there
      // then too. Bounded, as every request is.
      there = await holds(github, onto, commit)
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
 * The pull request `pull`, opened from the reviewer's branch the sending just
 * made, if it carries `commit`: its head is the commit, or holds it. Another
 * writer of the repository can replace the branch between its making and the
 * opening of the pull request, which then shows that writer's commits.
 *
 * @throws An `Error` saying so when it does not carry the commit, and
 *   `Uncertain` when GitHub could not say.
 */
async function carrying(github: Writer, pull: PullJson, commit: string, head: string): Promise<PullJson> {
  let carried: boolean
  try {
    carried =
      pull.head.sha === commit ||
      ['identical', 'ahead'].includes(
        (
          await github.call<{ status: string }>(
            'GET',
            `/compare/${encodeURIComponent(commit)}...${encodeURIComponent(pull.head.sha)}`,
          )
        ).status,
      )
  } catch (error) {
    throw new Uncertain(
      `the pull request #${pull.number} from ${head} was opened, but GitHub could not say whether it carries the ` +
        `commit sent (${reason(error)}): read the branch before undoing anything`,
    )
  }
  if (carried) return pull
  throw new Error(
    `${head} was replaced on GitHub before its pull request was opened: the pull request #${pull.number} does not ` +
      'carry the work, so nothing was sent; close it on GitHub',
  )
}

/**
 * Opens the pull request `review: <reviewer>` from `head` into `base` as the
 * login the sending began under ({@link AsLogin}), with its token, and checks
 * that it carries `commit` ({@link carrying}). When GitHub gives no answer,
 * or refuses, the pull requests from `head` into `base` are looked up — the
 * opening is never made twice: a pull request found there is the one opened.
 *
 * @returns The pull request, or why it is not open: `unconfirmed` when the
 *   lookup could not be made either.
 */
async function opening(
  github: Writer,
  sender: Sender,
  head: string,
  base: string,
  reviewer: string,
  commit: string,
): Promise<{ pull: PullJson } | { message: string; unconfirmed?: true }> {
  let opened: PullJson
  try {
    opened = await sender.writing((writer) => writer.openPull(head, base, reviewer))
  } catch (error) {
    // Refused before anything was asked of GitHub: the login has ended.
    if (error instanceof LoggedOut) return { message: reason(error) }
    let found: PullJson | undefined
    try {
      found = (await github.pullsFrom(head, 'open', base))[0]
    } catch (lookup) {
      return {
        message: `GitHub did not say whether the pull request was opened (${reason(error)}), and the pull requests from ${head} could not be listed (${reason(lookup)})`,
        unconfirmed: true,
      }
    }
    if (found === undefined) return { message: reason(error) }
    opened = found
  }
  return { pull: await carrying(github, opened, commit, head) }
}

/**
 * Whether the commit of `published` is on GitHub: on the branch it was put
 * onto, or on the branch read, which a pull request from it was merged into.
 * `false` only when GitHub, with the repository readable, knows the commit on
 * neither: GitHub says it knows no commit and no branch also when the token
 * can no longer read the repository, which tells nothing.
 *
 * @throws An `Error` when GitHub could not be asked, did not answer in time,
 *   or no longer lets the repository be read: it is not known then.
 */
export async function landed(read: BranchRead, published: Publication, request: Requesting): Promise<boolean> {
  const { owner, repo } = read.branch
  const github = new Writer(owner, repo, request, LOCKED_WITHIN_MS)
  let unknown = false
  for (const branch of new Set([published.onto, published.base])) {
    try {
      const compared = await github.call<{ status: string }>(
        'GET',
        `/compare/${encodeURIComponent(published.commit)}...${encodeURIComponent(branch)}`,
      )
      if (compared.status === 'identical' || compared.status === 'ahead') return true
    } catch (error) {
      if (!(error instanceof Refused) || error.status !== 404) throw error
      unknown = true
    }
  }
  // A "not found" says the commit or the branch is not there only while the
  // repository can be read: GitHub says the same of what it hides.
  if (unknown) await github.call('GET', '')
  return false
}

/** What a sending says when work it was sending was undone before it was published. */
export const UNDONE_WHILE_SENDING = 'some of the work was undone while it was being sent; nothing was published'

/**
 * Sends `work`, held on `read` — the latest reading of the branch alone — as
 * one commit, as `reviewer`. Never throws: what could not be done is a
 * `failed` outcome, and nothing is committed then. Every update of a branch
 * goes through `publishing`. Every request is bounded by `within`.
 */
export async function send(
  read: BranchRead,
  work: HeldWork,
  reviewer: string,
  request: Requesting,
  { publishing = PUBLISH_FREELY, asLogin = AS_ANY_LOGIN, within = LOCKED_WITHIN_MS }: Authority = {},
): Promise<Sent> {
  const { owner, repo, branch, pull, headRepo } = read.branch
  const github = new Writer(owner, repo, request, within)
  try {
    if (headRepo !== undefined) {
      return {
        outcome: 'failed',
        message: `the branch of this pull request is in ${headRepo}; send from a branch of ${owner}/${repo}`,
      }
    }
    const repository = await github.call<{
      default_branch: string
      node_id: string
      permissions?: { push?: boolean }
    }>('GET', '')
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
      const ours = named.head.ref === branch && sameRepository(named.head.repo?.full_name, `${owner}/${repo}`)
      if (named.state === 'open' && ours) own = named
    } else {
      own = (await github.pullsFrom(branch, 'open'))[0]
    }
    // Every write is made with the token of the login the sending began under.
    const sender = new Sender(github, asLogin, repository.default_branch, repository.node_id)
    await sender.bind()
    if (own !== undefined) return await direct(github, sender, read, work, reviewer, own, publishing)
    return await viaReviewer(github, sender, read, work, reviewer, isDefault, false, publishing)
  } catch (error) {
    if (error instanceof Uncertain) return { outcome: 'failed', message: error.message, uncertain: true }
    return { outcome: 'failed', message: reason(error) }
  }
}

/** The mode a file written at `path` keeps: its own when the parent holds it, a plain file's when new. */
function modeOf(modes: Map<string, string>, path: string): string {
  const mode = modes.get(path)
  return mode === '100644' || mode === '100755' ? mode : '100644'
}

/**
 * The commit of `items` on `parent`, or `undefined` when it would change
 * nothing. What is read is read with `github`; every blob, tree and commit
 * is written as the login the sending began under ({@link Sender.writing}).
 */
async function commitOn(
  github: Writer,
  sender: Sender,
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
    const blob = await sender.writing((writer) =>
      writer.call<{ sha: string }>('POST', '/git/blobs', { content: toBase64(bytes), encoding: 'base64' }),
    )
    const at = `${prefix}${path}`
    entries.push({ path: at, mode: modeOf(base.modes, at), type: 'blob', sha: blob.sha })
  }
  if (entries.length === 0) return undefined
  const tree = await sender.writing((writer) =>
    writer.call<{ sha: string }>('POST', '/git/trees', { base_tree: base.tree, tree: entries }),
  )
  const commit = await sender.writing((writer) =>
    writer.call<{ sha: string }>('POST', '/git/commits', {
      message: messageOf(reviewer, items),
      tree: tree.sha,
      parents: [parent],
    }),
  )
  return commit.sha
}

/**
 * What a move of `branch` from `from` that GitHub refused says: `moved` when
 * the branch is no longer at `from`, and otherwise why GitHub refused.
 */
async function refusedMove(github: Writer, branch: string, from: string, error: Refused): Promise<Sent> {
  if ((await github.tipOf(branch)) !== from) return { outcome: 'moved' }
  return { outcome: 'failed', message: `GitHub refused to move ${branch}: ${error.message}` }
}

/**
 * A check, made under the lock just before the update of `head`, that the
 * pull request `pull` is still open from it into the branch it was open into:
 * the update of a branch checks its tip, not its pull request, which may have
 * been closed meanwhile.
 */
function openStill(pull: PullJson, head: string, repository: string): (writer: Writer) => Promise<void> {
  return async (writer) => {
    const now = await writer.call<PullJson>('GET', `/pulls/${pull.number}`)
    if (!stillOpen(now, head, pull.base.ref, repository)) {
      throw new NotSent(`the pull request #${pull.number} was closed while the work was being sent; nothing was sent`)
    }
  }
}

/**
 * What a sending onto `head`, whose pull request `pull` was open, says once
 * `commit` is on it: `sent` in that pull request while GitHub says it is
 * still open; otherwise — closed since, or GitHub could not say — the commit
 * is on `head` without an open pull request known to carry it, which the
 * reviewer opens on GitHub.
 */
async function sentInto(
  github: Writer,
  pull: PullJson,
  head: string,
  commit: string,
  repository: { owner: string; repo: string },
): Promise<Sent> {
  const { owner, repo } = repository
  const base = pull.base.ref
  let now: PullJson
  try {
    now = await github.call<PullJson>('GET', `/pulls/${pull.number}`)
  } catch (error) {
    return {
      outcome: 'unopened',
      commit,
      branch: head,
      base,
      compare: compareUrl(owner, repo, base, head),
      message: `GitHub did not say whether the pull request #${pull.number} from ${head} is still open (${reason(error)})`,
      unconfirmed: true,
    }
  }
  if (stillOpen(now, head, base, `${owner}/${repo}`)) return { outcome: 'sent', commit, branch: head, pull: pullOf(now, false) }
  return {
    outcome: 'unopened',
    commit,
    branch: head,
    base,
    compare: compareUrl(owner, repo, base, head),
    message: `the pull request #${pull.number} from ${head} was closed while the work was being sent`,
  }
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
  const from = read.tip.commit
  const commit = await commitOn(github, sender, read, work.items, reviewer, from, branch)
  const pull = pullOf(own, false)
  if (commit === undefined) {
    // Nothing to commit: the tip read holds it all, if the branch is still there.
    if ((await github.tipOf(branch)) !== from) return { outcome: 'moved' }
    return { outcome: 'sent', commit: from, branch, pull, already: true }
  }
  try {
    const published = await publish(
      github,
      sender,
      publishing,
      { onto: branch, base: branch, commit },
      (writer) => writer.move(sender.repositoryId, branch, from, commit),
      openStill(own, branch, `${read.branch.owner}/${read.branch.repo}`),
    )
    if (published === null) return { outcome: 'failed', message: UNDONE_WHILE_SENDING }
  } catch (error) {
    if (error instanceof Refused && error.status === 422) return await refusedMove(github, branch, from, error)
    throw error
  }
  return await sentInto(github, own, branch, commit, read.branch)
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
  const commit = await commitOn(github, sender, read, work.items, reviewer, parent, onto.name)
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
            : // Moved only from the tip looked at.
              writer.move(sender.repositoryId, onto.name, onto.tip, commit),
        // Work added to an open pull request goes in only while it is open.
        onto.open === undefined ? undefined : openStill(onto.open, onto.name, `${read.branch.owner}/${read.branch.repo}`),
      )
      if (published === null) return { outcome: 'failed', message: UNDONE_WHILE_SENDING }
    } catch (error) {
      if (!(error instanceof Refused) || error.status !== 422) throw error
      // Another sending made or moved the reviewer's branch meanwhile — its
      // name is taken, or its tip is not the one looked at: look again, once.
      // Refused otherwise, as by a rule of the repository, looking again
      // would not help: the work stays held, with GitHub's reason.
      if ((await github.tipOf(onto.name)) === onto.tip) {
        return { outcome: 'failed', message: `GitHub refused to update ${onto.name}: ${error.message}` }
      }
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
  if (onto.open !== undefined) return await sentInto(github, onto.open, onto.name, commit, read.branch)
  // As the login the sending began under, with its token.
  const opened = await opening(github, sender, onto.name, branch, reviewer, commit)
  if ('pull' in opened) return { outcome: 'sent', commit, branch: onto.name, pull: pullOf(opened.pull, true) }
  const { owner, repo } = read.branch
  // Without a pull request, the work is on GitHub only while the branch
  // made holds it: another writer may have replaced the branch meanwhile.
  let there: boolean
  try {
    there = await holds(github, onto.name, commit)
  } catch (error) {
    throw new Uncertain(
      `the pull request from ${onto.name} was not opened (${opened.message}), and ${onto.name} could not be read ` +
        `again (${reason(error)}): the work may be on it; read the branch before undoing anything`,
    )
  }
  if (!there) {
    return {
      outcome: 'failed',
      message: `${onto.name} was replaced on GitHub before its pull request was opened, and does not hold the work: nothing was sent`,
    }
  }
  return {
    outcome: 'unopened',
    commit,
    branch: onto.name,
    base: branch,
    compare: compareUrl(owner, repo, branch, onto.name),
    message: opened.message,
    ...(opened.unconfirmed === true ? { unconfirmed: true as const } : {}),
  }
}
