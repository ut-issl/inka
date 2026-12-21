/**
 * The wiring constants: where the bundle talks to `inka serve`.
 *
 * The server reads the project, signs and writes; the page computes. Every
 * address is relative to wherever the bundle is mounted.
 */

/**
 * The name the page is asked for by, with the queue choice as its query
 * (`page?state=…`). It is computed in the browser, not fetched.
 */
export const PAGE_URL = './page'

/** Endpoint saying who the server records decisions as, if it records. */
export const SESSION_URL = './api/session'

/** Endpoint answering with the files the core reads, and the state of that reading. */
export const FILES_URL = './api/files'

/** Endpoint the records a decision wrote are signed at; present only on a server that signs. */
export const SIGN_URL = './api/sign'

/** Endpoint the files a decision wrote are written to; present only on a recording server. */
export const WRITE_URL = './api/write'

/** Endpoint the names in the roles of the policy are converted to accounts at; present only on a recording server. */
export const ACCOUNTS_URL = './api/accounts'
