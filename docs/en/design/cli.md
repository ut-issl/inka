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
- A decision that is refused writes nothing, prints `error:` and the reason on standard error, and exits
  with 1. Arguments that cannot be told apart at all — a node with no flag of a decision, two decisions at
  once — are a usage error, which exits with 2 before the project is read.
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
| Accept | `<node> --accept [--comment <text>]` |
| Mark resolved | `<node> --resolved [--comment <text>]` |
| Place hold | `<node> --hold --comment <text>` |
| Abstain, on a node | `<node> --abstain [--comment <text>]` |
| Abstain, on a hold | `--abstain --on <hold> [--comment <text>]` |
| Dismiss | `<node> --dismiss --comment <text>` |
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

### Signing

- The device key and its certificate (`spec.md`, Identity) are two files in inka's configuration directory:
  `device_ed25519`, an OpenSSH private key without a passphrase, and `device_ed25519-cert.pub`, its OpenSSH
  certificate. The directory is `~/.config/inka/` on Linux (`$XDG_CONFIG_HOME/inka/` when `XDG_CONFIG_HOME`
  is an absolute path; a relative one is ignored),
  `~/Library/Application Support/inka/` on macOS and `%APPDATA%\inka\` on Windows; the environment variable
  `INKA_CONFIG_DIR` names another. `inka auth` puts them there; `inka review` and `inka serve` only read them.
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

## The interactive walk

`inka review --as <reviewer>` with no flag of a decision walks the review on a terminal. A record made in it
has the `frontend` value `review`.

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
  A recording `inka serve` — started with `--as`, or without it on a device with a valid certificate (Signing)
  — is a session and registers as it starts, once it has its address: a
  server that cannot listen registers nothing. Started read-only it writes nothing and warns of the
  defeaters that are not registered.
- After the registrations, a session covers each place a hold stands on, by its text or by its id after an
  edit, and does not reach (`spec.md`, Recording): a hold on the node, under the reviewer of the session, with the comment
  `covers <hold> on <lister>`, and a line for each:
  `covered fiat:twin under structure:right for hold sha256:…: recorded a hold on it in records/alice.jsonl`.
  All of them are written together or not at all, and a session started again writes nothing more.
  A recording `inka serve` covers as it registers. Started read-only it writes nothing and warns of
  each place: `` warning: hold sha256:… does not cover fiat:twin under structure:right; a read-only server
  writes nothing: start `inka review`, or `inka serve` with --as, to cover it ``.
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
  session, since the argument does not pass while it stands.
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
5. An accept or a resolved is recorded when no hold is left in force on the node. Otherwise nothing is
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
  acceptance a filter such as `fresh` leaves out is asked again (see `web-ui.md`, Review surface).
- Evidence that is not there does not block a bind by itself. A bind that is otherwise
  reviewable — on a side, its `until:` not passed — is a target like any other, and its header says so after
  its state — `── [2/3] bind:contrary ── con ── on hold ── evidence not there ──` — and a line under the
  header says why, in the words of a blocked reason: `` no imported test evidence provides `t::contrary` ``.
  `inka review --list` says the same under the target's line: `` evidence not there: no imported test
  evidence provides `t::contrary` ``.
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
- A target the reviewer has judged as it reads now is shown with that judgement — `your judgement: accept` —
  and takes Change decision, which offers the words of the node's situation and asks for the reason.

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

The filters of a rule (`only:`) leave records out of what counts under it (`policy-language.md`, Filters).
`inka eval` and `inka review` say how many, so that none is dropped silently, and with `--verbose` list each
with the reason.

- A record is counted once for each node it is left out on, or, for a release, once for the hold it refers to:
  an acceptance that the filters of an `accept` or `resolved` rule applying to its node leave out, a hold that
  the `hold` rules of a node it is in force on leave out, and a release of a hold in force that the filters of
  a `release` rule on the hold leave out. A record one rule leaves out and another keeps is counted, with the
  rule that leaves it out. An acceptance is counted whatever else stands on its node, a hold in force or a
  deadline passed. A release of a hold that has ended is not.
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
  and again when it ends, after `decisions recorded: …`. The walk does not run on a project of format 3 yet
  (#752), and only such a project has a policy, so these lines of the walk cannot be reached yet.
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

## A policy that is not accepted

In format 3, while the version of the policy in the file is not formal (`policy-language.md`, Reviewing the
policy), `inka eval` computes with it all the same, says that the policy is not accepted, and fails: the
argument is not established, whatever its nodes say.

- The report follows the count, before the blame. Its first line names the version in the file. Then, for each
  version that an acceptance of one of its parts names as the one it replaces, the parts whose acceptances are
  missing, each with the `accept policy` rules of that version its acceptances do not meet, or `no acceptance`
  when no rule is on the part and no one has accepted it. A first version and a restart replace none, and are
  listed `under no policy`. The holds in force on its parts come last.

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
- `inka review --list` says the same lines, after everything else it lists, and nothing when the policy is
  formal.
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
| `holds` | Each hold in force on a part: `{"id", "part", "by", "comment"}`; `kept_out_by` gives its holds so too |

- The LSP server says it in one lens on the first line of every file of the argument, above the verdicts
  of the blocks: `✗ the policy is not accepted: acceptances are missing of role:chief, current`, and
  `; on hold: list` after it when a part is held. While no acceptance names a version, it says
  `: no acceptance of a part names a version to replace yet` instead, and `; a version named as replaced is not
  formal` when one is not, followed by `, kept out by holds on current` with the parts whose holds keep such a
  version out, on its own parts or on those of a version it rests on, each part once.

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
    be deleted; and to add the two lines `records/*.jsonl -text` and `records/views/** -text` to
    `.gitattributes` in the project directory, so that git does not convert the files again. For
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
- In a project of format 3 the history is read a second time, for the policy files the manifests name. When
  that reading fails, the check is made but for the versions of the policy: what is missing or changed is
  reported as above, `history_check` is `"made"`, and one `warning:` line says what was not checked, with
  the reason.
  - `warning: ./inka.toml: the policy files the manifests name could not be read from the history (a parent
    commit of HEAD cannot be read), so the versions of the policy of HEAD were not checked against the
    history`
- `inka eval --json` says which it was in `history_check`, after `total`: `"made"` or `"not made"`.

### A range of commits, with `--since`

The check above covers one step: a line that a commit before the parents of HEAD removed is not seen by it.
`inka eval --since <commit>` first makes the comparison of a commit with its parents for every commit after
`<commit>` up to HEAD — `<commit>` itself is not checked — and then evaluates as it does without the flag.
This is what CI runs over the commits of a pull request, on a full clone:
`inka eval --since <the base commit of the pull request>`.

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
  is in force and the text it was placed on. It takes `re[l]ease hold` or `a[b]stain`. No judgement is asked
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

## Not invariant

- Colours, and the exact wording of a usage error, which is the argument parser's.

## References

- `spec.md` Records (the record a decision appends), Recording (what may be recorded), Identity (the
  `frontend` value, signing), Front ends (one core, one pair of functions) and Evaluation semantics (a hold
  that fails the overall result, record lines against the history)
- `web-ui.md` Words (the names of the operations) and Recording a decision
