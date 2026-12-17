# inka — Issuer

The issuer gives a certificate to the key on a device once the provider has confirmed that the user logged in, and
logs every certificate it gives in public. It is run by the inka project at `https://issuer.inka-project.org`, as a
Cloudflare Worker built from `issuer/` in this repository. What a certificate means to inka, and how inka verifies
one, is in the specification (`spec.md`, Identity).
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/issuer/).

## The code

- `issuer/core` (the crate `inka-issuer`) holds all the logic: reading a request, checking the signature over the
  challenge, confirming the login with GitHub, building and renewing the certificate, the rows of the log, the
  transformed account numbers, the rate limits, the routes and their answers, and the SQL. It builds and is tested
  natively.
- `issuer/worker` (the crate `inka-issuer-worker`) joins it to Cloudflare: the D1 database, `fetch`, the rate
  limiters, the secrets and the clock. It is built for `wasm32-unknown-unknown` with `worker-build`.
- `issuer/migrations` holds the D1 tables, and `issuer/wrangler.toml` the Worker's settings.
- `issuer/` is a Cargo workspace of its own, with its own `Cargo.lock`. The Worker builds only for wasm32 and brings
  workers-rs and its wasm-bindgen with it; as a member of the root workspace it would put those into inka's lockfile,
  into `cargo deny` of what inka ships, and into the builds and tests on three operating systems that inka needs and
  the issuer does not. The issuer uses the `ssh-key` version that inka-core uses, and its tests take inka-core itself as
  a dev-dependency: a certificate the issuer issues is verified there by inka-core, records signed under it included,
  so the two cannot drift apart unnoticed. The workflow `issuer.yaml` builds, lints and tests it.

## The API

Every answer is JSON, with the status 200 on success. An error is `{"error": <code>, "message": <text>}` with its
status; a message names what was wrong, and quotes nothing of the request. No answer is cached.

| Request | Answer |
| --- | --- |
| `POST /challenge` | `{"challenge", "expires_at"}`: a one-time value and its expiry in Unix seconds. |
| `POST /certificate` | `{"certificate"}`: the certificate, one OpenSSH line without a comment. |
| `POST /renew` | `{"certificate"}`: a new certificate in place of the one given, as `POST /certificate` answers. |
| `POST /keys` | `{"keys"}`: the keys certified for the account that logs in ([Stopping a key](#stopping-a-key)). |
| `POST /stop` | `{"row"}`: the row of the public log that stopped the key ([Stopping a key](#stopping-a-key)). |
| `POST /google/device` | Google's start of a device flow, passed on ([Login with Google](#login-with-google)). |
| `POST /google/token` | `{"access_token"}` once the user has entered the code ([Login with Google](#login-with-google)). |
| `POST /github/web/token` | The tokens of the review app for the code of a redirect ([Login from the browser](#login-from-the-browser)). |
| `POST /github/web/refresh` | New tokens of the review app for a refresh token ([Login from the browser](#login-from-the-browser)). |
| `GET /log?after=<seq>&limit=<n>` | `{"rows", "next_after"}`: up to `limit` rows after `after`, in order. |
| `GET /log/certificate/<hash>` | The row of the certificate of that hash, or 404. |
| `GET /log/key/<fingerprint>` | `{"rows"}`: the rows of the key of that fingerprint, in order. |
| `GET /issuer-key` | `{"current", "next", "renewable", "not_renewable"}`: the issuer keys ([The keys](#the-keys)). |

- A challenge is 32 random bytes in lowercase hexadecimal. It can be used once, within 5 minutes; the time it is
  held to is read when the body of `POST /certificate` or `POST /renew` has come in, not when the request started.
- The body of `POST /certificate`, at most 16 KiB:

  ```json
  {
    "public_key": "ssh-ed25519 AAAA…",
    "challenge": "<from POST /challenge>",
    "signature": "<sshsig blob in base64>",
    "login": {"provider": "github", "access_token": "<from the device flow of inka's GitHub login app>"},
    "display_name": "Iwata Taro"
  }
  ```

  `public_key` is the device's ed25519 public key. `signature` is an sshsig by that key over the characters of the
  challenge, under the namespace `certificate-request@inka-project.org`, as a record's `sig` holds one: the binary
  blob in base64 on one line. `display_name` may be left out.
- The issuer answers `POST /certificate` in this order, and a step that fails ends the request with no certificate:
  1. It holds the request to the rate limit of its address (429 `rate_limited`). Nothing of the body is read before.
  2. It reads the body as a stream, and stops as soon as it is past 16 KiB (413 `too_large`; a larger
     `Content-Length` is refused before anything); then the device key, which must be ed25519.
  3. It checks the signature over the challenge (400 `signature`). A bad signature leaves the challenge unused.
  4. It checks that the key was not stopped (403 `key_stopped`), leaving the challenge unused. inka then makes a new
     key, and asks again for it with the same token (`cli.md`, `inka auth`).
  5. It takes the challenge, so that it is used once (400 `challenge` when it is unknown, used or expired).
  6. It asks GitHub whether the token was given to inka's login app: `POST /applications/{client_id}/token`, with the
     app's client id and client secret. A token of another app, or one GitHub does not know, gets 401
     `login_refused`, and GitHub is asked nothing more.
  7. It asks GitHub's `GET /user` with the token for the login, the account number and the profile name, which must
     be of the account the check named. A token GitHub does not take gets 401 `login_refused`; GitHub failing gets
     502 `provider`.
  8. It checks that the login can be a reviewer name in inka (422 `reviewer_name`): a login that is a device name of
     Windows, such as `con`, cannot.
  9. It issues the certificate, appends its row to the log, stores the transformed account number for the key, and
     returns the certificate.
- The body of `POST /renew`, at most 16 KiB:

  ```json
  {
    "certificate": "ssh-ed25519-cert-v01@openssh.com AAAA…",
    "challenge": "<from POST /challenge>",
    "signature": "<sshsig blob in base64>"
  }
  ```

  `certificate` is the certificate the device holds, as the issuer gave it. `signature` is an sshsig by the
  certified key over the characters of the challenge, under the namespace `certificate-renewal@inka-project.org`,
  in the form of `POST /certificate`. The namespace is apart from that of a request, so that a proof made for one
  route is good for no other.
- A renewal asks the provider nothing: the device proves it holds the certified key, and the certificate says who it
  is for and when the login was ([Renewal](#renewal)). The issuer answers `POST /renew` in this order, all at the time
  read when the body has come in, and a step that fails ends the request with no certificate:
  1. It holds the request to the rate limit of its address (429 `rate_limited`). Nothing of the body is read before.
  2. It reads the body as a stream, as `POST /certificate` does (413 `too_large`).
  3. It checks the certificate (400 `certificate`): an OpenSSH user certificate of an ed25519 key with no critical
     option, signed with the issuer's current key or a key of `RENEWABLE_ISSUER_KEYS`, and not with a key of
     `UNRENEWABLE_ISSUER_KEYS`; not expired, and valid now, with one principal and a display name.
  4. It checks that the certificate's `logged-in` day began less than 90 days ago (403 `login_expired`). A
     certificate without the extension, or with one that is not a day, is refused the same way.
  5. It checks the signature over the challenge (400 `signature`). A bad signature leaves the challenge unused.
  6. It checks that the certificate is in the public log (400 `certificate`): what the issuer did not log, it did not
     issue, and it is not renewed.
  7. It checks that the key was not stopped (403 `key_stopped`).
  8. It takes the challenge, so that it is used once (400 `challenge`).
  9. It issues the new certificate, appends its row to the log, and returns it, as `POST /certificate` does in its
     step 9. The transformed account number is stored already, so nothing new is stored.
- `GET /log` gives 100 rows when `limit` is left out, and 500 at most. When a page is full, `next_after` is the
  `after` of the next; otherwise it is `null`. `GET /log/key/` gives 1000 rows at most. The hash in
  `/log/certificate/` is as the log holds it. The fingerprint in `/log/key/` is `SHA256:…` as OpenSSH prints it; its
  `/` and `+` may be percent-encoded or not.
- `GET /issuer-key` shows the current key, which signs, and the next key, which does not sign until it is promoted,
  each `{"slot", "public_key"}`, `next` possibly `null`; and the lists `renewable` and `not_renewable` of
  [Renewal](#renewal), public keys as OpenSSH lines (see [The keys](#the-keys)). Anyone can compare them with
  `crate/inka-core/issuer-keys`.
- A Google login is `{"provider": "google", "access_token": "<from POST /google/token>"}` in `login`, in
  `POST /certificate`, `POST /keys` and `POST /stop` alike. Steps 6 to 8 are then those of
  [Login with Google](#login-with-google); every other step is the same.
- A login from the application opened directly in a browser is
  `{"provider": "github-web", "access_token": "<the review app's access token>"}` in `login`, in `POST /certificate`,
  `POST /keys` and `POST /stop` alike. Step 6 then checks the token against the review app's client id and secret, in
  place of the login app's; every other step is the same, and the certificate's key id is `github:<account number>`,
  as for `inka auth` ([Login from the browser](#login-from-the-browser)).

## Login with Google

A person without a GitHub account logs in with Google (#470). Google's device flow, unlike GitHub's, needs the
client secret to finish, and inka holds no secret: so the issuer goes through the flow for inka, and inka talks to the
issuer alone.

1. `POST /google/device`, with no body, asks Google's `https://oauth2.googleapis.com/device/code` with the client id
   and the scopes `openid email`, and answers what Google answers:
   `{"device_code", "user_code", "verification_url", "expires_in", "interval"}`. The device code is good for nothing
   without the client secret.
2. The user opens the page and enters the code. Meanwhile inka polls `POST /google/token` with
   `{"device_code": "…"}`, at the interval, at most 16 KiB. The issuer asks Google's
   `https://oauth2.googleapis.com/token` with the client id, the client secret and the device code, and answers, as
   Google says: 400 `authorization_pending` until the code is entered, 400 `slow_down` when inka polls too often
   (inka then waits 5 seconds more each time), 403 `access_denied` when the user refused, 400 `expired_token` when
   the code expired or is not Google's, and 502 `provider` for any other answer. Once the code is entered, it answers
   `{"access_token"}`: the access token alone. Google's ID token and refresh token are passed on to no one, and kept
   nowhere.
3. inka sends the access token in `login`, as for GitHub. In place of GitHub's steps 6 and 7, the issuer asks
   Google's `https://oauth2.googleapis.com/tokeninfo`, over TLS, with the token in the body and not the URL. The
   answer must name inka's client as the token's `aud` (and as its `azp`, when it has one), or the login is refused
   with 401 `login_refused`, as is a token Google does not take. Its `sub` is the account id, which must be decimal
   digits; its `email` must be one Google verified (`email_verified`), or the login is refused with 403
   `email_not_verified`. Nothing else of the account is read: the scopes give no profile name.
4. In place of step 8, the address must be a reviewer name in inka (422 `reviewer_name`): one `@`, up to 249
   characters of ASCII letters, digits, `.`, `_`, `-`, `+` and `@`, not starting or ending with `.`, and with no
   device name of Windows before its first `.`. An address with another character is refused, not changed. The
   bound of 249 leaves room for `.jsonl` in the name of the file of the reviewer's records, which a file system
   takes up to 255 bytes; an address may be up to 254.

The certificate of a Google login has the address as its principal, which is the reviewer name, and
`google:<sub>` as its key id; the display name is the one given, or else the address. A GitHub login cannot contain
`@`, so a reviewer name from Google never is one from GitHub. The account is stored, transformed, as
`google:<sub>`, so the owner of a Google account lists and stops its keys with a Google login, and with no other.
Renewal is the same for both providers.

While `GOOGLE_CLIENT_ID` in `wrangler.toml` is empty or the secret `GOOGLE_CLIENT_SECRET` is missing
([Setting up](#setting-up), step 9), `POST /google/device`, `POST /google/token` and every request with a Google login
answer 503 `unavailable`, and nothing else changes. A client id or secret that cannot be read is taken the same way.

## Login from the browser

The application opened directly in a browser (release 6, #448) reads and writes the repositories of a project
through GitHub's API, in the name of the person who logs in, so it logs in with an app that can do so: inka's
*review app*, a second GitHub App beside the login app of `inka auth`. The review app has the permissions Contents
(read and write), Pull requests (read and write) and Metadata (read); the owner of a project installs it on the
project's repository once. The login app keeps no permission, so a token of `inka auth` still reads and writes
nothing.

The application logs in by a redirect, with PKCE, and the code is exchanged through the issuer, which holds the
review app's client secret:

1. The application makes a code verifier, sends the user to GitHub's `https://github.com/login/oauth/authorize` with
   the review app's client id, the redirect URL `<APP_ORIGIN>/auth/callback`, the S256 challenge of the verifier
   and a state, and keeps the verifier and the state in the tab.
2. GitHub redirects back with a code and the state. The application checks the state and calls
   `POST /github/web/token` with `{"code", "code_verifier"}`, at most 16 KiB. The issuer asks GitHub's
   `https://github.com/login/oauth/access_token` with the client id, the client secret, the code, the verifier and
   the redirect URL, which the issuer builds from `APP_ORIGIN` and is not sent by the page. It answers
   `{"access_token", "expires_in", "refresh_token", "refresh_token_expires_in"}`, or 401 `login_refused` when GitHub
   does not take the code, and 502 `provider` for any other answer. An app whose user tokens do not expire gives no
   refresh token, and is taken as one set up wrong (502).
3. Before the access token expires (8 hours), the application calls `POST /github/web/refresh` with
   `{"refresh_token"}`, and the issuer asks the same endpoint with the grant `refresh_token`. GitHub gives a new
   refresh token each time, and the old one stops working.

The issuer keeps none of the tokens, logs nothing of them, and passes them to no one but the page that asked. The
application keeps them in the browser (`web-ui.md`).

A page may call the issuer only from `APP_ORIGIN`, the variable of `wrangler.toml`: the answer to a request whose
`Origin` is that origin exactly carries `Access-Control-Allow-Origin` with it; a preflight (`OPTIONS`) from it is
answered 204 with the methods `GET, POST` and the header `Content-Type`. Every answer, preflights included, carries
`Vary: Origin`. A page of any other origin gets no `Access-Control-Allow-Origin`, so its browser does not let it read
the answer. Nothing is sent with credentials: the
issuer sets no cookie, and a login travels in the body.

While `GITHUB_WEB_CLIENT_ID` in `wrangler.toml` is empty, or the secret `GITHUB_WEB_CLIENT_SECRET` or the variable
`APP_ORIGIN` is missing or cannot be read ([Setting up](#setting-up), step 10), `POST /github/web/token`,
`POST /github/web/refresh` and every request with a `github-web` login answer 503 `unavailable`, and nothing else
changes. `APP_ORIGIN` must be `https://` and a host name, with nothing after it.

## The certificate

An OpenSSH user certificate of the device key (`spec.md`, Identity):

- its one principal is the reviewer name: the GitHub login, or the verified address of the Google account;
- its key id is `github:<account number>`, or `google:<sub>`;
- its extension `display-name@inka-project.org` holds the display name: the one given, or else the GitHub profile
  name, or else the login; for Google, the one given or else the address. A display name is 1 to 100 characters with
  no control character, with the whitespace around it dropped; one given that is not is refused, and a profile name
  that is not is passed over;
- its extension `logged-in@inka-project.org` holds the UTC day the issuer confirmed the login with the provider, as an
  RFC 3339 `full-date`, `YYYY-MM-DD`: the day of the moment of issue. A renewal carries it over unchanged, so the
  certificate always says when its holder last logged in, and the issuer need store nothing to know it;
- its `valid after` is the moment of issue minus 5 minutes, so that a device whose clock is a little behind can use
  it at once, and its `valid before` is the moment of issue plus 30 days. It is so valid for 30 days and 5 minutes,
  and stops being valid exactly 30 days after it was issued. The moment of issue is read after the provider has
  confirmed the login, and the day of the certificate's row in the log is the UTC day of that same moment;
- it has no critical option and no other extension, a random nonce and the serial 0;
- it is signed with the current issuer key.

inka verifies a certificate with or without the `logged-in` extension: those the issuer gave before it wrote one
still verify, and verifying a record does not read it.

## Renewal

A certificate is renewed by `POST /renew`, with the certificate and a signature by its key alone: inka keeps no
GitHub token, so the issuer cannot ask GitHub again. The new certificate is of the same key, with the same
principal, key id, display name and `logged-in` day; its validity is new, from 5 minutes before the moment of
renewal to 30 days after it, as at issue. It is logged as an issued certificate is.

- **90 days from the login.** A certificate is renewed only while fewer than 90 days have passed since the start of
  its `logged-in` day: one whose day is `D` is renewed up to the end of the UTC day `D + 89`, and refused from the
  start of `D + 90` with 403 `login_expired`. The user then logs in again with `inka auth`. A renewal on the last day
  gives a certificate valid for 30 days more, so a device can sign up to about 120 days after a login.
- **Not after expiry.** An expired certificate is not renewed, however little past its expiry: the device logs in
  again. inka renews a certificate while it has days left (`cli.md`, `inka auth`).
- **The current key, and the keys a planned change replaced.** The issuer renews a certificate signed with its
  current key or with a key of the secret `RENEWABLE_ISSUER_KEYS`, and never one signed with a key of the secret
  `UNRENEWABLE_ISSUER_KEYS`, which wins over both, the current key included. The renewed certificate is signed with
  the current key. `promote` adds the key it replaces to `RENEWABLE_ISSUER_KEYS`, so a planned change of key asks no
  one to log in again; `emergency` adds the key it replaces to `UNRENEWABLE_ISSUER_KEYS` and takes it out of
  `RENEWABLE_ISSUER_KEYS`, so nothing signed with a key that may be known to others is renewed, and its devices log
  in again. Each list is one OpenSSH ed25519 public key a line, `#` lines and blank lines passed over; a list that
  does not read fails every request that needs the issuer's secrets, as any secret does. The keys come from the
  Worker's secrets alone, never from a request, and the next key is not renewed for unless it is listed. A key may
  stay in `RENEWABLE_ISSUER_KEYS` for good: 30 days after it last signed, no certificate under it is valid to
  renew.
- **Only what was logged.** The certificate must be in the public log, so a certificate made with a stolen issuer key
  is not laundered into one under the current key.
- **Not a stopped key** ([Stopping a key](#stopping-a-key)).

## Stopping a key

The owner of a lost or stolen device stops its key without waiting for its certificate to expire. They log in with the
provider of the account, GitHub or Google, as for a certificate, on any device: nothing but the login is asked, since
the device that holds the key may be the one that was lost. inka does it with `inka auth --stop`
(`cli.md`, `inka auth`); the issuer has no page of its own.

- The body of `POST /keys` and of `POST /stop`, at most 16 KiB:

  ```json
  {
    "login": {"provider": "github", "access_token": "<from the device flow of inka's GitHub login app>"},
    "key_fingerprint": "SHA256:…"
  }
  ```

  `key_fingerprint`, the key to stop, is in the body of `POST /stop` alone.
- The issuer answers each in this order: it holds the request to the rate limit of its address (429
  `rate_limited`); reads the body as `POST /certificate` does (413 `too_large`; 400 `bad_request` for a
  `key_fingerprint` that is not one, before the provider is asked); and confirms the login with the provider as
  `POST /certificate` does in its steps 6 and 7, or as [Login with Google](#login-with-google) does (401
  `login_refused`, 502 `provider`). The account is then transformed as
  for the table `accounts`, and the keys certified for it are those the table holds for that value.
- `POST /keys` answers `{"keys": [{"key_fingerprint", "first_certified", "last_certified", "stopped"}, …]}`, in the
  order of their first certificate: per key, the UTC days of its first and last certificates in the public log, and
  the day it was stopped, or `null`, over the whole log. The keys of another account are never listed. At most
  1000 keys are listed, those of the first certificates, so that the answer stays within what inka reads of it.
- `POST /stop` stops the key when it was certified for the account: it appends a row of the kind `stop` to the
  public log, and answers `{"row": <that row>}`. A key stopped already appends nothing, and the answer is its first
  stop. A key certified for another account, or for none, gets 404 `unknown_key`, the same answer either way, so
  nothing is learnt of the keys of others. Whether the key is the account's is looked up for that key alone, not in
  the list.
- A stopped key is certified no more: `POST /certificate` and `POST /renew` answer 403 `key_stopped`. Nothing undoes
  a stop. The append of a row itself requires that the log has no stop of its key, so a certificate whose request
  was checked before a stop came in is not logged after it (403 `key_stopped`), and two stops of a key that come in
  together append one row; a unique index on the stops of a key holds the same. A trigger on the log refuses the row
  of a certificate for a stopped key whatever SQL appends it, so a request the Worker deployed before served while a
  deploy began cannot log one either. A log read from the issuer is taken only when each row's kind and certificate
  hash agree: a certificate's row has 64 lowercase hexadecimal digits, and a stop's has none.
- Records the key signed before are not invalidated: their certificates still verify offline. The check before a
  shared branch (#442) turns them away by the public log; people decide on the others with `inka eval --signed-by`
  (`cli.md`).

## The public log

The table `log` holds one row per certificate issued and per key stopped, and is only appended to: the database
refuses to change or delete a row. A row holds exactly:

- `seq`: the sequence number, from 1;
- `kind`: `certificate` for a certificate issued, `stop` for a key stopped;
- `certificate_hash`: for a certificate, SHA-256 of the binary certificate, in lowercase hexadecimal; `null` for a
  stop. The binary certificate is what the base64 field of its OpenSSH line decodes to, the comment apart, so the
  hash of a record's `cert` is the hash of its certificate;
- `key_fingerprint`: the SHA-256 fingerprint of the device key, `SHA256:<base64>`;
- `date`: the UTC day of the moment of issue, or of the stop, `YYYY-MM-DD`;
- `previous_hash`: the hash of the row before, or 64 zeros for the first row.

The hash of a row is SHA-256, in lowercase hexadecimal, of five lines in this order, each followed by a line feed,
the number in decimal:

```text
<seq>\n<certificate_hash>\n<key_fingerprint>\n<date>\n<previous_hash>\n
```

For a stop, the second line is `stop`, which no certificate hash can be, so the kind is covered by the hash. The hash
of a certificate's row is what it was before the log held stops: the rows logged before are unchanged, and so is the
chain.

So a row that is changed or removed breaks the chain at the row after it, and anyone who keeps a copy of the log can
tell. Nothing in the log points at an account: no account number, login, display name, email address or provider.

## What is stored, and what is not

The issuer stores and logs nothing but the public log and the transformed account values, and the challenges while
they wait to be used. Its D1 database has these three tables, and nothing else:

- `challenges`: each challenge handed out and not yet used, with its expiry. It is deleted when it is used, and
  every expired one is deleted each time a challenge is handed out.
- `log`: the public log.
- `accounts`: per key fingerprint, the account it was certified for, transformed: HMAC-SHA256 of the key id,
  `github:<account number>` or `google:<sub>`, under the secret `ACCOUNT_HMAC_KEY`, in lowercase hexadecimal. A key
  certified for two accounts has two rows. It is kept so that the owner of a lost device can later find the keys of
  their account and stop one. It is not public.

The issuer neither stores nor logs an access token, login, account number, name, display name, email address,
connection address or certificate. The Worker writes no log line, and `wrangler.toml` turns Workers Logs and Logpush
off.

Cloudflare, as the operator of the network that carries each connection, sees the address it comes from. The issuer
neither reads that address into its storage nor logs it. The rate limits use it only in memory, as the key of a
count that Cloudflare's rate limiter keeps for one period.

A test (`issuer/core/tests/issue.rs`) issues certificates through the same SQL on SQLite, then reads every table and
finds only these values.

## Limits

| What | Limit |
| --- | --- |
| A challenge | used once, within 5 minutes |
| The body of any `POST` route but `POST /challenge` and `POST /google/device` | 16 KiB |
| A display name | 1 to 100 characters, no control character |
| `GET /log` | 100 rows by default, 500 at most |
| `GET /log/key/` | 1000 rows at most |
| `POST /keys` | 1000 keys at most |
| `POST /challenge` | 20 per minute per address |
| `POST /certificate` | 10 per minute per address |
| `POST /renew` | 10 per minute per address |
| `POST /keys`, `POST /stop` | 10 per minute per address, each |
| `POST /google/device` | 20 per minute per address |
| `POST /google/token` | 120 per minute per address: one login polls every 5 seconds or more |
| `POST /github/web/token`, `POST /github/web/refresh` | 20 per minute per address, together |
| Renewing a certificate | while its `logged-in` day began less than 90 days ago |

The rate limits are the Workers Rate Limiting bindings `CHALLENGE_LIMIT`, `CERTIFICATE_LIMIT`, `RENEWAL_LIMIT`,
`KEYS_LIMIT`, `STOP_LIMIT`, `GOOGLE_DEVICE_LIMIT`, `GOOGLE_TOKEN_LIMIT` and `GITHUB_WEB_LIMIT` of `wrangler.toml`,
counted per client address over 60 seconds. They are generous enough for a room of people behind one address to log in
at once. A request over the limit gets 429 `rate_limited` with `Retry-After: 60`, and changes nothing: no challenge is
stored or used, and no provider is asked. Should the rate limiter itself fail, requests are let through, so that its
outage does not keep everyone out.

## The keys

The Worker holds these secrets, and one setting:

- `ISSUER_KEY_A` and `ISSUER_KEY_B`: two slots of ed25519 private keys that certificates are signed with, each in
  PKCS #8 PEM as `openssl genpkey -algorithm ed25519` writes it.
- `ISSUER_KEY_SLOT`: `a` or `b`, the slot of the *current* key, which signs. The other slot holds the *next* key, if
  there is one: it signs nothing until it is promoted, so that a release of inka can trust it first.
- `ACCOUNT_HMAC_KEY`: 32 random bytes in base64, as `openssl rand -base64 32` writes them.
- `GITHUB_CLIENT_SECRET`: the client secret of inka's GitHub login app.
- `GITHUB_CLIENT_ID`, a variable in `wrangler.toml` and not a secret: the app's client id, which is public.
- `GOOGLE_CLIENT_SECRET`, optional: the client secret of inka's Google login client. `GOOGLE_CLIENT_ID`, a variable in
  `wrangler.toml`, is its client id ([Login with Google](#login-with-google)).
- `RENEWABLE_ISSUER_KEYS` and `UNRENEWABLE_ISSUER_KEYS`, optional: the earlier issuer keys whose certificates
  `POST /renew` renews, and the keys whose certificates it never renews ([Renewal](#renewal)). They hold public keys,
  and `GET /issuer-key` shows them; they are secrets so that `issuer-keys.yaml` can change them without a deploy,
  reading them back from `GET /issuer-key`. Missing, each is empty.

They are changed by the workflow `issuer-keys.yaml`, started by hand on `main`, in the environment `issuer`:

- it makes each key on the runner, in a shell variable, and pipes it to `wrangler secret put`: no private key or
  secret is written to a file or to the log;
- it prints only public keys, and their fingerprints, to the job summary.

Its operations are:

- `setup`: the first setup. It makes a key in each slot, makes `ACCOUNT_HMAC_KEY`, and names `a` current, in that
  order. It is refused once the Worker has `ISSUER_KEY_SLOT` or `ACCOUNT_HMAC_KEY`, and when the Worker's secrets
  cannot be listed. If it stops before `ACCOUNT_HMAC_KEY` is put, run it again. If it stops after that and before
  `ISSUER_KEY_SLOT` is put, or the run is cancelled there, running it again alone does not recover: it is refused,
  since `ACCOUNT_HMAC_KEY` exists. Recover by hand, logged in to the Cloudflare account:
  1. Check that `npx wrangler secret list --name inka-issuer` lists `ACCOUNT_HMAC_KEY` and does not list
     `ISSUER_KEY_SLOT`, and that `GET /issuer-key` answers 500. No certificate has then been issued, so nothing has
     been transformed with that `ACCOUNT_HMAC_KEY`.
  2. Delete it with `npx wrangler secret delete ACCOUNT_HMAC_KEY --name inka-issuer`.
  3. Run `setup` again.

  Never do this once `ISSUER_KEY_SLOT` is listed: the Worker may have issued certificates, and a new
  `ACCOUNT_HMAC_KEY` would no longer find their accounts.
- `make-next`: makes a new next key in the slot that is not current, without touching the current key. It is
  refused when the Worker has a next key already, unless `replace-next-public-key` names that key; the key is then
  replaced, and the summary says so.
- `promote`: makes the next key current. It is refused unless the key given as `next-public-key` is the Worker's next
  key and the latest release of inka ships it in `crate/inka-core/issuer-keys`, and when that key is in
  `UNRENEWABLE_ISSUER_KEYS`. Before it switches the slot, it puts the key then current into
  `RENEWABLE_ISSUER_KEYS`, with the keys already there, less those of `UNRENEWABLE_ISSUER_KEYS`.
- `emergency`: first puts the key then current into `UNRENEWABLE_ISSUER_KEYS`, and `RENEWABLE_ISSUER_KEYS` without
  it, so that no certificate under it is renewed from that moment, even while it still signs; then makes a new key
  in the slot that is not current and makes it current at once.
- `github-client-secret`: puts the environment secret `INKA_OAUTH_CLIENT_SECRET` into the Worker as
  `GITHUB_CLIENT_SECRET`.

`ACCOUNT_HMAC_KEY` is made once, by `setup`: a new one would no longer find the accounts of the keys already
certified.

### Replacing the issuer key

A key is replaced in two steps, with a release of inka between them, so that every inka that trusts the old key is
followed by one that trusts the new key before the issuer signs with it:

1. Run `issuer-keys.yaml` with `make-next`. Copy the public key from the job summary. If the Worker has a next key
   already, the run is refused: promote that key instead, or name it in `replace-next-public-key` to discard it.
2. Add the line to `crate/inka-core/issuer-keys` by a pull request, below the keys already there. Keep the old keys:
   records certified under them still verify.
3. Release inka ([RELEASING.md](https://github.com/ut-issl/inka/blob/main/RELEASING.md)), and say in the release
   notes that it trusts a new issuer key. Run `app-deploy.yaml` on `main` too: the application opened directly is
   built with the issuer keys of the commit it is deployed from, and serves them at
   `https://app.inka-project.org/issuer-keys`.
4. Give people time to update: an inka older than the release does not trust what the new key signs.
5. Run `issuer-keys.yaml` with `promote`, giving the public key as `next-public-key`. The run checks that the
   Worker's next key is that key, that the latest release ships it and that the application opened directly serves
   it among its issuer keys, lists the old key in `RENEWABLE_ISSUER_KEYS`, then makes the new key current. The
   check of the application is not skipped, even when only the command line is in use: the application opened
   directly is part of what inka deploys, and while it is unreachable or serves older keys, `promote` is refused and
   the old key keeps signing; deploy it with `app-deploy.yaml` and run `promote` again. A `promote` and a deploy
   of the application never run at once (the one waits for the other), so the keys the check read are those
   served when the key is made current. `emergency` does not check it, and takes no group of the application's
   deploy.
6. Tell the users of the application opened directly to reload its tabs: a tab opened before the deploy of step 3
   keeps the core it loaded, which does not trust the new key. Such a tab says to reload when it meets a
   certificate under the new key, and deletes nothing.
7. Check that `GET /issuer-key` shows it as `current`, and the old key in `renewable`. The old key stays in the other
   slot as `next`, and signs nothing; the certificates it signed are renewed under the new key, so no one logs in
   again for the change. To make a new next key, run `make-next` with `replace-next-public-key` set to that old key, as
   `GET /issuer-key` shows it: `make-next` does not overwrite a next key that is not named.

A key that was ever current stays in `crate/inka-core/issuer-keys` for good: records certified under it must keep
verifying, and inka trusts only the keys of that file. The key that `make-next` replaces in step 7 is such a key.
Only a next key that was never promoted may be removed from the file, when `make-next` replaces it before any
`promote`: it never signed, and a release that shipped it shipped a key that will never be used.

Every step that makes a key makes it, writes its public key and puts it into the Worker before it changes
`ISSUER_KEY_SLOT`, and a run that fails changes the slot no more. `promote` and `emergency` change `ISSUER_KEY_SLOT`
only after all of that, and the lists of [Renewal](#renewal), have been put. The lists are put first, and are not
put back when a later step fails:

- `promote` that fails after it put `RENEWABLE_ISSUER_KEYS` leaves the key still current listed as renewable, which
  changes nothing, since the current key is renewed for anyway. Run `promote` again.
- `emergency` that fails after it put `UNRENEWABLE_ISSUER_KEYS` leaves the old key still current and signing, while
  no certificate under it is renewed, its own new ones included: devices sign until their certificates expire, and
  then log in again. This is what an emergency asks for, so recover by finishing it, as
  [When the current key may be known to others](#when-the-current-key-may-be-known-to-others) says.

On the first setup, `setup` makes both slots at once: add both public keys to `issuer-keys` and release inka before
any certificate is relied on. Since that release ships the next key too, the first replacement can start at step 4.

### When the current key may be known to others

1. If a run of `issuer-keys.yaml` with `promote` is waiting for a deploy of the application, cancel it first: the
   operations of that workflow run one at a time, so the emergency would wait behind it, and a promotion that
   waits has changed nothing yet. Then run `issuer-keys.yaml` with `emergency`. The old key is listed in
   `UNRENEWABLE_ISSUER_KEYS` first, so no certificate under it is renewed; then the issuer signs with a new key at
   once, and the old key signs nothing more.
   Check that `GET /issuer-key` shows the old key in `not_renewable` and not in `renewable`. Its devices log in again
   with `inka auth`.

   If the run fails, read its job summary and `GET /issuer-key`. When `not_renewable` lists the old key but
   `current` is still the old key, the lists were changed and the new key was not made or not switched to; they
   stay changed. Run `emergency` again: it lists the old key again, which changes nothing, makes a new key in the
   other slot, replacing whatever a failed run left there, and switches to it. When `not_renewable` does not list
   the old key yet, nothing was changed. Either way, check again that `current` is a new key, that `not_renewable`
   lists the old one, and that `renewable` does not.
2. Add the new public key to `crate/inka-core/issuer-keys` by a pull request and release inka at once. Until people
   update, their inka does not trust the certificates the issuer gives. Once the pull request is merged, run
   `app-deploy.yaml` at once too: until it is deployed, the application opened directly does not trust them either,
   and a browser renewing its certificate keeps the one it holds, which it uses to its end. Deploying an older
   bundle again does not help, since the issuer signs with the new key only. Then tell the users to reload the
   application's tabs: a tab opened before the deploy keeps its core, and says to reload when it meets a
   certificate under the new key.
3. Keep the old key in `issuer-keys`, so that records certified under it still verify. Decide, in an issue, what to
   do about certificates under it: those the issuer logged were issued by the issuer, and one under the old key that
   is not in the public log was not.

## Deploying

The Worker is deployed by the workflow `issuer-deploy.yaml`, also started by hand on `main` in the environment
`issuer`. It refuses the placeholders of `wrangler.toml`, applies the D1 migrations not yet applied, and deploys the
Worker built from that commit. A release of inka does not deploy the issuer.

The privacy policy and the terms of service that cover the issuer are on the site
`https://inka-project.org/privacy/` and `/terms/` (and `/ja/privacy/`, `/ja/terms/`), whose pages are in
`homepage/public`. The site is a Worker of its own, `inka-site`, that serves those files and
nothing else, deployed by the workflow `site-deploy.yaml` by hand, on `main`, in the environment `site`, as the
application opened directly is by `app-deploy.yaml`: the two static Workers are deployed with a token of their
own, without the D1 permission ([Setting up](#setting-up), step 11). A change to what the issuer
receives or stores changes the policy in the same pull request, and once it is merged, `site-deploy.yaml` is run as
well as `issuer-deploy.yaml`, so that the published policy is that of the issuer deployed.

## Who can change the issuer

Only the issuer's function can use its private keys: a key is a secret of the Worker, which Cloudflare gives to the
Worker and to no one else, not even to the maintainers who put it there. Those who can change the function or its
settings are those who can release inka:

- the code and `wrangler.toml` are changed only through pull requests to `main`, which is protected;
- the keys and the deploys go through `issuer-keys.yaml` and `issuer-deploy.yaml`, which run only in the environment
  `issuer`, whose required reviewers are those who can release inka, and which holds the only Cloudflare API token
  that reaches the D1 database;
- the static Workers (the site and the application opened directly) are deployed in the environment `site`, whose
  required reviewers are the same, with a token without the D1 permission, so that it cannot reach the D1 database
  through Cloudflare's API. Cloudflare grants *Workers Scripts: Edit* for a whole account, not for one Worker, so
  that token could still replace the issuer Worker's code and change its secrets, and a Worker so replaced would run
  with the issuer's database and keys. The separate token keeps a leak of it from reaching the database directly;
  the required reviewers of `site` guard the rest, as those of `issuer` do. What code served from the application
  could do with the GitHub tokens and the key a browser holds there, and how putting it right starts if it was
  not reviewed, is in `web-ui.md` (Deploying and operating the application);
- the Cloudflare account that runs the Worker has as members only those who can release inka;
- the GitHub login app belongs to the organization inka-project, and is managed by its owners;
- the Google login client belongs to a Google Cloud project whose owners are those who can release inka.

All of them use two-factor authentication, on GitHub (which the organization requires in its settings) and on
Cloudflare (which the account requires).

## Setting up

Done once by a maintainer who can release inka, in this order:

1. **Cloudflare account.** Use an account to which only those who can release inka belong, each with two-factor
   authentication; require it in the account's settings. Add the zone `inka-project.org` to the account, if it is not
   there.
2. **D1 database.** Run `npx wrangler d1 create inka-issuer`, logged in to that account, and put the `database_id`
   it prints into `issuer/wrangler.toml` in place of the placeholder.
3. **GitHub login app.** In the settings of the organization inka-project, under Developer settings → GitHub Apps,
   create a GitHub App (inka's is *inka-login*) with the homepage `https://github.com/ut-issl/inka`, no callback URL,
   *Expire user authorization tokens* checked, *Enable Device Flow* checked, the webhook inactive, no permission at
   all, and installable on any account. It is apart from any app that automates the repository: a login only learns
   who the user is, so the token a reviewer's device holds can do nothing else, and it expires within eight hours.
   The device flow also returns a refresh token, valid for six months, which renews the token without the client
   secret: `inka auth` (#438) uses the access token for the one request to the issuer and keeps neither.
   Put its client id into `issuer/wrangler.toml` as `GITHUB_CLIENT_ID` in place of the placeholder; it is public and
   is compiled into inka (#438). Generate a client secret, and keep it for step 5 only. No private key is needed.
4. **Pull request.** Merge the two placeholders' replacements, steps 2 and 3, by a pull request. The deploy workflow
   refuses the placeholders.
5. **API token and GitHub environment.** In the Cloudflare dashboard, under My Profile → API Tokens, create a token
   for that account only, with the permissions *Workers Scripts: Edit*, *D1: Edit* and, for the zone
   `inka-project.org`, *Workers Routes: Edit* and *DNS: Edit* (a custom domain makes its own DNS record). Give it no
   other permission. In GitHub's Settings → Environments, create `issuer`. Add as required reviewers those who can
   release inka, check *Prevent self-review* once there are two of them, and limit its deployment branches to
   `main`. Store the token as the environment secret `CLOUDFLARE_API_TOKEN`, the app's client secret as the
   environment secret `INKA_OAUTH_CLIENT_SECRET`, and the Cloudflare account id as the environment variable
   `CLOUDFLARE_ACCOUNT_ID`.
6. **Deploy.** Run `issuer-deploy.yaml`. It creates the tables and the Worker at `issuer.inka-project.org` (the route
   in `wrangler.toml` makes the custom domain), with its rate limits.
7. **Secrets.** Run `issuer-keys.yaml` with `github-client-secret`, then delete the environment secret
   `INKA_OAUTH_CLIENT_SECRET`, which is no longer needed. Run it again with `setup`.
8. **Trust.** Add both public keys of the `setup` summary to `crate/inka-core/issuer-keys` by a pull request, check
   that `GET /issuer-key` shows the same keys, and release inka.
9. **Login with Google.** It can come after the rest; until then a Google login is refused as not set up.
   1. In the Google Cloud console, create a project for inka's login only (inka's is *inka-login*), owned by those
      who can release inka.
   2. Under Google Auth Platform (the OAuth consent screen), choose the audience *External*, with the app name
      inka, the homepage `https://github.com/ut-issl/inka` and a maintainer's support address. Add the scopes
      `openid` and `.../auth/userinfo.email`, and no other: these are not sensitive scopes, so no verification by
      Google is needed. Publish the app (*In production*); in *Testing*, only the test users listed could log in.
   3. Under Clients, create an OAuth client of the type *TVs and Limited Input devices*, the one type that has the
      device flow.
   4. Put its client id into `issuer/wrangler.toml` as `GOOGLE_CLIENT_ID` by a pull request; it is public. Store its
      client secret as the environment secret `INKA_GOOGLE_CLIENT_SECRET` of the environment `issuer`.
   5. Once the pull request is merged, run `issuer-deploy.yaml`; then run `issuer-keys.yaml` with
      `google-client-secret`, and delete the environment secret `INKA_GOOGLE_CLIENT_SECRET`, which is no longer
      needed.
   6. Log in with `inka auth --provider google`, and check that a record signed under the certificate verifies.
10. **Login from the browser.** It can come after the rest; until then a login from the browser is refused as not set
    up.
    1. In the settings of the organization inka-project, under Developer settings → GitHub Apps, create the review
       app (inka's is *inka-review*): homepage `https://inka-project.org`, callback URL
       `https://app.inka-project.org/auth/callback`, *Expire user authorization tokens* on, *Request user
       authorization (OAuth) during installation* off, no webhook. Repository permissions: Contents read and write,
       Pull requests read and write, Metadata read; no other. Make it public, so that any project can install it.
    2. Put its client id into `issuer/wrangler.toml` as `GITHUB_WEB_CLIENT_ID` by a pull request; it is public.
       Generate a client secret and store it as the environment secret `INKA_GITHUB_WEB_CLIENT_SECRET` of the
       environment `issuer`.
    3. Once the pull request is merged, run `issuer-deploy.yaml`; then run `issuer-keys.yaml` with
       `github-web-client-secret`, and delete the environment secret `INKA_GITHUB_WEB_CLIENT_SECRET`, which is no
       longer needed.
11. **The static Workers.** The site (`site-deploy.yaml`) and the application opened directly (`app-deploy.yaml`)
    are deployed with a token of their own, not the issuer's, which has no permission on the D1 database.
    1. In the Cloudflare dashboard, under My Profile → API Tokens, create a token for that account only, with the
       permissions *Workers Scripts: Edit* and, for the zone `inka-project.org`, *Workers Routes: Edit* and
       *DNS: Edit* (a custom domain makes its own DNS record). Give it no other permission: no *D1*, so that it
       cannot read or change the D1 database, which holds the public log and the keys of the accounts, through
       Cloudflare's API. Cloudflare grants *Workers Scripts: Edit* for the whole account, so this token could still
       replace the issuer Worker's code and change its secrets
       ([Who can change the issuer](#who-can-change-the-issuer)).
    2. In GitHub's Settings → Environments, create `site`, with the same required reviewers as `issuer` and its
       deployment branches limited to `main`. Store the token as the environment secret
       `CLOUDFLARE_STATIC_API_TOKEN`, and the Cloudflare account id as the environment variable
       `CLOUDFLARE_ACCOUNT_ID`.
    3. Check that `github_client_id` in `app/app-config.json` is the client ID of the review app of step 10, which
       the issuer has as `GITHUB_WEB_CLIENT_ID`: the browser asks GitHub for a login with the one, and the issuer
       exchanges its code with the other. Change it by a pull request, if it is not, and merge it first.
    4. Run `site-deploy.yaml` and `app-deploy.yaml`.
