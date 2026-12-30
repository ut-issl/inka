# inka — Web UI

Invariants the Web UI holds. It is one application with two surfaces, built on the same shared model as every
other output: a **review surface**, where a reviewer walks the review queue and records decisions as
`inka review` does, and a **graph surface**, where the whole argument is explored and a selected node can be
judged under its local view. A project with a policy has, beside them, the **policy page**, where the parts of
the policy are reviewed as `inka review --policy` reviews them. An argument that defines terms, figures or tables
has the **page of the items**, which lists them with the nodes that refer to each.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/web-ui/).

## Screens

![Review surface: the queue in the sidebar, and one target's local view, its supporters and its defeaters set apart, with the judgements it takes under it.](assets/web-ui/review.png)

![The review surface at a phone's width: one column, the queue in a drawer, the judgements at the bottom.](assets/web-ui/review-narrow.png)

![Graph surface: the argument as cards, expanded from the objective down; a defeater hangs from the node it argues against by a dashed edge.](assets/web-ui/graph.png)

![A selected card: its local view opens beside the graph, which stays in place, with the holds in force on it.](assets/web-ui/graph-selected.png)

## Foundation

- The Web UI shows the shared argument view — the same projection every other output is built on — together
  with the review queue and the evaluation the core derives from it.
- Meaning is decided in Rust, once. The TypeScript code of the Web UI never parses the argument and derives
  nothing that carries meaning: no hash, no review state, no verdict, no queue order, no ordering or grouping
  of nodes, no rule about what may be recorded. Those come from the core, exactly as `inka review` and
  `inka eval` read them. The TypeScript code decides only where things are drawn and what the viewer has open —
  layout, expansion, selection, search text — and holds what the viewer chose for the queue, which it sends to
  the core and does not apply itself (see [Filters and order](#filters-and-order)).
- The core runs in the browser. The bundle carries the core built as Wasm from the source the command line is
  built from, and the page computes with it; for the same input it returns what the native core returns
  (`spec.md`, Front ends). There is no second path in which a server computes the page.
- One application, two places it is opened from. The bundle that `inka serve` serves and the one opened
  directly in a browser are the same. They differ in what the core reads and writes: the working tree, through
  the server, or a branch on GitHub, through its API (see [Opened directly in a browser](#opened-directly-in-a-browser)).
- The `inka serve` server reads and writes the working tree and signs with the key on the device: it computes
  no page and decides nothing about what may be recorded. It computes one thing, the conversion of the names in
  the roles of the policy to accounts (`POST /api/accounts` below), with the function `inka policy accounts`
  runs: that conversion reads the network when it is asked to, and the two must write the same file. A write
  request from the page
  carries the state of the files the page computed from, and the server checks that this state is unchanged
  and writes, atomically; to decide that, it compares bytes and computes no hash of a view (`spec.md`,
  Front ends). Apart from deciding, the write route validates what it is sent: a stored view is held to the
  hash its file name is, which the server computes from the view's content.
  Its routes for a page that computes:
  - `GET /api/files`: the files the core reads — `inka.toml`, the policy files beside it, the `*.inka` files
    under `argument/`, the values and evidence files the manifest names, the image of every figure those
    `*.inka` files define, which the core checks and hashes, the records and stored views, and
    the stored versions of the policy, `records/policies/*.inkapolicy`, so that a
    page reads whether the policy in the file is formal, and the roles a reviewer held, as the disk gives them —
    in one snapshot, with the state of that reading: the digest of every file read and the entries of every
    directory listed. What a link takes outside the project or into `.git` is left out, a directory is
    entered once however many links lead to it, a name the manifest gives through `..` is read where it
    leads inside the project, and a file that is there and cannot be read, or is not a regular file, fails
    the snapshot rather than leaving it short. A name the manifest gives fails the snapshot too when the page
    could not read the file the core reads by it: an absolute path to a file inside the project, which is to
    be named relative to the project instead; and a name with `..` after a link, which the disk resolves
    after the link and the page by name, so that the two lead to different files — name that file without
    `..`. A write checks the names again, and is answered as a change when one no longer leads where it did.
    A reading that cannot be told to the page whole, such as a name that is not UTF-8, is marked so, and no
    write is made from it.
  - `GET /api/files/<path>`: one file inside the project, such as the image of a figure, and with
    `?sha256=<digest>` only while its bytes have that digest. Nothing outside the project's directory, once
    links are followed, and nothing in `.git` is served. A PNG, JPEG, GIF or WebP image, by its bytes, is
    answered to be shown, under a policy that lets it load and run nothing (`default-src 'none'; sandbox`).
    An SVG is answered to be shown, as `image/svg+xml`, only when it is one a figure may show: named `.svg`,
    an SVG document by its content, of at most 5 MiB, and without a script, an event handler, a
    `foreignObject` or a reference to anything outside the file (`spec.md`, Terms, figures and tables) —
    the check a project is loaded with, made on the bytes that are answered. It is answered under a policy
    that lets it draw with the styles and the data written in it and do nothing else
    (`default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox`). Any other file is answered as
    a download, never as a page, a script or an image that could run one. Every answer carries
    `X-Content-Type-Options: nosniff` and `Cache-Control: no-store`. The policy of the page itself lets it
    show an image of this server and of no other origin (`img-src 'self'`).
  - `POST /api/sign`, on a server that signs: the records the page wrote for the session, signed with the key
    on the device. A record is held to its form, not decided on: it is the session reviewer's, made in
    `inka serve`, stamped within five minutes of the server's clock, and unsigned or addressed to this key —
    written with its `key_id` and `cert` and `-` for `sig`, as the core in the page writes it for a session
    that signs. A record of another record version is refused (`spec.md`, Records). A record on a node and a
    record on a part of the policy ([The policy page](#the-policy-page)) are signed alike, and the server
    decides nothing about either. It does not look at the target, the hash or the version of the policy a
    record names, and reads no file of the project to sign: the core in the page decided those from the
    project, and the write holds the record to the project as it then is. The server signs what its
    reviewer's page drafted, and refuses what is not that:
    - the request passed the checks of the routes that write (below), and the server holds a key: a server
      that records unsigned has no such route;
    - the line reads as a record of this inka's record version, with every field such a record has and no
      other;
    - its `reviewer` is the session's reviewer, which is the one the certificate on the device names, its
      `frontend` is `serve`, and its timestamp is within five minutes of the server's clock;
    - a record on a part is the draft and nothing else: it carries the `key_id` and the `cert` of the device,
      as texts, whole, and `-` for `sig`. Sent unsigned it is refused: `` a record on a part of the policy is
      signed as the core of the page drafts it for this session: with the `key_id` and the `cert` of this
      device, and `-` for `sig` ``. A record on a node may come unsigned too;
    - a record with a signature in `sig`, or with the `key_id` or the `cert` of another key or another
      certificate, is refused: `a record that is signed already, or addressed to another key, is not signed
      again`;
    - the signed record verifies before it is answered, as the store verifies it when it is read: under an
      issuer key inka ships, for the reviewer its certificate names, at an instant inside the validity of
      the certificate. The instant is the timestamp of the record: the server does not compare its clock
      with the validity. So a record stamped before the certificate expires is signed while the server's
      clock is within five minutes of that timestamp, which may be after the expiry; and a record stamped at
      the expiry or after it, or before the validity begins, is refused:
      `the signed record does not verify: …`.

    The answer is `{"records": […]}`, the signed lines in the order sent. One line that is refused refuses
    the whole request, with status 422 and `{"message": …}`: nothing is signed. The route writes nothing.
  - `POST /api/write`, on a recording server: what a decision wrote, with the state of the snapshot it was
    computed from, written in one step if that state still holds and with nothing written otherwise. Only
    what a decision writes is written:
    - records of the session appended to the reviewer's file — signed with the device's key on a server that
      signs — sent as the lines appended, not as the file, so that a write stays small however long the
      file grows; a last record with no line ending gets one before them. The server reads
      `inka.toml` as it is at the write. The write is conditional on that reading of `inka.toml` too,
      whether the state of the snapshot
      holds the manifest or not: when `inka.toml` changes before the files are written, the state no
      longer holds, and nothing is written. A line whose record version is not 3 is refused,
      since the store would no longer load with it (`spec.md`, Records).
      When `inka.toml` cannot be read or does not parse, the whole write is
      refused: `inka.toml cannot be read: …`, or `inka.toml does not read: …`. Each refusal is answered
      with status 422 and writes nothing. A record on a part of the policy
      ([The policy page](#the-policy-page)) is among these records and is held as a record on a node is:
      the session reviewer's, made in `inka serve`, stamped within five minutes; unsigned on a server that
      records unsigned, and on a server that signs, verifying under its certificate and signed with the key
      on this device. A draft, whose `sig` is `-`, does not verify and is refused,
      `a record does not verify: …`, as is a record another key signed: no line that would keep the store
      from loading is written;
    - stored views, whole, each held to the hash its name is, as the core stores them; one that is there and
      is that view is kept as it is, and one that is there and is not is replaced only when the snapshot
      read its bytes;
    - an argument file with one defeater written into it and nothing else changed: the server holds the new
      text to the old one with the defeater written in as the core writes it — a `fiat` block added after
      one block, and its id added to that block's `defeaters:` — and decides nothing about the argument. The
      reviewer's hold on the new defeater, `raised in review`, is in the same write, as a raise writes the
      two in one step; a defeater sent without it is refused;
    - the version of the policy a record on a part stores (`spec.md`, Records), whole, as
      `records/policies/<hash in hex>.inkapolicy`, held to the hash its name is, which the
      server computes from the text. It is written only where no file has the name, and only in a write that
      appends a record on a part: `` `records/policies/….inkapolicy` is a version of the policy, which is
      stored with a record on a part of the policy, in the same write; the write carries none ``. It is the
      version in the file and no other: the server reads the policy file the manifest names, as it is at the
      write, and holds the hash of its canonical form to the name; the write is conditional on that reading
      too. A valid version of another policy is refused, `` `…` is not the version of the policy in the
      file ``, and a policy file edited since the snapshot read it makes the write a change. This holds the
      file to the project and decides nothing about the record. The version is written before the record, as
      the core writes the two, so that a write that fails part-way leaves no record without its version. A
      file under the name is never replaced. One the snapshot did not see, or saw with other bytes, came after
      the page read the project and makes the write a change, whatever it holds. One the snapshot read is kept
      as it is when it holds that version, and refused with status 422 when it does not.

    Any other file is refused: `` a page writes the records of its reviewer, stored views, argument files
    and the version of the policy a record on a part stores; not `…` ``.

    Every file is written where its path leads inside the project, through no link and into no `.git`. The
    server looks at the path of each file before the write, and the storage holds each file to the project
    again when it replaces it, under the project's lock (`spec.md`, Writes to a working tree): a link put in
    the place of a file, or of a directory on the way to it, after the server looked is refused like one
    that was there before, with nothing written. That holds for the file that is replaced; the staging file
    that holds the new content before it is renamed, and what is left of both, are in the same section of
    `spec.md`. A file is read without waiting on it: a pipe in the place
    of a file is refused, and one the snapshot read as a file has changed. A file the snapshot read that is
    gone, or is no longer a file, makes the write a change, which the page reads the project again for; and
    a record file the snapshot saw only as missing is appended to only while it is still missing.

    "In one step" holds among inka's own writes, which take the project's lock: no other write of inka lands
    between the check of the state and the write. An editor saving a file takes no lock, so a save that lands
    after the check and before the write, to a file the write does not replace, is not seen: the record is
    written against what the snapshot read. A save before the check is seen, as a change.

  - `POST /api/accounts`, on a recording server: the names in the roles of the policy converted to accounts
    ([The policy page](#the-policy-page)). The request is
    `{"state": …, "roles": ["lead"], "online": false}`: the state of the snapshot the page computed from, the
    roles to convert, every role when there is none, and whether GitHub is asked. It carries no text of the
    policy: the server reads the policy file, converts with the function `inka policy accounts` runs
    (`cli.md`, Converting names to accounts), and writes the policy file and no record. GitHub is asked only
    when `online` is `true`, which sends it the GitHub names in those roles; left out, it is `false`.
    - 200 answers with what the command prints, as data:
      `{"file": "project.inkapolicy", "written": true, "members": [{"role": "lead", "name": "alice",
      "outcome": {"kind": "converted", "account": "id(github:583231)", "source": "records"}}, …],
      "changed_roles": ["lead"]}`. `source` is `records` or `provider`. A member that is left has the `kind`
      `no_record`, `no_record_and_not_asked`, `unknown`, or `disagree`, which carries `records`, the accounts of
      the signed records, and `provider`, the account GitHub names, or `null`. `written` is `false` when no
      member was converted. A name whose numbers disagree is answered with 200 too: the others are converted,
      as by the command.
    - 409, with nothing written, when the project is not what the page read: `inka.toml` or the policy file
      has other bytes than the state holds, or a name of the manifest no longer leads where it did. Both
      files are held to the state when the request arrives, and again when the conversion reads them. The
      conversion reads the project and its records through the storage it writes through, and the policy
      file is written under the project's lock only while every file it read — `inka.toml`, the policy file,
      the argument, the records — still holds what it read: a project that changed while GitHub answered,
      as when `inka.toml` came to name another policy file, is answered with 409 too.
    - 422, with nothing written, when the conversion cannot be made: a role that is not declared, a project
      that does not check or names no policy, a state that does not hold the policy file, and a policy file
      that is a link, lies outside the project or is in a `.git` directory. Where the policy file leads is
      looked at when the request arrives, and again once GitHub has answered; the storage then holds the
      file to the project when it replaces it, under the project's lock, as it does each file of
      `POST /api/write`: a link put in the place of the file while GitHub answered, or after that last look
      and before the file is replaced, is not written through. What is left, on either route, is what
      `spec.md`, Writes to a working tree, says of a directory on the way to the file that is swapped for a
      link between a look of the storage at the path and the step that follows it at once: after the last
      look, the rename goes where the link leads; after the look before the staging file is created, the
      new content is written there, and the write is then refused before the rename. Only operations
      relative to an open directory, following no link, would close the two.
    - 502, with nothing written, when GitHub gave no answer to read; 500 when the file could not be written.
      Each answer other than 200 is `{"message": …}`. A 500 that also says `"partial": true` is a write
      that replaced the policy file, failed after that and could not put it back: the file may hold the
      conversion.

  The routes that write sit behind the same checks as a decision: the server's own name, its own page, its
  session token. A read-only server routes none of them.

  They sit behind one check more: the core of the page is of the server's own version. The server writes what
  the page decided and does not make the decision again, so for a page computing with the core of another
  version of inka it would append a record decided under the rules that core knows, not under its own. A
  request to `POST /api/write`, `POST /api/sign` or `POST /api/accounts` therefore states, in the header
  `X-Inka-Core`, the version of inka the core that computed is built from, as the core says it. The server
  compares it with its own version: the two as texts, whole, a pre-release tag included, as
  `[project] inka-version` is compared with the inka that runs (`spec.md`, The version). It holds no table of
  which rule came with which version, and an older core and a newer one are refused alike. A request that
  states another version, or none, as a bundle from before this check does, is answered with 403, and nothing
  is written or signed:
  `{"refused": "core_version", "message": …, "core": "0.0.12", "server": "0.0.13"}`, where `core` is what the
  request stated, `null` when it stated none. The message is
  `` this page computes with the core of inka 0.0.12, and this server is inka 0.0.13: a recording server
  writes only what a page computing with the core of its own version decided; nothing was written. Load the
  page again from this server, or record with inka 0.0.12 ``, or, for a request that states none,
  `` this page does not say which version of inka its core is of, and this server is inka 0.0.13: … nothing
  was written. Load the page again from this server ``. The answer is not a 409: the project did not change,
  and reading it again would change nothing. The conversion of `POST /api/accounts` is the server's own
  computation and is held to the check all the same, since the page that asks for it showed the policy with
  its core. The check comes after those of the name, the page and the token, so that only a page of this
  server is told which inka it is.

  Reading is not held to the version: `GET /api/files` and `GET /api/session` answer a page of any core. The
  session says which inka serves, `{"reviewer": …, "inka_version": "0.0.13"}`, so that a page can tell before
  its first write that it records nothing (see [Recording a decision](#recording-a-decision)).
- The data the core hands the TypeScript code has one definition, in Rust. The TypeScript types are generated
  from it; the bundle holds no hand-written copy that could drift.
- Nothing keeps state of its own about the argument. Every page is derived from the project's files as they are
  when it is made, so the page and the command line never disagree about what the project says. What the
  browser remembers is what the viewer had open (see [What the browser remembers](#what-the-browser-remembers)),
  and it decides nothing. A project that fails `check` is
  shown as its diagnostics, never as a partial argument.
- Text that comes from the argument, a comment or a record is never run as script and never loads an outside
  resource. The page may hold a token that can write to the repository and a key that signs, and that text was
  not written by the reviewer.
- The Web UI changes four things and no others. It appends records
  (see [Recording a decision](#recording-a-decision)), it adds a defeater to the argument: one new block and
  one entry in a `defeaters:` list (see [Raising a defeater](#raising-a-defeater)), with a record on a
  part of the policy, it stores the version of the policy in the file beside the records, where it is not
  stored yet, and, when the reviewer asks for it, it rewrites the names in the roles of the policy file as
  accounts, as `inka policy accounts` does (see [The policy page](#the-policy-page)). Nothing in it edits text
  that is already in the argument, the values, the evidence, a stored version, or an existing record.
- The argument is a DAG. Every node appears exactly once in the graph; a node with multiple parents is shown
  through edges, never by duplication.
- Rendering is deterministic: identity and ordering derive from the view's sorted block-ID order and from the
  queue's order, so the same repository content always renders the same pages.
- Implementation: the renderer is a single TypeScript bundle (`web/`, the one source of these
  invariants) with the Wasm core, served by `inka serve` (Rust) or by the inka project for opening directly.
  The graph library is vendored into the bundle, not part of inka.

## The local view

The local view is the unit both surfaces present a node in. It is what an acceptance binds to
(`concept.md` core idea 2), so it is what a reviewer reads.

- A node's local view shows, in this order: the comment on the block, the description, the evidence reference,
  the descriptions of the direct supporters and then of the direct defeaters — each with the comment on its
  entry — and the deadline annotations, each property with the comment attached to it. This is the content and
  the order `inka review` prints.
- A `test` bind whose evidence is imported shows the contract body of the test under its reference, in full and
  verbatim as source: its line breaks and indentation are kept, and nothing of it is folded away behind a click.
  An acceptance binds to the body through the interface hash (`test-evidence.md`), so a reviewer reads it like
  the description. A bind whose evidence is not there has no body to show, and says why instead.
- A node that refers to terms, figures or tables shows them after the deadline annotations, under `items:`:
  every item its description refers to and every item reached through the body of another, each once, in the
  order the view hash numbers them (`spec.md`, Hashing). An item is shown with the comment on it, then its
  kind, its display name and its id, then the image and the path of the file of a figure, and then its body,
  rendered as a description is: Markdown for a term and a table, the caption for a figure. A table
  written in a body is drawn as a table, as one written in a description is ([Contract text](#contract-text)),
  and reads as written in the source view.
  `inka review` prints the same items in the same order, each with its body under its heading and, for a figure, the
  file, its type and its digest under the body, where the page has the image above it (`cli.md`). All of it is on
  screen, and nothing of it is folded away behind a click: an item is contract content of the node. The items a listed
  node refers to are not part of this local view and are not shown in it.
- The description under judgement is visually set apart from the descriptions of the listed nodes around it,
  and the defeaters are set apart from the supporters: which way a listed node points is never left to its
  wording.
- Nothing deeper is shown, and nothing is expanded in place: a listed node appears as its description only.
  Reading below it means navigating to that node's own local view.
- Each listed node also says where it stands: its [status](#node-status), and what the status needs said beyond
  its name — every reason a blamed node fails on, or how many blamed nodes lie below a node that is not
  established only because of them. The queue offers a node whatever state the nodes it lists are in, and a
  blocked node is never offered at all, so without this a reviewer could not tell why a node turned up before
  the claims under it. `inka review` writes the same in the listed node's frame. The status is not contract
  content — no acceptance binds to it — and it is set apart from the description.
- A listed structure that is on hold says who holds it and not why. The comment on such a hold argues about how
  the structure is built from the nodes it lists, which the parent's local view does not show; quoted there it
  would read as a remark on the parent's content. It is read in the structure's own local view.
- The holds in force on the node itself are shown with the local view and apart from it: who placed each one,
  its comment, and the text as it was when the hold was placed — for a bind whose evidence was not there then,
  with the reference it was hashed with, said to be without its evidence. A hold whose own node is gone, and
  that is now in force here, says which node it was placed on. A hold the `hold` rules of the node leave out is
  shown too, marked as `inka eval` marks it, and is not counted among the holds that keep a judgement waiting;
  a hold whose releases do not meet a `release` rule says which rule. Holds are not contract content.
- The records the filters of the policy leave out on the node, and the releases left out of a hold in force on
  it, are listed after the contract content and apart from it, under `records left out by the policy: N`, each
  in the words of `inka eval --verbose` (`cli.md`, Records left out by the policy): `` accept by ? bob in inka
  review on cell: left out by the rule `accept fiat *` of the policy: not frontend(browser), signed ``. Nothing
  is shown when there is none. An acceptance its reviewer's own `until` leaves out is listed there in the same
  way: `` accept by ? bob in inka serve on cell: left out by its own until:M1: the current phase `M2` is
  past it ``. A release left out of a hold that is in force on no node is in no node's local
  view: it is said under that hold where the page lists the holds that fail the overall result. A release left
  out of a hold in force on a node is listed in that node's local view, also when the hold fails the overall
  result through a lost branch.
- A node the reviewer accepted in an earlier version shows what has changed since the text they accepted.
- Everything that enters the view hash is on screen without a hover, a click or a scroll inside a nested box:
  no contract content is reachable only through an interaction. The one exception is the exact spacing of a
  description — the whitespace and line breaks that rendering it as Markdown folds — which is read in the
  description's source (see [Contract text](#contract-text)).
- The header names the target (`<mode>:<id>`), its side — pro or con, or no side for a node no objective
  reaches — and its [status](#node-status), and, for a queued target, its review state. A bind whose evidence
  is not there says so in its header, Evidence not there, and why under it, in the words `inka review` gives
  a blocked reason.
- The side of the node under judgement cannot be missed: besides the word in the header, the local view of a
  con-side node has a different background from that of a pro-side node; each side has a background of its
  own. What Accept, Mark resolved and a
  hold mean depends on the side, so a reviewer must not have to work it out. The word carries it; the colour
  repeats it and never carries it alone. `inka review` does the same on the command line: the side is printed in
  the header, and coloured when the output is coloured.

## Node status

- Every node carries the verdict `inka eval` gives it. A pro-side node is Established or Not established. A
  con-side node is Defeater standing or Defeater resolved: whether it still stops the node it hangs from.
- A node that is not established is one of two things, and the two are told apart: *blamed* — it fails through a
  cause of its own, named as `inka eval` names it (no acceptance, Changed since accepted, On hold, Defeater
  standing, `until:` expired, evidence missing, no evidence imported, evidence failed) — or unestablished only because something
  below it is.
- A hold whose own node is gone is named Hold without a target, wherever it is listed.
- A hold fails the overall result when it is in force on no node, or when one of its branches was lost: the
  node that listed the held node is gone and nothing recorded above it survives (`spec.md`, Evaluation
  semantics). Every node still carries its status, but the argument is not shown as established, and the page
  says which holds are the cause and, for a lost branch, which node it ended at. Such a hold stays listed until
  it is released or reattached, also after a reviewer has abstained on it.
- This status is what is shown wherever a node is named with a state: a card, a local view's header, a listed
  node in the local view of the node that lists it, a sidebar entry, a hover preview. It is always spelled out;
  colour repeats it and never carries it alone. A node that fails on several causes of its own names every state
  that applies, in the order On hold, Changed since accepted, Not established; a defeater that stands is named
  so first.
- The count `inka eval` prints — established nodes out of all nodes — is always visible. Beside it, where the
  page says that the argument does not pass for a hold, it says how many records the filters of the policy
  leave out, as `inka eval` counts them: `established 4/5 · records left out by the policy: 2`. Nothing is
  said when there is none.
- While the policy in the file is not formal, the count is followed by `· the policy is not accepted`, and a
  notice at the top of every surface gives the report of `inka eval` in its words (`cli.md`, A policy
  that is not accepted): the version, the parts whose acceptances are missing to replace each version its
  acceptances name, the holds that keep out a version so named that is not formal, on its own parts or through a
  version it rests on, and the holds on its parts.
- The review queue's states (not accepted, changed since accepted, accepted by others, on hold, blocked) are the
  same validity function read from the reviewer's side, so a node's status and its place in the queue never
  disagree.

## Contract text

- A description is rendered as CommonMark. Comments, ids and evidence targets are plain text.
- A table written in the syntax of GitHub Flavored Markdown is drawn as a table, wherever Markdown is drawn:
  in a description, in the body of an item, in a preview, on a card and in the texts a review shows. Its
  columns are aligned as the delimiter row says. A cell is drawn as any other text is: Markdown in it is read,
  a reference to an item is its link, a character that is not drawn as written is its stand-in, and raw HTML
  is text. A display name is put back into its cell after the table is read, so a `|` in a display name is
  text of that cell and makes no column. No cell that is written is left out: a row that
  writes more cells than the head is drawn with all of them, and the head and every shorter row are filled
  with empty cells to the width of the widest row. A table wider than the text around it scrolls sideways in
  a box of its own, which takes the keyboard, and widens nothing; this is the one place where a description
  scrolls, and the source view shows the rows as written. No other extension of that dialect is read: a bare
  URL is not made a link, which the text would not show as one, and `~~text~~`, `- [ ]` and a footnote are
  the text they are.
- Rendering never hides or alters contract content. Raw HTML in a description is shown as text, not
  interpreted. No remote resource is loaded: an image is shown as its alternative text and destination, and a
  link shows where it leads.
- A reference to a term, a figure or a table (`spec.md`, Terms, figures and tables) is rendered as its display
  name, linked to the item; pointing at it previews the item. The local view of a target shows the items it refers
  to, and a page lists every item with the nodes that refer to it.
  - The core hands a description, and the body of an item, to the page cut into pieces: runs of text, and the
    display name of each reference with the id of its item. The pass that expands the references notes where
    each stands, and the places are followed through the normalization, so no display name is ever looked
    for in the text. The pieces joined are the text the hash is computed from, byte for byte, and the page
    draws them only when they are: otherwise it draws the text without links.
  - Only the places that carry the notation are links. The display name is shown as the text it is: Markdown
    and HTML in a display name are not interpreted. Inside the text of a Markdown link a reference is the
    display name and no link of its own, and so it is in a destination, in a title, in the alternative text
    of an image and in raw HTML shown as text. A reference with a combining mark written right
    after it — or any character that may join the one before it when the text is composed — has no place of
    its own in the hashed text, whether or not the two compose, and is text.
  - The link leads to the item where it is shown in full: on the local view being read when the item is among
    its items, and otherwise on the page of the items, at `#/items/<id>`. A reference in the description of
    a listed node leads to that page unless the node being read reaches the item too.
  - The preview opens on hovering the link and on reaching it with the keyboard. It shows the kind, the
    display name, the id, the comment and the body of the item, and for a figure where its image is shown;
    it holds no link, no control and no image, and nothing is readable only through it. In it a reference
    is its display name as text, and a Markdown link is its text, its title and its destination, none of
    them followed. The preview of a node and a card of the graph draw a reference as its display name as
    text too: the local view of the node is where it is a link.
  - The page of the items is in the bar at the top when the argument defines an item. It lists every item in
    id order, also one that nothing refers to, each in full as a local view shows it, with its tags. Under
    each it names the nodes whose description refers to the item and, apart from them, the nodes that reach
    it only through the body of another item; each node is a link to its local view on the review surface.
    The list can be narrowed to the terms, the figures or the tables. Nothing is decided on this page, and
    an image shown there stands for no acceptance: a target is accepted on its own local view.
  - The stored view of a hold shows the items it holds — kind, display name, comment, body, and for a figure
    the digest of its image — without links and without an image: a stored view holds neither the ids of
    the items, nor where the references stood, nor the path of a file.
- The image of a figure is a file of the project,
  not a remote resource, and it is fetched by the digest the local view holds: `inka serve` serves the file only
  while its bytes have that digest, and the Web UI opened directly in a browser reads it from the commit the page
  was built from. When the digest no longer matches, the page shows that the image has changed instead of an
  image, and the target cannot be accepted until the page is reloaded. A target that refers to a figure can be
  accepted only once its image is shown: while the image is being fetched the page says so, and when the fetch
  fails it says why and the target cannot be accepted until the page is reloaded. So the image a reviewer sees is
  the one the view they accept holds, and no figure is accepted unseen. It is served with the media type of its
  kind and shown only as an image element, so an SVG can run no script.
  - Under `inka serve` the image element is given the address of the file with the digest
    (`GET /api/files/<path>?sha256=<digest>`). When it shows nothing, the page asks the server once more to
    say why: 409 is an image that has changed, and anything else is said as it was answered. Opened directly
    in a browser, the page holds the bytes of the commit to the digest itself and gives the element an object
    of the media type of the figure; a file the commit does not hold is said to be missing from it.
  - While an image of the target's local view is not on screen, the step of the judgement does not offer
    Accept or Mark resolved and says which image it waits for; a hold and an abstain are still offered. For
    an image that has changed or could not be fetched it offers Reload, which reads the project again.
    An accept or a resolved that waited for the holds on the node (step 5 of
    [The order of one target](#the-order-of-one-target)) is held to the same when it is sent, and so is one
    sent again with the reason the server asked for: it waits for an image that is being fetched, with what
    the reviewer entered kept, and is recorded once the image is on screen; for an image that has changed
    or could not be fetched it is dropped, the page says so, and the target stays on screen. Every decision
    of a target is sent through one place that holds an acceptance to this, so no way of sending one is
    without it.
  - An image on screen stays when the page is read again and the figure still has the same file path, the
    same media type and the same digest; when any of the three changed, the image is fetched afresh. One
    that is not on screen is asked for again each time the page is read again.
- The description's source — the interpolated, normalized text the hash is computed from — is one control away
  from its rendering. Rendering is for reading: every word of the description is on screen in it, but Markdown
  folds whitespace and line breaks, and those are contract content too. The source is where they are inspected,
  and this is the only contract content that takes an interaction to see.
- Text from the argument is never executed or trusted as markup beyond CommonMark and the table syntax.
- A control character other than a tab or a line feed, and a bidirectional embedding, override or isolate
  control, never reaches the page, and none is dropped: each is drawn as its stand-in, its code point as in
  `<U+202E>`, as `inka review` draws it (`spec.md`, Front ends, which lists the characters; the list the page
  uses is generated from the one in the core). Two texts that differ only in such a character therefore read
  differently, as they are accepted differently.
  - A stand-in is an element of its own, with a colour and a frame of its own, read left to right whatever
    the text around it does, and named for assistive technology: `control character U+202E`. Text typed in the
    argument cannot make one: `<U+202E>` written in a description is that text, without the frame.
  - It is drawn wherever text from the argument, the policy, the evidence or a record is shown, on both
    surfaces: a description, a comment, an id, an evidence target, the contract body of a test, the texts of a
    hold and of a defeater, the difference since an acceptance, a card of the graph, a preview.
  - In a rendered description the characters are taken out before the text is parsed as CommonMark and put
    back as stand-ins after, so none is folded as white space, replaced or read as a line ending by the
    parser. The source of the description shows the same stand-in at the same place for each such character
    the description holds. A character reference is another matter: `&#x202E;` in a description is eight
    plain characters of the text that is hashed. The rendering reads it as CommonMark does, as the character
    it names, and draws that as its stand-in; the source shows the reference as it is written, and decodes
    nothing. A link whose destination holds such a character is not a link: the destination is shown, with
    the stand-in, and is not followed.
  - Where no element can be — the accessible name of a region — the stand-in is the bare text `<U+202E>`.
  - A contract body ends a line at CRLF as at a line feed, as its interface hash does; any other carriage
    return is drawn as `<U+000D>`.

## Review surface

- The queue is the one `inka review --list` prints: the same targets, grouped by state — not accepted, changed
  since accepted, accepted by others, on hold, blocked — and ordered from the leaves up within each group.
- The queue is the reviewer's own. Every reviewer is entitled to judge every target, so a target that the
  acceptances of others already establish stays in the queue of a reviewer who has not accepted its current
  content, as accepted by others, and leaves it when they do. A read-only server has no reviewer and lists no
  such target.
- A target whose acceptances do not meet a rule of the policy that applies to it is listed as accepted by others
  too, read-only server included, since it waits for more acceptances. It is offered to every reviewer who has no
  acceptance of its current content that every applying rule keeps, and leaves the queue of one who has. A
  reviewer whose acceptance a filter such as `fresh` leaves out is therefore asked again.
- A target on hold is listed for everyone with what resolves it: an acceptance does not end a hold, a release
  does. It stays in the queue of a reviewer who has neither released nor abstained on each hold in force on it.
- A session walks the targets that can take a decision — not accepted, changed since accepted, accepted by others,
  and those on hold that the reviewer has yet to deal with — one local view at a time, in queue order. Blocked targets are
  listed with what resolves them and offer no decision: every reason a target is blocked for, one to a line, and
  who holds it after the last. That it is on neither side comes first; `inka eval` does not report it, since it
  is not a cause a node fails on. The reasons `inka eval` gives follow, in its order: a deadline that has passed,
  then the evidence. A bind on veriq evidence lists its deadline first too: it takes records, so the deadline
  is what takes them away, and past it a dismissal of the bind no longer counts; `inka eval` gives the two in
  the same order. The page carries the reasons as a list, `reasons`. The evidence blocks no target: a bind
  whose evidence is not there is offered with what it takes (see [Words](#words)), and the page carries why its
  evidence is not there as `without_evidence`.
- A target changed since accepted names who accepted the earlier content; a target accepted by others names
  who accepted the current content; one on hold names who holds it. Each is named as every front end names a
  judgement (`spec.md`, Identity), with the front end it was made in: `? sato on the command line`,
  `✓ Iwata Taro <iwata> in inka serve`.
- Any queued target can also be opened directly; the queue's order is a recommendation, not a gate. Any node a
  record can be made on can be opened too, and one the reviewer has judged offers Change decision.
- Progress — the position in the queue and what remains — is always visible.

### Filters and order

The reviewer can narrow the queue and choose its order, with the same result as `inka review` with `--state`,
`--tag`, `--namespace` and `--order` (`cli.md`, Narrowing by state and namespace, and the order).

- Filters: by review state, by tag (every tag chosen), and by namespace (a namespace and those under it; `::` is
  the root). The states chosen are joined by "or", and so are the namespaces; the tags chosen are joined by
  "and"; different kinds are joined by "and". Orders: from the leaves up (the default),
  from the roots down, by file, and by id.
- The sidebar offers them. The choice is sent with the request for the page, and the core narrows and orders
  the queue and says on the page what was chosen and how large the whole queue is. The front end holds only
  the choice, as it holds the search text; it filters and orders no target itself. The values a control offers
  are the tags and namespaces the page's nodes carry.
- The queue in the sidebar keeps its sections by state, and the order applies within each. The walk takes only
  the narrowed targets, in the chosen order; the progress counts them, and says how many the whole queue holds.
- The filters by tag and by namespace also narrow the list of every node.
- The verdict is not narrowed: the count, the statuses and the holds that fail the overall result are those of
  the whole argument, and while a filter is active the sidebar says so, with the size of the whole queue.
- A hold in the queue whose node is gone is not listed while a filter by state or namespace is active: it has
  neither. The holds that fail the overall result are listed whole, as above.
- A target has one address, and its steps are taken on it. A judgement that waits for the holds on the node is
  kept by the page until it is recorded; leaving the target before then drops it, and the page says so.
- The page is read again after every write and whenever its window comes back into focus. A reading that fails
  leaves the page in hand on screen, says so in one line with why, and the next focus reads it again. When the
  reading before an accept or a resolved fails, nothing is recorded, the page says so, and the judgement is
  offered again.
- A server started without an reviewer shows everything a recording one shows and offers no operation, and
  says in one sentence that it was started without `--as`.
- The defeaters of the source that no hold registers yet are named on the page, with what registers them: a
  review session, when it starts. A session that signs has only the certificate in the core, and its hold is
  judged as the record its key will sign, so it registers a defeater whose `hold` rules keep only signed holds;
  a defeater whose rules would leave the session's hold out stays named here (`spec.md`, Recording).
- So are the places a hold stands on, by its text or by its id after an edit, and does not reach (`spec.md`,
  Recording), a line for each node and text, with what covers them: a review session, or `inka serve` with
  `--as`, when it starts. A line reads `hold <id> does not cover <kind>:<id> under <kind>:<id>`; when the hold
  reaches neither of two nodes that list it,
  they are on the one line, separated by commas: `hold <id> does not cover fiat:twin under structure:a,
  structure:b`. A read-only server shows them and covers nothing.
- A place of holds that stand on a node by its id, whose text is not stored, is one no session can cover
  (`spec.md`, Recording). Its line ends with `(text not stored)`, and the notice says so instead of promising it
  to a session: `No session can cover a place marked “text not stored”: the text its hold was placed on is not in
  the store. Restore that stored view, or release the hold.` It promises a session only for the places one can
  cover.

### Holds that fail the overall result come first

A hold that fails the overall result — in force on no node, or with a lost branch — is not dealt with in any
one target's local view, so a session starts with them: every reading of the page puts those the reviewer
has neither abstained on nor released at the head of the walk, one to a screen. One whose own node is gone is named Hold
without a target; one that is still in force somewhere and lost a branch is named Hold that fails the overall
result. Each is shown with who placed it, its comment and the text as it was, and offers three operations.

- Release hold ends it. Where the releases do not meet a `release` rule of the policy on it, it stays in force:
  the session goes on to the queue, and the reviewer is not asked about that hold again; it stays in the list,
  marked as released by them.
- Reattach hold places it on a node the reviewer chooses, among the nodes of the hold's side: a new hold that
  quotes the old one, and a release of the old one that names the new (`spec.md`, Recording). For a hold with a
  lost branch, the node it is still in force on is among the choices; choosing it keeps the hold where it is
  and records its place afresh. The choice is of the node as it read then: once it reads otherwise, is on the
  other side or is no longer among the choices, the page says so and asks for a choice again. A reattachment
  whose release a `release` rule on the hold would never count is refused by the core, with the rule and why
  (`policy-language.md`, Holds, Who may reattach): the page shows the refusal, and nothing is recorded.
- Abstain leaves it in force. The session goes on to the queue, since the evaluation still runs, and the
  reviewer is not asked about that hold again; it stays in the list.
- A hold asked about here is not asked about again on the node it is still in force on.

### The order of one target

One target is taken in a fixed order, so that the judgement on the node and the handling of each objection are
separate, recorded steps.

1. The local view is shown and the judgement is offered: the operations the table under [Words](#words) gives
   for the node's situation. Any number of defeaters can be added to the node here. Adding one changes the local view,
   so the view is shown again with the new defeater in it and the judgement is offered again: the judgement
   that stands is the one made on the view as it was last shown, and that view's hash is the one it names.
2. The defeaters that were added are recorded. The judgement is recorded if it was a hold or an abstain.
3. Each hold already in force on the node is shown, one at a time, with Release hold, Abstain, and Turn into
   defeater. A hold the reviewer has released, and that stays in force, is not shown again.
4. The choice for each hold is recorded.
5. If the judgement in step 1 was Accept or Mark resolved, it is recorded when every hold has been released;
   otherwise nothing is recorded for it, and the page says so. When step 3 turned a hold into a defeater, the
   local view has changed since the judgement was made, so the view is shown again with the new defeater in it
   and the judgement is offered again first, as in step 1: an accept or a resolved always names the view that
   was on screen when it was given. What is recorded is the judgement chosen then. Accept or Mark resolved is
   recorded under the same condition, that every hold has been released. Place hold records a hold, with its
   comment, and Abstain records an abstain, on the view shown then. The page is read again before an accept
   or a resolved is recorded: one that a hold still keeps out is not sent, and the page says so in the words
   `inka review` prints.

- A hold is shown with the local view as it was stored when it was placed, whole; one placed on the text the
  node has now says so instead of repeating it, and one whose text is not stored says that.
- Skip judgement gives none now and goes on to the holds; Skip target leaves the target as it is.
- A decision given without a reason that the rules refuse only for want of one — the reviewer already has a
  record on the target as it reads, such as the release of a hold placed on its text — shows the refusal and
  asks for the reason, then is sent again with it, as `inka review` does. Nothing is recorded if no reason is
  given.

### Words

The words say what an operation means in the place it is offered.

| Situation | Offered |
| --- | --- |
| A hold that fails the overall result | Release hold, Reattach hold, Abstain |
| A pro-side node | Accept, Place hold, Abstain, Raise defeater |
| A con-side node that lists nothing yet and is not a bind | Place hold, Abstain, Answer defeater |
| A con-side node that lists a node, or is a bind | Mark resolved, Not resolved, Abstain, Answer defeater |
| A pro-side bind whose evidence is not there | Place hold, Abstain, Raise defeater |
| A con-side bind whose evidence is not there | Place hold, Abstain, Dismiss, Answer defeater |
| A hold in force on the node | Release hold, Abstain, Turn into defeater |
| A target the reviewer has judged as it reads | Change decision, and Raise defeater or Answer defeater |

For a bind whose evidence is not there, the row of its side for such a bind takes the place of the row of its
side for any other node; a bind the reviewer has judged as it reads offers Change decision, as any target does.

These are the words of `inka review` (`cli.md`, Words and keys). Which situation a node is in is the core's to
say: the page carries it for every node a record can be made on.

- Mark resolved is not offered on a con-side node that lists nothing and is not a bind: with nothing hung
  from it and no evidence to fail, it cannot be defeated. Otherwise Mark resolved records the judgement. The
  node is defeated when that judgement stands with no hold in force on the node, and one thing it rests on or
  is answered by is settled against it: a ground of it defeated, an answer to it established, or, for a bind,
  its evidence not passing.
- Not resolved records a hold; Mark resolved records a `resolved`; Accept records an `accept`.
- In a project with phases, the step that offers Accept, Mark resolved or Dismiss has one more control under
  the comment, `Until (optional)`: a list of the phases from the current one on, with `no until` first, which
  is chosen until the reviewer chooses another. A phase chosen there goes into the record as its `until`, the
  reviewer's own reservation: past that phase the record no longer counts (`spec.md`, Evaluation semantics).
  It goes with Accept, Mark resolved and Dismiss only: a hold or an abstain recorded from the same step
  carries none. An accept that waits for the holds on the node keeps the phase it was given, and says it:
  `Your accept until M2 is recorded once every hold on the node is released.` What was recorded is said with
  it, `Recorded accept of fiat:leaf until M2.`, and the reviewer's own judgement is shown with it,
  `your judgement: accept until M2`. The phases offered are the core's to say; the page carries them. When
  the page is read again and no longer offers the phase chosen, the choice goes back to `no until`; an accept
  or a resolved that was waiting with that phase is not recorded, which is said, and the judgement is offered
  again. A
  project without phases is offered no such control, and neither is a page computed by a core that knows no
  `until` of a record, which would record the judgement without it.
- A bind whose evidence is not there takes no Accept and no Mark resolved: until the evidence is there, there
  is nothing to agree to. Dismiss, on such a bind of the con side, records a `dismiss` at once, as a hold is
  recorded, and asks for the reason: the counterclaim is set aside because its evidence cannot be gathered.
  It counts as Mark resolved does once no hold is in force on the node, and only until the evidence is
  imported.
- The other operations are named Change decision, Release hold, Raise defeater (write a defeater on this node),
  Answer defeater (hang a defeater from a defeater), Turn into defeater (write a defeater from a hold and
  release the hold) and Reattach hold (place a hold without a target on a chosen node).
- A target the reviewer has already judged offers Change decision, which asks for the reason and appends a
  further record.
- Release hold on a defeater that is not defeated says what the release leads to: the defeater can be removed
  from the argument without leaving a block behind only once every hold on it has been released, and the page
  says how many others remain and whose they are, before the release and after it. Whose they are is worked
  out by the core, which tells people apart as records are and never by display name: the page carries it as
  `holders` on the node and as `remaining_holders` on each hold, and the Web UI only shows it.

## Recording a decision

A decision recorded in the browser is the record `inka review` writes: the same fields, the same file, made by
the same code. Only the `frontend` field tells them apart, and it is there to do so (`spec.md`, Identity).

- **Who records.** Under `inka serve`, the reviewer is fixed when the server starts: the reviewer of the
  certificate on the device, or, with no valid certificate, the name given with `--as`, whose records are
  unsigned. Opened directly in a browser, the reviewer is the account that logged in, and every record is
  signed; a visitor who has not logged in gets a read-only page. The page shows who it records as at all times,
  by display name with the reviewer name beside it, and cannot choose or change it: `Recording as ✓ Iwata Taro
  <iwata>`, or `Recording as ? sato` for a server that records unsigned.
- **Not verified is said.** A judgement from an unsigned record is marked as not verified wherever it is shown,
  and every judgement is shown with the front end it was made in, in the words of `inka review`:
  `on hold by ? sato on the command line, placed on fiat:leaf: …`. The page carries who made each judgement as
  an object, `{"reviewer", "display_name", "frontend"}` (`spec.md`, Identity), and the Web UI words it. How many
  records the rules of the policy leave out is shown, and each is listed with the reason when asked. Until a
  record is signed, every judgement is marked as not verified.
- **Loopback only.** An `inka serve` that records listens on a loopback address; asking for recording on any
  other address is refused at startup. Review over a network is what opening directly in a browser is for.
- **Own pages only.** Under `inka serve`, a decision is accepted only from a page this server served for this
  run — another site open in the same browser cannot cause a record to be written.
- **The server's own core only.** Under `inka serve`, a decision is written only from a page that computes
  with the core of the server's version (see [Foundation](#foundation)). The bundle built into `inka` carries
  that core, so the page a server serves by itself is always such a page. A bundle served with
  `--assets <DIR>` carries whatever core it was built with. When a page opens on a server that records, it
  compares the version of its core with the `inka_version` of `GET /api/session`; when they differ, or the
  server states none, the page is read-only. It shows the argument as on a server that records as nobody,
  starts no session, offers no decision, and says above the surfaces
  `` Nothing is recorded from this page: this page computes with the core of inka 0.0.12, and the server is
  inka 0.0.13: a recording server writes only what a page computing with the core of its own version decided.
  Load the page again from the server, or record with inka 0.0.12. `` A core that could not be loaded has no
  version to compare: the page then records nothing for the moment and claims no difference, and it compares
  again with each page read, without asking the server a second time, until the core loads. The server's
  refusal enforces this, not the page's comparison. A write the server refuses for the core all the same is
  shown with the server's sentence where a decision that failed is shown; the page then sends no further
  request that writes or signs, and does not read the project again to try once more.
- **The hash on screen.** A decision names the view hash of the local view that was displayed. It is recorded
  only if that is still the target's current hash; otherwise nothing is written and the page shows the current
  content. An edit made while the page is open can never be accepted unseen. The check and the write are one
  atomic operation: the write request carries the state that the view was computed from, and the storage
  implementation — the `inka serve` server for the working tree, the one that calls the GitHub API for a
  branch — writes only if that state is unchanged. An edit that lands between the page's check and the write
  is therefore detected as well.
- **The whole local view.** A judgement is offered only on a local view shown in full, for a target that can
  take a decision: the one on the review surface, or the one beside the graph (see
  [Deciding from the graph](#deciding-from-the-graph)). No control anywhere else — a graph card, a list entry, a
  hover — records anything.
- **The same rules.** What may be recorded is decided by the rules of `spec.md` (Recording), through the
  function the command line uses. A decision they refuse writes nothing, and the page says what is missing.
- **A reason where one is required.** A hold, a release, and a change of a decision already recorded each
  require a comment; a first accept or abstain may carry one.
- **Append-only.** One decision appends one record. No retraction, edit or deletion of a record is offered:
  changing a decision appends a further record, and a hold ends by a release, not by removing it.

## Raising a defeater

Raise defeater, Answer defeater and Turn into defeater write to the argument, under the same conditions as a
decision: the same reviewer, and a current view of the block being written next to.

- The new defeater is written directly after the block it argues against, and its id is added to that block's
  `defeaters:`. Nothing else in the source changes, and the result is in the canonical layout.
- The reviewer's hold on the new defeater is recorded in the same step, with the comment `raised in review`.
- Turn into defeater writes the defeater from a hold and releases that hold in the same step; the release's
  comment names the defeater.
- The write is what `inka review` makes: the same block, the same records, by the same code path.
- The page asks what `inka review` asks: the id of the new block, its text, and the phase of its `until:`,
  chosen among the phases the page carries for it — those from the current one on whose names an `until:` can
  be written with — or none. The block is a `fiat`. The text is shown beside the form as the local view will
  render it: a text with `{$` or `{@` in it is read by the core, which puts in the values of the project and the
  display names of its items as it will in the block, and says of a name the project does not define what
  `inka check` says, with the text as it is typed under it; any other text is shown as it is typed, as is a text
  with `{$` or `{@` until the core has answered.
- Turn into defeater starts from the comment of the hold as the text, unless the comment has `{$` or `{@` in it:
  the page then says so and the text is typed. The check is conservative: the text of a block reads `{$name}` as
  the name of a value and `{@id}` as a reference to an item, and other text with `{$` or `{@`, such as `{$}`, as
  it is, but any comment with `{$` or `{@` is left out.
  Which comment can be the text, and why one cannot, is the core's to say, for the terminal and the page alike.
- A defeater the rules refuse — an id that is taken, say — writes nothing; the page says why, keeps what was
  typed, and reads the project again, saying so when the block now reads differently. The text may have blank
  lines; only its ends are trimmed. A defeater written is not put next into the walk.
- A write that fails part-way, and is not all put back, says what it left and what to do, with the commands
  of `inka review` for the project and the reviewer: the core words it once, and the terminal and the page show
  it alike.
- Once one is written, the page is read again, and nothing is offered until the page with the defeater has
  arrived. A reading that fails is said as any failed reading is, and in the steps too: the defeater was
  written, but the project could not be read again, which is done when the window comes back. The local view
  is then shown
  with it, and the judgement is offered again on that view: one given before, from step 1 or before a hold was
  turned into a defeater, is not recorded.
- While the node takes no record as the project reads now, the form says so, offers no Write defeater, and
  keeps what was typed. While the form is open, a hold that goes meanwhile moves the steps nowhere: they go on
  once the form is closed.
- The answer to the write names the defeater written and the records, as it names the records of every
  decision.

## The policy page

The parts of a policy are reviewed apart from the argument (`policy-language.md`, Reviewing the policy, Where):
on a page of its own, at the route `#/policy`. It shows what `inka review --policy` shows (`cli.md`, Reviewing
the policy), in the same words, and writes the records it writes.

- **Reached from the top of the page, where there is a policy.** The page of the argument carries the hash of
  the version of the policy in the file as `policy_version`; while it does, the bar at the top of the page names
  this page, Policy, beside Review and Graph. A project that names no policy
  has no such entry, and the route says in the words of the core that the project has no policy.
- **Computed by the core.** The page is computed in the browser from the files the page on screen was computed
  from, by the functions `inka review --policy` prints from: what the store says of the version replaced, and
  the review of the parts against a version. The TypeScript code holds one thing, the version the reviewer
  stated as replaced, and sends it to the core; it does not compare versions, parts or records itself.
- **The version replaced comes first.** The first line says it as the list of `inka review --policy` does:
  `the policy in the file, version sha256:…, replaces version sha256:…`, or `… replaces no version: a first
  version`, or `… replaces no version: a restart`.
  - Where the records put one version forward (`policy-language.md`, Settling the replaced version), the parts
    are shown against it, and the page offers Confirm and Change. Nothing is recorded on a part, and no
    operation is offered, until the reviewer has confirmed it or stated another.
  - Change lists the choices: each formal version that has not been replaced, then no version — a first version,
    or a restart, which is said to fail the check against the history — then any other version by its hash.
    A version stated that is not formal is refused in the sentence of the core, and the choice is asked for
    again.
  - Where the records put none forward, as after a merge of two branches that each replaced the same version,
    the page says `the records do not say which version this change replaces`, shows the choices at once, and
    shows no part until one is stated.
  - What is stated holds for the version of the policy it was stated for, while the page is open. It is not
    kept in the browser's storage: a page opened again asks again.
- **Only the parts that changed.** `parts that changed: N`, then each part in the order of the terminal, with
  its place, its name, `added` or `changed`, and `acceptances missing` or `no acceptance missing`; under it
  what is missing, in the words of `inka eval`; `your last judgement on it:` with the reviewer's own accept,
  hold or abstain; and the difference of the canonical forms, line by line.
- **Who each account of a role is.** Under the difference of a role, one line for each member written as
  `id(<provider>:<number>)` says who the account is, in the words of the terminal (`cli.md`, Who each account
  is): the names the signed records carry for it, as in `` id(github:583231): `alice`, from a signed record ``.
  A comment beside the member that gives another name is marked with the word `MISMATCH` in bold, in text and
  not by colour: `` id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob` ``. The
  page reads the records only and asks no provider here, so an account no record is signed by reads
  `` nothing is known of this account: no record is signed by it; `inka review --policy --online` asks GitHub ``.
- **What a rule changes opens like a drop-down.** For a rule, the line
  `selects 3 nodes; the requirement of 1 changes` is the summary of a disclosure. Opened, it lists each node
  whose requirement changes: its id, its mode and the opening of its description, then what was asked of it
  before and what is asked after, one rule to a line with its heading, its `require` and its filters, and
  `the built-in requirement` where no rule applies. A rule with the filter `fresh` ends with the phase whose
  records it keeps, as in the terminal: `(fresh: of phase cdr)`. A rule that changes the requirement of no node has nothing
  to open and is one line. A removed rule is named and shown with the `list`, and a rule whose text is the
  same with `current` or `phases`, as in the terminal. A rule on the parts of the policy says the parts of its
  own version it selects instead.
- **The holds in force on parts** come last, each in the words of `inka eval` with its identifier, and one the
  reviewer has abstained on says so.
- **The operations.** On a part: Accept, Place hold, which must say why, and Abstain. On a hold in force:
  Release hold, which must say why, and Abstain. Each is one record, made by the core through the function
  `inka review --policy` records through, with the `frontend` value of the page's records on nodes, and names
  the version stated as replaced. Each is offered to a session that records unsigned and to one that signs
  alike. The answer says what was recorded as the terminal does:
  `Recorded accept of role:lead, replacing version sha256:….` A further record of the reviewer on the same
  part must say why: the refusal of the core is shown by the part, and the same operation is taken once a
  comment is given. The comment of one record is not offered for the next. An Accept of `current` under a
  version whose rule asks `eval-clean` is refused while the evaluation fails, in the sentence of the core,
  which says what is not established (`cli.md`, One decision on a part): nothing is written.
- **What is written.** The record, appended to the reviewer's file, and the canonical text of the version in
  the file under `records/policies/`, unless it is stored already, in the one conditional write of a decision
  (see [Foundation](#foundation)). A request names the version of the policy that was on screen, and the core
  records nothing when the file holds another: the page then reads the project again. A decision is made on
  the project the review on screen was computed from: while the review is computed again for a page read
  since, the one on screen stays and offers no operation.
- **A record left without its version is not repaired here.** A write that failed part-way and could not be
  undone can leave a record on a part without the stored version. `inka review --policy` with the same
  decision stores the version and answers that the record is there already. The page does not: the same
  decision is refused as the record that is there, and nothing is written. This is kept as a known limit
  (`policy-language.md`, Reviewing the policy, Known limits): the server takes no stored version without a
  record on a part appended in the same write, and gets no way to store one alone.
- **A formal policy.** When the version in the file is formal the page says
  `the policy is accepted: version sha256:… is formal` and `no part of the policy has changed`, asks for no
  version, and lists the holds in force, which take their release and their abstain; such a record names that
  version itself.
- **Converting names to accounts.** Under a server that records, the last section of the page, Names and
  accounts, offers the conversion of `inka policy accounts` (`cli.md`, Converting names to accounts), and
  writes the file the command writes.
  - The core lists the roles that name a member by name, in the order of the file. Each is a checkbox, ticked
    at first; with none there is nothing to convert, and the page says so and shows no button.
  - A second checkbox, off at first, asks GitHub:
    `Ask GitHub for the account of each name: this sends the login names in the roles chosen to GitHub`.
    Without it the network is not used, as for the command without `--online`.
  - Convert names to accounts sends the roles ticked, whether GitHub is asked, and the state of the snapshot
    the policy on screen was computed from, to `POST /api/accounts` (see [Foundation](#foundation)). The
    server converts and writes; the page computes nothing of it.
  - The answer is said in the words of the terminal, one line for each member named by name, then
    `` wrote `project.inkapolicy`: 2 converted, 4 left ``, or
    `` nothing was converted: `project.inkapolicy` is not written ``. One line differs from the terminal's:
    where it says `` `--online` asks GitHub ``, the page says `ticking the box asks GitHub`.
  - A name whose numbers disagree is left, with every number, and the words `the numbers disagree` of its
    line are in bold, in text and not by colour:
    `` role `lead`: `frank` is left: the numbers disagree: the signed records name `id(github:7)`, and GitHub
    names `id(github:9)` ``.
    Under the lines, an alert names it as the `error:` line of the command does:
    `` the numbers disagree for `frank`: a name that passed to another account is not converted ``. The other
    names are converted all the same.
  - No record is written. After a conversion that wrote the file, the page says
    `` the version in the file is not formal until `role:lead` is accepted again: on this page, or with
    `inka review --policy` ``
    and reads the project again, so the roles converted show among the parts that changed, to be accepted.
  - A project that changed since the page read it is not converted: the page says so and reads the project
    again. Any other refusal, and a GitHub that gave no answer to read, is said with the reason of the server,
    after `Nothing was converted:`; nothing was written. A write that failed part-way is not said so, nor
    is a request whose answer was lost or does not say what was converted, since the file may be written: the
    page says `The conversion did not end:` with the reason, then
    `The policy file may have been changed. What it holds now is on screen: look at it before converting
    again.`, and reads the project again.
  - The conversion writes no record, so a session that signs is offered it too.
- **A session that signs.** Under `inka serve` on a device with a valid certificate, a record on a part goes
  the way a record on a node goes (see [Foundation](#foundation)), for every label: an accept, a hold and an
  abstain on a part, a release of a hold and an abstain on a hold.
  - The core of the page holds the certificate alone. It drafts the record with the `key_id` and the `cert`
    of the certificate and `-` in place of the signature, and hands it back with the version of the policy
    to store. The identifier of the draft is already that of the signed record, so the answer names the
    record, and a release names its hold, before anything is signed.
  - The page sends the draft to `POST /api/sign`. The server signs it with the key on the device, holding it
    to the session and to its form and to nothing of the policy.
  - The page sends the signed record and the version to `POST /api/write`, in the one conditional write of a
    record on a part, under the rules of that write unchanged: the version is the canonical form of the
    policy the server reads, it is written before the record, and a version file that appeared after the
    snapshot makes the write a change. The server verifies the record under the certificate of the device
    before it writes it.
  - A draft is never written. The rule that a certificate alone signs no record on a part
    (`spec.md`, Front ends) is this: the draft is held in the page until the key has signed it, and the
    write of a server that signs refuses a line that does not verify.
  - The record counts as any signed record: a rule that keeps only signed records, `only: signed`, keeps it
    once it is written. The rules are not asked about the draft: a record on a part is recorded whether or
    not it will count (`cli.md`, One decision on a part), and the page reads the project again after the
    write.
  - When the signing is refused, nothing was written, and the page says
    `Nothing was recorded:` with the reason of the server: a record stamped at the expiry of the certificate
    or after it, `the signed record does not verify: …`; a server that was started again, whose token the
    page does not hold, `the server answered 403 to the signing`; a server that is gone,
    `could not reach the server: …`. The signing writes nothing, so a signing whose answer was lost
    recorded nothing either. The operation stays offered. The core in the page holds the certificate to the
    instant it stamps the record with, by the clock of the browser: at the expiry or after it, it drafts
    nothing and nothing is sent, `the certificate does not hold: …`.
  - When the write was sent and no answer says what became of it — the request went out and no answer came,
    or the answer is a 200 that does not read `{"outcome": "written"}` — the signed record and the version
    may be in the project, and the record may count. The page does not say that nothing was recorded. It
    says `The write did not end:` with the reason, then
    `It is not known whether the record was written. Read the project again, and look at what it holds,
    before deciding again.`, and reads the project again, as after a conversion that did not end. A write
    the server marks as failed part-way is said the same way, with what the server says it may have left.
    The same holds for a record on a part of a session that records unsigned. A decision on a node whose
    write got no such answer is said in the same words; the page of the argument is read again when its
    window comes back into focus, and not at once.
  - When the write is answered with 409, the signed record is not written and is dropped: the page says that
    the project has changed and reads it again, as for a record on a node. A decision taken again is
    drafted and signed again.
  - Both requests state the version of inka of the core in `X-Inka-Core`, as every request that writes or
    signs does.
- **Read-only.** A server started without a reviewer shows everything above and offers no operation, and says
  so. The version to compare against can still be chosen, since that writes nothing. It does not offer the
  conversion of names to accounts, which writes the policy file, and has no route for it.
- **Opened directly in a browser.** The page is shown and records nothing on a part, and says so: the work
  held in the browser holds judgements on nodes only, and the key a browser keeps signs a record on a node
  and no record on a part (`spec.md`, Front ends). The conversion of names to accounts is not offered
  there yet: it is the server that writes the policy file, and the application opened directly has none
  (#469). A project computed with the core of a version of inka from before this page has no entry for it.

## Opened directly in a browser

The Web UI opened directly in a browser does what `inka serve` does with a branch on GitHub in place of the
working tree. It needs neither git nor inka on the device, and it assumes a repository on GitHub and a login
with GitHub.

- **Login.** The user authorizes the app on GitHub's page and returns to the page they came from; GitHub sends
  the code only to the callback registered for the GitHub App, which is under the application's origin. GitHub's
  login endpoints accept no call from a page, so the issuer of certificates, at its own origin, carries the
  exchange: it holds the app's secret, and lets pages of the application's origin, and of no other, read its
  answers (`issuer.md`, Login from the browser). It stores and logs no token, name, address or content of an
  argument — only what the issuer keeps (`spec.md`, Identity).
- **One token across tabs.** Tabs of the origin share the token, and one tab at a time renews it. A request the
  token is refused for is retried once with the latest token.
- **Where it is served, and how it logs in.** The application is the bundle `inka serve` serves, built with an
  absolute base (`npm run build:app`) and served from `app/public` at `https://app.inka-project.org`, its own
  origin ([Deploying and operating the application](#deploying-and-operating-the-application)), under a content
  security policy that lets it talk to that origin, to GitHub's API and to the issuer
  only. It knows it is the application opened directly by the `app-config.json` served beside it (the issuer, the
  review app's client id, the origin), which `inka serve` does not serve. The build puts that file and
  `_headers`, which carries the policy, beside the bundle, and fails without either, so what is served from
  `app/public` is whole. It logs in with inka's review app, a GitHub App the owner of a project installs on its
  repository, by a redirect with PKCE: the code and, every 8 hours, the refresh token are exchanged through the
  issuer.
- **A key in the browser.** At a login the browser makes an ed25519 key with WebCrypto, whose private half
  cannot be read out, and the issuer certifies it for the GitHub account, as for `inka auth`. The key signs raw
  bytes, and the core builds what it signs and wraps the signature (`spec.md`, One core), so its records are those
  a device's key signs. The certificate is renewed when a page opens with fewer than 7 days of it left, while the
  login is fewer than 90 days old. Once the login is 90 days old or more, it is not renewed: it is used to its
  end, and the user logs in again once it has ended. Every record the application writes is signed, with the
  front end `in the browser`.
- **Read-only until logged in, and a way out.** A visitor who has not logged in gets a read-only page. Logging out
  deletes the login and what is held from the browser; on a device that is not the user's, the key is stopped at
  the issuer first (`issuer.md`, Stopping a key). How the browser holds the login, and what holds of it whatever
  its tabs do, is under [The login in the browser](#the-login-in-the-browser).
- **Read live.** The page reads the repository and branch named in the URL as they are when it is opened, from
  the API, with the user's own token, or without one for a visitor, who can read public repositories. The content
  of the argument is sent neither to where the application is served from nor to the login function.
- **The URL names the branch as GitHub's does.** `https://app.inka-project.org/<owner>/<repo>/tree/<branch>` opens a
  branch, with the project's directory after it when the project is not at the root of the repository, and
  `…/<owner>/<repo>/pull/<number>` opens the branch of a pull request; so a link to a branch on GitHub becomes one
  to its review by changing the host. A branch name may hold `/`: the longest branch the path begins with is the
  branch, and what follows it is the directory. A pull request from a fork is read at its head commit in the
  repository it is made to.
- **One commit, the files the core reads.** A reading is of one commit, the tip of the branch: its tree is listed
  once, and the files the core computes with are fetched blob by blob — the same files `GET /api/files` hands a page
  for a checkout of that commit, chosen by the core from the listing and `inka.toml`, and then the images the
  core finds the figures of the fetched argument files to name. A link in the tree is not
  followed, so a name of the manifest whose `..` comes after a link, or after a name that is not there, is refused
  and is to be named without `..`, as for a checkout. The tip is the state of the reading. Once the page drops a
  reading, it asks GitHub nothing more for it. What the page remembers of a project is kept per pull request, or
  per branch and directory. A tip read once is not fetched again: each later reading asks for
  the branch, and reads the files again only when it has moved. A repository that cannot be read, a branch or
  pull request that is not in the repository, a directory without `inka.toml`, a tree too large for GitHub to list
  at once, and GitHub's limit on requests are each said as such, in place of the page. GitHub answers alike for a
  repository that is not there and for one the request cannot read, so the page says both, with what makes a
  private repository readable: to a visitor, a login; to someone logged in, an account that can read it and the
  review app installed on it. When GitHub answers that something is not found, the page asks for the repository
  itself, to say which of the two is missing.
- **The core of the version the project names.** A project that names a version of inka in `[project] inka-version`
  is computed with the core of that version, as that inka computes it (`spec.md`, The version). Every release
  attaches its core built as Wasm, `inka-core-<version>.tar.gz`, and the deploy of the application puts the core of
  every released version at `https://app.inka-project.org/core/<version>/`, checked against the release's
  `SHA256SUMS`; a release's core never changes once it is served. The page loads it from there, from its own
  origin. When no core of the version is served and the bundle's own core is of it, the bundle's is used; otherwise
  the page says that the core of that version is not served, and computes nothing. A project that names no version
  is computed with the bundle's core. Releases made before the core was a release asset have none. This is the
  application opened directly, which writes through no `inka serve`. Under `inka serve` the page computes with
  the core of its bundle and loads no other: the server stops on a project that names another version than its
  own, and writes only for a page whose core is of its version (see [Foundation](#foundation)).
- **The record lines checked against the parent commits.** Each new tip is checked as `inka eval` checks a checkout
  (`cli.md`, Records against the history): the record lines and stored views each parent commit of the tip holds
  must be in the tip, and what the tip holds must be in what the page computes with. The core makes the check, on
  the store of records of the tip and of each parent read from GitHub; a blob read once is not read again. What is
  missing is said above the page in the words of `inka eval`, and the page is shown all the same, as `inka serve`
  shows a working tree whatever its history holds. A parent that cannot be read is said too. The check is of the
  records alone: the record files and the stored views, with a symbolic link a commit holds where one of
  them or one of their directories goes. The versions of the policy are not
  checked here, and the page says nothing of them: what it lists as missing is missing records and nothing
  else. That check takes the manifest and the policy file of each commit, and the page hands the core only
  what the commits hold under the store of records. What a commit holds under `records/policies/` is not
  looked at either, a symbolic link there included: whether a commit keeps stored versions is what its own
  manifest says, and the manifest the page reads from the tip is not taken in its place. `inka eval` on a
  checkout makes the check of the versions (`cli.md`, Records against the history).
- **Held until sent.** Judgements made and defeaters written are held in the browser until they are sent, as
  signed records, the local views stored with them, and changes to the argument — what the lines not yet
  committed are locally. The page shows the state with them included, and what is not yet sent can be undone.
  The holds that register defeaters when a session starts are held with them.
  - The core decides as under `inka serve`, on the branch with what is held put in; the records it drafts are
    signed with the browser's key, and kept in the browser's storage, per branch, project directory and
    account, until they are sent: a pull request and the branch it is from share what is held. Nothing is
    written to GitHub before.
  - Undoing a held judgement undoes the ones held after it too, which may rest on it: a judgement of a defeater
    a raise wrote. What a session registered as it started is held as an item too, and can be undone: the
    session then starts again at the next reading, and registers again what is missing.
  - A page computed before another tab of the same browser held work decides nothing: it is read again.
  - When the branch is at another commit than one a held item was decided on, the page names the held
    judgements whose target's content, or side, is not what was judged, and those whose files — a stored view,
    an argument file a raise wrote — the branch changed meanwhile. Each item keeps the commit it was decided on:
    a branch that is back where the first was decided is still checked for the later ones.
  - A record is signed and held only when the core that drafted it names the browser as where it was made. A
    project that names a version of inka from before recording in the browser is read, and a judgement on it is
    refused with that reason: its records would say they were made under `inka serve`.
  - A pull request whose branch GitHub names no repository for (a fork that was deleted) is read, and nothing is
    recorded on it, from the reading on that finds it so, though the tip is the one read before: there is no
    branch to hold the work under, and it is not held under the repository the pull request is made to, where a
    branch of the same name may be.
  - Logging out with work held asks first, since it deletes it. What holds of the work held, whatever the tabs
    of the browser do, is under [The work held in the browser](#the-work-held-in-the-browser).
- **Sending is a commit.** Sending makes one commit of what is held, with the user's own token: onto the
  branch read, when it heads an open pull request and is not the repository's default branch; otherwise — the
  default branch, whatever is open from it, or a branch no pull request is open from — onto a branch of the
  reviewer's made for it, with a pull request into the branch read. The checks of the repository run as they
  would for a push. What a sending holds to, and what it does not prevent, is under
  [Sending the work held](#sending-the-work-held).
- **Not onto a branch that moved.** If the branch is no longer at the commit that was read, nothing is
  committed: the page reads the latest content and shows which held judgements are on targets whose content
  changed.
- **One open pull request per reviewer.** While the pull request a sending opened for a branch is open, a later
  sending from that branch adds a commit to it. Records are appended to one file per reviewer, so two such pull
  requests would always conflict.
- **Provided by the inka project.** The inka project provides one set of the application, the login function
  and the GitHub App, and a project uses that set. Running a set of one's own is not offered: the login
  function is the issuer of certificates, and eval trusts only the issuer keys that ship with inka, so the
  records of another issuer would not verify. It comes with a project naming an issuer of its own
  (`open-questions.md`).

### The login in the browser

What the application opened directly keeps of a login, what holds of it whatever the tabs of the browser do,
and what is left to the user.

It rests on these premises:

- **P1. One person uses a browser profile.** Every tab of the origin is that person's. Two of their tabs acting
  at once is a matter of the browser holding something consistent; no tab is defended against another.
- **P2. One login at a time.** A browser holds at most one login.
- **P3. The code served is trusted.** Whatever `app.inka-project.org` serves can use the tokens and have the key
  sign.
- **P4. A current browser.** The login needs WebCrypto with Ed25519 and Web Locks. Every browser that has the
  first has the second. The page asks the browser for both as it opens, before any login is offered; a browser
  without either gets a read-only page that says so, and that still offers to clear what the browser holds
  of a login from before, which needs neither.
- **P5. One fault at a time.** What is handled is one request that fails, is not answered within its deadline
  (20 seconds for a request to the issuer) or is never answered, and a tab closed part way. Two faults together,
  and what another device does, are not prevented; what then happens is said below.

What holds:

- **L1. No login, or one, written whole.** The login is one record in IndexedDB: the account, its GitHub tokens,
  the key, the key's certificate, and the generation of the login. A login first gets every part, in memory: the
  code is exchanged, GitHub is asked whose the login is, the key is made, and its certificate is given and read
  by the core, which holds it to an issuer key inka ships, and to that account and that key. Then the record is
  written in one transaction. A step that fails writes nothing, and the browser is as it was.
- **L2. Nothing is written under another generation.** Every write of the login goes through one function of
  the store, and every write of work not sent through its sibling (H1). Each
  reads the generation and writes in the same transaction, and writes nothing when the generation is not the one
  the writer saw. A login and a logout each start a generation. So a token or a certificate a tab receives after a
  logout or another login is not kept, and a login begun before one writes nothing; its code is not even
  exchanged when the change came before GitHub sent the user back. This rests on the transaction, not on a lock.
- **L3. A tab shows the login it loaded.** A tab acts on that login and on no other; a login it starts is
  started from that login too, and is not started when the browser already holds another. When the login changes in
  another tab, which the tab is told, or finds when a write of its own is refused, it shows "The login changed in
  another tab. Reload this page to go on." with a reload button and no other action. It neither follows the
  change by itself nor reloads by itself. What a tab is told is the generation that started: one that is not
  newer than the one it shows is late, and changes nothing. A tab starts one login at a time.
- **L4. One tab at a time renews the tokens.** GitHub gives a new refresh token at each renewal and refuses the
  old one, so the tab that renews holds a Web Lock, and a tab that waited for it uses the tokens the other got.
  A request a token is refused for is made once more with the latest token, the request that stops a key
  included. The lock is only for this; L1, L2 and L5 do not need it.
- **L5. A logout is one write.** When the generation is the one the tab shows, it clears the application's
  IndexedDB object store, which holds the record and the work not sent, and starts the next generation, in one
  transaction. Nothing of a login is kept anywhere else: `localStorage` holds only the view state
  ([What the browser remembers](#what-the-browser-remembers)), and `sessionStorage` holds only what a login on
  its way to GitHub and back needs, in its tab, which the callback uses once: the PKCE verifier, the state, the
  path to return to, which brings the user back to the page they were on, and the generation the login started
  from, by which a login begun before a logout or another login is refused. A logout touches neither. While a
  logout runs, the page offers nothing else, and no message from another tab replaces what it shows: it ends by
  itself, and says how it went.
- **L6. Another account, another record.** A login of another account replaces the record whole, with a key of
  its own: the browser asks GitHub whose the login is before any key is certified, so a key is never certified
  for two accounts. A login of the same account keeps its key. A key its owner stopped is replaced by a new one
  at the next login.

Logging out of a device that is not the user's first asks the issuer to stop the login's key, by its
fingerprint, with the login's own token, and then logs out (L5). The browser is cleared even when the key could
not be stopped (the issuer cannot be reached or refuses, or its answer does not name that key), and the page
says so, and that `inka auth --stop` stops it from another device. The tab that asked goes on saying so: when
another tab logs in afterwards, it shows the reload with that warning still.

What the user sees when something fails:

- A login that fails says why and offers the login again. A callback is used once: when it has finished or
  failed, the address is the page the user came from, or the start, so a reload opens what the browser holds.
- A login that is over as the page opens, because the certificate has ended and cannot be renewed, or because
  the refresh token has ended by the browser's clock, asks for a login again. Nothing is deleted for that.
  Wherever the page is not signed in but the browser may still hold a login, it offers to clear the browser,
  which needs no login.
- That GitHub no longer takes the login (the user revoked the app, or the refresh token was spent elsewhere) is
  not asked as the page opens: the page shows the login until a token is needed, and what needs the token then
  says the login is over. In this application so far only stopping the key needs one, and says so in its
  warning.
- A callback that is not this tab's login, by its `state`, says the login was not started from this tab,
  whatever else the address says, and uses nothing up: a login the tab did start can still be finished. An
  error from GitHub is shown only for the tab's own login.
- A certificate that cannot be renewed, because the issuer cannot be reached or refuses, or because the renewed
  one does not hold for the core, is used to its end, and replaced by nothing, while the login is still the one
  the tab shows; when it changed meanwhile, the tab asks for a reload. A certificate is used up to its
  `valid_before`, which it is not valid at.
- A certificate under an issuer key newer than the page's core asks for a reload, and nothing is deleted
  ([Deploying and operating the application](#deploying-and-operating-the-application)).
- A certificate not valid yet by the browser's clock is kept, and the page says the clock seems behind instead
  of signing in.

What is not prevented:

- A renewal of the tokens whose answer is lost after GitHub took the refresh token leaves a refresh token
  GitHub refuses: the request timed out or its answer never came, the browser gave up the write of the new
  tokens, or the tab was closed before it. The login is over, and the user logs in again.
- A tab that was still opening when another tab changed the login can show the login it read a moment before.
  Its first action is refused (L2), and it then asks for a reload (L3).
- Logging out of a device that is not the user's in a tab whose login another tab has replaced meanwhile can
  stop the key and then be refused the logout. Nothing is cleared, and the tab that asked says, beside the
  reload, how the stop went: that the key was stopped, or why it could not be and that `inka auth --stop` stops
  it. When the other tab's login is of the same account, it holds the stopped key: its certificate is not
  renewed, and the user logs in again, which makes a new key.
- Clearing the browser needs no core, so it works in a page that could not load it.
- The tokens of a login that was exchanged and then not written, because the login changed meanwhile, are kept
  nowhere and are not revoked: they end by themselves.

### The work held in the browser

What the application opened directly holds of work not sent, under the premises of
[The login in the browser](#the-login-in-the-browser), and this one:

- **P6. Every page that can clear the store counts what it clears.** The login, the work held and sending are
  served together for the first time, so no page was ever served that clears the store without counting the work
  held (H4). A later change to what the store holds must keep that true of the pages served before it: it raises
  the version of the IndexedDB database, whose upgrade closes the older pages' connections, so that they can no
  longer open the store. That is a rule for that change; nothing enforces it now.

What holds:

- **H1. Held under the login the tab shows.** Work is held, and undone, through one function of the store, the
  sibling of the one that writes the login. It reads the generation and writes in the same transaction, and
  writes nothing when the generation is not the one the tab shows. So a judgement made in a tab whose login
  another tab ended or replaced is not held: the tab says so and asks for a reload (L3). This rests on the
  transaction, not on a lock.
- **H2. Held on what was read.** A judgement is held only if what is held is still what its page was computed
  with, checked in the transaction that holds it. Of two tabs that decide on the same reading, one holds, and
  the other is told the page changed and reads it again.
- **H3. Kept per branch, directory and account.** What one account holds is kept under that account, as its
  certificate names it (`github:<id>`), not under the name it records as, which an account can change and another
  can take. A login of another account in the same browser, without a logout, leaves it as it is: the new
  account neither sees it nor can send it, and it is there again when its account logs in. It stays in the
  browser until then.
- **H4. A logout deletes it, and no more than was said.** Logging out, and clearing the browser, delete all the
  work held in the browser, for every branch and every account, in the write that ends the login (L5). The page
  first says how many items that is — judgements, and what sessions registered as they started — and asks. The
  count is read again before the issuer is asked to stop a key, and again inside the write that clears: when more
  is held than the user was told, nothing is cleared, no key is stopped that had not been already, and the page
  asks again with what is held now. The issuer is asked to stop a key once, however often the page asks. While a
  logout runs the page shows no branch: nothing is judged or undone until it has ended. A user who answers no
  keeps the login, when it is still the browser's; when it changed meanwhile, the page asks for a reload (L3).

What is not prevented:

- Work held in another tab while the issuer is being asked to stop the key stops the logout after the key was
  stopped. Nothing is cleared, and the page asks again; when the user then keeps the work, the page shows the
  login as before, and says that the key is stopped already, or that it could not be. It goes on saying so
  while it shows that login: a later logout of it starts from how the stop went, does not ask the issuer again,
  and says it still when it is given up, fails, goes through, or finds the login changed.
- Undoing an item undoes every item held after it, those another tab of the same account held meanwhile
  included.
- Held work is named by the repository's owner and name, not by an identifier GitHub never gives again. When a
  repository is deleted or renamed and another takes the same owner and name, with a branch and a project
  directory of the same names, what this browser holds for the same account is shown over the new repository.
  It stays in this browser until the user sends it or undoes it, and showing it writes nothing to GitHub.
  Naming it otherwise later is a change to what the store holds (P6).
- What an account holds stays in a shared browser while another account uses it (H3), readable by the code
  served (P3), until someone logs out or clears the browser.

### Sending the work held

What sending the held work as one commit holds to, under the premises of
[The login in the browser](#the-login-in-the-browser). A sending promises only what GitHub does in one step, or
what the browser does in one: nothing ties the move of a branch to the state of a pull request, to the
repository's settings, to the login or to what the browser stores, so nothing is promised across them.

What holds:

- **S1. The branch moves only from the tip read.** The commit is made on the tip the page read, as its one
  parent, and the branch is moved to it only from that tip, in one step and never forced (GitHub's `updateRefs`
  with the tip as the value before). A branch that is anywhere else by then — advanced, or moved back — is not
  moved: nothing is committed, and the page reads the branch again and marks the held judgements whose target
  changed. A reviewer's branch that is added to (S2) is not the branch the page read: the sending reads its tip
  as it starts, makes the commit on that tip, and moves the branch only from it, in the same way.
- **S2. A reviewer's branch is only made.** The branch a sending makes is `inka/<reviewer>` for the default
  branch and `inka/<reviewer>--on--<branch>` for another, each name spelled so that two branches never share one:
  ASCII letters and digits stay as they are, and so does a `-` with a character other than `-` on each side, as
  in `inka/shunsuke-shimomura`; every other byte of the name in UTF-8 is `_` and its two hexadecimal digits, as
  in `feature_2Fx` for `feature/x` and `_E6_97_A5` for `日`. The name holds no `%`, which whatever takes a
  branch's name from a URL would read back as the character it escapes.
  It is made only where no branch has the name, which GitHub refuses otherwise. A branch that is there is never
  replaced and never taken up: a name held by a branch with no open pull request into the branch read is
  passed over for the next (`…--2`, `…--3`), whoever made it, up to twenty names; when all are taken the sending
  says so, and the reviewer deletes those left without an open pull request. A branch that has such a pull
  request open, from this repository and not from a fork, is added to, by S1.
- **S3. No record line twice on a branch.** A record line the branch committed onto already holds is not added
  again, and a file held whole that the branch already holds as it is held is left. A sending that would change
  nothing makes no commit, and says so.
- **S4. The default branch is not chosen.** The application commits onto the branch read only while it heads an
  open pull request and is not the default branch, and never takes the default branch for a reviewer's branch,
  whatever it is named. The default branch is the one the repository named when the sending began.
- **S5. One thing at a time changes the work, in one browser.** A sending holds one Web Lock, named for the work
  — the branch, the directory and the reviewer — from its start to its end. An undo, a judgement and a second
  sending ask for the same lock without waiting, and do nothing when it is held: the page says the work is being
  sent. The browser gives the lock up when the tab that holds it is closed. Every page that changes held work
  asks for the lock: holding work, undoing it and sending it are served together for the first time (P6). A
  sending sends the items its page
  listed, and no others: holding the lock, it sends nothing when what is held is no longer that list — another
  tab held or undid work meanwhile — and the page lists what is held now and asks again, as a judgement is held
  only on what its page was computed with (H2).
- **S6. Forgotten only once it is on the branch.** The browser forgets the work when GitHub answered that the
  branch was moved or made, or, without an answer, when the branch read again holds the commit; and when the
  sending found that the branch already holds all of it (S3), so that there was nothing to commit. Until then
  the work stays held, whatever else went wrong.

What is done as well as it can be, and how it shows:

- **No answer to the move of the branch.** No answer, an answer that says neither that the branch moved nor why
  not, and an answer that GitHub failed (a status of 500 or more) are the same: the branch is read again, once.
  When it holds the commit, at its tip or under commits added since, the work was sent. Otherwise — the branch
  is still where it was, or could not be read — the page says that it is not known: a branch still where it was
  does not say that the write will not land. The work stays held. Sending it again is safe: by S3 nothing is
  added twice to a branch, and a record line that two branches hold is one record wherever they are merged
  (`spec.md`, Records: lines with the same identifier are one record). A line that was committed twice must
  then stay twice: taking one copy out later is a record line removed, which the history check reports
  (`cli.md`, Records against the history).
- **The pull request could not be opened.** The commit is on the reviewer's branch, and the page names the
  branch and links to GitHub's page for opening the pull request from it. The page never opens it later, and by
  S2 a later sending does not add to that branch while it has no open pull request. When it was GitHub's answer
  that was lost, GitHub's page shows the pull request that is already open.
- **A logout, or another login, during a sending.** A sending is made with one token, taken as it starts. The
  login is asked for once more, just before the branch is moved or made: when it is no longer the one the tab
  shows, nothing is committed, and the page asks for a reload (L3). What was uploaded before — files, a tree, a
  commit no branch holds — is not taken back. A logout after the branch moved leaves the commit on GitHub, as
  any push would be.
- **GitHub refuses the move.** When the branch is still at the tip read, the refusal is a rule of the
  repository's, and the page gives GitHub's reason. The work stays held.
- **The reviewer's pull request already changes the file.** A defeater raised on the branch read, while the
  reviewer's open pull request for that branch already changes the same argument file, is not committed onto
  that pull request: the item was made on a file that is not the one the pull request holds. Nothing is sent,
  and the page links to the pull request opened in the application, where the item is made instead; or the pull
  request is merged or closed first.

What is not prevented:

- A pull request closed, or the repository's default branch changed, between the moment a sending chose its
  branch and the moment it moved it. The commit then goes where it was going. A repository that must not take
  commits on a branch protects that branch with a ruleset, which GitHub applies to this application as to any
  push.
- A branch someone else rewrites, or replaces, within the seconds of a sending (P5): a branch rewritten between
  the moment a sending read it and found all of the work on it, and the moment the work is forgotten; and a
  reviewer's branch replaced between its making and the opening of its pull request, which then shows what
  replaced it. The page names the branch and the commit, so that the reviewer can look.
- Two devices of one reviewer sending for the same branch at the same moment can each make a reviewer's branch
  and open a pull request. Both hold valid judgements: merge both, or close one.
- A tab closed in the middle of a sending may leave the commit on GitHub and the work in the browser. Undoing
  it then removes the browser's copy only; sending it again adds nothing to the branch that holds it.
- The branch read moving while the commit for a new reviewer's branch is being made. The branch read is asked
  for once, as the sending starts; the commit rests on the tip read all the same (S1), and its pull request
  shows it against the branch as it is.

### Deploying and operating the application

How the application opened directly is deployed, what is accepted of that, and what is done when it goes wrong.
This is about operating the hosted application; how it logs in is above.

- **Deployed by hand, with a token of its own.** `app-deploy.yaml` builds the bundle from `main` and deploys it,
  run by hand in the environment `site`, whose required reviewers approve each deploy. It uses the Cloudflare
  token of the static Workers, which has no D1 permission (`issuer.md`, Setting up, step 11).
- **Nothing refuses a deploy; what is served is checked after it.** A deploy of the application is never held
  back, by the issuer's state or anything else, so a bundle that should not be served can always be replaced.
  Once deployed, the run asks the origin itself and fails unless:
  - `/` is answered with every header of `app/_headers`, the Content-Security-Policy among them, each with the
    value of the file;
  - `/app-config.json` is answered with the settings of `app/app-config.json`;
  - `/issuer-keys` is answered with the issuer keys of the commit;
  - those keys list the key the issuer signs with now, which the run asks the issuer for (`GET /issuer-key`). An
    issuer that cannot be asked fails this too.

  A run that fails there has deployed already, and takes nothing back: it says what is served is not right yet.
  The maintainers deploy again or put it right before the application is used.
- **The issuer keys it was built with are served, and only a promotion is refused for them.** The core in the
  bundle trusts the issuer keys of the commit it was built from, and the deploy serves that file at
  `/issuer-keys`. Before an issuer key is promoted, `issuer-keys.yaml` reads it and refuses while the
  application does not serve the next key (`issuer.md`, Replacing the issuer key). A promotion and a deploy of
  the application never run at once: the promotion waits in the deploy's concurrency group, so the keys it read
  are those served when it makes the key current. An emergency replacement of the key checks nothing of the
  application and takes no group of its deploy. The operations on the issuer's keys still run one at a time,
  so an emergency started while a promotion waits for a deploy is behind that promotion: the maintainer cancels
  the waiting promotion first (`issuer.md`, When the current key may be known to others).
- **A page older than an issuer key says to reload.** A tab keeps the core it loaded. When it meets a certificate
  under an issuer key that core does not trust — one given at a login, one a renewal gave once the certificate
  held has ended, or one a newer tab wrote — it writes nothing, deletes nothing, and asks for a reload, which
  loads the core the application serves now. Beside the reload it offers a login with GitHub and, as
  elsewhere, to clear the browser: when a reload shows the notice again, because the certificate held is one
  no core the application serves will trust, a login replaces it and keeps the key and the work not sent,
  where clearing would delete them. Until the application is deployed with the issuer's key, a reload or a
  login shows the same notice again. Only a certificate whose signer is none of the issuer keys the core
  ships is treated so, which the core says apart: one that names a key the core ships and does not verify, as
  one with an empty validity, asks for a login again, as any certificate that does not hold.

Two things are accepted as they are:

- **The static token can change any Worker of the account.** Cloudflare grants *Workers Scripts: Edit* for a
  whole account, so the token could replace the issuer Worker's code and change its secrets, though it cannot
  reach the D1 database through Cloudflare's API (`issuer.md`, Who can change the issuer).
- **The code served is trusted (P3).** The origin holds the user's GitHub tokens of the review app and can have
  the browser's key sign. Code served from it, by a deploy of a changed bundle or with the static token, could
  do on GitHub whatever the review app's permissions (contents and pull requests, read and write) allow on the
  repositories where the app is installed and the user has access, not only the one the page shows, and record
  judgements in the user's name. What limits it is the Content-Security-Policy, which lets the page run only
  its own scripts and talk only to its origin, GitHub's API and the issuer; the deploy by hand from `main` with
  required reviewers; and the token of its own.

If a bundle that was not reviewed was served, the maintainers put it right by hand. They start by revoking
the static token, and have reviewed issuer code running again before any secret is written. The steps in
detail are being written in [#750](https://github.com/ut-issl/inka/issues/750) and are not part of this
document yet. Deploying a reviewed bundle again undoes nothing that was done with the tokens, and does not stop
a page that is already open, which keeps running the bundle it loaded.

## Narrow screens

The layout follows the width of the screen and nothing else, so it is the same under `inka serve` and opened
directly. At the width of a phone every operation of the review can be done, through to sending, and the local
view being judged is read whole.

- A narrow screen is one narrower than 720 CSS pixels.
- The review surface becomes one column. The sidebar becomes a drawer that lies over the local view only while
  it is open: a control at the top of the review opens it, and choosing an entry — the one shown too — its
  own control or Esc closes it. Opened, it has the keyboard; closed, it gives the keyboard back to the control
  that opened it, and a target the entry opens then takes it at its first step.
- The operations offered for the situation stay at the bottom edge of the screen, wherever the page is
  scrolled to: the row of buttons of the step on screen, whether it is the judgement's, Change decision's,
  Write defeater and Cancel, or the operations of reattaching a hold. One step is on screen at a time, so one
  row is. The comment, the hints, the fields of the form of a defeater and the choice of a node to reattach a
  hold to stay in the flow of the page.
- The whole local view is read by scrolling down while it is judged. Nothing that is in plain sight on a wide
  screen moves behind a tap or a sideways scroll: an acceptance binds to the local view, so none of it may be
  folded away. A long word breaks where it must; whitespace is kept as each part has it, the source of a
  description and the lines of a comment included. A hold shown whole, its stored text included, wraps alike.
- The holds on a node are shown one to a screen, each with who placed it, its comment and the text as it was,
  shown whole, and that screen takes the choice for that hold. While a hold has the screen, the local view of
  the node, on which no judgement is then asked, is folded under a line that opens it. Opened, it stays open
  while the holds of the same target are taken, and starts folded again on another target. A hold placed on
  the text the node has now whose stored text could not be read is shown by the local view, which is then not
  folded.
- A defeater can be written, and the local view with it is shown at once for the judgement to be made again.
- The graph surface is not redesigned for a narrow screen: every card can be reached by pinching and dragging.
  Its sidebar is the same drawer, the graph takes the whole width, and the local view of a selected node lies
  over the graph until it is closed, as a dialog named by its heading: it has the keyboard and keeps it, what
  it covers takes none, and closed, it gives the keyboard back to where it was. Nothing moves behind a
  sideways scroll there either. On a wide screen the local view beside the graph is no dialog.

## Graph surface

- Every node is a card that carries its mode, its id, its [status](#node-status) and its description, rendered
  as in the local view. A long description may be clipped on the card; the node's local view shows it whole.
- The four discharge modes (objective / structure / bind / fiat) are visually distinct and also named on the
  card.
- The layout is a top-down layered DAG — roots at the top, edges flowing downward. An edge points from a
  node to each node it lists (arrowhead at the listed node), and every edge is drawn with the same weight.
- A node hung as a defeater is told apart from a supporting node, and so is the edge to it: a defeater's card
  and edge never look like a supporter's. A defeater's card says whether it is standing or resolved. The
  difference is spelled out; colour repeats it and never carries it alone.
  - The edge to a defeater is dashed and labelled `defeater`; its card says `defeater` beside its state.
  - Defeater standing and Defeater resolved each have a word, a symbol and a shading of their own, wherever
    the state is shown; the symbol and the shading repeat the word.
  - A node's local view sets its `defeaters:` apart from its `supporters:`, and each defeater listed there
    says whether it stands. In the lists of the sidebar, a node hung as a defeater says so beside its id.
- An edge whose list entry carries a comment shows that it does; the comment itself is read in the listing
  node's local view.

### Exploring

- In this section a node's *children* are the nodes it lists, supporters and defeaters alike.
- The graph hangs from its roots: the nodes no other node lists. They are the objectives the
  argument rests on and, when `inka check` warns of nodes no objective reaches, the topmost of those. Every node
  lies below at least one root, so none is left out of the graph.
- A root that no objective reaches is set apart from the objectives and marked as unreachable, as the warning
  says; it and everything below it are otherwise drawn and explored like the rest.
- The graph opens collapsed: the roots and their direct children are visible. Opened again, it is as the viewer
  left it (see [What the browser remembers](#what-the-browser-remembers)).
- A node with children is expanded or collapsed on its own. Expanding shows its direct children; collapsing
  hides every descendant that is not also reachable through another expanded, visible node.
- A collapsed node says that it has hidden children, how many nodes lie below it, and how many of those are
  blamed — so nothing is hidden silently, and what needs attention can be found without expanding everything.
- A node is visible exactly when it is a root or a child of an expanded, visible node. Whether a node is
  visible never depends on the order in which things were expanded.
- The whole graph can be expanded, and collapsed again, in one action.
- Revealing a node from elsewhere — a search result, a queue entry, a link in a local view — expands a path
  from a root down to it.

### Selecting

- Selecting a card opens that node's local view beside the graph; the graph stays in place. There is no
  separate one-hop graph for a node: the local view is the node's close-up.
- The local view lists the node's parents as supplementary navigation, set apart from the content the acceptance
  binds to.
- Esc, or a tap on the empty background, clears the selection.

### Deciding from the graph

A reviewer who reads the argument as a graph judges a node where they read it, without leaving the graph.

- The local view beside the graph offers what the review surface offers for the same node, under it: the same
  steps in the same order (see [The order of one target](#the-order-of-one-target)), drawn by the same
  component, so that the two surfaces cannot drift apart. Every rule of
  [Recording a decision](#recording-a-decision) holds unchanged: only on a page that records — under
  `inka serve` started with a reviewer, or opened directly in a browser by an account that logged in — on the
  hash on screen, with a reason where one is required, one record per decision. A node that can take no decision
  offers none, and a read-only page offers nothing.
- The local view there is shown in full as the review surface's is: it scrolls as a whole, with no box scrolled
  inside it, and at its narrowest width it follows the rules of [Narrow screens](#narrow-screens) — a long word
  breaks, whitespace is kept, and nothing moves behind a sideways scroll.
- A card records nothing, and nor does anything else on the graph. Several nodes are never decided at once:
  each decision names the hash of one local view that was read.
- After a decision is recorded the page is read again, the node stays selected, and the cards show the new
  statuses. The graph does not move on to another node: it has no walk and no progress. Leaving the node before
  a judgement that waits for its holds is recorded drops it, and the page says so, as on the review surface.
- The queue's order stays a recommendation and is not shown on the graph; any target can be judged where it is
  found, as any target can be opened directly on the review surface.
- Open in review stays, for a reviewer who wants the walk from that node on.
- On a narrow screen the local view lies over the graph as a dialog (see [Narrow screens](#narrow-screens)),
  and the same steps are taken in it, with the operations of the step at its bottom edge.

## Supplementary information

Context that helps a reviewer but is not part of what an acceptance binds to. It is always visually separate from
the local view's contract content.

- **Sidebar.** On both surfaces a sidebar lists the review queue and every node of the argument, and finds
  nodes by id and by description text. An entry shows the node's mode and status; choosing one opens the node.
  The search is one, shared by the two surfaces. The sidebar also offers the filters and the order of the queue
  (see [Filters and order](#filters-and-order)).
- **Hover.** Hovering a reference to a node — a listed node in a local view, a parent, a sidebar entry, a
  clipped card — previews that node's mode, id, status and description. A preview never offers a decision, and
  nothing is reachable only through one.
- **Holds by tag.** The holds in force can be listed by the tags their nodes carried when they were placed.
- **Namespace.** A node's namespace is shown with its id wherever the node is named: the namespace of the
  specification (`spec.md`, DSL syntax), from the directories of its argument file under `argument/`, and none for
  a node at the root. The argument file itself is carried separately, as `file`, for a grouping or a filter by
  file.
- **Links between surfaces.** A local view on the review surface can be located in the graph, and a queued
  node selected in the graph can be opened in the review surface. The bar at the top of the page leads to
  both, to [the policy page](#the-policy-page) where the project has a policy, and to the page of the items
  ([Contract text](#contract-text)) where the argument defines one.

## What the browser remembers

What the viewer has open survives leaving the surface, opening another target, reloading the page, restarting
`inka serve` and closing the browser. It is kept in the browser's `localStorage`, and only there.

- **What.** The nodes expanded on the graph surface; the pan and zoom of the graph's canvas; the widths of the
  graph surface's panes; the sidebar's search text; what was chosen for the queue; and the comment of a decision
  being written, per target and per view hash.
- **View state only.** Nothing remembered is sent to the server, and nothing the server answers depends on it,
  except the choice for the queue, which is sent with the request for the page and decides only which targets
  the page lists and in what order. A tag or a namespace the page no longer offers is dropped from it.
  The page is still read on every load and never cached. It decides no ordering, grouping, verdict or anything
  else the Foundation leaves to the core.
- **Scoped by project.** The page names its project by an identifier the server gives it: the same for the same
  project directory across restarts of `inka serve`, and different for another. Every key is scoped by it, so
  the state of one project is never restored on another served at the same address. A page that names no
  project remembers nothing.
- **When the project changed.** An id the page no longer has is dropped without a word, and the rest is
  restored. A node that is new is collapsed, as on a fresh graph. The canvas returns to where it was left unless
  the selected node would be out of sight there; then it is framed as when the node is selected.
- **Drafts.** A draft comment is shown only under the local view whose hash it was written for, so a comment
  written for one content is never offered under another. It is deleted when a decision on its target and hash
  is recorded, and, whenever a page is read, if its hash is no longer the current hash of its target.
- **Nothing to clear.** No control clears what is remembered: Collapse all, clearing the search, and emptying
  the comment return each to its initial state. Two tabs on the same project share it; the last change wins.
- **The application opened directly keeps more.** Besides the view state, it keeps in IndexedDB, on its own
  origin, the login (the GitHub tokens, the key it signs with and the key's certificate) and the work not sent
  ([The login in the browser](#the-login-in-the-browser)). Logging out deletes those.

## Not invariant

- Colours, card dimensions, how many lines a card shows before clipping, spacing, zoom behaviour, sidebar
  layout and keyboard shortcuts are presentation parameters, tuned freely; they are not invariants.

## References

- `concept.md` core idea 1 (the four discharge modes the cards make visible), core idea 2 (the local view an
  acceptance binds to), core idea 4 (defeaters and sides), core idea 5 (the labels, and a hold that stays),
  core idea 9 (whose judgement a record is) and core idea 10 (one review, wherever it is held)
- `spec.md` Comments (presentation at review), Sides, Records (the record a decision appends), Recording (what
  may be recorded and when), Identity (certificates, unsigned records, the front end of a record), Front ends
  (one core, three front ends), Evaluation semantics (established, defeated and blame)
- `policy-language.md` Reviewing the policy (the parts, the version replaced, what a rule changes) and `cli.md`
  Reviewing the policy (what the terminal shows, which the policy page shows too)
- `full-plan.md` capability 2 (review-session upgrades) and capability 10 (visualization)
