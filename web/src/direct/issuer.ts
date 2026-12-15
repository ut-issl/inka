/**
 * Requests to the issuer from the application opened directly
 * (`docs/en/design/issuer.md`). The issuer lets pages of the application's
 * origin, and of no other, read its answers.
 */

/** An answer of the issuer that is not a success: its status and error code. */
export class IssuerError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = 'IssuerError'
    this.status = status
    this.code = code
  }
}

/**
 * How long a request to the issuer may take, its answer read in full. Some
 * are made while holding the identity lock, which a logout waits for: an
 * issuer that never answers must not keep the browser's login from being
 * cleared.
 */
export const ISSUER_TIMEOUT_MS = 20_000

/**
 * Posts `body` to `path` of the issuer at `issuer`, and reads its JSON answer,
 * giving up after `timeoutMs` with the code `timeout`.
 */
export async function post<T>(
  issuer: string,
  path: string,
  body: unknown,
  fetcher: typeof fetch = fetch,
  timeoutMs: number = ISSUER_TIMEOUT_MS,
): Promise<T> {
  const controller = new AbortController()
  let timedOut = false
  const late = () =>
    new IssuerError(0, 'timeout', `the issuer did not answer within ${timeoutMs / 1000} s`)
  // A fetcher that does not watch the signal is raced against the deadline too.
  const deadline = new Promise<never>((_, reject) => {
    controller.signal.addEventListener('abort', () => reject(late()), { once: true })
  })
  deadline.catch(() => undefined)
  const timer = setTimeout(() => {
    timedOut = true
    controller.abort()
  }, timeoutMs)
  try {
    let response: Response
    try {
      response = await Promise.race([
        fetcher(`${issuer}${path}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(body),
          // Nothing of the page's origin is sent: the issuer sets no cookie.
          credentials: 'omit',
          cache: 'no-store',
          signal: controller.signal,
        }),
        deadline,
      ])
    } catch {
      if (timedOut) throw late()
      throw new IssuerError(0, 'unreachable', 'the issuer could not be reached')
    }
    let answer: unknown
    try {
      answer = await Promise.race([response.json() as Promise<unknown>, deadline])
    } catch {
      if (timedOut) throw late()
      throw new IssuerError(response.status, 'unreadable', `the issuer answered ${response.status}`)
    }
    if (!response.ok) {
      const { error, message } = (answer ?? {}) as { error?: unknown; message?: unknown }
      throw new IssuerError(
        response.status,
        typeof error === 'string' ? error : 'unknown',
        typeof message === 'string' ? message : `the issuer answered ${response.status}`,
      )
    }
    return answer as T
  } finally {
    clearTimeout(timer)
  }
}
