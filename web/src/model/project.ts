/**
 * The project as the page computes with it: read from `inka serve` in one
 * snapshot, presented and decided on by the core in the browser, and written
 * back through the server, which signs and writes and decides nothing.
 *
 * - `GET /api/files` hands over the files the core reads and the state of
 *   that reading.
 * - The core computes the page, the decision and the preview from those
 *   files ({@link core}).
 * - A decision's records are signed by the server when it signs
 *   (`POST /api/sign`), and every file the decision wrote is written with the
 *   state of the snapshot it was computed from (`POST /api/write`): the
 *   server writes only if that state still holds, so an edit or another
 *   reviewer's record that lands after the page was read writes nothing.
 *
 * The last snapshot read is the one a decision is made on: the page on
 * screen was computed from it.
 *
 * The review of the parts of the policy is computed from the same snapshot
 * ({@link policyPage}), and a record on a part is written with the version
 * of the policy it stores, in one write ({@link decideOnPart}): unsigned for
 * a session that records unsigned, and for one that signs, drafted by the
 * core under the certificate and signed by the server first, as a record on
 * a node is.
 *
 * One thing the server computes itself: the names in the roles of the policy
 * converted to accounts (`POST /api/accounts`, {@link convertAccounts}). It
 * is the function `inka policy accounts` runs, which reads the network when
 * asked to, so the page sends which roles and whether GitHub is asked, with
 * the state of the snapshot, and is answered with what became of each member.
 *
 * A session that records starts once, before its first page: the core places
 * the hold a session places on each defeater of the source that is not
 * registered and on each place a hold does not reach ({@link startSession}),
 * and what that wrote is signed and written as a decision's records are.
 *
 * Every request that has the server write or sign states the version of
 * inka the core that computed is built from (`X-Inka-Core`): the server
 * decides nothing again, and writes only what a core of its own version
 * decided. A page whose core is of another version than the server's — a
 * bundle `inka serve --assets` serves, for one — says so once it has asked
 * the session, and records nothing ({@link recordsNothing}).
 *
 * A source the page reads from in place of `inka serve` may keep what is
 * decided itself ({@link ProjectSource.record}): the application opened
 * directly signs with the browser's key and holds the work in the browser.
 */

import { ACCOUNTS_URL, FILES_URL, SESSION_URL, SIGN_URL, WRITE_URL } from '../config'
import type { DecisionRequest } from '../generated/DecisionRequest'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { Choice } from '../generated/Choice'
import type { ConversionReport } from '../generated/ConversionReport'
import type { Page } from '../generated/Page'
import type { PartDecisionRequest } from '../generated/PartDecisionRequest'
import type { PolicyPage } from '../generated/PolicyPage'
import type { Preview } from '../generated/Preview'
import type { ReviewerSession } from '../generated/ReviewerSession'
import type { Session } from '../generated/Session'
import { type Core, type Frontend, core } from './core'

/** One reading of the project, as `GET /api/files` answers it. */
export interface ProjectRead {
  /** The identifier the page scopes what it remembers by. */
  readonly project: string
  /** Each file by its path relative to the project, written with `/`. */
  readonly files: Map<string, Uint8Array>
  /** The state of the reading, which a write is conditional on; sent back as it came. */
  readonly state: unknown
}

/** Raised when the project could not be read at all. */
export class ReadError extends Error {
  override readonly name = 'ReadError'
}

let lastRead: ProjectRead | null = null
/**
 * The snapshot each page was computed from, by the page. A decision and a
 * preview are made on the snapshot of the page on screen, which the caller
 * hands in: a page read meanwhile and not yet shown is not the one the
 * reviewer acted on.
 */
const readOf = new WeakMap<object, ProjectRead>()
/** Why the session did not start, while it has not; `null` once it has. */
let startFailure: string | null = null

let session: Promise<Session> | null = null
/** What the server answered about who it records as, asked once. */
let answered: Promise<Session> | null = null
/** Whether the core could not be loaded when the session was last asked for. */
let undecided = false
let started: Promise<string | null> | null = null
/**
 * Why this page records nothing on a server that records: its core is not
 * of the server's version. `null` while nothing says so.
 */
let notRecording: string | null = null

/** The header a request that writes or signs states the version of inka of its core in. */
const CORE_HEADER = 'X-Inka-Core'

/** What a recording server holds a page to, as its refusal says it. */
const OWN_VERSION_ONLY = 'a recording server writes only what a page computing with the core of its own version decided'

/**
 * What a page whose core is of inka `own` says on a server that is inka
 * `serving`, or that does not say which it is.
 */
function otherCore(own: string, serving: string | undefined): string {
  return serving === undefined
    ? `the server does not say which version of inka it is, and this page computes with the core of inka ${own}: ` +
        `${OWN_VERSION_ONLY}. Record with inka ${own}`
    : `this page computes with the core of inka ${own}, and the server is inka ${serving}: ` +
        `${OWN_VERSION_ONLY}. Load the page again from the server, or record with inka ${own}`
}

/**
 * Why this page records nothing though `inka serve` records, when it does
 * not: the core it computes with is not of the server's version, which the
 * page saw when it asked the session, or the server said when it refused a
 * write. `null` otherwise. The page can still be read.
 */
export function recordsNothing(): string | null {
  return notRecording
}

/**
 * Where the project is read from when it is not `inka serve`: the
 * application opened directly reads a branch on GitHub. The page is
 * computed from what it reads as from what the server hands over.
 */
export interface ProjectSource {
  /** One reading of the project. */
  read(signal?: AbortSignal): Promise<ProjectRead>
  /** Who records, asked once. */
  session(): Promise<Session>
  /**
   * The core `read` is computed with, when it is not the bundle's: the core
   * of the version of inka the project names.
   */
  coreOf?(read: ProjectRead): Promise<Core>
  /**
   * The front end the records made through this source name: the
   * application opened directly says `browser`; `inka serve`'s, the default,
   * says `serve`.
   */
  readonly frontend?: Frontend
  /**
   * Keeps what a decision or the start of a session wrote, in place of
   * signing and writing it through `inka serve`: the application opened
   * directly signs with the browser's key and holds the work in the
   * browser until it is sent (#450). `writes` are the files as the core
   * wrote them on `read`; `request` is the decision, absent for the start
   * of a session. `null` when everything was kept, and the outcome that
   * says otherwise when not: `changed` when what `read` was computed from
   * is no longer what the source holds.
   */
  record?(
    reviewer: ReviewerSession,
    read: ProjectRead,
    writes: Map<string, Uint8Array>,
    request?: DecisionRequest,
  ): Promise<DecisionResponse | null>
}

let source: ProjectSource | null = null

/**
 * Reads the project through `given` from now on, in place of `inka serve`;
 * what was read before is forgotten.
 */
export function readFrom(given: ProjectSource): void {
  source = given
  forgetProject()
}

/** Whether the project is read from `inka serve`, and not through another source ({@link readFrom}). */
export function servedByInka(): boolean {
  return source === null
}

/**
 * The event the page reads the project again on, besides coming back to the
 * window: the source says so when what it holds changed by itself.
 */
export const PROJECT_CHANGED = 'inka:project-changed'

/** Has the page read the project again: what the source holds changed. */
export function projectChanged(): void {
  window.dispatchEvent(new Event(PROJECT_CHANGED))
}

/** The snapshot the page computed last was computed from, if one was read. */
export function currentRead(): ProjectRead | null {
  return lastRead
}

/** The snapshot `page` was computed from, when it was computed here. */
export function readOfPage(page: object): ProjectRead | null {
  return readOf.get(page) ?? null
}

/**
 * What `inka serve` answered when asked who it records as, asked once: it
 * was fixed when the server started. A server that cannot be asked is one
 * that does not record.
 */
function answerOf(url: string): Promise<Session> {
  answered ??= (async () => {
    try {
      const response = await fetch(url, { headers: { Accept: 'application/json' } })
      if (!response.ok) return { reviewer: null }
      const said = (await response.json()) as Partial<Session>
      return {
        reviewer: said.reviewer ?? null,
        ...(typeof said.inka_version === 'string' ? { inka_version: said.inka_version } : {}),
      }
    } catch {
      return { reviewer: null }
    }
  })()
  return answered
}

/**
 * Who this page records as: whoever the server records as, asked once,
 * where the core of the page is of the server's version, and nobody where
 * it is not, which {@link recordsNothing} then says. A server that cannot
 * be asked is one that does not record.
 *
 * While the core cannot be loaded its version is not known: the page
 * records as nobody for now, claims no difference of versions, and the
 * session is not kept, so that the next call asks the core again
 * ({@link sessionUndecided}). The server is not asked a second time.
 */
export function sessionOf(url: string = SESSION_URL): Promise<Session> {
  if (source !== null) {
    session ??= source.session()
    return session
  }
  if (session !== null) return session
  let decided = true
  const attempt = (async (): Promise<Session> => {
    const said = await answerOf(url)
    if (said.reviewer === null) return { reviewer: null }
    let own: string
    try {
      own = (await core()).coreVersion()
    } catch {
      // Not a session that records nothing: one not decided yet.
      undecided = true
      decided = false
      return { reviewer: null }
    }
    undecided = false
    // A server that records writes what this page decides, and only what
    // a core of its own version decided: with another core the page is
    // read-only, and says why, in place of failing at its first write.
    if (said.inka_version !== own) {
      notRecording = otherCore(own, said.inka_version)
      return { reviewer: null }
    }
    return said
  })()
  session = attempt
  // An answer given without the core's version is not kept: this runs
  // before whoever awaits the answer goes on, so their next call asks again.
  void attempt.then(() => {
    if (!decided && session === attempt) session = null
  })
  return attempt
}

/**
 * Whether the last answer of {@link sessionOf} was given without knowing
 * the version of the core, which could not be loaded: it says nobody
 * records, for now, and is to be asked again once the core loads.
 */
export function sessionUndecided(): boolean {
  return undecided
}

/** Forgets what was read and who records: for tests, which start afresh. */
export function forgetProject(): void {
  lastRead = null
  session = null
  answered = null
  undecided = false
  started = null
  notRecording = null
}

/**
 * Has the session started again the next time a page is computed: what its
 * start placed was undone. A start places only what is not there, so one
 * made again registers nothing twice.
 */
export function restartSession(): void {
  started = null
}

/** What a start that wrote nothing, or wrote all it placed, says: nothing. */
const STARTED = null

/**
 * Starts the session of `reviewer` once: the core places the holds a session
 * places when it starts, on a fresh snapshot, and what that wrote is signed
 * when the server signs and written on the snapshot's state. A session that
 * signs registers first and covers on a second start, once the registrations
 * are signed and written (`more`). A project that changed between the
 * reading and the write is read and started again, a few times. Never
 * throws: `null` when the session started, and otherwise why not, which
 * leaves the page as it is.
 */
export function startSession(reviewer: ReviewerSession): Promise<string | null> {
  // A server that refused this page's core refuses it again: not asked.
  if (notRecording !== null) return Promise.resolve(notRecording)
  started ??= (async () => {
    for (let attempt = 0; attempt < 4; attempt += 1) {
      let read: ProjectRead
      let answer: { started: string; writes: Map<string, Uint8Array> }
      try {
        read = await readProject()
        answer = (await coreFor(read)).start(
          read.files,
          reviewer.approver,
          now(),
          reviewer.certificate ?? undefined,
          source?.frontend,
        )
      } catch (error) {
        return message(error)
      }
      const said = JSON.parse(answer.started) as { failed: { message: string } | null; more: boolean }
      let writes = answer.writes
      if (writes.size > 0 && source?.record !== undefined) {
        let kept: DecisionResponse | null
        try {
          kept = await source.record(reviewer, read, writes)
        } catch (error) {
          // A source that should answer and throws instead leaves the start
          // to be made again, not a rejected start remembered.
          return message(error)
        }
        if (kept !== null && kept.outcome === 'changed') continue
        if (kept !== null) return describe(kept)
      } else if (writes.size > 0) {
        if (reviewer.certificate !== null) {
          const signed = await signRecords(reviewer, read, writes)
          if (!(signed instanceof Map)) return describe(signed)
          writes = signed
        }
        const written = await write(reviewer, read, writes)
        if (written !== null && written.outcome === 'changed') continue
        if (written !== null) return describe(written)
      }
      if (said.more) continue
      return said.failed === null ? STARTED : said.failed.message
    }
    return 'the project kept changing while the session started'
  })()
  const attempt = started
  // A start that failed is made again, from a fresh reading, the next time
  // a page is computed: what it registered before it failed is in that
  // reading, so nothing is registered twice.
  void attempt.then((failure) => {
    if (failure !== null && started === attempt) started = null
  })
  return attempt
}

/** Why the session of this page did not start, when it did not. */
export function sessionStartFailure(): string | null {
  return startFailure
}

/**
 * Reads the project from the server, or from the source the page reads
 * from instead ({@link readFrom}).
 *
 * @throws {ReadError} when the server cannot be reached or does not answer
 * with a snapshot.
 */
export async function readProject(signal?: AbortSignal): Promise<ProjectRead> {
  if (source !== null) return source.read(signal)
  let response: Response
  try {
    response = await fetch(FILES_URL, { signal: signal ?? null, headers: { Accept: 'application/json' } })
  } catch (error) {
    throw new ReadError(`could not reach \`${FILES_URL}\`: ${message(error)}`)
  }
  if (!response.ok) {
    throw new ReadError(`\`${FILES_URL}\` answered ${response.status} ${response.statusText}`)
  }
  let body: { project?: unknown; files?: unknown; state?: unknown }
  try {
    body = (await response.json()) as typeof body
  } catch (error) {
    throw new ReadError(`\`${FILES_URL}\` did not answer JSON: ${message(error)}`)
  }
  if (typeof body.project !== 'string' || typeof body.files !== 'object' || body.files === null) {
    throw new ReadError(`\`${FILES_URL}\` did not answer with the project's files`)
  }
  const files = new Map<string, Uint8Array>()
  for (const [path, content] of Object.entries(body.files as Record<string, unknown>)) {
    if (typeof content !== 'string') throw new ReadError(`the file \`${path}\` is not in base64`)
    files.set(path, fromBase64(content))
  }
  return { project: body.project, files, state: body.state }
}

/**
 * The page of the project, computed in the browser for whoever the server
 * records as, with the queue as `choice` — the query of `page?state=…`
 * ({@link choiceOf}) — arranges it.
 *
 * @throws {ReadError} when the project cannot be read, and the core's error
 * when it cannot compute.
 */
export async function computePage(choice: string | undefined, signal?: AbortSignal): Promise<Page> {
  const who = await sessionOf()
  if (who.reviewer !== null) {
    startFailure = await startSession(who.reviewer)
  }
  const read = await readProject(signal)
  const computing = await coreFor(read)
  const reviewer = who.reviewer
  const text = computing.page(
    read.files,
    reviewer === null || reviewer.certificate !== null ? undefined : reviewer.approver,
    reviewer?.certificate ?? undefined,
    choice,
  )
  const page = JSON.parse(text) as Page
  if (page.kind === 'argument') page.project = read.project
  lastRead = read
  readOf.set(page, read)
  return page
}

/**
 * The queue choice a page is asked for by, as the core reads it: from the
 * query of a name such as `page?state=on-hold,blocked&order=id`. `undefined`
 * when nothing is chosen.
 */
export function choiceOf(name: string): string | undefined {
  const query = name.includes('?') ? name.slice(name.indexOf('?') + 1) : ''
  if (query === '') return undefined
  const params = new URLSearchParams(query)
  const list = (key: string) => (params.get(key) ?? '').split(',').filter((part) => part !== '')
  const order = params.get('order')
  return JSON.stringify({
    state: list('state'),
    tag: list('tag'),
    namespace: list('namespace'),
    ...(order === null ? {} : { order }),
  })
}

/**
 * Makes the decision `request` as `reviewer` on the snapshot the page `shown`
 * — the page on screen, which the reviewer acted on — was computed from, and
 * has what it wrote signed and written on that snapshot's state. A page read
 * later is never decided on in its place. Never throws: what could not be
 * done is a `failed` outcome with the reason, and a project that changed
 * since the shown page was read is `changed`, with nothing written.
 */
export async function decide(
  reviewer: ReviewerSession,
  request: DecisionRequest,
  shown: object,
): Promise<DecisionResponse> {
  const read = readOf.get(shown)
  if (read === undefined) return failed('the page on screen was not read from the project')
  let decided: { response: string; writes: Map<string, Uint8Array> }
  try {
    decided = (await coreFor(read)).decide(
      read.files,
      reviewer.approver,
      JSON.stringify(request),
      now(),
      reviewer.certificate ?? undefined,
      source?.frontend,
    )
  } catch (error) {
    return failed(message(error))
  }
  const response = JSON.parse(decided.response) as DecisionResponse
  if (response.outcome !== 'recorded' || decided.writes.size === 0) return response
  if (source?.record !== undefined) return (await source.record(reviewer, read, decided.writes, request)) ?? response
  let writes = decided.writes
  if (reviewer.certificate !== null) {
    const signed = await signRecords(reviewer, read, writes)
    if (!(signed instanceof Map)) return signed
    writes = signed
  }
  const written = await write(reviewer, read, writes)
  return written ?? response
}

/** What is said where the core a project is computed with has no review of the policy. */
const NO_POLICY_REVIEW =
  'the core this project is computed with is from before the review of the parts of a policy: `inka review --policy` reviews them'

/**
 * The review of the parts of the policy of the project the page `shown` was
 * computed from, for whoever the server records as: against the version
 * `replaced` states, or the one the store puts forward when it is `null`.
 * Never throws: what could not be computed is an `unavailable` page that
 * says why.
 */
export async function policyPage(shown: object, replaced: Choice | null): Promise<PolicyPage> {
  const unavailable = (why: string): PolicyPage => ({ kind: 'unavailable', message: why })
  const read = readOf.get(shown)
  if (read === undefined) return unavailable('the page on screen was not read from the project')
  try {
    const who = await sessionOf()
    const reviewer = who.reviewer
    const computing = await coreFor(read)
    if (computing.policyPage === undefined) return unavailable(NO_POLICY_REVIEW)
    const text = computing.policyPage(
      read.files,
      reviewer === null || reviewer.certificate !== null ? undefined : reviewer.approver,
      reviewer?.certificate ?? undefined,
      replaced === null ? undefined : JSON.stringify(replaced),
    )
    const page = JSON.parse(text) as PolicyPage
    // A source that keeps what is decided itself holds judgements on nodes
    // until they are sent, and no record on a part: said, where a core from
    // before a session that signs recorded on a part has not said already
    // that the session records none.
    if (page.kind === 'policy' && reviewer !== null && page.records_nothing === null && source?.record !== undefined) {
      page.records_nothing = HELD_ON_NODES_ONLY
    }
    return page
  } catch (error) {
    return unavailable(message(error))
  }
}

/** Why a source that holds work until it is sent records nothing on a part. */
const HELD_ON_NODES_ONLY =
  'a record on a part of the policy is not held in the browser to be sent: `inka review --policy` writes one; nothing was written'

/**
 * Makes the decision on a part of the policy `request` as `reviewer` on the
 * snapshot the page `shown` was computed from, and has what it wrote — the
 * record appended to the reviewer's file, and the version of the policy
 * stored beside the records — written on that snapshot's state, in one
 * write. For a session that signs, the core drafts the record under the
 * certificate, the server signs the draft with the key on the device
 * (`POST /api/sign`), and the signed record goes in that one write with the
 * version: a draft is never written, and a signing the server refuses
 * writes nothing. Never throws, as {@link decide}.
 */
export async function decideOnPart(
  reviewer: ReviewerSession,
  request: PartDecisionRequest,
  shown: object,
): Promise<DecisionResponse> {
  const read = readOf.get(shown)
  if (read === undefined) return failed('the page on screen was not read from the project')
  if (source?.record !== undefined) return { outcome: 'refused', message: HELD_ON_NODES_ONLY }
  let decided: { response: string; writes: Map<string, Uint8Array> }
  try {
    const computing = await coreFor(read)
    if (computing.decideOnPart === undefined) return { outcome: 'refused', message: NO_POLICY_REVIEW }
    decided = computing.decideOnPart(
      read.files,
      reviewer.approver,
      JSON.stringify(request),
      now(),
      reviewer.certificate ?? undefined,
      source?.frontend,
    )
  } catch (error) {
    return failed(message(error))
  }
  const response = JSON.parse(decided.response) as DecisionResponse
  if (response.outcome !== 'recorded' || decided.writes.size === 0) return response
  let writes = decided.writes
  if (reviewer.certificate !== null) {
    // The draft is signed where the key is kept; the version of the policy
    // is no record, and goes as the core wrote it.
    const signed = await signRecords(reviewer, read, writes)
    if (!(signed instanceof Map)) return signed
    writes = signed
  }
  const written = await write(reviewer, read, writes)
  return written ?? response
}

/** What came of a conversion of names to accounts. */
export type AccountsOutcome =
  /** The conversion was made: what became of each member, and whether the policy file was written. */
  | { readonly outcome: 'converted'; readonly report: ConversionReport }
  /** The project is not what the page on screen read; nothing was written. */
  | { readonly outcome: 'changed' }
  /**
   * The conversion was not made; nothing was written, unless `partial`: the
   * write failed after the policy file was replaced and could not be undone,
   * so the file may be changed.
   */
  | { readonly outcome: 'failed'; readonly message: string; readonly partial?: true }

/**
 * Whether this page converts the names in a role to accounts: one served by
 * `inka serve` does, where the server records, which writes the policy file.
 * The application opened directly in a browser does not yet (#469).
 */
export function convertsAccounts(): boolean {
  return source === null
}

/**
 * Has the server convert the names in `roles` of the policy to accounts, as
 * `inka policy accounts` does, on the state of the snapshot the page `shown`
 * was computed from: the policy file is converted only while it is what that
 * page read. GitHub is asked for the account of each GitHub name in those
 * roles only when `online`, which sends it those names. Never throws: what
 * could not be done is a `failed` outcome with the reason, and nothing was
 * written, but for a failure the server marks `partial`.
 */
export async function convertAccounts(
  reviewer: ReviewerSession,
  shown: object,
  roles: readonly string[],
  online: boolean,
): Promise<AccountsOutcome> {
  const read = readOf.get(shown)
  if (read === undefined) return failed('the page on screen was not read from the project')
  if (source !== null) {
    return failed('the names in a role are converted by `inka policy accounts`, or on the page of `inka serve`')
  }
  if (notRecording !== null) return failed(notRecording)
  let headers: Record<string, string>
  try {
    headers = await writing(reviewer, read)
  } catch (error) {
    return failed(message(error))
  }
  let response: Response
  try {
    response = await fetch(ACCOUNTS_URL, {
      method: 'POST',
      headers,
      body: JSON.stringify({ state: read.state, roles, online }),
    })
  } catch (error) {
    // The request may have reached the server and its answer been lost: it is not known that nothing was written.
    return { ...failed(`no answer came from the server: ${message(error)}`), partial: true }
  }
  if (response.status === 409) return { outcome: 'changed' }
  const answer = (await response.json().catch(() => null)) as
    | (Partial<ConversionReport> & { message?: string; partial?: boolean })
    | null
  const refusal = refusedForCore(answer)
  if (refusal !== null) return failed(refusal)
  if (!response.ok) {
    const why = failed(answer?.message ?? `the server answered ${response.status} to the conversion`)
    // A write that failed part-way did not put the file back: said so, not as one that wrote nothing.
    return answer?.partial === true ? { ...why, partial: true } : why
  }
  if (answer === null || !Array.isArray(answer.members) || typeof answer.written !== 'boolean') {
    // The server answered that it converted, and not what: the file may be written.
    return { ...failed('the server did not answer with what became of each member'), partial: true }
  }
  return { outcome: 'converted', report: answer as ConversionReport }
}

/**
 * The text of a new block of `namespace` as it would read in the project
 * the page `shown` was computed from. Never throws: what could not be
 * computed is a `failed` preview.
 */
export async function preview(written: string, shown: object, namespace: string): Promise<Preview> {
  const read = readOf.get(shown)
  if (read === undefined) return failed('the page on screen was not read from the project')
  try {
    return JSON.parse(
      (await coreFor(read)).preview(read.files, written, namespace === '' ? undefined : namespace),
    ) as Preview
  } catch (error) {
    return failed(message(error))
  }
}

/**
 * `writes` with each record the decision appended to a record file signed
 * by the server, or the outcome that says why it could not be.
 */
async function signRecords(
  reviewer: ReviewerSession,
  read: ProjectRead,
  writes: Map<string, Uint8Array>,
): Promise<Map<string, Uint8Array> | DecisionResponse> {
  const decoder = new TextDecoder()
  const encoder = new TextEncoder()
  const signed = new Map(writes)
  if (notRecording !== null) return failed(notRecording)
  let headers: Record<string, string>
  try {
    headers = await writing(reviewer, read)
  } catch (error) {
    return failed(message(error))
  }
  for (const [path, content] of writes) {
    if (!path.endsWith('.jsonl')) continue
    const before = decoder.decode(read.files.get(path) ?? new Uint8Array())
    const after = decoder.decode(content)
    if (!after.startsWith(before)) return failed(`the decision rewrote \`${path}\``)
    const lines = after.slice(before.length).split('\n').filter((line) => line !== '')
    let response: Response
    try {
      response = await fetch(SIGN_URL, {
        method: 'POST',
        headers,
        body: JSON.stringify({ records: lines }),
      })
    } catch (error) {
      return failed(`could not reach the server: ${message(error)}`)
    }
    const answer = (await response.json().catch(() => ({}))) as { records?: string[]; message?: string }
    const refusal = refusedForCore(answer)
    if (refusal !== null) return failed(refusal)
    if (!response.ok || answer.records?.length !== lines.length) {
      return failed(answer.message ?? `the server answered ${response.status} to the signing`)
    }
    signed.set(path, encoder.encode(before + answer.records.map((line) => `${line}\n`).join('')))
  }
  return signed
}

/**
 * Writes `writes` on the state of `read`; `null` when every file was
 * written, and the outcome that says otherwise when not: a failure with a
 * `note` when the write may be in the project, in part as the server says,
 * or whole when no answer that says what became of it was read. The records a
 * decision appended to the reviewer's file are sent as the lines appended,
 * not as the file, so that a write stays small however long the file grows;
 * every other file is sent whole.
 */
async function write(
  reviewer: ReviewerSession,
  read: ProjectRead,
  writes: Map<string, Uint8Array>,
): Promise<DecisionResponse | null> {
  const decoder = new TextDecoder()
  const files: Record<string, string> = {}
  const append: string[] = []
  for (const [path, content] of writes) {
    if (isRecordFile(path)) {
      const before = decoder.decode(read.files.get(path) ?? new Uint8Array())
      const after = decoder.decode(content)
      if (!after.startsWith(before)) return failed(`the decision rewrote \`${path}\``)
      append.push(...after.slice(before.length).split('\n').filter((line) => line !== ''))
    } else files[path] = toBase64(content)
  }
  if (notRecording !== null) return failed(notRecording)
  let headers: Record<string, string>
  try {
    headers = await writing(reviewer, read)
  } catch (error) {
    return failed(message(error))
  }
  let response: Response
  try {
    response = await fetch(WRITE_URL, {
      method: 'POST',
      headers,
      body: JSON.stringify({ state: read.state, files, append }),
    })
  } catch (error) {
    // The request may have reached the server and its answer been lost: it
    // is not known that nothing was written.
    return unanswered(`no answer came from the server: ${message(error)}`)
  }
  if (response.ok) {
    // Written, when the server says so: an answer that does not read, or
    // says something else, does not say what became of the write.
    const said = (await response.json().catch(() => null)) as { outcome?: unknown } | null
    return said?.outcome === 'written' ? null : unanswered('the server did not answer that it wrote')
  }
  if (response.status === 409) return { outcome: 'changed' }
  const answer = (await response.json().catch(() => ({}))) as { message?: string; partial?: boolean }
  const refusal = refusedForCore(answer)
  if (refusal !== null) return failed(refusal)
  const why = answer.message ?? `the server answered ${response.status} to the write`
  // A write that failed part-way did not put everything back: said so, with
  // what to do, instead of as one that recorded nothing.
  return answer.partial === true
    ? {
        outcome: 'failed',
        message: why,
        note: 'Part of the write may be in the project. Read it again, and look at what it holds, before deciding anything more.',
      }
    : failed(why)
}

/**
 * What a write whose request went out and whose answer does not say what
 * became of it comes to: a failure that is not said to have written
 * nothing, as one the server marks `partial` is not. The write is
 * conditional on the snapshot, so the same decision taken again on that
 * snapshot appends nothing twice.
 */
function unanswered(why: string): DecisionResponse {
  return {
    outcome: 'failed',
    message: why,
    note: 'It is not known whether the record was written. Read the project again, and look at what it holds, before deciding again.',
  }
}

/**
 * The headers of a request that has the server write or sign for
 * `reviewer` what was computed from `read`: the session token, and the
 * version of inka the core that computed is built from. A core that does
 * not say its version states none, and the server refuses the request.
 */
async function writing(reviewer: ReviewerSession, read: ProjectRead): Promise<Record<string, string>> {
  const computing: Partial<Pick<Core, 'coreVersion'>> = await coreFor(read)
  const version = computing.coreVersion?.()
  return {
    'Content-Type': 'application/json',
    'X-Inka-Session': reviewer.token,
    ...(version === undefined ? {} : { [CORE_HEADER]: version }),
  }
}

/**
 * The sentence of the server when `answer` is its refusal of this page's
 * core, and `null` for any other answer. The refusal is kept: the server
 * would answer every later request the same, so none is sent, and nothing
 * is tried again.
 */
function refusedForCore(answer: unknown): string | null {
  if (typeof answer !== 'object' || answer === null) return null
  const said = answer as { refused?: unknown; message?: unknown }
  if (said.refused !== 'core_version') return null
  notRecording =
    typeof said.message === 'string'
      ? said.message
      : `${OWN_VERSION_ONLY}, and this page computes with another; nothing was written`
  return notRecording
}

/** The core `read` is computed with: the source's, or the bundle's. */
function coreFor(read: ProjectRead): Promise<Core> {
  return source?.coreOf?.(read) ?? core()
}

/** Whether `path` is a record file of the store, not a stored view. */
function isRecordFile(path: string): boolean {
  return path.startsWith('records/') && !path.startsWith('records/views/') && path.endsWith('.jsonl')
}

/** The instant of a decision, in whole seconds, as a record spells it. */
function now(): string {
  return new Date().toISOString().replace(/\.\d+Z$/, 'Z')
}

/** What an outcome that is not a recorded one says. */
function describe(outcome: DecisionResponse): string {
  return outcome.outcome === 'failed' ? outcome.message : `the write answered ${outcome.outcome}`
}

function failed(why: string): { outcome: 'failed'; message: string } {
  return { outcome: 'failed', message: why }
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function fromBase64(text: string): Uint8Array {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

function toBase64(bytes: Uint8Array): string {
  let binary = ''
  for (let start = 0; start < bytes.length; start += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000))
  }
  return btoa(binary)
}
