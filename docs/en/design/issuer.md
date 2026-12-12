# inka — Issuer

The issuer gives a certificate to the key on a device once the provider has confirmed that the user logged in, and
logs every certificate it gives in public. It is run by the inka project at `https://issuer.inka-project.org`, as a
Cloudflare Worker built from `issuer/` in this repository. What a certificate means to inka, and how inka verifies
one, is in the specification (`spec.md`, Identity).
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/issuer/).

## The code

- `issuer/core` (the crate `inka-issuer`) holds all the logic: reading a request, checking the signature over the
  challenge, confirming the login with GitHub, building the certificate, the rows of the log, the transformed account
  numbers, the routes and their answers, and the SQL. It builds and is tested natively.
- `issuer/worker` (the crate `inka-issuer-worker`) joins it to Cloudflare: the D1 database, `fetch`, the secrets and
  the clock. It is built for `wasm32-unknown-unknown` with `worker-build`.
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
| `GET /log?after=<seq>&limit=<n>` | `{"rows", "next_after"}`: up to `limit` rows after `after`, in order. |
| `GET /log/certificate/<hash>` | The row of the certificate of that hash, or 404. |
| `GET /log/key/<fingerprint>` | `{"rows"}`: the rows of the key of that fingerprint, in order. |
| `GET /issuer-key` | `{"public_key"}`: the public key the issuer signs with now. |

- A challenge is 32 random bytes in lowercase hexadecimal. It can be used once, within 5 minutes.
- The body of `POST /certificate`, at most 16 KiB:

  ```json
  {
    "public_key": "ssh-ed25519 AAAA…",
    "challenge": "<from POST /challenge>",
    "signature": "<sshsig blob in base64>",
    "login": {"provider": "github", "access_token": "<from GitHub's device flow>"},
    "display_name": "Iwata Taro"
  }
  ```

  `public_key` is the device's ed25519 public key. `signature` is an sshsig by that key over the characters of the
  challenge, under the namespace `certificate-request@inka-project.org`, as a record's `sig` holds one: the binary
  blob in base64 on one line. `display_name` may be left out.
- The issuer answers `POST /certificate` in this order, and a step that fails ends the request with no certificate:
  1. It reads the body, and the device key, which must be ed25519.
  2. It checks the signature over the challenge (400 `signature`). A bad signature leaves the challenge unused.
  3. It takes the challenge, so that it is used once (400 `challenge` when it is unknown, used or expired).
  4. It asks GitHub's `GET /user` with the token for the login, the account number and the profile name. A token
     GitHub does not take gets 401 `login_refused`; GitHub failing gets 502 `provider`.
  5. It checks that the login can be a reviewer name in inka (422 `reviewer_name`): a login that is a device name of
     Windows, such as `con`, cannot.
  6. It issues the certificate, appends its row to the log, stores the transformed account number for the key, and
     returns the certificate.
- `GET /log` gives 100 rows when `limit` is left out, and 500 at most. When a page is full, `next_after` is the
  `after` of the next; otherwise it is `null`. The hash in `/log/certificate/` is as the log holds it. The fingerprint
  in `/log/key/` is `SHA256:…` as OpenSSH prints it; its `/` and `+` may be percent-encoded or not.
- Logging in with Google (#470) will be another value of `login.provider`: everything after step 4 is the same.

## The certificate

An OpenSSH user certificate of the device key (`spec.md`, Identity):

- its one principal is the GitHub login, the reviewer name;
- its key id is `github:<account number>`;
- its extension `display-name@inka-project.org` holds the display name: the one given, or else the GitHub profile
  name, or else the login. A display name is 1 to 100 characters with no control character, with the whitespace
  around it dropped; one given that is not is refused, and a profile name that is not is passed over;
- it is valid from the moment it is issued for 30 days;
- it has no critical option and no other extension, a random nonce and the serial 0;
- it is signed with the issuer key.

## The public log

The table `log` holds one row per certificate issued, and is only appended to: the database refuses to change or
delete a row. A row holds exactly:

- `seq`: the sequence number, from 1;
- `certificate_hash`: SHA-256 of the binary certificate, in lowercase hexadecimal. The binary certificate is what the
  base64 field of its OpenSSH line decodes to, the comment apart, so the hash of a record's `cert` is the hash of its
  certificate;
- `key_fingerprint`: the SHA-256 fingerprint of the device key, `SHA256:<base64>`;
- `date`: the UTC day of issue, `YYYY-MM-DD`;
- `previous_hash`: the hash of the row before, or 64 zeros for the first row.

The hash of a row is SHA-256, in lowercase hexadecimal, of its five fields in that order, each followed by a line
feed, the number in decimal:

```text
<seq>\n<certificate_hash>\n<key_fingerprint>\n<date>\n<previous_hash>\n
```

So a row that is changed or removed breaks the chain at the row after it, and anyone who keeps a copy of the log can
tell. Nothing in the log points at an account: no account number, login, display name, email address or provider.

## What is stored, and what is not

The D1 database has three tables, and the issuer stores nothing else:

- `challenges`: each challenge handed out and not yet used, with its expiry. It is deleted when it is used, and
  every expired one the next time a challenge is handed out.
- `log`: the public log.
- `accounts`: per key fingerprint, the account it was certified for, transformed: HMAC-SHA256 of
  `github:<account number>` under the secret `ACCOUNT_HMAC_KEY`, in lowercase hexadecimal. A key certified for two
  accounts has two rows. It is kept so that the owner of a lost device can later find the keys of their account and
  stop one. It is not public.

The issuer stores and logs no access token, login, account number, name, display name, email address, IP address
or certificate. The Worker writes no log line, and `wrangler.toml` turns Workers Logs and Logpush off. Cloudflare
itself sees each connection as the network that carries it; the issuer keeps nothing of it.

A test (`issuer/core/tests/issue.rs`) issues certificates through the same SQL on SQLite, then reads every table and
finds only these values.

## The keys

The Worker holds two secrets:

- `ISSUER_KEY`: the ed25519 private key certificates are signed with, in PKCS #8 PEM as
  `openssl genpkey -algorithm ed25519` writes it.
- `ACCOUNT_HMAC_KEY`: 32 random bytes in base64, as `openssl rand -base64 32` writes them.

Both are made by the workflow `issuer-keys.yaml`, started by hand on `main`, in the environment `issuer`:

- it makes each secret on the runner, in a shell variable, and pipes it to `wrangler secret put`: no secret is
  written to a file or to the log;
- it prints only the public key of the issuer key, and its fingerprint, to the job summary;
- the public key is then added to `crate/inka-core/issuer-keys` by a pull request, and a release of inka trusts it.

Replacing the issuer key goes through the same workflow, with `secret: issuer-key`. The Worker signs with the new key
at once, so until a release of inka that ships it, the inka that people have does not trust the certificates the
issuer gives. Keep the old public key in `issuer-keys`: records certified under it still verify. `GET /issuer-key`
says which key the Worker signs with. The account key is made once: a new one no longer finds the accounts of the
keys already certified.

The Worker is deployed by the workflow `issuer-deploy.yaml`, also started by hand on `main` in the environment
`issuer`. It applies the D1 migrations not yet applied and deploys the Worker built from that commit. A release of
inka does not deploy the issuer.

## Who can change the issuer

Only the issuer's function can use its private key: the key is a secret of the Worker, which Cloudflare gives to the
Worker and to no one else, not even to the maintainers who put it there. Those who can change the function or its
settings are those who can release inka:

- the code is changed only through pull requests to `main`, which is protected;
- the keys and the deploys go through `issuer-keys.yaml` and `issuer-deploy.yaml`, which run only in the environment
  `issuer`, whose required reviewers are those who can release inka, and which holds the only Cloudflare API token;
- the Cloudflare account that runs the Worker has as members only those who can release inka.

All of them use two-factor authentication, on GitHub (which the organization requires in its settings) and on
Cloudflare (which the account requires).

## Setting up

Done once by a maintainer who can release inka, in this order:

1. **Cloudflare account.** Use an account to which only those who can release inka belong, each with two-factor
   authentication; require it in the account's settings. Add the zone `inka-project.org` to the account, if it is not
   there.
2. **D1 database.** Run `npx wrangler d1 create inka-issuer`, logged in to that account, and put the `database_id`
   it prints into `issuer/wrangler.toml` in place of the placeholder, by a pull request. The deploy workflow refuses
   the placeholder.
3. **API token.** In the Cloudflare dashboard, under My Profile → API Tokens, create a token for that account only,
   with the permissions *Workers Scripts: Edit*, *D1: Edit* and, for the zone `inka-project.org`, *Workers Routes:
   Edit* and *DNS: Edit* (a custom domain makes its own DNS record). Give it no other permission.
4. **GitHub environment.** In Settings → Environments, create `issuer`. Add as required reviewers those who can
   release inka, check *Prevent self-review* once there are two of them, and limit its deployment branches to
   `main`. Store the token as the environment secret `CLOUDFLARE_API_TOKEN`, and the Cloudflare account id as the
   environment variable `CLOUDFLARE_ACCOUNT_ID`.
5. **Deploy.** Run `issuer-deploy.yaml`. It creates the tables and the Worker at `issuer.inka-project.org` (the route
   in `wrangler.toml` makes the custom domain).
6. **Keys.** Run `issuer-keys.yaml` with `secret: both`. Then add the public key in its summary to
   `crate/inka-core/issuer-keys` by a pull request, and check that `GET /issuer-key` answers the same key.
7. **GitHub OAuth App.** In the organization's Settings → Developer settings → OAuth Apps, create the app *inka*
   with the homepage `https://github.com/ut-issl/inka` and any callback URL (the device flow does not use it), and
   check *Enable Device Flow*. Its client id is public and is compiled into inka (#438); its client secret is not
   needed and is not made. The app asks for no scope: `GET /user` needs none.
