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

/** Posts `body` to `path` of the issuer at `issuer`, and reads its JSON answer. */
export async function post<T>(
  issuer: string,
  path: string,
  body: unknown,
  fetcher: typeof fetch = fetch,
): Promise<T> {
  let response: Response
  try {
    response = await fetcher(`${issuer}${path}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      // Nothing of the page's origin is sent: the issuer sets no cookie.
      credentials: 'omit',
      cache: 'no-store',
    })
  } catch {
    throw new IssuerError(0, 'unreachable', 'the issuer could not be reached')
  }
  let answer: unknown
  try {
    answer = await response.json()
  } catch {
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
}
