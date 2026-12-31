# Changelog

Release notes for inka ([日本語](CHANGELOG.ja.md)).
Each `## v<version>` section becomes the body of its GitHub Release, and `CHANGELOG.ja.md` has the same section in Japanese.
GitHub Releases keep line breaks, so write one sentence per line.
See [RELEASING.md](RELEASING.md) for how a release is cut.

## v0.0.15

This release adds terms, figures and tables.
An argument defines each once, a description refers to it, and every front end lists them with the nodes that use each.
A reviewer can give their own acceptance until a phase.
A character that no surface draws as written is shown as its code point.
It breaks compatibility: a stored view written by v0.0.14 is not read until two keys are added to it.
By the rule in `RELEASING.md` such a release bumps the minor version.
This one carries a patch version as an exception.
`docs/en/design/spec.md` describes the items, and `docs/en/design/cli.md` the commands.

### Breaking changes

- A stored view (`records/views/<hash>.json`) has the keys `items` and `references`, and both are required.
  A stored view without them is an error.
  Add `"items": []` and `"references": []` to an existing file.
  For a node that refers to no item this is its content, and the hash that names the file stays the same.
  No hash of an existing node changes, so the acceptances stay as they are.
- `{@id}` in a description is a reference to an item.
  A `{@id}` that names no item, or names a node, is an error of `inka check`.
  In a comment it is literal, as `{$var}` is.
- `inka-evidence-rust` writes its JUnit report into a directory of the run under cargo's target directory.
  The directory is `inka-evidence-run-*` and is removed after the run.
  The report was `nextest/<profile>/junit.xml` before.
- `inka-core`: `ViewDifference` has the field `items`, and the stored view has `items` and `references`.
  The local view carries the items of the node and the pieces of its description.

### Terms, figures and tables

- An argument file takes three more kinds of block: `term`, `figure` and `table`.
  Each has an id, optional tags, a display name in `name:` and a body in the fence.
  A `figure` also names an image file of the project in `file:`.
  The three words are not reserved: one opens an item only where a block begins.
- An item is not a node: it is not in the graph, has no status and is not reviewed as a target.
  Its id shares the id space of the nodes.
- `{@id}` in a description, or in the body of an item, expands to the display name of the item.
  The body of an item may use `{$var}` as well.
- An item is contract content of every node that refers to it, directly or through the bodies of other items.
  A change of its display name, its body, the comment on it or its image makes the acceptances of those nodes stale.
- An image is PNG, JPEG, SVG or WebP, at most 5 MiB.
  An SVG is refused when it carries a script, an event handler, a `foreignObject` or a `<!DOCTYPE`.
  So is one that refers to anything outside the file.
- `inka check` reports a reference that names no item, and a cycle of references between items.
  It reports a figure whose file is missing, outside the project, of another type or too large.
  An item that nothing refers to is a warning.
- `inka review` shows the items of a target in the walk.
  A terminal shows no image: it prints the file, its type and the digest the acceptance binds to.
  `--list` and a single decision do not show the items.
- `inka items [--kind <kind>]... [--tag <tag>]... [--json]` lists the items with the nodes that refer to each.
  `inka export` carries the items and their references.
- The Web UI links a reference to its item and previews it.
  It shows the items of a target in the local view, and lists every item on a page of its own.
  It shows the image of a figure only while the bytes have the digest of the local view.
  It offers no acceptance of a target whose figure is not on screen.
- The language server completes, hovers, jumps to, finds and renames an item.
  The VS Code extension colours the blocks and the references.
- The Web UI draws a table written in the syntax of GitHub Flavored Markdown as a table.
  This holds in every text it draws as Markdown, and no other part of that dialect is taken.
  A wide table scrolls in a box of its own, and no cell that is written is left out.
  The terminal prints the rows as written.

### A reviewer's own `until`

- A reviewer can give their `accept`, `resolved` or `dismiss` until a phase.
  The record stops counting once the project is past that phase.
  Only the positions in `phases` are compared, never a time.
- On the command line it is `--until <phase>` beside `--accept`, `--resolved` or `--dismiss` of `inka review`.
  A `--dismiss` needs its `--comment`, as before.
  In the walk it is the key `u`, and in the Web UI an `Until` select.
- It is refused in a project without phases, for a phase the project does not list, and for a phase already passed.
- A record that is past its `until` is listed among the records left out, with the reason.
  Every surface lists it, and so does `left_out` of `inka eval --json`.
- The record keeps its form: its version stays 3, and no hash changes.
  No front end wrote an `until` before; a record that already carries one is now enforced.

### Characters that are not drawn as written

- Some characters were dropped from a text before it was shown, while the hashes keep them.
  They are the control characters other than a tab and a line feed.
  They are also the bidirectional embedding, override and isolate controls.
- Such a character is now shown as its code point, `<U+202E>`.
  A styled terminal shows it in reverse video, and the Web UI as an element of its own.
  The character itself reaches neither the terminal nor the page.
- This holds in `inka review` and in the Web UI, for descriptions, comments, ids and evidence targets.
  It also holds for contract bodies and for the texts of a hold and of a difference.
- `inka check` warns of such a character in an argument file, the policy file and imported evidence.
  The warning carries the file and the position, and the check still exits 0.
- A line feed in a text shown on one line is `<U+000A>`, where it was dropped.
- No hash, record or verdict changes.

### Fixes

- `inka-evidence-rust` finds its JUnit report when cargo's target directory is set outside the workspace.
  `CARGO_TARGET_DIR` and `build.target-dir` set it so.
  It failed there with a message that blamed a nextest configuration.
  Two runs in one target directory no longer share a report.
- The application opened directly in a browser said that the branch was missing when it could not read a repository.
  It now says that the repository cannot be read.
- The issuer Worker is built with `worker-build` 0.10.0, which the `worker` crate 0.10 needs.

### Other changes

- The aocs example has a term, a figure and a table.
- This release ships no new issuer key.

## v0.0.14

This release adds the policy language: a project states, in a file that is reviewed like the argument, whose agreement
each part of the argument needs.
It breaks compatibility: a project of v0.0.13 is not read until it is moved, and its argument is reviewed again.
By the rule in `RELEASING.md` such a release bumps the minor version; this one carries a patch version as an
exception.
inka no longer has project formats: from here on, compatibility is managed by the version of inka.
`docs/en/design/policy-language.md` describes the language, and `docs/en/design/cli.md` the commands.

### Breaking changes

- `inka.toml` names no format.
  A `format` key is an unknown key, whatever its value, and `inka init` writes none.
  Remove the key from an existing project.
- `[phases]` in `inka.toml` is an unknown table.
  The phases are declared by `phases { … }` and `current …` in a policy file, which `[policy] file` in `inka.toml`
  names.
  A project without phases needs neither.
- A project with a policy is not established while the policy in the file is not accepted: accept its parts with
  `inka review --policy`.
- `inka init` without `--phases` makes a project without phases and without a policy.
  With `--phases a,b,c` it also writes `project.inkapolicy`.
  `--phases` has no default.
- Records are of version 3, and the hash of a node takes in its tags.
  A record of version 2 is an error that names both versions, and so is a stored view without tags.
  Remove the files under `records/` and review the argument again; the holds go with the records.
- The commit that moves a project removes record lines.
  `inka eval` fails while that commit is HEAD, since it holds HEAD against its parents, and `inka eval --since` fails
  on a range that contains it.
  Make a commit after the move, as the first new record does, and check from the commit of the move on.
- The `.gitattributes` of a new project has a third line, `records/policies/** -text`.
  Add it to an existing one.
- `inka serve`: `POST /api/write` and `POST /api/sign` are refused with 403 unless the header `X-Inka-Core` carries
  the version of the server.
  The page sends it, and shows itself read-only when its core is of another version.
- The branch the application opened directly in a browser makes for a reviewer is named without a percent sign:
  `inka/a-b` where it was `inka/a%2Db`.
- `inka-core`: the code of the earlier formats is removed, `Record::approver` is `Record::reviewer`, and the records
  of a project are read into the struct `Records`.

### The policy language

- A policy is one `.inkapolicy` file with a grammar of its own.
  Such files were parsed and formatted since v0.0.12; from this release the policy takes effect.
  It declares roles, with their members and the tags they are in charge of, the phases, and rules.
- The rules are `accept`, `resolved`, `release` and `hold`.
  A rule selects nodes by mode, by id or namespace (`power::*`) and by tag.
  `require:` joins predicates with `and` and `or`: `any(n)`, `role(r, n)`, `including(a)`, `owner(node)`,
  `owner(hold)`, `holder`, `forbidden` and `eval-clean`.
  `only:` lists filters on the records: `fresh`, `fresh(p)`, `signed` and `frontend(...)`.
- Rules only add: every rule that applies to a node has to be met, and there is no `not`.
  A project without a policy counts as before: one acceptance from anyone, and anyone releases a hold.
- A member of a role is a name or an account, `id(github:583231)`.
  An account is matched against the certificate of a signed record, so a renamed account stays the same member.
- `inka check` checks a policy against the argument, and reports a part of the policy that no one could replace
  under its own rules.
- `inka eval` and `inka review` say how many records the rules left out, and list each with the reason under
  `--verbose`.
  `inka eval --json` gives them as `left_out`.
- The language server renames a block of a namespace.

### Reviewing the policy

- A policy is accepted part by part: each role, `phases`, `current`, each rule, and the list of the headings.
  A version of the policy becomes formal under the rules and the roles of the version it replaces.
  The roles of a record are read from the version it was made under.
- `inka review --policy` lists the parts that changed, shows what a changed rule changes for the nodes, and
  records on a part.
  `--online` says who each account in a role is now.
- The Web UI has a page for the policy with the same parts and decisions.
  A session of `inka serve` that signs also signs a record on a part.
- `inka policy accounts [<role>...] --online` converts the names in a role to accounts, and the policy page does the
  same from the browser.
  A name that cannot be converted is left as it is.
- A reattachment of a hold is refused when a `release` rule would never count the person who makes it.
- `inka eval --since <commit>` checks the versions of the policy against the parent commits, as it checks the
  records.
  It fails a step that adds a hold on a part naming no formal version.
- A rule on `current` may ask `eval-clean`: an acceptance that advances the phase is recorded only while the
  evaluation passes, and the check against the history evaluates that commit again.
  A project that uses it keeps what the evaluation reads, the evidence included, in the repository.
- A policy path that is absolute, has a `..`, is under `records/` or names a directory is an error of `inka.toml`.
- The limits of the check against the history that are kept are listed under Known limits in
  `policy-language.md`.

### The Web UI and `inka serve`

- A decision can be made from the local view beside the graph, with the same steps as on the review surface.
- The local view shows the contract body of a `test` bind in full under its reference, and so does `inka review`.
- A link followed while the page was still opening the review is kept.
- A write of `inka serve` refuses a link, and a path that leaves the project, at the moment it replaces a file.
  A directory swapped between the last check and the rename is not prevented; `spec.md` says so.
- When the answer to a write is lost, the page says that the outcome is unknown and asks for a reload, where it
  said that nothing was recorded.

### Other changes

- The record carries its own version in `v`, which is incremented whenever the record changes.
  It is not tied to a version of the project.
- The golden vectors of views, records and policies are replayed natively and in Wasm, and those of test evidence
  natively.
  CI compares everything under `tests/golden` with `main`.
- The Japanese documents say バージョン for a version.
- This release ships no new issuer key.

## v0.0.13

This release moves the computing of the Web UI into the browser and adds what a reviewer needs around a signed record.
The core is now also built as Wasm, and the page `inka serve` serves computes with it: the server reads, writes and
signs, and computes nothing.
`inka auth` logs in with Google as well as GitHub and stops a lost key, and `inka eval --since <commit> --online`
checks the certificates of added records against the issuer's public log.
`inka auth` itself was already in v0.0.12, whose notes said it did not exist yet.
The review queue can be filtered by state and namespace and listed in another order.
The release also contains the application opened directly in a browser, which reads a branch on GitHub and records
on it.
It is not served yet: nothing is deployed at `app.inka-project.org`, and it has not been tried against GitHub.

### Breaking changes

- `inka serve` no longer answers `GET /api/page`, `POST /api/decisions` and `POST /api/preview`.
  The page computes them in the browser with the core, from `GET /api/files`, and has the server sign and write with
  `POST /api/sign` and `POST /api/write`.
  A program that read the page from the server has to compute it with the core.
- Building the Web UI from source needs Rust with the target `wasm32-unknown-unknown`, since the bundle carries the
  core (`npm run core` in `web/`, which runs wasm-pack).
  The released `inka` has the bundle built in, as before.
- `inka-core`: `ArgumentView` has the field `declared_at`, and `ReviewerSession` the field `certificate`.

### The review queue

- `inka review` takes `--state`, `--namespace` and `--order` beside `--tag`, for `--list` and for the walk.
  `--state` is `not-accepted`, `changed`, `accepted-by-others`, `on-hold` or `blocked`; `--namespace` takes a
  namespace and those under it; `--order` is `leaves-up` (the default), `roots-down`, `file` or `id`.
  With none of them, the output is unchanged.
- The sidebar of the Web UI offers the same filters and orders, and remembers the choice per project.
  While a filter is active it says so, with the size of the whole queue.
  The verdict is not narrowed: it is that of the whole argument.
- `inka review --as <name> --list` lists the queue of another reviewer than the certificate on the device.
  With a valid certificate on the device, everything that records still refuses another name.

### Signed records

- `inka auth --provider google` logs in with a Google account, for a person without a GitHub account.
  The reviewer name is the verified email address.
  Without `--provider`, `inka auth` logs in with GitHub as before.
- `inka auth --stop [FINGERPRINT]` stops a key certified for the account, such as that of a lost device, from any
  device.
  The issuer certifies a stopped key no more, and a stop cannot be undone.
  A device whose key was stopped gets a new key from `inka auth`.
  For a Google account, both the stop and the new key take `--provider google`.
- `inka eval --since <commit> --online` checks each signed record added since the commit: its certificate is in the
  issuer's public log, its key has not been stopped, and the certificate is valid now.
  It is meant for the checks that guard a shared branch, and uses the network only when a signed record was added.
- The issuer is deployed on its own, not by a release.
  Its public log has rows of the kind `stop` beside the certificates.
- This release ships no new issuer key.

### The core in the browser

- The core is built as Wasm (`crate/inka-core-wasm`, not published) and compared with the native build on every
  change: both must answer the same bytes for the same files and requests.
- The Web UI of `inka serve` looks and records as before.
  The server hands the page the files of the project, signs the records the page wrote when the device holds the
  key, and writes only while the files are as the page read them.
  An editor's save that lands between the check and the write, to a file the write does not replace, is not seen.
- A key kept outside the core, as a browser keeps one, can sign a record: the core hands out the bytes to sign and
  wraps the signature it gets back.
- Each release now has the asset `inka-core-<version>.tar.gz`, the core as Wasm.

### The application opened directly in a browser

The same bundle is an application of its own when it is served without `inka serve`.
It is in this release as code and design, and is not served yet.

- It logs in with GitHub by a redirect, keeps the key in the browser, and gets its certificate from the issuer.
- It reads the branch or the pull request its URL names, in the form of GitHub's own URLs, and shows it as
  `inka serve` shows a checkout.
  It checks the record lines of the branch against the parent commits, as `inka eval` does.
- It computes a project with the core of the version the project names in `inka-version`.
- What a reviewer records is held in the browser, and sent as one commit with the reviewer's own token.
- `docs/en/design/web-ui.md` (Opened directly in a browser) says what holds of the login, of the work held and of
  sending, and what is not prevented.
- The application and the site `inka-project.org`, with its privacy policy and terms of service, are deployed by
  hand, each on its own, not by a release.

## v0.0.12

This release prepares signed records and brings namespaces from the directories under `argument/`.
inka now verifies the records signed under a certificate of the issuer at `issuer.inka-project.org`, and signs what it
records when the device has such a certificate.
Until `inka auth` exists, nobody can obtain a certificate from inka itself, so existing projects behave as before.
A project may now put argument files in subdirectories of `argument/`, which become namespaces.
The release also names who made each judgement and in which front end, remembers what the Web UI had open, and starts
the policy language with its parser, its formatter and editor support.

### Breaking changes

- In `inka eval --json` and the page of `inka serve`, a judge is an object `{"reviewer", "display_name", "frontend"}`
  where it was a name.
  This is so for `by` of the blame causes `changed_since_accepted` and `on_hold`, `by` of the review states
  `changed_since_accepted`, `accepted_by_others` and `on_hold`, and `held_by` of `blocked`.
  A hold has `by` in place of `approver`.
  A program that read the name reads `by.reviewer`.
- In the view, the page and `inka export`, `namespace` is the namespace from the directories under `argument/`, empty
  for a node at the root, where it was the stem of the argument file.
  The argument file is in the new field `file`.
- A store with a signed record that does not verify no longer loads: `inka eval`, `inka review`, `inka serve` and the
  language server report the file and the line.
- The VS Code extension needs VS Code 1.150 or later.
- `inka-core`: the loading functions, `review::page`, `review::check_store`, `wire::page` and `wire::decide` take
  `&Issuers`; `Reviewer` has the fields `issuers` and `device`; `Record::signature` returns `Option<&Signature>`;
  `recording::Operation` has `SignAgain`, and `Refusal` two more variants.

### Namespaces

- Argument files may sit in subdirectories of `argument/`.
  A block in `argument/power/eps/wheels.inka` is in the namespace `power::eps`, and its id is qualified with it.
- A reference without `::` names a block of the same namespace.
  A block at the root is written `::x` from inside a namespace.
- A project without subdirectories sees the same ids and the same results, and no record is lost: records are matched
  by kind and hash.
- The language server does not rename a block whose id has `::` yet.

### Signed records

- With a valid certificate on the device, `inka review` and `inka serve --as` sign every record they write, and `--as`
  cannot name another reviewer.
  `inka review` without `--as`, and `inka serve` without it on a loopback address, read the device first.
- inka verifies a signed record on load against the keys of the issuer it ships.
  Two keys of one account are one reviewer; one name under two accounts is two.
- `inka review --sign-holds` offers each unsigned hold, one at a time, to be signed again under the certificate on the
  device.
- `inka eval --signed-by <fingerprint>` lists the records a key signed, each with the commit that added it.
- The issuer, a Cloudflare Worker under `issuer/`, issues certificates for device keys.
  It is deployed on its own, not by a release.

### Who made a judgement

- `inka eval`, `inka review`, the code lens and the Web UI name each judge with the front end the record was made in,
  such as `? sato on the command line` or `✓ Iwata Taro <iwata> in inka serve`.
  A reviewer is listed once for each front end, and a signed and an unsigned record under one name are listed apart.

### Web UI

- The Web UI remembers, per project, the nodes expanded on the graph, the pan and zoom of its canvas, the sidebar's
  search, and the comment of a decision being written.
  The page of `inka serve` carries `project`, the identifier they are kept under.
- The two surfaces share one search.

### The policy language

- `*.inkapolicy` files in a project root are parsed, given a canonical form, and laid out by `inka fmt`.
  No project reads a policy yet.
- The language server diagnoses and completes policy files, and VS Code highlights them.

### Design

- The design documents describe the policy language and format 3, terms, figures and tables in format 3, and how a
  decision is to be recorded from the local view beside the graph.

## v0.0.11

This release makes format 2 the only format.
Every project is read as format 2, and format 1 and `children:` are no longer read.
An existing project of format 1 has to move before this version can read it.
[Migrating to format 2](https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/) gives the steps.
A project that names its `inka-version` in `inka.toml` keeps working with that version.
The release also brings the review of format 2 to the browser and checks the records against the git history.
It says "acceptance" where format 1 said "approval".

### Breaking changes

- A project without a `format` key is of format 2, and `inka init` writes `format = 2`.
  The warning that format 2 is experimental is gone.
- `format = 1` is an error, and the project does not load.
  To move a project, write `format = 2` in `inka.toml`, write `supporters:` where the argument says `children:`, and
  then make the records again under `records/` with `inka review`.
  The records under `approvals/` are not read, and inka says nothing about the directory.
- `children:` is a parse error: `` `children:` is no longer read: write `supporters:` ``.
  `inka fmt` cannot rewrite a file that does not parse, so the list has to be renamed by hand.
- `--approve`, `--decline` and `--key-id` are gone from `inka review`, and `--key-id` from `inka serve`.
  An accept is recorded with `--accept`, a resolved with `--resolved`, and a hold with `--hold`.
- The word "approval" is gone from what inka prints and sends; an accept or a resolved is an acceptance.
  - In the output: `no acceptance covers the current content`, `changed since accepted: X accepted an earlier version`,
    `acceptances no longer count: …`, and the queue groups Not accepted, Changed since accepted and Accepted by others.
  - In `inka eval --json` and the page: the blame causes `missing_acceptance` and `changed_since_accepted` (with the
    field `by`), the review states and groups `not_accepted`, `changed_since_accepted` and `accepted_by_others` (with
    the field `by`), and the node fields `accepted_before` and `changed_since_accepted`.
  - The labels of a decision request are those of format 2: `accept` on the pro side, `resolved` on the con side, and
    `hold`.
    A label that is not the one of the side stated is refused, and nothing is written.
- The page and the decision response have the one shape of format 2.
  The fields format 1 left out are always sent: `unregistered`, `uncovered`, `failing_holds` and `deadlines` on the
  page, `side` and `holds` on a node, `defeaters` in a local view, and `records` in a `recorded` answer.
  The declined state and group are gone.
- A blocked target gives every reason it is blocked for: its review state has `reasons`, a list, in place of `reason`.
- `inka export --json` names the list `supporters`.
- In `inka-core`, the format-1 code is removed: the v1 hash and record, the `approvals` module, `review::decide`, and
  the counting of v1 records.
  `eval::evaluate` and `review::derive_queue` are the functions of format 2, and `Reviewer::approvals_dir` is
  `Reviewer::records_dir`.
  `enum Format` keeps the one variant `V2`.

### The records and the git history

- `inka eval` checks the records against the git history before it reads them.
  Every line a parent commit of HEAD has in `records/<reviewer>.jsonl` must be in HEAD, every line HEAD has must be in
  the working tree, and a stored view under `records/views/` must keep its bytes.
  Each line that is missing is an error, and the command exits with 1.
  When the history cannot be read, a warning says why and the evaluation goes on.
  `inka eval --json` gives `history_check`, `"made"` or `"not made"`.
- `inka eval --since <commit>` checks every commit after `<commit>` up to HEAD the same way, which is what CI runs over
  the commits of a pull request.
  `--json` then gives `history_range`.
  The READMEs show the CI step.
- `inka init` writes a `.gitattributes` that keeps git from converting the line endings of the records.
  `inka fmt` gives the records LF line endings, and `inka eval` says so when the only difference it finds is one of line
  endings.
- A rename by the language server rewrites no record and loses no acceptance or hold; tests now hold it to that.

### Review in the browser

- `inka serve` reviews a target in the order `inka review` does, with the words of each situation.
  Holds that fail the overall result come first, and each takes Release hold, Reattach hold or Abstain.
  An accept or a resolved waits until every hold in force on the target has been taken, and is recorded only when none
  is left.
- The browser shows what changed since you accepted a node, line by line, and what a release leaves on a defeater.
- Sides have colours of their own, an edge to a defeater is dashed and labelled `defeater`, and a defeater that stands
  and one that is resolved each have a word, a symbol and a shading.
- Raise defeater, Answer defeater and Turn into defeater are offered in the browser, through the same write as `inka
  review`.
  The text of a defeater is previewed as the local view will render it.
- Below 720 CSS pixels the review is one column, the queue is a drawer, and the operations of the step on screen stay at
  the bottom edge.

### Holds and binds

- A bind whose evidence is not imported has a view hash, made from its reference, and takes records.
  A counterclaim of that kind no longer has to be written as a `fiat`.
  It takes a hold and an abstain, and on the con side the new label `dismiss`, which needs a comment and defeats it
  while no hold is in force on it.
  Once the evidence is imported, the bind has another hash and stands or falls on its evidence.
- A project that imports no test evidence is told apart from evidence that lacks a test: `the project imports no test
  evidence: nothing provides <test-id>`.
- A hold now covers every node that lists a node it stands on.
  When a node comes to share the text of a hold, or a held node whose text changed is moved under another lister, a
  review session or a recording `inka serve` writes a hold that covers the new place.
  `inka check` reports a place that no session can cover, because the text the hold was placed on is not stored.

### Fixes

- The write of a review operation is conditional on every file the operation read for its own view.
  A file that reads otherwise after the operation checked the project than before stops the write.
- On Unix, a file that a write to a working tree replaces keeps its group.
  When the group cannot be kept, nothing is written.

## v0.0.10

This release brings format 2 to the command line, as an opt-in.
Format 2 adds counterclaims (`defeaters:`), sides, and holds that stay in force until they are released.
Its records follow a node by its text.
A project uses it by setting `[project] format = 2` in `inka.toml`.
It is experimental, and inka says so on every load.
A project without the key is of format 1.
Its hashes, its approval records and the page `inka serve` sends are unchanged, byte for byte.
The switch to format 2 as the only format comes in a later release.

### Breaking changes

- `inka init` writes `[project] inka-version` with the version that made the project.
  A project that names a version is refused by any other version of inka, before anything is computed.
  The key is optional: remove it to let any version read the project.
- A command that writes to a project leaves an empty file, `.inka.lock`, in the project root and never removes it.
  Add `.inka.lock` to the project's `.gitignore`.
- `inka fmt` writes under that lock and through the same checks as a decision.
  It rewrites nothing when a file it read has changed since.
  It no longer replaces a file it has no permission to write.
- In `inka-core`, a front end reaches a review through `review::page` and `review::apply`.
  Reading and writing go through the `storage` module (`Storage`, `WorkingTree`, `InMemory`).
  `review::decide` and `review::check_store` take a storage or a reader.
  The request of a page (`DecisionRequest`) can carry `side`, and its `target` and `view_hash` can be `null`.

### The argument language

- `supporters:` is the name of the list that was `children:`.
  `children:` is still read, with a warning, and `inka fmt` rewrites it.
  The hashes are the same under either name.
- `defeaters:` lists the nodes that argue against a block, on a block of every mode.
  Every node an objective reaches is on the pro side or the con side, by the lists that reach it.
  A node that no objective reaches has no side.
  A node reachable on both sides is an error of `inka check`.
- The language server shows each block's side as an inlay hint, `(pro)` or `(con)`, in a project of format 2.
  It keeps the hints that a duplicated id or a reference to nothing leaves certain.
- The language server works on Windows.

### Format 2 (opt-in, experimental)

- The view hash of a node includes its direct defeaters.
  Records are written to `records/`, each with the local view it was made on under `records/views/`.
- A record is an `accept`, a `resolved`, a `hold`, an `abstain` or a `release`.
  An approval is matched by the kind and the text of a node, so renaming a node keeps its approvals.
- A hold stays in force until a release names it; an approval or an edit does not end it.
  A hold whose node is removed moves to the node that listed it.
  A hold that has lost its place fails the overall result until it is released or reattached.
- A defeater stops the node it argues against until it is defeated.
  It is defeated by an answer that is established, or, for a bind, by evidence that fails.
- Every defeater carries a hold from the moment it exists.
  A session of `inka review` or `inka serve --as` registers the defeaters of the source that have none.
  `inka check` fails on a defeater that is not registered.
- A bind without imported test evidence cannot be a counterclaim or be listed under `defeaters:`.
  `inka check` says to deliver the evidence or to write the block as a `fiat`.
- Approver names that differ only in the case of their letters are one approver.

### Review of format 2 on the command line

- `inka review <node>` takes `--accept`, `--resolved`, `--hold` and `--abstain`.
  `--abstain --on <hold>`, `--release <hold>` and `--reattach <hold> --to <node>` act on a hold.
  A hold is named by its identifier or by its first eight digits or more.
- The interactive review shows the side of each target and takes each hold on it in turn.
  It shows what changed since the version you approved, item by item.
  `--all` walks every target, those you have judged among them.
- Raise defeater and Answer defeater write a counterclaim into the source from within the review.
  Turn into defeater makes one from a hold.
- `inka review --list` lists every hold in force.
  `inka eval --json` gives each hold with the text it was placed on, or `null` when that text is not stored.
- `--tag <tag>` on `inka eval` and `inka review` narrows what is listed and walked.
  The overall result, and the exit code of `inka eval`, stay those of the whole argument.
- `docs/en/design/cli.md` describes the commands, the prompts and the output.

### Writing to a project

- One inka at a time writes to a project, and a write is refused when the project is no longer what was read.
- A write of several files that fails is put back.
  The error says `nothing was written` or names what could not be put back.
- A write that succeeded is durable: the files and their directories are synced.
- An interactive `inka review` reads the project again for every decision.
  A record made by someone else, or an edit, during a session affects the one decision it meets.
  It no longer ends the session, unless the project can no longer be read for review, as when an edit leaves it
  failing to check.
  A session over a project of format 2 also ends when an edit makes it one of format 1.
- `docs/en/design/spec.md`, Project layout, states what a write guarantees and where that stops.

### Fixes

- `inka serve` sends a Content-Security-Policy, and the Web UI never runs text that comes from the argument.
- The Web UI no longer opens a preview nobody is pointing at after a click on a node reference.
- `inka eval` and the review page are read whatever is wrong with `records/views`.
- The Rust tests run on Windows and macOS as well as Linux.

## v0.0.9

This release gives every reviewer a review queue of their own.
What one reviewer decides no longer takes a target away from the others.

### Breaking changes

- The queue of `inka review --as <approver>` and `inka serve --as <approver>` is the one of that approver.
  It is longer than before for a reviewer who shares a project with others.
- The page `inka serve` sends can carry the review state and queue group `approved_by_others`.
  A `declined` review state carries `undecided`.
- In `inka-core`, `review::derive_queue`, `wire::page` and `wire::snapshot` take the reviewer the queue is derived for.
  `QueueState`, `ReviewState` and `ReviewGroup` have a new variant, and their `Declined` variants a new field.

### Review (`inka review` and `inka serve`)

- A target that only other reviewers have approved stays in your queue, as approved by others.
  It leaves the queue when you approve its current content yourself.
  It used to disappear for everyone as soon as one reviewer approved it.
- `inka review --list` and the sidebar of the Web UI list these targets under `Approved by others`, with who approved.
- A target another reviewer declined takes your decision until you have recorded one on its current content.
  It used to be listed for information only.
- An approval still does not lift a veto: that takes an edit or a retraction.
- A read-only `inka serve` has no reviewer, and its queue is as before.
- What `inka eval` reports is unchanged.
- A target shows where each direct child stands.
  That is its status, each reason it is blamed, or how many blamed nodes lie below it.
  A parent can come up before the claims under it, and this says why.
- A declined child that is a structure says who declined it and not why.
  The comment is about the structure's own children, so it is read in the structure's own local view.

## v0.0.8

This release brings `inka review` to the browser and redraws the graph as cards.
`inka serve` now hosts a Web UI with two surfaces: one walks the review queue, the other explores the whole argument.

### Breaking changes

- `inka serve` no longer answers `GET /elements.json`; `inka export` is the way to get the cytoscape `elements` JSON.
- `inka serve` starts on a project that fails `inka check` and shows its findings in the page.
  It used to exit with an error.

### Web UI (`inka serve`)

- The review surface walks the queue `inka review --list` prints, one target at a time.
- Each target is shown as its local view: its description, evidence reference, direct children and deadline.
- Every comment is shown with what it is attached to.
- Descriptions are rendered as Markdown, and the source text the hash is computed from is one click away.
- `inka serve --as <approver>` records approve and decline from the browser, as the same record `inka review` writes.
- A recording server listens on a loopback address only and accepts a decision only from its own pages.
- A decision is recorded only if the target still has the content that was on screen.
- The graph shows every node as a card with its mode, id, status and description.
- The graph opens with the objectives and their direct children, and each card expands or collapses on its own.
- A collapsed card says how many nodes lie below it and how many of them are blamed.
- Clicking a card opens its local view beside the graph, and the panes can be resized by dragging.
- A sidebar on both surfaces lists the review queue and every node, and searches them by id and description.
- Hovering a reference to a node previews it.
- Every node shows the verdict `inka eval` gives it, and the count of established nodes is always in sight.
- Nodes that no objective reaches are drawn as roots of their own and marked as unreachable.
- The page reads the project again on every load, so an edit or a new approval shows without restarting the server.

### Command line (`inka`)

- `inka review` lists and walks its targets from the leaves up, so a subtree is finished before the claim it supports.

### Development

- The data the Web UI receives is defined in Rust (`inka_core::wire`), and its TypeScript types are generated from it.
- The Web UI is developed against a running `inka serve`; the Vite dev server no longer answers from fixtures.
- `scripts/release.py prepare` stops before the commit, so the release notes are written before the pull request opens.
- CodeRabbit reviews a pull request when it is opened, not on every push.

## v0.0.7

This release makes the output of `inka review` easier to read, with colour and a clearer layout.

### Command line (`inka`)

- `inka review --list` groups the queue under a heading per state, with the number of targets in each heading.
- The queue shows who approved or declined a target, or why it is blocked, in one aligned column.
- Each interactive target opens with a rule as wide as the terminal that carries the position, `mode:id` and the state.
- The description under judgement sits in a frame in the colour of its state and wraps to the terminal width.
- Children are drawn as a tree, each in a frame of its own with its id in the top edge.
- Unapproved is yellow, stale magenta, declined red, blocked dim, and a recorded approval green.
- The state is always written as text too, so nothing depends on colour alone.
- Colour follows standard output, so `inka review --list | less` carries no escape sequences without `--color always`.

### Development

- `scripts/release.py prepare` opens the pull request that prepares a release.

## v0.0.6

This release resolves dotted value paths into nested tables and adds completion to the language server.

### Values

- `{$instrument.diameter_cm}` resolves through nested tables in a values file.
- A values file grouped by area works as it stands, without a flattened copy.
- Collisions between values files are still checked at the top-level key only.
- A nested key outside the identifier grammar has no dotted path.

### Language server (`inka-lsp`)

- The language server answers `textDocument/completion`.
- Completion works from the text before the cursor, so it helps while the file does not parse.
- It offers mode keywords between blocks and the properties a block's mode still lacks.
- It offers block ids in a `children:` list, phases after `until:`, promote targets, and value keys after `{$`.
- A dotted value path counts as one word when value keys are completed.

### Documentation

- The documentation site, in English and Japanese, is published to GitHub Pages from `main`.
- The READMEs list every field `inka export` writes.
- The documentation site lists the Formatting, Test Evidence and Web UI pages.

## v0.0.5

This release changes nothing in inka itself and fixes how the release workflow publishes the crates.

### Distribution

- The crates are published to crates.io, which v0.0.4 failed to do, so `cargo install inka-cli` embeds the viewer.
- A dry run of the release workflow rehearses the crates.io publish with `cargo publish --dry-run`.

## v0.0.4

This release builds the graph viewer into `inka`, so `inka serve` works without downloading anything else.

### Command line (`inka`)

- `inka serve` serves the graph viewer compiled into the binary, so `--assets` is no longer needed.
- `--assets <DIR>` still serves a viewer bundle from disk, for working on the viewer itself.
- `cargo install inka-cli` embeds the viewer as well.

### Distribution

- The web viewer bundle `inka-web-<version>.tar.gz` is no longer attached to the GitHub Release.
- The npm package is staged on npm by the release workflow and made public when a maintainer approves it.
- The crates were not published to crates.io; v0.0.5 publishes them.

## v0.0.3

This release changes nothing in inka itself and fixes how the release workflow publishes the packages.

### Distribution

- The npm package `@inka-project/inka-evidence` is published to npm, which v0.0.2 failed to do.
- Publishing to Open VSX fails at once when the `OVSX_PAT` secret is missing, instead of waiting for a token.

## v0.0.2

This release adds `inka init` and is the first to publish the packages to their registries.

### Command line (`inka`)

- `inka init [PATH]` scaffolds a new project with `inka.toml`, an empty `values.toml`, and a starter argument.
- The new project passes `inka check` and `inka fmt --check` as it stands.
- The project name defaults to the directory's name, and `--name` overrides it.
- `--phases` sets `phases.order`, and its first entry becomes `phases.current` (`M0` by default).
- `inka init` only adds files and never overwrites an existing project.

### Distribution

- GitHub Releases now attach prebuilt binaries for Linux (musl) and macOS on x86_64 and aarch64, and Windows on x86_64.
- They also attach the VS Code extension per platform, the Python wheels and sdist, and the npm package.
- The web viewer bundle for `inka serve --assets` is attached as well.
- Every asset has a build provenance attestation and is listed in `SHA256SUMS`.
- The crates are published to crates.io, `inka-evidence` to PyPI, and `@inka-project/inka-evidence` to npm.
- The VS Code extension is published as `inka-project.inka-vscode` to the VS Code Marketplace and Open VSX.
- The VS Code extension bundles `inka-lsp`, and uses it before one on `PATH`.

### Breaking changes

- The npm package is renamed from `@ut-issl/inka-evidence` to `@inka-project/inka-evidence`.

## v0.0.1

The first release of inka, a text DSL for writing design arguments as structured, reviewable claims.
Every package in the repository is released together under this version.

### Command line (`inka`)

- `inka check` loads a project and reports every structural problem in its argument.
- `inka eval` evaluates the argument: whether it is currently valid, and if not, why not.
- `inka review` lists the approval targets, walks them interactively, or records a single decision.
- `inka fmt` rewrites every argument file in the canonical layout; `--check` only lists the files it would change.
- `inka export` writes the argument as cytoscape `elements` JSON, and `inka serve` serves the read-only graph viewer.

### Editor support

- `inka-lsp` provides diagnostics, hover, go to definition, find references, rename, and semantic tokens.
- It also provides inlay hints, approval code lenses, and document formatting.
- A VS Code extension in `editors/vscode` registers the language and starts the server.

### Test evidence

- Test evidence v1 is a JSON schema for the results of test runs that an argument can cite.
- `inka-evidence-rust` emits it from cargo-nextest runs.
- The `inka-evidence` Python package emits it, with a pytest plugin.
- The `@ut-issl/inka-evidence` npm package emits it, with a Vitest adapter.

The packages are not yet published to crates.io, PyPI, npm, or the VS Code Marketplace.
Build them from this repository.
