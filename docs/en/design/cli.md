# inka — Command line

What the command line fixes about a review: the arguments `inka review` takes, what it prints and what it
refuses. The rules of what may be recorded are those of `spec.md` (Recording), and the words are those of
`web-ui.md` (Words); this page says how the terminal spells them. It is written as the command line is built,
and holds only what is built.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/cli/).

## Foundation

- The terminal is a front end like the others (`spec.md`, Front ends). It reads a page and records a decision
  through the pair of functions the core exposes for a review, and through nothing else: no rule about what
  may be recorded, and no state of a node or of the queue, is decided in the command line.
- Every write goes through the storage of the project and is conditional on what was read for that decision.
  A decision that finds the project changed writes nothing.
- Text out of an argument file, the policy, imported evidence or a record never reaches the terminal with a
  character that could act on it, and none of it is dropped. `inka review` draws each control character
  other than a tab, and each bidirectional embedding, override or isolate control, as its stand-in — its code
  point, as in `<U+202E>` (`spec.md`, Front ends, which lists the characters) — wherever it prints such
  text: in the list, in the walk and after one decision; in a description, a comment, an id, an evidence
  target and the contract body of a test; in what a hold, a defeater and the difference since an acceptance
  show; and in the review of the policy. So an escape sequence in a comment is read, not run —
  `// red <U+001B>[31malert` — and two texts that differ only in such a character print differently.
  - When the output is styled, a stand-in is in reverse video, switched on and off by itself, so the colour
    of the text around it carries on after it. A frame is as wide as the stand-ins make its text.
  - Without styling — a pipe, `NO_COLOR`, `--color never` — the stand-in is the bare `<U+202E>`, as a state
    without colour is the bare word: nothing is added to it and nothing in the text is escaped. It then reads
    as the same characters typed in the argument would. `inka check` tells the two apart: it warns of
    every such character with its file, line and column, and warns of nothing for the typed text.
  - Where the text is on one line — a hold with its comment, a reason — a line feed in it is drawn as
    `<U+000A>`: it would otherwise break the line where the layout has none. Text shown over several lines —
    a description, a comment above a property, a contract body — ends its lines at line feeds.
  - A message written to standard error is not styled, and its stand-ins are bare.
  - The same holds outside `inka review`, for what a command prints of the project for a person to read.
    Every finding — an error, a warning, with or without a snippet — is printed in one place, which draws the
    stand-ins in its message, in the name of its file and in its snippet; the header of a snippet still gives
    the line and the column the finding has in the file as it is written. The report `inka eval` prints for a
    person, which has no styling, is drawn the same way as a whole. So a file name or an id that carries an
    escape sequence is read in what `inka check`, `inka eval` and `inka review` print for a person, and is not
    run.
  - Output for a program is not such output. JSON output — `inka eval --json`, and any other a command
    gives — is data, and carries the text as it is, with no stand-in: a hold whose comment holds U+202E has it
    there. JSON escapes what JSON requires, the control characters below U+0020, and nothing more; what reads
    the output is the one to draw it.
- A decision that is refused writes nothing, prints `error:` and the reason on standard error, and exits
  with 1. Arguments that cannot be told apart at all — a node with no flag of a decision, two decisions at
  once — are a usage error, which exits with 2 before the project is read.
- A recording `inka serve` — started with `--as`, or on a loopback address on a device with a valid
  certificate ([Signing](#signing)) — writes and signs only for a page that computes with the core of its own
  version. The server writes what the core in the page decided and does not decide again (`web-ui.md`,
  Foundation), so that core has to be the one of this inka. This is what the command line does with
  `[project] inka-version`, where an inka of another version stops instead of computing (`spec.md`, The
  version).
  - Every request that has the server write or sign (`POST /api/write`, `POST /api/sign`,
    `POST /api/accounts`) states the version of inka the core of the page is built from. The server compares
    it with its own version, as a whole text, a pre-release tag included. It keeps no list of which rule came
    with which version: an older core and a newer one are refused alike.
  - A request that states another version, or none, is refused with nothing written:
    `` this page computes with the core of inka 0.0.12, and this server is inka 0.0.13: a recording server
    writes only what a page computing with the core of its own version decided; nothing was written. Load the
    page again from this server, or record with inka 0.0.12 ``. The page shows this sentence and does not
    try again.
  - The bundle built into `inka` carries the core of that inka, so the page a server serves by itself always
    records. `inka serve --assets <DIR>` serves a bundle from disk in its place, with whatever core that
    bundle was built with. When that core is of another version, the page is read-only whatever `--as` says:
    it shows the argument, offers no decision, starts no session, and says
    `Nothing is recorded from this page: …` with both versions (`web-ui.md`, Recording a decision). To record
    through such a bundle, build it from the source of the inka that serves it.
  - Reading is not held to the version: a page of any core is handed the project and shows it.
- Wherever a judgement of a record is shown — by `inka eval`, by `inka review --list` and in the walk — it is
  shown with who made it and the front end it was made in, in the words of every front end (`spec.md`,
  Identity): a signed record as `✓ <display name> <<reviewer>>`, an unsigned one as `? <reviewer>`, then
  `in the browser`, `in inka serve`, `in inka review` or `on the command line`. For example
  `on hold by ✓ Iwata Taro <iwata> in inka serve, placed on fiat:leaf: …` and
  `fiat:leaf  ? sato on the command line accepted an earlier version`. Several are separated by commas, each
  approver once for each front end their records were made in, sorted by reviewer name, the signed before the
  unsigned. A signed and an unsigned record under the same name and front end are two entries, since the name
  on an unsigned record is not verified. Two reviewers who share a display name are told apart by the reviewer
  name beside it. In `inka eval --json` each is an object: `reviewer`, the record's `approver`;
  `display_name`, that of its verified certificate, `null` when the record is not signed; and `frontend`, as
  the record spells it.

## One decision on the command line

`inka review --as <reviewer>` with the flag of a decision records that one decision and exits. No page is
shown for it, and the record says so: its `frontend` is `review-args`, the value of the one front end in
which a record can be made without a person looking at a page (`spec.md`, Identity).

### Flags

| Decision | Arguments |
| --- | --- |
| Accept | `<node> --accept [--comment <text>] [--until <phase>]` |
| Mark resolved | `<node> --resolved [--comment <text>] [--until <phase>]` |
| Place hold | `<node> --hold --comment <text>` |
| Abstain, on a node | `<node> --abstain [--comment <text>]` |
| Abstain, on a hold | `--abstain --on <hold> [--comment <text>]` |
| Dismiss | `<node> --dismiss --comment <text> [--until <phase>]` |
| Release hold | `--release <hold> --comment <text>` |
| Reattach hold | `--reattach <hold> --to <node> [--comment <text>]` |

- `--hold` only ever places a hold. A hold that already exists is named by the flag of what is done with it:
  `--release <hold>`, `--abstain --on <hold>`, `--reattach <hold>`. A decision about a hold names no node.
- A hold on a node whose text stands in other places — nodes of the same kind and view hash under other
  nodes — is recorded as a hold for each place (`spec.md`, Recording). A line is printed for each record,
  and one more says why there are several:
  `recorded 2 holds, one for each place this text stands`. Each is in force on every node of the text, so
  each of those nodes shows them all, and each is released on its own.
- The label is not chosen apart from the side of the node. `--accept` on a node of the con side, and
  `--resolved` on a node of the pro side, are refused; the message says which side the node is on and which
  flag a node of that side takes.
- A bind whose evidence is not there — no imported test evidence provides its test, or its veriq evidence is
  not evaluated — takes `--hold` and `--abstain`, and, on the con side, `--dismiss` (`spec.md`, Sides).
  The flag of an acceptance that fits its side — `--accept` on the pro side, `--resolved` on the con side — is
  refused with why its evidence is not there:
  `` `shown` takes no accept now: no imported test evidence provides `t::shown` ``. The other is refused for
  the side first, as on any node. `--dismiss` on any other
  node is refused with what a dismissal is for and why the node is not such a bind:
  `` `shown` cannot be dismissed: a dismissal sets aside a bind of the con side whose evidence is not
  imported, and `shown` is on the pro side `` — or `is no bind`, or `has its evidence`.
- `--until <phase>` goes with `--accept`, `--resolved` and `--dismiss`: the record carries the phase as its
  `until`, the reservation of its reviewer, and no longer counts once the project is past that phase (`spec.md`,
  Evaluation semantics). Without the flag the record has none. The line that confirms the record names the
  phase: `recorded accept of fiat:leaf until M1 in records/bob.jsonl`.
  - The phase is one the `phases` of the policy lists, the current one or a later one. Any other is refused by
    the rules, with exit 1 and the reason: in a project without phases,
    `` `until: M1` names a phase, and the project has none: the phases are declared by `phases` and `current`
    in the policy ``; for a phase the project does not list,
    `` unknown phase `M9` in `until`; the `phases` of the policy lists `M0`, `M1` ``; for a phase the project
    is past, `` the current phase `M1` is past `until: M0`: the record would count for nothing ``.
  - With no flag of a decision, with `--hold`, `--abstain`, `--release` or `--reattach`, with `--list`, and
    with `--policy`, `--until` is a usage error: a hold, an abstain and a release are not given until a
    phase, and neither is a record on a part of the policy.
- A comment the rules require is asked for by the rules, not by the parser: `--hold`, `--release` or
  `--dismiss` without `--comment` is refused with the rule's sentence and exits with 1, like every other
  refusal. So is any further record on a target the reviewer has already judged: a decision can be changed,
  and the reason is kept.

### Naming a hold

- A hold is named by the identifier of its record: `sha256:` and 64 hex digits, as `inka eval` and
  `inka review --list` print it.
- The first 8 or more of the digits name it as well, with or without `sha256:` in front, when they are the
  start of the identifier of one recorded hold only. When they are the start of several, the decision is
  refused and the holds are listed, each with who placed it and on what, so that one can be named by more
  digits. When they are the start of none, the decision is refused.
- A prefix is looked up among every recorded hold, released ones included, so a prefix of a released hold is
  answered by the rule: the hold is already released.

### What is printed

- One line for each record written, on standard output:
  `recorded <label> of <kind>:<id> in <store>/<file>.jsonl`. The file is the one the record is in, which may
  spell the reviewer's name in another case than it was given in (`spec.md`, Records).
- A record about a hold names the hold, and in brackets what the hold was placed on:
  `recorded release of <hold> (on <kind>:<id>) in <store>/<file>.jsonl`. An abstain on a hold reads the same
  way, with `abstain`.
- Reattaching prints two lines, for the two records it writes together: the new hold on the destination, then
  the release of the old hold.
- After the release of a hold that was in force on a node of the con side that still stands, one more line
  says how many holds remain on that node and whose they are:
  `2 holds remain on fiat:doubt: by ? bob on the command line, ? carol in inka review`.
  When none remains it says so, and that the node can be removed:
  `no hold remains on fiat:doubt: it can be removed`. Such a node can be taken out of the argument without
  leaving a hold without a target only once every hold on it is released.
- After a release that does not end the hold, since the releases that refer to it do not meet a `release` rule
  of the policy on it, one more line says that it stays in force and why:
  `` hold sha256:… stays in force: the releases do not meet the rule `release *` of the policy ``.
- After the release of a hold that a session covered (`spec.md`, Recording), one more line for each hold that
  covers it says that it remains, since it is a hold of its own:
  `hold sha256:… by ? carol in inka review remains on fiat:twin: it was placed to cover the released hold on
  structure:right, and is released on its own`.

### Reattaching a hold

- `--reattach <hold> --to <node>` places a hold that fails the overall result on the node named: a new hold
  there, and a release of the old one, written in one write or not at all.
- Only a hold that fails the overall result is reattached: one that is in force on no node, and one that
  lost a path of its climb, also while it is still in force on another node. A hold that does not fail the
  overall result is released instead, and the refusal says so. A destination on the other side than the hold
  was placed on is refused.
- Under a policy, a reattachment whose release a `release` rule on the hold would never count is refused, with
  the rule and why, and nothing is written: neither the new hold nor the release (`policy-language.md`, Holds,
  Who may reattach). The command fails; a session says so, goes on to the queue, and fails when it ends.

### Signing

- The device key and its certificate (`spec.md`, Identity) are two files in inka's configuration directory:
  `device_ed25519`, an OpenSSH private key without a passphrase, and `device_ed25519-cert.pub`, its OpenSSH
  certificate. The directory is `~/.config/inka/` on Linux (`$XDG_CONFIG_HOME/inka/` when `XDG_CONFIG_HOME`
  is an absolute path; a relative one is ignored),
  `~/Library/Application Support/inka/` on macOS and `%APPDATA%\inka\` on Windows; the environment variable
  `INKA_CONFIG_DIR` names another. `inka auth` puts them there ([Logging in](#logging-in-inka-auth));
  `inka review` and `inka serve` read them, and write only a renewed certificate ([Renewal](#renewal)).
- A certificate is valid when it certifies the key beside it, verifies under an issuer key inka ships, has the
  form of a certificate (`spec.md`, Identity) and is valid at the time on the device's clock. On Unix, the key
  file must also be readable and writable by its owner only, as ssh requires of a private key. With a valid
  certificate, every record `inka review` and a recording `inka serve` write is signed — decisions, holds,
  releases, the holds a session registers and covers with — under the certificate's reviewer:
  - without `--as`, `inka review` records as the certificate's reviewer;
  - without `--as`, `inka serve` on a loopback address records as the certificate's reviewer too, and says so
    as it starts: ``inka serve: recording decisions as `iwata` in records/iwata.jsonl, signed with the
    certificate on this device``. On any other address it stays read-only, since a recording server listens on
    a loopback address only, and when a certificate file is on the device, valid or not, it says so:
    `inka serve: read-only: a server that listens beyond this machine does not record, even with the
    certificate on this device`;
  - `--as` with the certificate's name, in any case, records as the certificate spells it;
  - `--as` with another name is refused before anything is read, and nothing is written:
    `` error: the certificate on this device is for `iwata`; `--as sato` cannot record under another name ``.
    `inka review --list` records nothing and is not refused: it shows the queue of the reviewer `--as` names,
    as that reviewer sees it with no certificate on the device.
- A certificate that cannot be used — expired, not valid yet, not verifying under an issuer key, for another
  key, with a key protected by a passphrase or that others than its owner can read or change, or a file that
  cannot be read — is warned of with the reason, and records are written unsigned under `--as`:
  `` warning: the certificate on this device cannot sign: the certificate expired at 2026-12-08T00:00:00Z;
  records are written unsigned, under --as; `inka auth` gets a new certificate ``. A key others can reach is
  named with what to do: `` …: ~/.config/inka/device_ed25519 can be read or changed by others than its owner;
  `chmod 600` it; … ``. Without `--as` there is then no reviewer: `inka review` stops with the usage error for
  a missing `--as`, which exits with 2, and `inka serve` is read-only, which the warning says in place of the
  unsigned records: `the server is read-only`.
- With no certificate on the device, records are written unsigned under `--as`, and nothing is said of it;
  `inka serve` without `--as` is read-only.
- A session takes the time of each record from the clock. A record whose time is past the end of the
  certificate's validity — a session that outlived its certificate — is refused and not written, with the
  reason and that `inka auth` gets a new certificate.

## Logging in: `inka auth`

`inka auth` gives the device what it needs to sign: a key, and a certificate for it from the issuer
(`issuer.md`), after a login with GitHub, or with Google under `--provider google`. It takes the flags
`--provider <github|google>`, `github` when it is left out, and `--display-name <NAME>`; with `--stop` it stops a key
instead (Stopping a key, below).

- **The key.** When the configuration directory has no `device_ed25519`, `inka auth` makes the directory if
  needed and an ed25519 key there, without a passphrase, readable and writable by its owner only on Unix, and
  says so on standard error: `inka auth: made the device key ~/.config/inka/device_ed25519`. The private key
  is written there and nowhere else, and only its public key is sent. A key already there is used as it is,
  under the rules of [Signing](#signing): one others can reach, protected by a passphrase or not ed25519 is
  refused, and nothing is asked.
- **The login.** It runs GitHub's device flow with the client id of inka's login app, which is compiled in:
  `inka auth: open https://github.com/login/device and enter the code WDJB-MJHT`, then
  `inka auth: waiting for the login on GitHub…`, on standard error, and it waits until the code is entered or
  expires. The binary holds no secret. GitHub's access token is used for the requests of the command to the
  issuer and cleared from memory; neither it nor the refresh token GitHub also gives is stored.
- **The login with Google.** Under `--provider google`, the device flow goes through the issuer, which holds the
  secret Google requires (`issuer.md`, Login with Google):
  `inka auth: open https://www.google.com/device and enter the code GQVQ-JKEC`, then
  `inka auth: waiting for the login on Google…`, on standard error. The reviewer name is then the address of the
  Google account, which Google must have verified, and the display name, when none is given or remembered, is
  the address too. Google's access token is used and cleared as GitHub's is; the issuer passes on no other token.
  Until the issuer offers it, the login ends with
  `error: the issuer does not offer login with Google yet; log in with GitHub`. A device holds one certificate:
  logging in with the other provider replaces it, and the device then records under the other reviewer name.
- **The certificate.** It gets a challenge from the issuer, signs it with the key, and asks for the certificate
  with the token. The certificate is checked as [Signing](#signing) checks one, written to
  `device_ed25519-cert.pub`, and replaces the one there. Standard output then says who the device records as,
  in the words of every front end, and until when:

  ```text
  this device records as ✓ Iwata Taro <iwata>
  the certificate is valid until 2027-01-12T09:00:00Z
  ```

- **A stopped key.** When the issuer answers that the key was stopped, `inka auth` removes the key and its
  certificate, says so on standard error
  (`inka auth: the key SHA256:… on this device was stopped; it is removed with its certificate`), makes a new
  key, and asks for its certificate with the same token: one login is enough.
- **Writing.** A key and a certificate are each written in full to a
  file of their own first, then put in place, so neither is ever left half written; a key is never put over one
  that appeared meanwhile. A certificate is put in place while the lock of the empty file
  `device_ed25519-cert.pub.lock` is held, so two inka replace it one at a time. If only the display name cannot be
  remembered, that is warned of, and the login stands.
- **The display name.** `--display-name` asks for that display name and remembers it on the device, in the file
  `display-name` of the configuration directory, once the certificate is written. Without the flag, the name
  remembered is asked for, or, when there is none, the issuer uses the profile name of the GitHub account, or else
  the login; for a Google account, the address. A display name is 1 to 100 characters with no control character, the
  whitespace around it dropped; another is refused before anything is asked. To go back to the profile name, delete
  the file.
- **The issuer and GitHub are compiled in**: `https://issuer.inka-project.org` and `https://github.com`. A
  released inka cannot be pointed at another issuer. A build that trusts the test issuer keys, which only the
  tests make, asks only the issuer and GitHub that the variables `INKA_ISSUER_URL` and `INKA_GITHUB_URL` name,
  and no other, so a test never reaches the real ones. The same holds for GitHub's API, which
  `inka policy accounts --online` asks: `https://api.github.com` is compiled in, and such a build asks only the
  one `INKA_GITHUB_API_URL` names.
- A failure ends with `error:` and the reason on standard error, and exit code 1: the code expired
  (`` the code expired before the login; run `inka auth` again ``), the login was cancelled, the issuer refused
  (`the issuer gave no certificate: it refused: …`, with the issuer's message), or it could not be reached.
  The certificate on the device is then left as it was.

### Stopping a key: `inka auth --stop`

The owner of a lost or stolen device stops its key, so that the issuer certifies it no more (`issuer.md`,
Stopping a key). It cannot be undone. `inka auth --stop` logs in as `inka auth` does, on any device, with GitHub or,
under `--provider google`, with Google, and gets no certificate. It lists and stops the keys of the account it logs
in to, and of no other.

- **Choosing.** `inka auth --stop` lists the keys certified for the account on standard output, numbered, each
  with the days of its first and last certificates, and says which is this device's and which are stopped:

  ```text
  the keys certified for this account:
    1. SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s  certified 2026-11-02 to 2026-12-01
    2. SHA256:K3LBypgidbV5WkMq9cGZNArW1jkUP25JwpEVtGCrsoE  certified 2026-12-14 to 2026-12-14, this device
  ```

  It then asks on standard error for the number of the key to stop; nothing stops none. A key stopped already
  cannot be chosen. The list has at most 1000 keys, the first certified; when it is that long, a line says so,
  and a key missing from it is still stopped by naming it.
- **Naming.** `inka auth --stop SHA256:…` stops that key, without the list.
- **Confirming.** Either way it asks
  `stop the key SHA256:…? It is certified no more, and this cannot be undone. Type y to stop it:`, and stops it
  only on `y`. `--yes` stops it without asking. When the input is not a terminal, a fingerprint and `--yes` are
  needed, and without them it ends with an error before it asks GitHub or the issuer anything.
- **Stopped.** Standard output says so, with the row of the public log:
  `stopped the key SHA256:… on 2026-12-14: the issuer certifies it no more, and its stop is row 17 of the public
  log`. A key certified for another account, or for none, is not stopped:
  `` error: no key SHA256:… was certified for the account you logged in with; `inka auth --stop` lists those that
  were ``.
- **This device's key.** Stopping the key of this device removes it and its certificate from the configuration
  directory, so the device signs nothing until `inka auth` makes a new key:
  `` inka auth: the key of this device and its certificate are removed; it signs nothing until `inka auth` makes
  a new key ``.
- The token is used for the list and the stop, and cleared from memory; it is not stored. Records the key signed
  before are not changed: `inka eval --signed-by` lists them ([Records signed by a key](#records-signed-by-a-key)).

### Renewal

The issuer renews a certificate without GitHub while the login is less than 90 days old (`issuer.md`,
Renewal). inka asks for it at the start of `inka review` and of a recording `inka serve`, the sessions that
read the device's certificate, once fewer than 7 days of the certificate are left:

- It asks the issuer with a timeout of 3 seconds for each of its two requests, so a session never waits long.
  The renewed certificate is written in place of the old one, and the session signs with it. Nothing is said
  and nothing is asked.
- The renewed certificate is written only if the one on the device is still the one sent: a login that finished
  meanwhile is newer, and is kept, and the session reads the device again and signs under it.
- When it fails — no network, the issuer down, a refusal — the session goes on with the certificate it has,
  which still signs, and says nothing; once fewer than 2 days are left it warns:
  `` warning: the certificate on this device expires at 2027-01-12T09:00:00Z, and it could not be renewed:
  the issuer: it could not be reached: …; `inka auth` gets a new one ``. A certificate that expired while the
  renewal was tried is not used: the session warns of it as of any expired one ([Signing](#signing)).
- When the login is 90 days old or more — by the certificate's `logged-in` day, or as the issuer answers — it
  is not renewed, and every such session warns until the certificate expires:
  `` warning: the login of the certificate on this device is 90 days old or more, so it is not renewed, and
  it expires at 2027-01-12T09:00:00Z; run `inka auth` to log in again ``.
- A certificate that does not say when the login was — as the issuer gave before it wrote the day — is not
  renewed either, and every such session says so until it expires:
  `` warning: the certificate on this device does not say when you logged in, so it is not renewed, and it
  expires at 2027-01-12T09:00:00Z; run `inka auth` to log in again ``.
- For a certificate of a Google account, these warnings name `inka auth --provider google` in place of
  `inka auth`, so that the device logs in again as the same reviewer.
- When the issuer answers that the key was stopped, the certificate is not used, though it is still valid: the
  session warns of it as of any that cannot be used ([Signing](#signing)),
  `` warning: the certificate on this device cannot sign: its key was stopped by the owner of the account, and is
  certified no more; … ``, and `inka auth` makes a new key.
- An expired certificate is not renewed: it cannot be used ([Signing](#signing)), and `inka auth` gets a new
  one. With a valid certificate and no network, signing works as ever: it needs no network.

## The interactive walk

`inka review --as <reviewer>` with no flag of a decision walks the review on a terminal. A record made in it
has the `frontend` value `review`.

- The walk takes a project with a policy or without. Its records are written under the version of
  the policy in the file when the project has one, and what counts is what the rules of the policy say
  (`policy-language.md`): the walk shows what they add where it shows the thing they are about, as said below
  and in [Records left out by the policy](#records-left-out-by-the-policy).
- A project that no longer loads later in the session ends it, as a project that does not load keeps it from
  starting: one whose `inka.toml` or store does not read is told what does not, and nothing is recorded on it.

### When a session starts

- A session writes, before anything is shown, a hold on every defeater of the source that is not registered
  (`spec.md`, Sides), under the reviewer of the session, with the comment `registered from source`, and prints
  a line for each: `registered fiat:doubt from source: recorded a hold on it in records/alice.jsonl`. All of
  them are written together or not at all. A session started again writes nothing more.
- A defeater whose `hold` rules would leave the session's hold out gets none (`policy-language.md`, Holds), and
  a line says why: `` did not register fiat:doubt from source: a hold of this session would be left out by the
  rule `hold doubt` (only: signed) of the policy, and would register nothing; a session whose hold the rule keeps
  registers it ``.
- Each defeater that is not registered gets a hold of its own, also when two of them have the same kind and
  view hash: two holds are written and two lines printed. While both exist, each of the two holds is in
  force on both, so the walk shows two holds on either node, and each takes its own release or abstain.
- Two defeaters have the same view hash only when everything the hash covers is equal. The same description
  with another `until:` is another hash: the hold of each is then in force on its own node alone.
- A defeater is registered already when a hold of its kind and view hash names the node that lists it
  (`spec.md`, Sides). One that is added later under the same node as a registered defeater of the same kind
  and view hash is therefore registered by the hold that is there: the next session writes no second hold
  and prints no line for it. Added under another node, it gets a hold.
- Only a session registers: `inka review --list` and a decision given on the command line write no such hold.
  Under a recording `inka serve` — started with `--as`, or without it on a device with a valid certificate
  (Signing) — the page is the session: when it opens, the core in the browser registers, and the server signs
  what it wrote when it signs, and writes it (`POST /api/sign`, `POST /api/write`). The server itself writes
  nothing as it starts, so one that cannot listen registers nothing. Nor does it print a line for a defeater
  registered or not registered: the page names the defeaters that are not registered (`web-ui.md`, Review
  surface). A session that signs registers first,
  and covers on a second start once the registrations are signed and written. Started read-only the server
  writes nothing and warns of the defeaters that are not registered.
- After the registrations, a session covers each place a hold stands on, by its text or by its id after an
  edit, and does not reach (`spec.md`, Recording): a hold on the node, under the reviewer of the session, with the comment
  `covers <hold> on <lister>`, and a line for each:
  `covered fiat:twin under structure:right for hold sha256:…: recorded a hold on it in records/alice.jsonl`.
  All of them are written together or not at all, and a session started again writes nothing more.
  Under a recording `inka serve` the page covers as it registers. Started read-only the server writes nothing
  and warns of
  each place: `` warning: hold sha256:… does not cover fiat:twin under structure:right; a read-only server
  writes nothing: start `inka review`, or `inka serve` with --as and open its page, to cover it ``.
- `inka check` fails on each such place and names it:
  `` hold sha256:… does not cover `fiat:twin` under `structure:right`: no hold names it there; start
  `inka review` to cover it ``.
- A place of holds that stand on a node by its id, whose text is not stored, is one no session can cover
  (`spec.md`, Recording). `inka check` says what a person can do instead:
  `` hold sha256:… does not cover `fiat:leaf` under `structure:right`: no hold names it there, and the text it
  was placed on is not stored; restore that stored view, or release the hold ``. A read-only server warns of it
  in the same words, with `warning:` in front and the node and lister without backquotes, and does not say that
  a session would cover it.
- `inka check` fails on a defeater that is not registered and names it:
  `` defeater `doubt` is not registered: no hold names it; start `inka review` to register it ``. When the
  records do not read, which defeaters they register is not known: the check fails with what is wrong with
  the store instead.
- A bind whose evidence is not there is no `check` error, on either side (`spec.md`, Sides): it is hashed
  with its reference, so a session registers it as it does any defeater, and `inka check` names it when it
  is not registered. `inka eval` reports a pro-side one as not established and a con-side one as standing,
  until it is dismissed or its evidence settles it.

### Holds that fail the overall result come first

- Before any target, each hold that fails the overall result is shown under a ruled line that names it —
  `Hold without a target` when the node it was placed on is gone, `Hold that fails the overall result` when
  it is still in force somewhere and lost a branch — with its identifier, who placed it, on what, why, where
  it is in force, why it fails, and the text it was placed on, or the words that this text is not stored.
- It takes `re[l]ease hold`, `r[e]attach hold` or `a[b]stain`. Reattaching lists the nodes of the hold's
  side that take a record, and takes the id of one of them only.
- A hold the reviewer has abstained on is not asked about again. It stays listed at the start of every
  session, since the argument does not pass while it stands. So is one the reviewer has released and that
  stays in force, since the releases do not meet a `release` rule of the policy on it: it is listed with that
  rule, and waits for the releases of others. A reviewer whose earlier release does not count — it was made
  before they held the role the rule asks for — and who could meet the rule now releases the hold again on the
  command line, with `--release`.
- A hold that fails the overall result and is still in force on a node is asked about here and not again on
  that node. Left in force, it keeps an accept or a resolved from being recorded there, as any hold does.
  A hold that comes to fail the overall result during the session — the argument was edited under it — was
  not asked about at the start: it is asked about on its node, with the choices a hold takes there.

### One target, in five steps

1. The local view is printed under its header, and the judgement is asked. A defeater can be written on the
   node here, any number of times: each changes the local view, which is printed again with the defeater in
   it, and the judgement is asked again.
2. A hold or an abstain is recorded at once.
3. Each hold already in force on the node is shown, one at a time, with who placed it, on what, why, and the
   text it was placed on. Under its line, each `release` rule its releases do not meet and each `hold` rule of
   the node that leaves it out is said as `inka eval` says it (Holds in force). It takes `re[l]ease hold`,
   `a[b]stain` or `[t]urn into defeater`. A hold the reviewer has released, and that stays in force, is not
   asked about again.
4. What is chosen for a hold is recorded before the next is shown.
5. An accept or a resolved is recorded when no hold that stops the node is left in force on it: a hold the
   `hold` rules of the node leave out stops nothing there, and does not keep it back. Otherwise nothing is
   recorded for it, which is said — `no accept recorded: 1 hold remains on fiat:leaf` — and is not a failure:
   the session goes on and exits with 0. Nothing is written on that way out, so the project is read once more
   before it is taken: when the holds on the target are no longer the ones that were shown — another
   reviewer released one — the target is shown again.
   When step 3 turned a hold into a defeater, the local view is no
   longer the one that was on screen: it is printed again with the defeater in it and the judgement is asked
   again first — whatever it was, and also when none was given — and what is chosen then is recorded on the
   view printed then. The holds that are left on the node follow.

- The header names the place in the walk, the target, its side and its state:
  `── [1/3] fiat:leaf ── pro ── not accepted ──`. The side is a word; colour only repeats it. The states are
  those of the queue, by the names of `web-ui.md`: not accepted, changed since accepted, accepted by others, on
  hold. `inka review --list` heads its sections with the same names. A target whose acceptances do not meet a
  rule of the policy that applies to it is accepted by others for every reviewer who has no acceptance of its
  current content that every applying rule keeps, and is not in the queue of one who has: a reviewer whose
  acceptance a filter such as `fresh` leaves out is asked again (see `web-ui.md`, Review surface). Under the
  header, after what the state says, each such rule is a line in the words of `inka eval`:
  `` the acceptances do not meet the rule `accept leaf` of the policy ``.
- Evidence that is not there does not block a bind by itself. A bind that is otherwise
  reviewable — on a side, its `until:` not passed — is a target like any other, and its header says so after
  its state — `── [2/3] bind:contrary ── con ── on hold ── evidence not there ──` — and a line under the
  header says why, in the words of a blocked reason: `` no imported test evidence provides `t::contrary` ``.
  `inka review --list` says the same under the target's line: `` evidence not there: no imported test
  evidence provides `t::contrary` ``.
- A `test` bind whose evidence is imported shows the contract body of the test under `test: "<test-id>"`, in
  full, in a frame titled `body`. Its line breaks and indentation are kept; a tab becomes four spaces, and a line
  wider than the terminal is wrapped, never cut. A line that ends in CRLF ends as one that ends in a line feed,
  as in the interface hash; any other carriage return is drawn as `<U+000D>` ([Foundation](#foundation)).
- A bind whose test no imported evidence provides is said so in one of two ways, wherever the reason is given:
  `` no imported test evidence provides `t::shown` `` when the project imports evidence that lacks the test, and
  `` the project imports no test evidence: nothing provides `t::shown` `` when its `[evidence]` section names no
  file (`test-evidence.md`).
- A blocked target is listed by `inka review --list`, and in the walk's prelude, with every reason it is blocked
  for, one to a line under the first — on neither side first, then in the order `inka eval` gives them, a
  deadline that has passed, then the evidence — and who holds it after the last. A bind on veriq evidence
  lists its deadline before the evidence too, as any other: it takes records, so the deadline is what takes
  them away, and past it a dismissal of the bind no longer counts. `inka eval` gives the two in the same order.
  With `--all` the walk has no such prelude, and a blocked target is not walked, so
  its reasons are not given there: `inka review --list` gives them. A target that turns out blocked at step 5 is
  said to take no decision now, with its reasons, either way.
- `[s]kip` at the judgement gives none now; the holds on the node are still gone through, each of which can be
  skipped too. `[q]uit` ends the session at any prompt that offers it.
- Step 5 is for the target as the project reads after the holds: one that is gone from the argument by then,
  or blocked — its `until:` has passed — gets no acceptance, which is said, as in
  `no accept recorded: fiat:leaf is no longer in the argument`, and is not a failure. What was recorded for
  its holds stays.
- The hold a reviewer has just placed in step 2 is not one that was already there, and is not shown to them
  in step 3. A hold they have abstained on is not shown either, also after the text of its node has changed,
  until it is released.
- A target the reviewer accepted in an earlier version is shown with what changed, under the local view,
  item by item over everything the view hash covers. Each item that changed has its own label, and one that
  did not is left out:
  - `description:` — the description they accepted and the one it has now, line by line: a line that is
    gone under `-`, a new one under `+`, one that stayed under neither. Two texts that differ over too many
    lines to compare are not compared: one line says so, with the number of lines of each.
  - `until:` and `promote:` — what was there and what is there now, `none` for an annotation that is not
    there: `until: was M0, is now M1`. A phase that is itself named `none` is set in quotes, so that
    a deadline at it is told from no deadline: ``until: was none, is now `none` ``.
  - `` comment on the block: `` and `` comment on `supporters:`: `` — the comment at each anchor, line by
    line as the description is.
  - `supporters:` and `defeaters:` — the entries that are gone under `-` and those that are new under `+`.
    A new entry is shown with its kind and id and the start of its text, and its comment when it has one:
    `+ fiat:extra "the extra is given" (comment: new)`. An entry that is gone is shown by its text alone:
    the stored view holds the text of what was listed and not its id. An entry whose text or comment was
    edited is one entry gone and one new.
  - `interface hash:` — for a bind, the hash that was there and the one that is there now.
  - `items:` — the terms, figures and tables the target reaches. An item that changed is named by its kind
    and its display name, with each thing of it that changed under it: `body:` and `comment:` line by line
    as the description is, and `image: was sha256:…, is now sha256:…` for a figure whose file changed. The
    stored view holds no id of an item, so an item is found again by what stayed: one of the same kind and
    display name; and, among the items that pairing leaves, the one of the same kind at the same place of the
    table, which is then shown as `` term "power bus", named "bus" before: ``. An item with neither is one gone
    under `-` and one new under `+`, each by its kind and display name. When no item changed and the
    description refers to them at other places, one line says `the references to them changed`.
- The local view of a target ends with the items it reaches, under `items:` — the terms, figures and tables
  its description refers to and those their bodies refer to, each once, in the order the view hash numbers
  them (`spec.md`, Hashing). Each is in a frame that carries its kind, its id and its display name in the top
  edge, under the comment on it, with its body in full: it is contract content, as the description and the
  contract body of a test are, and a line wider than the terminal is wrapped, never cut. The body is printed
  as text: the rows of a `table` are its lines as written, each with its `|`, and no table is drawn. A target
  that refers to no item has no `items:`.
  - A terminal shows no image. The foot of a figure's frame gives the file from the project root with its
    media type, the digest of its bytes that an acceptance binds to, and the line
    `the image is not shown in a terminal: open the file to see what you judge`. The walk does not keep an
    acceptance back until the image is seen, as the Web UI does (`web-ui.md`, Contract text): it cannot
    tell.
  - The list (`--list`) names the targets and shows the content of none, and a decision given on the
    command line prints no local view: neither shows an item.
- A decision is recorded only on the local view that was on screen, and on the side the target was shown on:
  the view hash does not cover the side, and the side decides whether an acceptance is an accept or a resolved.
  When the project has changed since — by an edit, or by a record someone else wrote — nothing is recorded,
  that is said, and the target is shown again as it reads now. That is not a failure.

### Words and keys

A key means one thing wherever it is offered.

| Operation | As it is printed | Key |
| --- | --- | --- |
| Accept | `[a]ccept` | `a` |
| Mark resolved | `mark [r]esolved` | `r` |
| Not resolved | `[n]ot resolved` | `n` |
| Place hold | `place [h]old` | `h` |
| Abstain | `a[b]stain` | `b` |
| Release hold | `re[l]ease hold` | `l` |
| Reattach hold | `r[e]attach hold` | `e` |
| Change decision | `[c]hange decision` | `c` |
| Raise defeater | `raise [d]efeater` | `d` |
| Answer defeater | `answer [d]efeater` | `d` |
| Turn into defeater | `[t]urn into defeater` | `t` |
| Dismiss | `d[i]smiss` | `i` |
| Accept until a phase | `accept [u]ntil a phase` | `u` |
| Mark resolved until a phase | `resolved [u]ntil a phase` | `u` |
| Dismiss until a phase | `dismiss [u]ntil a phase` | `u` |
| Sign hold again | `si[g]n` | `g` |
| (go on) | `[s]kip` | `s` |
| (end the session) | `[q]uit` | `q` |

| Situation | Offered |
| --- | --- |
| A hold that fails the overall result | `re[l]ease hold  r[e]attach hold  a[b]stain  [s]kip  [q]uit` |
| A pro-side node | `[a]ccept`, `place [h]old`, `a[b]stain`, `raise [d]efeater` |
| A con-side node that lists nothing and is not a bind | `place [h]old`, `a[b]stain`, `answer [d]efeater` |
| A con-side node that lists a node, or a bind | `mark [r]esolved`, `[n]ot resolved`, `a[b]stain`, `answer [d]efeater` |
| A pro-side bind whose evidence is not there | `place [h]old`, `a[b]stain`, `raise [d]efeater` |
| A con-side bind whose evidence is not there | `place [h]old`, `a[b]stain`, `d[i]smiss`, `answer [d]efeater` |
| A hold in force on the node | `re[l]ease hold`, `a[b]stain`, `[t]urn into defeater` |
| A target the reviewer has judged as it reads | `[c]hange decision`, and `raise [d]efeater` or `answer [d]efeater` |
| An unsigned hold, with `--sign-holds` | `si[g]n  [s]kip  [q]uit` |

For a bind whose evidence is not there, the row of its side for such a bind takes the place of the row of its
side for any other node. The rows that are not about a node's side apply as they do to any node: a bind the
reviewer has judged as it reads, a dismissed one with `--all` among them, offers `[c]hange decision` first, and
Change decision offers the words of the bind's row.

`[s]kip` and `[q]uit` follow on every prompt that offers choices, as in
`[a]ccept  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit >`.

In a project with phases, the row of a node that takes Accept, Mark resolved or Dismiss offers one more key,
directly after that word: `accept [u]ntil a phase`, `resolved [u]ntil a phase` or `dismiss [u]ntil a phase`, as
in `[a]ccept  accept [u]ntil a phase  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit >`. A project
without phases is offered none, and its prompts are as above.

- A prompt that asks for something to be typed — a comment, the node of a reattachment, the id, the text and
  the phase of a defeater — offers no keys: `q` there is what was typed. What an empty line does depends
  on the prompt:
  - a comment that is required is asked for again, with the reason it is required, as in
    `a release must say why`. Only the end of the input ends that prompt, with `no comment given; skipped`;
  - the node of a reattachment and the id of a defeater are cancelled by it, which is said:
    `no node given; skipped`, `no id given; skipped`;
  - the text of a defeater is ended by it, and the phase is none with it.

  Nothing is recorded for a prompt that ends without an answer.

- Not resolved records a hold, and Place hold does: each asks for the reason.
- Dismiss records a `dismiss`, at once, as a hold is recorded, and asks for the reason:
  `a dismissal must say why`. It counts once no hold is left in force on the node.
- `u` records what `a`, `r` or `i` records on that node, given until a phase: the reviewer's own `until`
  (`spec.md`, Evaluation semantics). It asks for the phase first, as the `until:` of a defeater is asked:
  the phases from the current one on under their numbers, none first —
  `until: [0] none  [1] EM  [2] FM`, then `until (a number; none when empty) >`. An empty line or `0` is none,
  and the record is then the one `a`, `r` or `i` would have made. A phase is named in a record as it is, so
  one whose name an `until:` of the argument cannot be written with is offered too. The end of the input at
  that prompt records nothing. What follows is what follows `a`, `r` or `i`: the reason where one is asked,
  the holds on the node, and the record, confirmed with its phase:
  `recorded accept of fiat:leaf until FM`.
- A target the reviewer has judged as it reads now is shown with that judgement — `your judgement: accept`, or
  `your judgement: accept until FM` when it carries an `until` — and takes Change decision, which offers the
  words of the node's situation and asks for the reason.

### Writing a defeater

- Raise defeater, on a node of the pro side, and Answer defeater, on a node of the con side, are one
  operation under the word of its place. It asks for the id of the new block, its text — lines, ended by an
  empty one — and the phase of an `until:`. Nothing else is asked: the block is a `fiat`.
- The phase is chosen, not typed. A deadline that has passed is none, so the phases the project is past are
  not offered, and are named in a line before the list:
  `` not offered, since the project is past them: `M0` ``. The phases from the current one on are listed in
  their order, with none first, each under a number — `until: [0] none  [1] BBM  [2] EM  [3] FM` — and the prompt
  `until (a number; none when empty) >` takes one of the numbers. An empty line is none. Anything else is
  not taken and is asked again, so a phase the project does not have cannot be given. A phase whose name an
  `until:` cannot be written with — the manifest takes names the grammar of an argument does not, such as
  one with a space — is not offered, and is named in a line before the list. A project with no phase to
  offer is not asked.
- The end of the input while a defeater is being typed — at the id, in the text, at the phase — is not an
  answer: no defeater is written, which is said. An empty id cancels it the same way. A defeater that was
  cancelled on a node is no judgement: the holds on the node follow, as after a skip. One that was cancelled
  on a hold leaves the hold as it is, and the walk moves on from that hold, as after a skip of it.
- Turn into defeater, on a hold, asks the same. The comment of the hold is the text unless another is typed.
  A comment that has `{$` or `{@` in it is not taken as the text: a comment is plain, and the text of a block
  reads `{$name}` as the name of a value and `{@id}` as a reference to an item, so the defeater would not say
  what the hold said. The walk says so, and
  the text is typed.
  The defeater is written on the node the hold is shown on, as the reviewer was shown it; a hold is turned
  into a defeater only on a node it is in force on.
- The new block is written directly after the block it argues against, and its id is added to that block's
  `defeaters:`. Only the new block and that property are laid out as `inka fmt` lays them out; nothing else in
  the file changes, so a file that was in the canonical layout still is.
- The reviewer's hold on the new defeater, with the comment `raised in review`, is recorded in the same step.
  For a defeater written from a hold, that hold is released in the same step, and the release's comment is
  `turned into defeater <id>`.
- The source and the records are written in one conditional write: the source, the stored view, the
  records. What such a write guarantees — it is conditional on what was read, it is put back when it fails
  part way, it is durable when it succeeds — and where that stops is in `spec.md`, Project layout, Writes
  to a working tree. After a failure that was put back, the source and the records are both as they were,
  and the walk says that nothing was written.
- When not all of a failed write was put back, the error names each file that was left and how: left as
  this write made it, changed by something else meanwhile, or unreadable. The walk adds a note, which claims
  of the source only what the error establishes:
  - when no file outside the record store was left, the source was put back and the defeater is not in it.
    When the files left are stored views alone, a hold it was to be written from stands, and the
    conversion, or the raising, can be tried again; of those views the note claims nothing, since a record
    may name one, and `inka check` says whether the store is sound. When a record file is among them, the
    records of the operation may be in the store — the release of the hold among them — so the note does
    not say that the hold stands: it says to see with `inka review --list` whether the hold is still in
    force before trying again, and, if it was released, to place a hold on the node again with its reason,
    since the defeater that was to take its place is not there. For a defeater that was raised, the record
    that may be there is its hold, which would show as a hold without a target and is to be released;
  - when the source was left as the write made it, the defeater is in it — without its records, unless a
    record file was left too, in which case the note says that they may or may not be in the store;
  - when the source was changed by something else, or could not be read, the note says that it is not
    known whether the defeater is in it, and that the source is to be looked at: is the defeater there,
    and is it listed under `defeaters:` of the node it was to argue against.
- Whenever the defeater may be in the source, what follows is conditional and in one order, and the note
  gives each command with the project of the session and its reviewer, `--path <project> --as <name>`, so
  that none of them falls on another project: run `inka check`; start `inka review`, which registers a defeater
  that is not registered; see with `inka review --list` that a hold is in force on the new defeater, and
  place one by hand when none is; and release the hold the defeater was to be written from only then, with
  a reason. The release is never the first step: a defeater of the same kind and view hash under the same
  node counts as registered already — also by a hold that was released — so a session does not always
  place a hold on the new one, and `inka check` does not always name it. Releasing the old hold before a
  hold is in force on the defeater would leave the objection held by nothing. A crash leaves the same
  state, with nothing said.
- What is printed is `wrote defeater fiat:<id> on <kind>:<id>`, then a line for each record.
- A defeater that cannot be written as it was typed — an id that is taken or is no identifier — writes
  nothing, is said, and is not a failure: the target is shown again. When it was to be written from a hold,
  the target is shown again as well, the judgement is asked again, and the hold and its choices follow: so
  it is after every conversion that was submitted and not recorded, a project that changed meanwhile among
  them. A conversion that was cancelled before it was submitted is not one of these. The core
  refuses an `until:` that names no phase of the project, or cannot be written, all the same, for a request
  that is not made in this walk.

### Every target, with `--all`

- Without `--all` the walk is the targets that still take a decision of the reviewer: not accepted,
  changed since accepted, accepted by others, and those on hold with a hold the reviewer has neither released
  nor abstained on.
- `inka review --all` walks every node a record can be made on, in the order of the review, those the reviewer
  has judged among them. A blocked target — one whose deadline has passed, or that is on neither side — is
  not among them, and one that becomes blocked during the session is not offered. A target that is not
  in the reviewer's queue is shown under the status of its node.
- A defeater raised during a walk with `--all` is a target that was not there when the walk started: it is
  walked next, before the targets that were to follow. The walk writes no defeater that is blocked from the
  start, since it offers no deadline that has passed. The core takes such a deadline when it is asked
  for one — the phase is one of the project's — and that defeater is then blocked and is no target.

## Signing holds again

`inka review --sign-holds` offers the unsigned holds one at a time, for the person with the certificate on the
device to take over as signed ones (`spec.md`, Identity, Signing again). A record it writes has the `frontend`
value `review`.

- It signs with the certificate on the device (Signing), and with nothing else. Without a valid one it is an
  error before the project is read, and nothing is written:
  `` error: --sign-holds signs with the certificate on this device, and there is none; nothing is written;
  `inka auth` gets a certificate ``. A certificate that cannot be used is said with the reason in place of
  `there is none`, as in `and it cannot sign: the certificate expired at 2026-12-08T00:00:00Z`. `--as` may only
  repeat the certificate's name, as anywhere else; another name is refused with the error of Signing.
- It takes `--as` and `--path` and no other flag of `inka review`: `--list`, `--all`, `--tag` and the flag of a
  decision are a usage error with it.
- It asks on a terminal only, as the walk does: from a pipe it is refused and writes nothing. It registers and
  covers nothing when it starts: it writes the holds that are chosen and nothing else.
- It offers each unsigned hold that its effective releases do not end. A release is effective when it is signed:
  an unsigned release does not settle a hold here, even though unsigned records count. The effective releases end
  a hold when they meet every `release` rule of the policy on it, through the filters of each, and with none on
  it when there is one: a hold whose only signed release comes from a reviewer the rules do not allow, or was
  made in a front end they leave out, is offered. A hold
  the signer has signed again already — a signed hold of the same reviewer, the same reviewer name, provider
  and account, with the same six fields below — is not offered to them again; to another reviewer it is.
  Accepts, resolveds, dismissals, releases and abstains are never offered. The holds come in the order of the
  store: file by file, each in the order of its lines.
- It says once, before the first hold, that signing takes the hold on as the signer's own judgement:
  `Signing a hold takes it on as your own judgement, as ✓ Iwata Taro <iwata>: the name an unsigned hold was
  recorded under cannot be verified.`
- Each hold is shown under a ruled line with its place among those offered, then its identifier and what it
  was placed on, the name it was recorded under in the words of every front end, its comment, and the stored
  local view it was placed on:

  ```text
  ── [1/2] Unsigned hold ──────────────────────────────────────
    sha256:8375… on fiat:leaf
    recorded by ? sato on the command line
    comment: not given yet
    the local view it was placed on, as records/views/4205….json holds it:
      ╭────────────────╮
      │ taken as given │
      ╰────────────────╯

  si[g]n  [s]kip  [q]uit >
  ```

- The view is the one in the file the hold names by its view hash, `records/views/<hash>.json`, and not the
  text the node has now. Its description is in a frame; then `until:` and `promote:`, the entries of
  `supporters:` and `defeaters:`, each in a frame of its own, and the interface hash of a bind or the reference
  of evidence that is not imported. Every comment the view holds is shown above what it is on, as in the
  walk: the comment on the block, on each property — `until:`, `promote:`, `supporters:`, `defeaters:`,
  `test:`, `veriq:` — and on each entry. The view hash covers each of them, so each is part of what is signed.
  When the file is not there, that is said, and the hold can be signed all the same:
  `the local view it was placed on is not stored: records/views/<hash>.json is not there`.
- It takes `si[g]n`, `[s]kip` or `[q]uit`. `s` is skip wherever it is offered, so signing takes `g`.
- Sign appends one hold, signed under the certificate's reviewer, with the same `target`, `view_hash`, `side`,
  `comment`, `ancestors` and `tags` as the unsigned one, through the same conditional write as any decision,
  and prints `recorded hold of fiat:leaf in records/iwata.jsonl`. Every line that was there is left as it was,
  the unsigned hold among them, and no stored view is written. The unsigned hold stays in force, and is
  released on its own.
- A hold that is skipped is not offered again in the session; the next session offers it again. Quit ends the
  session.
- When the records have changed since the hold was shown — a signed release of it landed, say — nothing is
  written, that is said, and what is offered is shown as the records read now. That is not a failure. Any
  other refusal is an error, and the session goes on with the next hold.
- When no hold is left to offer, the session ends with how many were signed and how many unsigned holds are
  still offered, the skipped ones: `holds signed: 1; no unsigned hold is left to sign`, or
  `holds signed: 0; 2 unsigned holds are left to sign`. Quit ends with the same line. With nothing to offer
  from the start it says `no unsigned hold to sign`. It exits with 0 unless a hold that was chosen was not
  recorded. A session started again does not offer the holds it signed.

## Holds in force

A hold stays until it is released, whatever happens to the node it was placed on, so the commands that list
holds list every one that is in force.

- `inka eval` lists the holds in force under `holds:`, one to a line: the identifier, who placed it, on what,
  why, and in brackets the nodes it is in force on. Under it, indented, a line for each `release` rule its
  releases do not meet — `` the releases do not meet the rule `release *` of the policy `` — and for each node it
  is left out on — `` on leaf: left out by the rule `hold * #power` of the policy: it stops nothing here ``. The
  holds that fail the overall result are listed again under `holds that fail the overall result:`, each with
  why it fails.
- `inka review --list` lists them after the queue, under `Holds in force (N)`, in the same form. The holds
  that fail the overall result are in a section of their own, `Holds that fail the overall result (N)`, and
  not in the first one; the summary line counts them.
- A hold whose own node is gone from the argument is named a hold without a target wherever it is listed, with
  the node it is in force on now: `(hold without a target, in force on branch)`.
- A hold that fails the overall result stays listed by both commands until it is released or reattached,
  also after a reviewer has abstained on it.

### Holds in force for a program

`inka eval --json` gives the holds in force as `holds`, an array with one entry for each hold; the key is left
out when there is none. A released hold has no entry. A hold in force on several nodes has one entry, which
names them all.

| Key | Value |
| --- | --- |
| `id` | The identifier of the hold record, `sha256:` and 64 hex digits, which a release names it by |
| `target` | What it was placed on when it was recorded, `<kind>:<id>` |
| `view_hash` | The hash of the local view it was placed on |
| `by` | Who placed it, and where: `reviewer`, `display_name` and `frontend` (see [Foundation](#foundation)) |
| `comment` | Why: the reviewer's instruction to the author of the argument |
| `tags` | The tags the node carried when the hold was recorded |
| `in_force_on` | The ids of the nodes it is in force on now, in the order of the argument; empty when there is none |
| `lost_at` | The ids of the recorded nodes at which a path of its climb was lost |
| `fails` | Whether it fails the overall result |
| `left_out_on` | Each node of `in_force_on` it stops nothing on, `{"node", "rules"}`; left out when none |
| `unmet` | The headings of the `release` rules its releases do not meet; left out when no release refers to it |
| `without_target` | Whether the node it was placed on is gone from the argument |
| `text` | The local view as it was when the hold was placed, as it is stored; `null` when it is not stored |

## Records left out by the policy

The filters of a rule (`only:`) leave records out of what counts under it (`policy-language.md`, Filters), and
the `until` a reviewer put on their own acceptance leaves it out once the current phase of the policy is past
the phase it names (`spec.md`, Evaluation semantics). `inka eval` and `inka review` say how many, so that none
is dropped silently, and with `--verbose` list each with the reason.

- A record is counted once for each node it is left out on, or, for a release, once for the hold it refers to:
  an acceptance that the filters of an `accept` or `resolved` rule applying to its node leave out, a hold that
  the `hold` rules of a node it is in force on leave out, and a release of a hold in force that the filters of
  a `release` rule on the hold leave out. A record one rule leaves out and another keeps is counted, with the
  rule that leaves it out. An acceptance is counted whatever else stands on its node, a hold in force or a
  deadline passed. A release of a hold that has ended is not.
- An acceptance its own `until` leaves out — an accept, a resolved or a dismiss — is counted once for each
  node it would count for, before those the rules leave out on that node. It counts under no rule, so no rule
  is named for it: the reason is its `until` and the current phase, as in
  `` accept by ? bob in inka review on cell: left out by its own until:M1: the current phase `M2` is past it ``.
  One whose phase the policy does not list reads
  `` …: left out by its own until:M9: the `phases` of the policy does not list it, and the current phase is
  `M2` ``. These are said in a project without a policy as well, under the same line: such a project has no
  phases, so a record that carries an `until` there — written by hand, or before the policy was taken away —
  reads `…: left out by its own until:M1: the project has no phases`.
- Without `--verbose`, one line after the blame and the holds says how many:
  `records left out by the policy: 3 (--verbose lists them)`. Nothing is said when there is none.
- With `--verbose`, the line is `records left out by the policy: 3`, and each record follows, indented, one to
  a line: what it is, who made it and where, the node it is left out on or the hold it refers to, and each
  rule there that leaves it out with the filters it does not pass. Two rules are separated by a semicolon:

  ```text
  records left out by the policy: 2
    accept by ? bob in inka review on cell: left out by the rule `accept fiat *` of the policy: not frontend(browser), signed
    release by ? dave on the command line of hold sha256:…: left out by the rule `release *` of the policy: not signed
  ```

- The acceptances and the holds come in the order of the argument, node by node, the releases after them, in
  the order the holds were recorded.
- `inka review --list` says the same after the holds: without `--verbose` the line above, and with it a section
  of its own, `Records left out by the policy (N)`, with each record as `inka eval --verbose` lists it.
- The interactive walk says the line, or with `--verbose` the list, when it starts, before the first target,
  and again when it ends, after `decisions recorded: …`: the second time as the session last read the project,
  which it does after each record, so with the records of the session among them.
- `--verbose` goes with `inka eval` and with a list or a walk of `inka review`. With the flag of a decision,
  with `--sign-holds`, or with `--signed-by`, it is a usage error.
- `inka eval --json` gives every record left out as `left_out`, with `--verbose` or without it; the key is left
  out when there is none. Each entry is an object:

| Key | Value |
| --- | --- |
| `id` | The identifier of the record |
| `label` | What it states: `accept`, `resolved`, `dismiss`, `release` or `hold` |
| `by` | Who made it, and where: `reviewer`, `display_name` and `frontend` (see [Foundation](#foundation)) |
| `target` | What it was addressed to when it was recorded, `<kind>:<id>` |
| `node` | The node it is left out on; left out for a release |
| `hold` | The identifier of the hold it refers to, for a release; left out otherwise |
| `rules` | Each rule there that leaves it out, in file order: `{"rule", "filters"}`, its heading and failed filters |
| `until` | Why its own `until` leaves it out: `{"phase", "current", "listed"}`; left out for any other record |

For a record its own `until` leaves out, `rules` is `[]`, and `until` gives the phase the record names as
`phase`, the current phase as `current` — `null` in a project without phases — and, as `listed`, whether the
`phases` of the policy lists the phase named: `true` when the current phase is past it, `false` when the phase
cannot be placed.

## A policy that is not accepted

While the version of the policy in the file is not formal (`policy-language.md`, Reviewing the
policy), `inka eval` computes with it all the same, says that the policy is not accepted, and fails: the
argument is not established, whatever its nodes say.

- The report follows the count, before the blame. Its first line names the version in the file. Then, for each
  version that an acceptance of one of its parts names as the one it replaces, the parts whose acceptances are
  missing, each with the `accept policy` rules of that version its acceptances do not meet, or `no acceptance`
  when no rule is on the part and no one has accepted it. Where one of those rules asks `eval-clean` and no
  acceptance it counts is recorded, the line of `current` goes on: `` …; `eval-clean` is not met: no acceptance
  of it is recorded yet, and one is recorded only while the evaluation passes ``. A first version and a
  restart replace none, and are listed `under no policy`. The holds in force on its parts come last.

  ```text
  established 4/4
  the policy is not accepted: its version sha256:… is not formal
    to replace sha256:…, acceptances are missing of:
      role:chief: the acceptances do not meet the rule `accept policy` of that version
      current: no acceptance
    list: on hold by ? erin in inka review: a rule is missing
  ```

- Only what the records name is listed, in record order, and no version is put forward. A version is listed
  when an acceptance of a part names it and it does not have that part with that hash. `under no policy` is
  listed when an acceptance that names no version is on a part that no formal version has with that hash. While
  no acceptance names one, the report says so in place of the list:

  ```text
  the policy is not accepted: its version sha256:… is not formal
    no acceptance of a part names a version to replace yet
  ```

- A version named that is not formal itself cannot be replaced. The report says so, with the holds that keep
  it out, and nothing of what would be missing. The holds on its own parts come first. A hold can also keep it
  out through a version it rests on: the version it replaced, the one that one replaced, and so on. Each such
  version that a hold keeps out is then named, with the holds on its parts under it. A version that would not be
  formal were there no hold has none listed so:

  ```text
    to replace sha256:…: that version is not formal, kept out by:
      phases: on hold by ? erin in inka review: wait for the board
      through sha256:…, a version it rests on:
        current: on hold by ? erin in inka review: not before the review
  ```

- `--tag` does not narrow the report, which is said of the policy and of no node.
- The parts are accepted with `inka review --policy` ([Reviewing the policy](#reviewing-the-policy)).
- `inka review --list` says the same lines, after everything else it lists, and nothing when the policy is
  formal. The interactive walk says them when it ends, after everything else it says: the walk records under
  the version in the file all the same.
- A hold on a part of a version that was formal when the hold was written leaves that version formal. `inka eval`
  then says so after the count, and does not fail for it:

  ```text
  the policy stays formal, with parts on hold:
    role:lead: on hold by ? erin in inka review: not yet
  ```

  `inka eval --json` gives those holds as `policy_holds`, each as in `holds` below; the key is left out when
  there is none.
- `inka eval --json` gives it as `policy_not_formal`; the key is left out when the version is formal, and in a
  project without a policy.

| Key | Value |
| --- | --- |
| `version` | The hash of the version in the file; in `kept_out_through`, of the version the holds keep out |
| `replacing` | Each version named as replaced: `{"replaces", "formal", "kept_out_by", "kept_out_through", "missing"}` |
| `replaces` | In an entry of `replacing`, the hash of that version, or `null` for none |
| `formal` | In an entry of `replacing`, whether that version is formal; `true` for none |
| `kept_out_by` | In an entry of `replacing`, each hold in force on that version's own parts that keeps it out |
| `kept_out_through` | In an entry of `replacing`, versions it rests on that holds keep out: `{"version", "holds"}` |
| `missing` | In an entry of `replacing`, each part that lacks acceptances: `{"part", "rules"}`; empty if not `formal` |
| `part` | The part, as a record names it: `role:<name>`, `phases`, `current`, `list` or `rule:<heading>` |
| `rules` | The headings of the rules not met; empty when one acceptance from anyone is missing |
| `eval_clean` | `true` when a rule not met asks `eval-clean` and no acceptance it counts is recorded; else left out |
| `holds` | Each hold in force on a part: `{"id", "part", "by", "comment"}`; `kept_out_by` gives its holds so too |

- The LSP server says it in one lens on the first line of every file of the argument, above the verdicts
  of the blocks: `✗ the policy is not accepted: acceptances are missing of role:chief, current`, and
  `; on hold: list` after it when a part is held. While no acceptance names a version, it says
  `: no acceptance of a part names a version to replace yet` instead, and `; a version named as replaced is not
  formal` when one is not, followed by `, kept out by holds on current` with the parts whose holds keep such a
  version out, on its own parts or on those of a version it rests on, each part once.

## Reviewing the policy

`inka review --policy` reviews the parts of the policy in the file instead of the nodes (`policy-language.md`,
Reviewing the policy). It has the three forms of the review of the nodes: a list, one decision on the command
line, and a session on a terminal. What it shows is computed by the core, from the argument, the records and the
version stated as replaced, and every record is made through the core. The Web UI shows the same on its policy
page and records through the same function (`web-ui.md`, The policy page): a recording `inka serve` writes
such a record, with the stored version, for a session that records unsigned, and neither signs nor writes one
for a session that signs.

| Form | Arguments |
| --- | --- |
| List the parts that changed | `--policy --list [--verbose] [--online] [--replaces <version>]` |
| Accept a part | `--policy <part> --accept [--comment <text>] [--replaces <version>]` |
| Place hold on a part | `--policy <part> --hold --comment <text> [--replaces <version>]` |
| Abstain, on a part | `--policy <part> --abstain [--comment <text>] [--replaces <version>]` |
| Abstain, on a hold | `--policy --abstain --on <hold> [--comment <text>] [--replaces <version>]` |
| Release hold | `--policy --release <hold> --comment <text> [--replaces <version>]` |
| Session | `--policy [--all] [--online] [--replaces <version>]` |

- A part is named as a record names it: `role:<name>`, `phases`, `current`, `list`, or `rule:<heading>` with the
  heading in its canonical text, such as `"rule:accept * #power"`. A part the policy does not have is refused:
  `` error: the policy has no part `role:nobody` ``.
- `--policy` does not go with what is about nodes: `--tag`, `--state`, `--namespace`, `--order`, `--sign-holds`,
  `--resolved`, `--dismiss` and `--reattach` with `--to`. `--replaces` and `--online` go with `--policy` only,
  and `--online` with the forms that show the parts, the list and the session, not with a decision on the
  command line. Each is a usage error, which exits with 2.
- `--as` is taken as in the review of the nodes. The list and the session read the reviewer's own judgements
  with it.
- In a project that names no policy, every form fails with 1:
  `error: the project has no policy: there is no part of a policy to record on`.
- A hold on a part is named as a hold on a node is (Naming a hold): by its identifier, or by the first 8 or more
  of its digits among the holds recorded on parts.

### The version replaced

Every record on a part names the version the policy in the file replaces, and whoever records states it
(`policy-language.md`, Reviewing the policy). The three forms settle it in the same way, and read no git history
for it.

- `--replaces <version>` states it: `none` for a first version or a restart, the hash of a version in full, or
  the first 8 or more of its digits when they are the start of the hash of one stored version only. What does
  not read so is refused: `` error: `latest` does not name a version: --replaces takes `none`, the hash of a
  version, `sha256:` and 64 hex digits, or the first 8 or more of the digits ``.
- Without `--replaces`, the one version the records put forward is taken. That is the version an acceptance of a
  part of the policy in the file names already, when the acceptances name one only; with none named, the formal
  version that has not been replaced, when there is one only; and no version, when no version is formal. Among
  the versions the acceptances name, only formal versions that have not been replaced count: an acceptance of a
  part that an earlier change brought names the version that change replaced.
- A restart — no version, while a version is formal — is never put forward, also when an acceptance names it
  already. It is stated with `--replaces none`.
- Where the records put none forward, as after a merge of two branches that each replaced the same version, the
  list and a decision on the command line fail with 1 and list the choices, and nothing is written:
  `error: the records do not say which version the policy in the file replaces; state it with one of: --replaces
  sha256:…, --replaces sha256:…, --replaces none (a restart)`. The session asks instead.
- The version stated is held to being formal by the core, and one that is not is refused:
  `error: the policy in the file cannot replace sha256:…: it is not a formal version of the policy`.
  Whether it was the one to state is asked by the check against the history
  ([Records against the history](#records-against-the-history)).
- Once the version in the file is formal, nothing is replaced: a record on a part of it names that version
  itself. `--replaces` is then not read, and a line says so:
  `--replaces is not read: the version in the file is formal, and a record on a part of it names that version
  itself`.

### The list

`inka review --policy --list` prints what is replaced, the parts that changed against it, and the holds in force
on parts. It writes nothing.

```text
the policy in the file, version sha256:…, replaces version sha256:…
parts that changed: 3

── [1/3] rule:accept * #power ── changed ── acceptances missing ────────────────
   rule:accept * #power: the acceptances do not meet the rule `accept policy` of that version
   your last judgement on it: abstain

  accept * #power {
-     require: role(lead, 1)
+     require: role(chief, 1) or role(lead, 1)
  }

selects 1 node; the requirement of 1 changes

── [2/3] rule:accept objective * ── added ── acceptances missing ───────────────
   rule:accept objective *: the acceptances do not meet the rule `accept policy` of that version

+ accept objective * {
+     require: any(2)
+ }

selects 1 node; the requirement of 1 changes

── [3/3] list ── changed ── no acceptance missing ──────────────────────────────

  role chief
  role lead
  accept * #power
+ accept objective *
  accept policy

holds in force on parts: 1
  list: on hold by ? erin in inka review: a rule is missing
    hold sha256:…
```

- The first line is `the policy in the file, version sha256:…, replaces version sha256:…`, or
  `… replaces no version: a first version`, or `… replaces no version: a restart` while a version is formal. When
  the version in the file is formal, it is `the policy is accepted: version sha256:… is formal`, no part is
  listed, and the holds in force follow.
- Only the parts that changed are listed: the parts of the policy in the file that the version replaced does not
  have with the same hash, in canonical order, and every part when no version is replaced. A part is `added` when
  the version replaced has none of its name, and `changed` otherwise. A removed rule has no part in the file: it
  changes the `list`.
- The header of a part says `acceptances missing` or `no acceptance missing`. What is missing is said under it in
  the words of `inka eval`: the `accept policy` rules of the version replaced its acceptances do not meet, or
  `no acceptance`. Where one of those rules asks `eval-clean` of `current` and no acceptance it counts is
  recorded, the line goes on: `` …; `eval-clean` is not met: no acceptance of it is recorded yet, and one is
  recorded only while the evaluation passes ``. `your last judgement on it:` gives the reviewer's own last
  accept, hold or abstain on the part as it reads now that names the version replaced, when there is one.
- The difference of the canonical forms follows, line by line: a line that is gone under `-`, a new one under
  `+`, and one that stayed under neither. An added part is all `+`.
- For a rule, a line says how many nodes it selects and of how many the requirement changes
  (`policy-language.md`, What a rule changes): `selects 3 nodes; the requirement of 1 changes`. A rule on the
  parts of the policy selects no node, and the parts of its own version it selects are said instead:
  `selects these parts of its own version: role:chief, list`.
- A rule that is shown with another part is named. A removed rule is shown with the `list`:
  `` removed rule `accept fiat *`: selects 1 node; the requirement of 1 changes ``. A rule whose text is the
  same and that asks something else of a node, since its `when` holds under one `current` only, is shown with
  `current`, or with `phases` when `current` did not change:
  `` rule `accept fiat * when phase >= pdr`, whose text is the same: selects 1 node; the requirement of 1
  changes ``.
- With `--verbose`, each node whose requirement changes follows its rule: its id, its mode and the opening of
  its description, then what was asked of it before and what is asked after, one rule of the same label to a
  line, with its heading, its `require` and its filters. No rule is `the built-in requirement`. A rule with the
  filter `fresh` ends with the phase whose records it keeps, the `current` of its version:
  `` after: `accept cell`: any(1); only: fresh (fresh: of phase cdr) ``.

  ```text
  selects 1 node; the requirement of 1 changes
    leaf (fiat): the leaf is given
      before: the built-in requirement
      after: `accept * #power`: role(lead, 1); only: signed
  ```

- The holds in force on the parts of the version in the file come last, each in the words of `inka eval` with
  its identifier under it. Nothing is said when there is none.

### Who each account is

A role is shown with one more block under its difference: one line for each member written as
`id(<provider>:<number>)`, in the order of the canonical text above it, that says who the account is
(`policy-language.md`, Names and accounts). The list shows it with and without `--verbose`, and the session
before it asks about the part. A decision on the command line shows no part, and so no such line.

```text
── [1/1] role:lead ── changed ── acceptances missing ───────────────────────────
   role:lead: no acceptance

- role lead { alice, bob, gina }
+ role lead {
+     // erin
+     id(github:42),
+     // alice
+     id(github:583231),
+     // gina
+     id(github:9)
+ }

id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`
id(github:583231): `alice`, from a signed record
id(github:9): nothing is known of this account: no record is signed by it; `--online` asks GitHub
```

- The names of an account are the reviewer names of the signed records, on nodes and on parts of the policy,
  whose certificate names that provider and number. An account that changed its name has several, and all are
  shown: `` id(github:1): `alice` and `alice2`, from signed records ``.
- The name the comment gives is the last line of the comment on the member, which is where
  `inka policy accounts` writes the name it converted. Names are compared as the counting compares reviewer
  names.
- A comment that gives a name is held against the names found. When it is none of them, the line says
  `MISMATCH:` after the account, then what the comment says and what was found. The word is there with and
  without colour, so `grep MISMATCH` finds every such member. A member without a comment has nothing to differ
  from, and is shown plainly.
- Without `--online` only the records are read, and the network is not used. An account no record is signed by
  is `nothing is known of this account: no record is signed by it`, followed by `` ; `--online` asks GitHub ``
  for a GitHub account and by `, and its provider is not asked` for any other.
- With `--online`, each GitHub account shown is asked of GitHub once, with
  `GET https://api.github.com/user/<number>` and no token: the request carries the number and nothing about who
  asks. A Google account is never asked. The name GitHub gives is one more name the comment may give:

  ```text
  id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`, and GitHub names `bob`
  id(github:583231): `alice`, from a signed record; `alice`, from GitHub
  id(github:7): `gina`, from GitHub
  id(github:8): `dave`, from a signed record; GitHub knows no such account
  id(github:9): nothing is known of this account: no record is signed by it, and GitHub knows no such account
  ```

  A mismatch whose account has no signed record reads
  `` MISMATCH: the comment says `erin`, GitHub names `bob` ``.
- GitHub is asked before anything is shown or recorded: the list asks before it prints, and the session once,
  after the version replaced is settled and before the first part. When GitHub gives no answer to read — it
  cannot be reached, or answers with another status than 200 or 404, as when it limits the rate of requests —
  the command exits with 1 with nothing recorded:
  `` error: GitHub cannot be asked who `id(github:42)` is: it answered with the status 403; nothing is
  recorded ``.
- The lines inform and decide nothing: a mismatch does not change the exit status, and the part takes the same
  decisions.

### One decision on a part

A part with the flag of a decision records that one decision and exits. Its `frontend` is `review-args`.

- One line is printed for the record, which says the version it names:
  `recorded accept of role:lead, replacing version sha256:… in records/carol.jsonl`, or
  `…, replacing no version in …`. On a part of a version that is formal it is
  `recorded hold of list, on version sha256:… of the policy, which is formal in records/erin.jsonl`.
- A record about a hold names the hold, and in brackets the part it is on:
  `recorded release of sha256:… (on role:lead), replacing version sha256:… in records/carol.jsonl`.
- The rules are those of every record (`spec.md`, Recording): `--hold` and `--release` without `--comment` are
  refused, and so is a further record of the reviewer on the same part as it reads now. An acceptance is recorded
  whether or not it will count: which acceptances make a version formal is read by the evaluation.
- An acceptance of `current` is refused while the evaluation fails, where a rule of the version replaced asks
  `eval-clean` of it (`policy-language.md`, `eval-clean`). The argument is evaluated as it stands, under the
  version replaced. Nothing is written, and the command exits with 1. The refusal names that version and gives
  what is not established, in the lines of `inka eval` joined into one:
  `` error: the acceptance of `current` is not recorded: a rule of the version sha256:…, which it replaces,
  asks for a clean evaluation (`eval-clean`), and the evaluation under that version does not pass: established
  1/2; blame: fiat:cell: no acceptance covers the current content ``. Once `inka eval` would pass under that
  version, the same command records the acceptance. A hold or an abstain on `current` is recorded either way.
- A hold on a part of a formal version can be placed, and leaves that version formal
  ([A policy that is not accepted](#a-policy-that-is-not-accepted)).
- The record is signed with the key on the device when its certificate is valid, and is unsigned otherwise,
  as a record on a node is ([Signing](#signing)). The command line drafts no record for a key kept elsewhere: a
  certificate whose key is not on the device, or cannot be read, cannot sign, which is warned of, and the
  record on a part is written unsigned under `--as`, as a record on a node is. A draft, with `-` in place of
  its signature, is made only for the page of `inka serve` on a device with a valid certificate, where the key
  on the device signs it before it is written (`web-ui.md`, The policy page).

### The session

`inka review --policy --as <reviewer>` with no flag of a decision goes through the parts on a terminal. A record
made in it has the `frontend` value `review`. When standard input is not a terminal it is refused with 1:
`` error: standard input is not a terminal; use --policy --list to see the parts that changed, or the flag of a
decision to record one, such as `--policy <part> --accept` or `--policy <part> --hold --comment "..."` ``. The
session registers no defeater and covers no hold: it writes only what the reviewer decides.

- Before anything is written, the session says the version replaced — the one `--replaces` states, or the one
  the records put forward — and asks:

  ```text
  this change replaces version sha256:…
  [y]es  [c]hange  [q]uit >
  ```

  A first version reads `this change replaces no version: a first version`, and a restart
  `this change replaces no version: a restart`.
- `[c]hange` lists the choices: each formal version that has not been replaced, then no version. The answer is
  the number of one, or `q`. Where the records put no version forward, the session says
  `the records do not say which version this change replaces` and shows the list at once.

  ```text
  the version this change replaces:
    1. version sha256:…
    2. version sha256:…
    3. no version: a restart
  number, or [q]uit >
  ```

- Then each part that changed and that the reviewer has not judged is shown as the list shows it, and takes
  `[a]ccept`, `place [h]old`, `a[b]stain`, `[s]kip` or `[q]uit`. A part with a rule that changes the requirement
  of a node also takes `[o]pen effect`, which prints those nodes as `--verbose` does and asks again.
- When some changed parts are left out since the reviewer has judged them, a line says how many:
  `parts that changed: 3; 1 you have judged, not asked about (--all asks about them)`. With `--all` every changed
  part is shown.
- A hold asks for its comment, which is required. A further record of the reviewer on the same part must say
  why: the rule's sentence is printed, the comment is asked for, and the record is made with it. No comment
  given skips the part.
- After every record the project is read again, and the next part is shown as it reads then. A record that is
  refused since the project changed is not made: the part is shown again as it reads now. When the policy in
  the file is no longer the version the session started on, the session ends and the command exits with 1:
  `` error: the policy in the file was version sha256:… when the session started and is version sha256:… now:
  the session ends here; start `inka review --policy` again to review it as it is now ``.
- When the version in the file becomes formal during the session, the parts left are not asked about, since a
  record on a part of a formal version no longer says what it replaces. A line says how many:
  `the version in the file is formal now: 2 parts are not asked about`.
- After the parts, each hold in force on a part is shown under a ruled line, `── hold on role:lead ──`, with who
  placed it, why, and its identifier. It takes `re[l]ease hold`, `a[b]stain`, `[s]kip` or `[q]uit`; a release
  asks for its comment. The holds the reviewer placed in this session, and those they have abstained on, are
  not asked about, and a line says how many:
  `holds in force on parts: 2; 1 you placed in this session or have abstained on, not asked about`.
- When the version in the file is formal as the session starts, it says
  `the policy is accepted: version sha256:… is formal` and `no part of the policy has changed`, and goes through
  the holds only.
- The session ends with `decisions recorded: N`. Then it says `the policy is accepted: version sha256:… is
  formal`, or, while the version is not formal, the lines `inka eval` says of it
  ([A policy that is not accepted](#a-policy-that-is-not-accepted)). It exits with 1 when a decision was taken
  and not recorded, and with 0 otherwise, also when the reviewer quits.

## Converting names to accounts

`inka policy accounts [<role>...] [--path <dir>] [--online]` rewrites the names in the roles of the policy of a
project as `id(<provider>:<number>)` (`policy-language.md`, Names and accounts). With roles, it converts those
roles; with none, every role. The conversion is one function of the core, and the whole of it on a project —
reading the records, asking GitHub, converting, writing the file — is one function too, which the command and
the policy page of a recording `inka serve` both run (`web-ui.md`, The policy page), so both write the same
file.

- The number of a name is that of the certificate of a record signed under it, on a node or on a part of the
  policy, in the record store of the project. Without `--online` nothing else is read, and the network is not
  used.
- With `--online`, each GitHub name in the roles converted is asked of GitHub, with
  `GET https://api.github.com/users/<login>` and no token: the request carries the name and nothing about who
  asks. A name without a signed record is converted from the answer. A name with one is converted only when
  GitHub names the same account, or knows no such login any more. A Google name, one that holds `@`, is never
  asked: Google gives no account number for an address.
- A converted member keeps its name as a comment above it, after the comment it has. Members written as
  `id(...)` already, and the rules, are not changed. The file is written as `inka fmt` lays it out, so a role
  with a converted member has one member per line.
- One line on standard output says what became of each member named by name:

  ```text
  role `lead`: `alice` becomes `id(github:583231)`, from a signed record
  role `lead`: `bob` becomes `id(github:42)`, from GitHub
  role `lead`: `carol` is left: no record is signed under it; `--online` asks GitHub
  role `lead`: `dana@example.com` is left: no record is signed under it, and Google gives no number for an address
  role `lead`: `erin` is left: no record is signed under it, and GitHub knows no such login
  role `lead`: `frank` is left: the numbers disagree: the signed records name `id(github:7)`, and GitHub names `id(github:9)`
  ```

- A name that is left does not stop the others from being converted. When the numbers of a name disagree — the
  signed records name one account and GitHub another, or the records alone name two — the name has passed to
  another account: it is left, every number is shown, an `error:` line on standard error names it, and the
  command exits with 1 after writing the others. A name left for lack of a record does not fail the command.
- The policy file is written as every file of a project is (`spec.md`, Project layout, Writes to a working
  tree): under the project's lock, and only while every file the command read — `inka.toml`, the policy
  file, the argument, the records — still holds what it read. A project that changed meanwhile, as while
  GitHub answered, is left as it is, and the command exits with 1:
  `` error: … changed after it was read; nothing was written ``.
- The policy file is written where its path leads inside the project, through no link and into no `.git`
  directory. That is looked at before GitHub is asked and again just before the file is written, and a policy
  file that is a link is refused with nothing written:
  `` error: … is a link; a conversion writes no file through one ``.
- Only the policy file is written, and no record. A converted role is a part whose hash changed, so the version
  in the file is not formal until the role is accepted again ([Reviewing the policy](#reviewing-the-policy)).
  The last lines say so:

  ```text
  wrote `project.inkapolicy`: 2 converted, 4 left
  the version in the file is not formal until `role:lead` is accepted again: run `inka review --policy`
  ```

  When no name was converted, the file is not written: `` nothing was converted: `project.inkapolicy` is not
  written ``.
- Nothing is written, and the command exits with 1, when a role named is not declared
  (`` error: the policy declares no role `crew` ``), when the project does not check or has no policy, and, with
  `--online`, when GitHub gives no answer to read: it cannot be reached, or answers with another status than 200
  or 404, as when it limits the rate of requests.

## Records against the history

`inka eval` holds the records of a project against the git history before it reads them: what each parent
commit of HEAD has under `records/` must still be in HEAD, and what HEAD has must be in the working tree
(`spec.md`, Evaluation semantics). No other command makes the check.

- Everything that is missing is one `error:` line on standard error, in the order of the files and of the
  lines. Nothing is printed on standard output, and the command exits with 1.
  - A line HEAD has, whichever commit added it, that the working tree does not:
    `error: records/alice.jsonl: line 2 of HEAD is missing from the working tree`. The number is the line's
    in the file as HEAD has it.
  - A line a parent commit of HEAD has that HEAD does not:
    `error: records/alice.jsonl: line 2 of parent commit 1a2b3c4 is missing from HEAD`, which goes on
    `and from the working tree` when the working tree lacks it too. The number is the line's in the parent
    commit's file. For a line that stands several times in that file, the working tree is only said to
    lack a copy, not this one: `…is missing from HEAD, and the working tree lacks a copy of the same line`.
  - A stored view: `error: records/views/<hash>.json: the stored view of HEAD is removed or changed in the
    working tree`, or `the stored view of parent commit 1a2b3c4 is removed or changed in HEAD`, which goes on
    `and in the working tree`.
  - The path is the one the project was given by, with `records/` and what follows. The text of a line is
    never printed.
- A file the working tree has with CRLF line endings where HEAD has LF is one error, and no line of it is
  listed unless it is missing even with each CRLF taken for LF:
  `error: records/alice.jsonl: the working tree has CRLF line endings where HEAD has LF: git's line-ending
  conversion wrote the file so, and a record is compared byte for byte`. A carriage return that no line feed
  follows is no line ending: a last line that ends with one is a missing line. After the errors, `help:`
  says once what is safe, and names no command that stages, commits, deletes or checks out:
  - When every error is one of line endings: that nothing is missing; to run `inka fmt <path>`, with the
    path `inka eval` was given (quoted when a shell would split it), which gives the record files LF line
    endings again in place; that no record is to be staged or committed before that and `records/` is not to
    be deleted; and to add the three lines `records/*.jsonl -text`, `records/views/** -text` and
    `records/policies/** -text` to `.gitattributes` in the project directory, so that git does not convert
    the files again: the records, the stored views and the stored versions of the policy. For
    `inka eval my-argument` the command reads ``Run `inka fmt my-argument` to give the record files LF line
    endings again, in place.`` The path is quoted when the shell would change it — on Unix a backslash too
    — and follows `--` when it starts with `-`, so that it is not taken for an option. A path that is not
    UTF-8 cannot be printed as it is, and the command is then ``In the project directory, run `inka fmt .` ``.
  - When something else is reported too — a line that is missing, a view that is changed — only that it
    must be put back first, and that no record is to be staged or committed until `inka eval` reports line
    endings alone. No command is named: `inka fmt` would not bring back what is missing, and staging then
    would commit the loss, where the check of one step no longer sees it.
  - Why no git command: with the conversion off, `git add` stores the CRLF lines as they are, which rewrites
    every committed line; and deleting `records/` to check it out again loses the record files git does not
    track or ignores, which inka reads all the same. `inka fmt` runs git only to read HEAD, and stages and
    commits nothing: it rewrites the files in place, those git does not track or ignores among them, through
    the same conditional write under the project's lock as the argument files, and leaves as it is a file
    HEAD holds with CRLF (`formatting.md`, Commands).
- What is at a record's path in the working tree and is no regular file — a pipe, a device — is not opened,
  and counts as gone.
- A commit that holds a symbolic link where the check looks is an error that names the path and the commit:
  `error: records/alice.jsonl: a symbolic link in HEAD: a record file committed as a symbolic link cannot be
  checked against the history; commit the file itself`, with `in parent commit 1a2b3c4` for a parent, and
  for `records/` or `records/views/` themselves `a directory of records committed as a symbolic link cannot
  be checked against the history; commit the directory itself`. A link that is in the working tree alone
  is not an error: the file is compared by what the link leads to.
- The history is that of the repository the project directory is in, whatever `records/` is in the working
  tree — a directory, a link to somewhere else, or gone — and whatever `GIT_DIR` and the variables like it
  name.
- Putting back what is missing, where it was, lets the evaluation run again. When a commit removed it, it is
  missing from HEAD until it is committed again.
- When the history cannot be read, the check is not made, which one `warning:` line on standard error says
  with the reason, and the evaluation goes on: the report and the exit code are those of an evaluation
  without the history check. No part of the check is made then, the comparison of HEAD with the working tree
  included.
  - `warning: the records were not checked against the history: the project is not in a git repository`
  - `warning: the records were not checked against the history: the commit at HEAD cannot be read`
  - `warning: the records were not checked against the history: a parent commit of HEAD cannot be read`,
    as in a shallow clone that ends at HEAD
  - `warning: the records were not checked against the history: a path in the history cannot be named on
    this system`
  - ``warning: the records were not checked against the history: `git` cannot be run``, when `git` is not
    on the path
- The record lines and the stored views are compared on a reading of `records/` alone. The manifests of
  HEAD and of its parents, and then the policy files they name, are read from the history afterwards, each
  apart. When one of those readings fails, the check is made but for the versions of the policy: a record
  line or a stored view that is missing or changed is reported as above, `history_check` is `"made"`, and
  one `warning:` line says what was not checked, with the reason. The stored versions of the policy are
  not compared then.
  - `warning: ./inka.toml: the manifests of HEAD and of its parents, or the policy files they name, could
    not be read from the history (a parent commit of HEAD cannot be read), so the versions of the policy of
    HEAD were not checked against the history`
- HEAD is also held to the versions of the policy against its parents
  (`policy-language.md`, Reviewing the policy, the check against the history). Each thing that fails is one
  `error:` line as above, and the command exits with 1. One of them is a policy that does not continue from the
  version in force in the first parent:
  - `error: project.inkapolicy: the version of the policy in HEAD is not the one in force in the first parent
    commit of HEAD, nor based on it: the change must be accepted under the version in force`. Under `--since`
    the commit and its first parent are named by their ids: `the version of the policy in commit 3c4d5e6 is not
    the one in force in its first parent commit 1a2b3c4, nor based on it`, with `its parent commit 1a2b3c4` for
    a commit that has one parent.
  - To resolve it before the step lands, while the merge or the commit is not made yet, make the change of
    the branch again on top of the version in force, the one of the first parent, and record its acceptance
    naming that version as the one replaced (`inka review --policy`). A merge keeps the policy of the branch
    it is made on, or has a version based on it.
  - A step that is already committed is not cleared by a commit after it. `inka eval --since` holds every
    commit of the range to its own first parent, and still fails on that commit, whatever a later commit
    accepts. The commit must be replaced in the history that is checked: the branch is rebuilt so that the
    step is made on the version in force, and the range is checked again. `inka eval` without `--since`
    checks HEAD alone against its parents, and no longer reports the step once a later commit is at HEAD.
- Another is an acceptance of the part `current` that HEAD adds, where a rule of the version it names asks
  `eval-clean` and HEAD does not pass the evaluation under that version (`policy-language.md`, `eval-clean`).
  The recording refuses such an acceptance, so this one was written by hand or by a tool that did not
  evaluate. What is evaluated is the commit, not the working tree: its argument, its values, its evidence and
  its records.
  - ``error: records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part `current` of the
    policy under a version whose rule asks for a clean evaluation (`eval-clean`), and the argument of HEAD does
    not pass the evaluation under that version (established 0/3): such an acceptance is recorded only while
    the evaluation passes``. Under `--since` the commit is named by its id: `line 1, which commit 3c4d5e6 adds`,
    `the argument of commit 3c4d5e6`. What is in brackets is the count `inka eval` would print for that
    commit under that version, followed, when either is so, by how many holds fail the overall result
    (`established 2/2; 1 hold fails the overall result`) and by `that version is not formal`; or the reason
    the evaluation could not run.
  - An acceptance a parent of HEAD holds already, written again on a line of its own, is not evaluated
    again. The commit is evaluated by the inka that runs, whichever `inka-version` its manifest names.
  - It fails the step that adds it and no step after it. Once the acceptance is in a parent of HEAD, the
    evaluation counts it as it is recorded.
  - When the commit cannot be evaluated, the acceptance is not held to it, and one line says so with the
    reason: a `warning:` of `inka eval`, after which the evaluation goes on, and an `error:` under `--since`.
    ``warning: records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part `current` of the
    policy under a version whose rule asks for a clean evaluation (`eval-clean`), and HEAD cannot be evaluated
    (what it holds does not load as a project: cannot read test evidence file `evidence.json`: no such file),
    so the acceptance was not checked against the history``. The reasons are a reading of the history that
    fails; a values or evidence file the manifest names by a path that is absolute or has a `..`; a symbolic
    link or a submodule where the argument, a values file or an evidence file goes; and files that do not
    load as a project, as when the commit does not hold an evidence file the manifest names. The working tree
    is not read in the place of the commit.
- Another is a hold on a part of the policy that names no version, or one that is not formal, added while a
  formal version has a part of that name. `inka review --policy <part> --hold` names a version wherever a
  formal version has the part, with one exception: with `--replaces none` while a version is formal, the
  review of a restart, it records a hold that names no version, and that hold fails the step that adds it,
  as the restart fails the step that makes it. Any other such hold was written by hand.
  - ``error: records/mallory.jsonl: line 1, which HEAD adds, is a hold on the part `role:lead` of the policy
    and names no formal version, while a formal version has that part: a hold on a part names the version it
    is placed under, and one that names none keeps every version that has the part from being formal``. Under
    `--since` the commit is named by its id: `line 1, which commit 3c4d5e6 adds`.
  - It fails the step that adds it and no step after it. A hold of this kind that a parent of HEAD has
    already is not reported: the evaluation runs, and reports the policy as not accepted with the hold until
    the hold is released.
- `inka eval --json` says which it was in `history_check`, after `total`: `"made"` or `"not made"`.

### A range of commits, with `--since`

The check above covers one step: a line that a commit before the parents of HEAD removed is not seen by it.
`inka eval --since <commit>` first makes the comparison of a commit with its parents for every commit after
`<commit>` up to HEAD — `<commit>` itself is not checked — and then evaluates as it does without the flag.
This is what CI runs over the commits of a pull request, on a full clone:
`inka eval --since <the base commit of the pull request>`. Run on the merge result of the pull request, the
range has the merge commit, whose first parent is the base branch: the policy of the pull request is
then held to the version in force on the base branch.

- `<commit>` is named as git names a commit — an id, a branch, `HEAD~3` — and must be an ancestor of HEAD.
- Every commit of the range that lacks what a parent of it holds is reported, oldest first, one `error:` line
  for each thing that is missing, in the form of the check of one step with the commit in the place of HEAD:
  `error: records/alice.jsonl: line 2 of parent commit 1a2b3c4 is missing from commit 3c4d5e6`, and
  `error: records/views/<hash>.json: the stored view of parent commit 1a2b3c4 is removed or changed in commit
  3c4d5e6`. Every parent of a merge is compared. Nothing is printed on standard output, and the command
  exits with 1.
- A range that cannot be read is an error too, with exit code 1 and no report, where the check of one step
  only warns:
  - ``error: the records cannot be checked since `main`: it names no commit in the repository``
  - ``error: the records cannot be checked since `main`: it is not an ancestor of HEAD``
  - ``error: the records cannot be checked since `main`: commit 3c4d5e6 or a parent of it cannot be read``,
    as in a shallow clone that does not reach back over the range. Every commit of the range must have its
    parents in the repository, also one that changes no record: what a commit that is not there removed
    cannot be seen
  - ``error: the records cannot be checked since `main`: the commit at HEAD cannot be read``
  - ``error: the records cannot be checked since `main`: the project is not in a git repository``
  - ``error: the records cannot be checked since `main`: `git` cannot be run``
- A commit of the range that holds a symbolic link where the check looks is reported in the same way, with
  the commit: `error: records/alice.jsonl: a symbolic link in commit 3c4d5e6: a record file committed as a
  symbolic link cannot be checked against the history; commit the file itself`.
- The range is read as the one step is: in the repository the project directory is in, whatever
  `records/` is in the working tree and whatever `GIT_DIR` and the variables like it name.
- When the range is clean nothing is printed for it, and the evaluation follows with its own check of HEAD
  and the working tree: the output and the exit code are those of `inka eval` without the flag.
- `--since` goes with `--json` and with `--tag`. `inka eval --json` then has `history_range`, after
  `history_check`, with the short ids of the commit the range starts after and of the one it ends with:
  `{"since": "1a2b3c4", "head": "9f8e7d6"}`. The key is left out without `--since`.
- The range check compares the commits that are there. A branch that was rewritten by a rebase or a force
  push no longer has the commits it had, so what they held is not compared with anything: that is left to
  the branch protection of the hosting service.

### Checking added records online

An evaluation is offline, and the timestamp of a record is what its writer says, so `inka eval` cannot tell
whether a certificate is valid now (`spec.md`, Identity). `inka eval --since <commit> --online` asks: it is
the check before a shared branch. `--online` goes with `--since` only, and without it is a usage error, which
exits with 2.

- The records checked are the signed records the record store loads in the working tree whose lines were
  not among the records it loaded at `<commit>`, whatever brought them there: a commit of the range, a file
  moved or renamed into the store, or the working tree alone. Both sides are what the evaluation reads: the
  `*.jsonl` files directly in the store, and of the lines of one record the first. A line the store held at
  `<commit>` where it was not read — in another kind of file, or after a line of the same record — is
  checked when it is read now. The records are compared across the whole store, so one that moved from one
  file of the store to another is not checked again. Unsigned records are not checked. When no signed record
  was added, nothing is asked and the network is not used. The records on parts of the policy are
  checked as those on nodes are.
- The issuer's public log is read whole, `GET /log` page by page, and held to its chain from the first row,
  as the issuer forms it (`issuer.md`, The public log). For each record, three things are confirmed:
  1. the certificate it carries is in the log, which is what refuses one made with a leaked issuer key;
  2. its key has not been stopped (Stopping a key: `inka auth --stop`);
  3. the certificate is valid now, by the clock of the machine the command runs on. A record made under a
     certificate that has since expired fails, even with a timestamp inside its validity, which
     `inka eval` accepts.
- The check runs after the range check and the check of HEAD, and reports in their form: one `error:` line
  for each record that fails, with its file and line and every reason, in the order of the files and
  their lines; nothing on
  standard output; exit code 1.
  - `error: records/alice.jsonl:3: the certificate is not in the public log of the issuer`
  - `error: records/alice.jsonl:3: the key SHA256:nThbg6… was stopped on 2026-12-20`
  - `error: records/alice.jsonl:3: the certificate expired at 2026-12-08T00:00:00Z; the change adds a record
    under a certificate that has expired: rewrite the unmerged branch so that it no longer adds this record,
    then record the judgement again under a current certificate`
- A check that cannot be made fails too, with one `error:` line and exit code 1, so that what was not
  confirmed does not reach a shared branch; running the command again is the remedy for a network that
  did not answer:
  - ``error: the records added since `main` cannot be checked online: the public log of the issuer cannot
    be read: it could not be reached: …``
  - ``error: the records added since `main` cannot be checked online: the public log of the issuer is not
    one chain: row 7 does not follow the row before it``
  - ``error: the records added since `main` cannot be checked online: what the record store held at `main`
    cannot be read from the history: …``
- The commit `<commit>` names is resolved once, for the range check, and the record store is compared with
  that commit: a branch that moves while the command runs does not change what counts as added. The
  records are read once too: what is checked online is what is evaluated. A record file that changes
  between the two — another `inka` appending to it — stops the evaluation, and running the command again
  checks what is there then:
  - `error: records/alice.jsonl changed while the records were checked online: what would be evaluated is
    not what was checked; run the check again`
- When every record passes, the output and the exit code are those of `inka eval --since <commit>`, with
  `--json` and `--tag` as there.
- A pull request that stays open past the 30 days of a certificate fails when the check runs again.
  Recording the judgement again does not take the expired record out of the range, since records are only
  appended: the branch, not yet merged, is rewritten so that it no longer adds that record, and the
  judgement is then recorded again under the certificate the device has by then. What a shared branch
  already holds is not rewritten.

It runs in CI over the records a pull request adds, on a full clone so that the range can be read:

```yaml
on: pull_request

jobs:
  records:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - run: cargo install --locked inka-cli
      - run: inka eval --since ${{ github.event.pull_request.base.sha }} --online
```

A project that does not run it, and `inka eval` on its own, do not stop such records.

## Records signed by a key

The records a key signed are not invalidated when the key is stopped: they are listed, and people decide
(`spec.md`, Identity). `inka eval --signed-by <fingerprint>` lists them in place of the evaluation, and exits
with 0.

```text
3 records signed by SHA256:nThbg6…
  2026-12-07T08:30:00Z  accept  fiat:drag_model_valid  1a2b3c4        records/iwata.jsonl:4
  2026-12-08T10:02:11Z  hold    bind:margin_ok         5d6e7f8        records/iwata.jsonl:7
  2026-12-12T09:15:40Z  accept  fiat:attitude_rule     not committed  records/iwata.jsonl:9
```

- `<fingerprint>` is the SHA-256 fingerprint of the key, as a record's `key_id` holds it and as `ssh-keygen -l`
  prints it: `SHA256:` and 43 characters of base64. Anything else is a usage error.
- Every record whose `key_id` is the fingerprint is listed, and no other: a record is read and verified as
  `inka eval` reads it, and a store that does not read is an error, with exit code 1. A heading counts them,
  `1 record signed by …` for one; a key that signed nothing gives the heading alone,
  `0 records signed by SHA256:…`.
- One line for each record, in the order of their timestamps, its columns lined up: the timestamp, the
  label, the target, the commit that first added the line, and the file, from the project directory, with
  the line.
- The commit is the short id of the commit that added the line, as `git blame` finds it in HEAD's file. A
  line HEAD does not have is `not committed`: it is in the working tree alone.
- The project is loaded as it is for an evaluation, and a project that does not load is reported in the same
  way. Nothing is evaluated, and the records are not checked against the history.
- When the history cannot be read, every commit is `unknown`, and one `warning:` line on standard error says
  why, as the check of the records against the history does:
  - `warning: the commits that added the records were not read from the history: the project is not in a git
    repository`
  - `warning: the commits that added the records were not read from the history: an earlier commit of the
    history cannot be read`, as in a shallow clone, where the commit at the edge would seem to have added
    every line it has
  - ``warning: the commits that added the records were not read from the history: `git` cannot be run``
- `--json` gives the same records as a JSON array, in the same order, one object for each:

  | Key | Value |
  | --- | --- |
  | `timestamp` | The record's timestamp, as it is stored |
  | `label` | The record's label |
  | `target` | What the record judges, `<kind>:<id>` |
  | `commit` | The short id of the commit that added the line; `null` when it is not committed or not known |
  | `commit_status` | `"committed"`, `"not committed"`, or `"unknown"` when the history cannot be read |
  | `file` | The record's file, from the project directory |
  | `line` | The record's line in the file, from 1 |

- `--signed-by` goes with `--json`. With `--since` or `--tag` it is a usage error: nothing is evaluated for
  a range to be checked before, and the records are listed whatever the nodes carry.

## Narrowing by tag

`--tag <tag>` on `inka eval` and on `inka review`, for the list and for the interactive walk, narrows what is
listed and walked, and nothing else.

- What is left is the nodes that carry the tag as the argument reads now, and the holds recorded on nodes that
  carried it when the hold was recorded. The tags of a hold are those of its record: they decide nothing about
  which node it is in force on, and a hold is still found by them after its node has lost the tag or is gone.
- Several `--tag` are needed together: only what carries every one of them is left. A tag is typed with or
  without its `#`.
- The overall result is not narrowed. The count of `inka eval`, its exit code, and the summary line of
  `inka review --list` are those of the whole argument, and the output says so while a filter is active, in
  one line after them: `showing only what carries #mass: 2 of 6 nodes and 1 of 3 holds are listed; the count
  above and the exit code are of the whole argument`. A walk says it first, and that what remains to review is
  of the whole argument.
- The last line of a walk counts what remains over the whole argument too, and under a filter adds how many
  of those carry the tags: `decisions recorded: 1; targets remaining: 2 (0 of them with #mass)`.
- A walk asks about the same holds the list shows. A hold that is listed and is in force only on nodes the
  walk does not come to — the tag was taken off the node after the hold was placed — is shown on its own
  before the targets, under `Hold on a node that is not listed`, with who placed it, on what, why, where it
  is in force, each `release` rule its releases do not meet and each `hold` rule that leaves it out, and the
  text it was placed on. It takes `re[l]ease hold` or `a[b]stain`. No judgement is asked
  on its node, which the filter does not list, and it is not turned into a defeater there: that is done on
  the node, in a walk that comes to it. When what was chosen for it is not recorded because the project
  changed, and the hold fails the overall result as the project then reads, it is asked about at once as
  such a hold is, with `r[e]attach hold` among its choices.
- A target is one that carries the tags as the project reads when it is to be shown. One that lost a tag
  during the session is not shown, which is said:
  `fiat:twin no longer carries #mass: left out of this walk`.
- In `inka eval --json` the arrays `nodes`, `blame`, `holds` and `left_out` are narrowed, `established` and
  `total` are not, and `filter` holds the tags: `{"tags": ["mass"]}`. The key is left out when no tag is given.
- The records left out by the policy that are said are those on the nodes listed and the releases of the holds
  listed.
- `--tag` goes with a list or a walk. With the flag of a decision it is a usage error.

## Narrowing by state and namespace, and the order

`inka review`, for the list and for the interactive walk, also narrows what is listed and walked by review
state and by namespace, and lets the reviewer choose the order. Each filter and each order is defined once, in
the core (`queue::QueueChoice`), and the Web UI offers the same ones with the same result (`web-ui.md`, Filters
and order).

- `--state <state>` leaves the targets in that state: `not-accepted`, `changed` (changed since accepted),
  `accepted-by-others`, `on-hold` or `blocked`. Several are joined by "or".
- `--namespace <namespace>` leaves the targets in that namespace or in one under it: `power` takes
  `power::eps` too. `::` is the root alone. Several are joined by "or".
- Filters of different kinds are joined by "and"; tags among themselves stay joined by "and", as above.
- `--order <order>` is `leaves-up` (the default: one subtree at a time, from the leaves up), `roots-down`
  (every node before everything below it), `file` (the targets of one argument file together, the files in
  the order of their paths, each in the order it declares its blocks) or `id`. The list keeps its sections by
  state, and the order applies within each; the walk follows it throughout. The order alone is not a filter
  and is not said.
- What is not narrowed is as for `--tag`: the summary line, the count and the exit code are of the whole
  argument, and the line after the summary, and the first line of a walk, say what is shown:
  `showing only what is on-hold and is in power: 1 of 3 targets and 1 of 1 holds are listed; the line above is
  of the whole argument`. The last line of a walk adds how many of what remains are listed:
  `decisions recorded: 1; targets remaining: 2 (1 of them listed)`; under tags alone it keeps
  `(… of them with #mass)`.
- A hold whose node is gone has neither a state nor a namespace: while `--state` or `--namespace` is given it
  is not listed, and the line above says how many holds there are in all. Under tags alone it is found by the
  tags of its record, as above.
- The records left out by the policy (Records left out by the policy) are narrowed by the tags alone.
  `--state` and `--namespace` do not narrow them: a record left out on a node these flags do not list, or a
  release of a hold they do not list, is counted in the line and, with `--verbose`, listed all the same.
- A target that the filters no longer admit when it is to be shown — it was moved to another namespace — is
  not shown, which is said: `fiat:twin is no longer listed: left out of this walk`.
- With `--all`, `--state` has no single state to go by for a target already judged, and only the filters by tag
  and namespace narrow the walk; the order applies.
- These flags go with a list or a walk, as `--tag` does. With the flag of a decision, or with `--sign-holds`,
  they are a usage error.

## The items: `inka items`

`inka items [--path <dir>] [--kind <kind>]... [--tag <tag>]... [--json]` lists the terms, figures and tables
of the argument, each with the nodes that refer to it. It reads the project and records nothing.

- Every item is listed, in id order: its kind, its id, its tags and its display name on one line, as in
  `term rw #aocs  "reaction wheel"`. Under it:
  - `file: figures/layout.svg (image/svg+xml)` on a figure: its file from the project root and its media
    type;
  - `referred to by: wheels, …` — the nodes whose description refers to the item, in id order;
  - `reached through other items by: …` — the nodes that reach it only through the body of another item:
    their acceptances are stale when the item changes, as those of the first are;
  - `referred to in the items: …` — the items whose body refers to it;
  - `referred to by no node` on an item no node refers to or reaches. That nothing refers to an item is a
    warning of `inka check`; the listing names the item all the same.
- `--kind term`, `--kind figure` and `--kind table` narrow the listing to the items of that kind; given
  several times, to those of any of them. Another value is a usage error.
- `--tag <tag>` narrows it to the items that carry the tag, written with or without `#`; several are needed
  together, as for `inka review --tag` (Narrowing by tag). The nodes named under an item are not narrowed.
- `--path` is the project directory, the current one when left out.
- A project that does not load is reported on standard error as every command that loads one reports it,
  nothing is listed, and the exit code is 1.
- `--json` writes the same listing as one document, `{"items": [...]}`, in the same order. Each entry has:
  `kind` (`term`, `figure` or `table`); `id`; `name`, the display name; `tags`, without `#`, as written;
  `body`, with its values and references put in; `comment`, the comment on the item, or `null`; `figure`,
  `null` on a term and a table, and on a figure an object with `file`, `media_type` and `digest`
  (`"sha256:<hex>"`, of the bytes of the file); `references`, the ids of the items its body refers to, each
  once, in the order it first names them; `referred_by` and `reached_by`, the ids of the nodes of the two
  lines above, in id order; `referred_by_items`, the ids of the items whose body refers to it, in id order.
  The last three are not narrowed with the listing: an item `--kind` or `--tag` leaves out is still named
  where it refers to one that is listed. An argument without items gives `{"items": []}`.

## The items in `inka export`

`inka export` writes the argument as cytoscape `elements`. The items come after the nodes and their edges,
so an argument without items exports as before.

- An item is an element whose `data` has `id`, `item` (`term`, `figure` or `table`), `name`, `body`, `tags`,
  `comment` when there is one, and on a figure `figure` with `file`, `media_type` and `digest`. It has no
  `mode`: an item is no node of the argument, and a consumer that draws the graph leaves out the elements
  with `item`.
- A reference is an edge element with `"kind": "reference"`, from the node or the item whose text holds
  `{@id}` to the item it names, with the id `source@>target`. There is one for each pair, however often the
  text names the item.
- The items come in id order. The references follow: those of the nodes in node order, then those of the
  items in id order, each source's in the order its text first names them.

## Not invariant

- Colours, and the exact wording of a usage error, which is the argument parser's.

## References

- `spec.md` Records (the record a decision appends), Recording (what may be recorded), Identity (the
  `frontend` value, signing), Front ends (one core, one pair of functions) and Evaluation semantics (a hold
  that fails the overall result, record lines against the history)
- `web-ui.md` Words (the names of the operations) and Recording a decision
