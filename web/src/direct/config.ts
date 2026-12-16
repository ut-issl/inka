/**
 * The settings of the application opened directly in a browser.
 *
 * The same bundle runs under `inka serve` and at `app.inka-project.org`. Only
 * the latter serves `app-config.json` next to `index.html`, with where the
 * issuer is and which GitHub App to log in with; its presence is what makes
 * the page the application opened directly. Under `inka serve` the name is
 * not found, or answers the page's own HTML, and the page is what it was.
 */

/** Where the settings are read from: the root of the application's origin. */
export const CONFIG_URL = '/app-config.json'

/** The settings of the application opened directly. */
export interface DirectConfig {
  /** The issuer's origin, such as `https://issuer.inka-project.org`. */
  issuer: string
  /**
   * The client id of inka's review app, the GitHub App the application logs
   * in with; empty until the app is made, when no one can log in yet.
   */
  githubClientId: string
  /** The origin the application is served from, which GitHub redirects back to. */
  origin: string
}

const isHttpsOrigin = (value: unknown): value is string =>
  typeof value === 'string' && /^https:\/\/[A-Za-z0-9.-]+(:\d+)?$/.test(value)

/** The settings in `text`, or `null` when it does not hold them. */
export function parseConfig(text: string): DirectConfig | null {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch {
    return null
  }
  if (typeof value !== 'object' || value === null) return null
  const { issuer, github_client_id: githubClientId, origin } = value as Record<string, unknown>
  if (!isHttpsOrigin(issuer) || !isHttpsOrigin(origin)) return null
  if (typeof githubClientId !== 'string' || !/^[A-Za-z0-9.]*$/.test(githubClientId)) return null
  return { issuer, githubClientId, origin }
}

/**
 * How long reading the settings may take, the body read in full: the page
 * waits for them before showing anything.
 */
export const CONFIG_TIMEOUT_MS = 10_000

/**
 * The settings of the application opened directly, or `null` when the page
 * is not it: under `inka serve`, or wherever `app-config.json` is not there.
 * Settings not read within `timeoutMs` are taken as not there, so that a
 * page is shown rather than none at all.
 */
export async function directConfig(
  fetcher: typeof fetch = fetch,
  timeoutMs: number = CONFIG_TIMEOUT_MS,
): Promise<DirectConfig | null> {
  const controller = new AbortController()
  let timer: ReturnType<typeof setTimeout> | undefined
  const deadline = new Promise<null>((resolve) => {
    timer = setTimeout(() => {
      controller.abort()
      resolve(null)
    }, timeoutMs)
  })
  try {
    return await Promise.race([readConfig(fetcher, controller.signal), deadline])
  } finally {
    clearTimeout(timer)
  }
}

async function readConfig(fetcher: typeof fetch, signal: AbortSignal): Promise<DirectConfig | null> {
  let response: Response
  try {
    response = await fetcher(CONFIG_URL, { cache: 'no-store', signal })
  } catch {
    return null
  }
  if (!response.ok) return null
  if (!(response.headers.get('Content-Type') ?? '').includes('application/json')) return null
  try {
    return parseConfig(await response.text())
  } catch {
    // The body broke off: as if there were no settings, and the page is the
    // one `inka serve` gives, rather than none at all.
    return null
  }
}
