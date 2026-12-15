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
 * - Only the head branch of an open pull request takes the commit itself,
 *   whether it was opened as the pull request or as the branch.
 * - Any other branch — `main`, or a branch no pull request is open from — is
 *   not committed to: the commit goes onto the reviewer's branch for it,
 *   `inka/<reviewer>` for the default branch and `inka/<reviewer>-on-<branch>`
 *   for another, made from the branch read, and a pull request
 *   `review: <reviewer>` into the branch read is opened for it. While that
 *   pull request is open, a later sending from the same branch adds a commit
 *   to it: two would always conflict in the reviewer's record file. A
 *   reviewer's branch with no open pull request — one merged or closed — is
 *   begun again from the branch read.
 * - The repository's checks run on the commit as on any push.
 */

import { GITHUB_API, HEADERS, LINK, type Requesting } from './github'
import type { BranchRead } from './github'
import { digest, type HeldItem, type HeldWork, isRecordFile, toBase64, withHeld } from './held'

/** What became of a sending. */
export type Sent =
  /** One commit was made: onto `branch`, and in the pull request `pull` when one carries it. */
  | { outcome: 'sent'; commit: string; branch: string; pull?: { number: number; url: string; opened: boolean } }
  /** The branch advanced past the commit read: nothing was committed. */
  | { outcome: 'moved' }
  /** Nothing was committed, for the reason given. */
  | { outcome: 'failed'; message: string }

/**
 * The branch sending from `base` commits onto, for `reviewer`: `inka/<reviewer>`
 * for the default branch, `inka/<reviewer>-on-<base>` for another. The two
 * forms never nest, as git refs cannot.
 */
export function reviewBranch(reviewer: string, base?: string): string {
  const name = (text: string) => text.replace(/[^A-Za-z0-9._-]/g, '-')
  return base === undefined ? `inka/${name(reviewer)}` : `inka/${name(reviewer)}-on-${name(base)}`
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

/** The part of GitHub's API one repository is written through. */
class Writer {
  constructor(
    private readonly owner: string,
    private readonly repo: string,
    private readonly request: Requesting,
  ) {}

  async call<T>(method: string, path: string, body?: unknown): Promise<T> {
    const url = `${GITHUB_API}/repos/${this.owner}/${this.repo}${path}`
    const response = await this.request(
      url,
      body === undefined
        ? { method, headers: HEADERS }
        : { method, headers: { ...HEADERS, 'Content-Type': 'application/json' }, body: JSON.stringify(body) },
    )
    if (!response.ok) {
      const said = (await response.json().catch(() => ({}))) as { message?: string }
      throw new Refused(response.status, said.message ?? `GitHub answered ${response.status}`)
    }
    return (await response.json()) as T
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

  /** The tree of the commit `sha`, and the blobs of its files by path. */
  async treeOf(sha: string): Promise<{ tree: string; blobs: Map<string, string> }> {
    const commit = await this.call<{ tree: { sha: string } }>('GET', `/git/commits/${sha}`)
    const listed = await this.call<{ tree: { path: string; mode: string; type: string; sha: string }[] }>(
      'GET',
      `/git/trees/${commit.tree.sha}?recursive=1`,
    )
    const blobs = new Map<string, string>()
    for (const entry of listed.tree) {
      if (entry.type === 'blob' && entry.mode !== LINK) blobs.set(entry.path, entry.sha)
    }
    return { tree: commit.tree.sha, blobs }
  }

  async blob(sha: string): Promise<Uint8Array> {
    const blob = await this.call<{ content: string }>('GET', `/git/blobs/${sha}`)
    const binary = atob(blob.content.replace(/\s/g, ''))
    const bytes = new Uint8Array(binary.length)
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
    return bytes
  }
}

/**
 * Sends `work`, held on `read` — the latest reading of the branch alone — as
 * one commit, as `reviewer`. Never throws: what could not be done is a
 * `failed` outcome, and nothing is committed then.
 */
export async function send(
  read: BranchRead,
  work: HeldWork,
  reviewer: string,
  request: Requesting,
): Promise<Sent> {
  const { owner, repo, branch, dir, pull, headRepo } = read.branch
  const github = new Writer(owner, repo, request)
  const prefix = dir === '' ? '' : `${dir}/`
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
    const now = await github.tipOf(branch)
    if (now !== read.tip.commit) return { outcome: 'moved' }

    // Only an open pull request's branch takes the commit itself, also when
    // it was opened as a branch.
    let own: { number: number; html_url: string } | undefined
    if (pull === undefined) {
      const from = await github.call<{ number: number; html_url: string }[]>(
        'GET',
        `/pulls?state=open&head=${encodeURIComponent(`${owner}:${branch}`)}`,
      )
      own = from[0]
    }
    const direct = pull !== undefined || own !== undefined
    const onto = direct
      ? branch
      : reviewBranch(reviewer, branch === repository.default_branch ? undefined : branch)
    let parent = read.tip.commit
    let open: { number: number; html_url: string } | undefined
    if (!direct) {
      const pulls = await github.call<{ number: number; html_url: string }[]>(
        'GET',
        `/pulls?state=open&head=${encodeURIComponent(`${owner}:${onto}`)}&base=${encodeURIComponent(branch)}`,
      )
      open = pulls[0]
      const reviewTip = await github.tipOf(onto)
      if (open !== undefined && reviewTip !== undefined) parent = reviewTip
    }

    // The files of the commit: the held work put in on what the parent holds.
    const base = await github.treeOf(parent)
    const touched = new Set(work.items.flatMap((item) => [...Object.keys(item.appends), ...Object.keys(item.files)]))
    const before = new Map<string, Uint8Array>()
    for (const path of touched) {
      const sha = base.blobs.get(`${prefix}${path}`)
      if (sha !== undefined) before.set(path, await github.blob(sha))
    }
    // A file held whole that the parent holds otherwise than it was judged on
    // would be overwritten: nothing is sent then.
    if (parent !== read.tip.commit) {
      for (const item of work.items) {
        for (const [path, was] of Object.entries(item.basis)) {
          if (path.startsWith('records/views/')) continue
          const now = before.get(path)
          const at = now === undefined ? null : await digest(now)
          if (at !== was && !isRecordFile(path)) {
            return {
              outcome: 'failed',
              message: `\`${path}\` differs on ${onto} from what was judged; open its pull request and send from there`,
            }
          }
        }
      }
    }
    const after = withHeld(before, work.items)
    const entries: { path: string; mode: string; type: string; sha: string }[] = []
    for (const path of touched) {
      const bytes = after.get(path)
      if (bytes === undefined) continue
      const blob = await github.call<{ sha: string }>('POST', '/git/blobs', {
        content: toBase64(bytes),
        encoding: 'base64',
      })
      entries.push({ path: `${prefix}${path}`, mode: '100644', type: 'blob', sha: blob.sha })
    }
    const tree = await github.call<{ sha: string }>('POST', '/git/trees', { base_tree: base.tree, tree: entries })
    const commit = await github.call<{ sha: string }>('POST', '/git/commits', {
      message: messageOf(reviewer, work.items),
      tree: tree.sha,
      parents: [parent],
    })

    if (direct) {
      try {
        await github.call('PATCH', `/git/refs/heads/${encodeURIComponent(onto)}`, { sha: commit.sha, force: false })
      } catch (error) {
        if (error instanceof Refused && error.status === 422) return { outcome: 'moved' }
        throw error
      }
      return {
        outcome: 'sent',
        commit: commit.sha,
        branch: onto,
        ...(pull !== undefined
          ? { pull: { number: pull, url: `https://github.com/${owner}/${repo}/pull/${pull}`, opened: false } }
          : own !== undefined
            ? { pull: { number: own.number, url: own.html_url, opened: false } }
            : {}),
      }
    }

    // From a branch without a pull request: onto the reviewer's branch, and its pull request.
    const exists = (await github.tipOf(onto)) !== undefined
    if (open !== undefined) {
      try {
        await github.call('PATCH', `/git/refs/heads/${encodeURIComponent(onto)}`, { sha: commit.sha, force: false })
      } catch (error) {
        if (error instanceof Refused && error.status === 422) return { outcome: 'moved' }
        throw error
      }
      return {
        outcome: 'sent',
        commit: commit.sha,
        branch: onto,
        pull: { number: open.number, url: open.html_url, opened: false },
      }
    }
    if (exists) {
      // A branch left by a pull request merged or closed: begun again from the branch read.
      await github.call('PATCH', `/git/refs/heads/${encodeURIComponent(onto)}`, { sha: commit.sha, force: true })
    } else {
      await github.call('POST', '/git/refs', { ref: `refs/heads/${onto}`, sha: commit.sha })
    }
    const made = await github.call<{ number: number; html_url: string }>('POST', '/pulls', {
      title: reviewTitle(reviewer),
      head: onto,
      base: branch,
      body: `Judgements recorded by ${reviewer} in inka's application opened in a browser, signed with the key of that browser.`,
    })
    return {
      outcome: 'sent',
      commit: commit.sha,
      branch: onto,
      pull: { number: made.number, url: made.html_url, opened: true },
    }
  } catch (error) {
    return { outcome: 'failed', message: error instanceof Error ? error.message : String(error) }
  }
}
