# inka — Web UI

Invariants the Web UI holds. It is one application with two surfaces, built on the same shared model as every
other output: a **review surface**, where a reviewer walks the review queue and records decisions as
`inka review` does, and a **graph surface**, where the whole argument is explored and a selected node can be
judged under its local view.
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
- The `inka serve` server reads and writes the working tree and signs with the key on the device, and nothing
  else: it computes no page and decides nothing about what may be recorded. A write request from the page
  carries the state of the files the page computed from, and the server checks that this state is unchanged
  and writes, atomically; to decide that, it compares bytes and computes no hash of a view (`spec.md`,
  Front ends). Apart from deciding, the write route validates what it is sent: a stored view is held to the
  hash its file name is, which the server computes from the view's content.
  Its routes for a page that computes:
  - `GET /api/files`: the files the core reads — `inka.toml`, the policy files beside it, the `*.inka` files
    under `argument/`, the values and evidence files the manifest names, and the records and stored views —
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
    answered to be shown, under a policy that lets it load and run nothing (`default-src 'none'; sandbox`);
    any other file is answered as a download, never as a page, a script or an SVG.
  - `POST /api/sign`, on a server that signs: the records the page wrote for the session, signed with the key
    on the device. A record is held to its form, not decided on: it is the session reviewer's, made in
    `inka serve`, stamped within five minutes of the server's clock, and unsigned or addressed to this key —
    written with its `key_id` and `cert` and `-` for `sig`, as the core in the page writes it for a session
    that signs.
  - `POST /api/write`, on a recording server: what a decision wrote, with the state of the snapshot it was
    computed from, written in one step if that state still holds and with nothing written otherwise. Only
    what a decision writes is written:
    - records of the session appended to the reviewer's file — signed with the device's key on a server that
      signs — sent as the lines appended, not as the file, so that a write stays small however long the
      file grows; a last record with no line ending gets one before them;
    - stored views, whole, each held to the hash its name is, as the core stores them; one that is there and
      is that view is kept as it is, and one that is there and is not is replaced only when the snapshot
      read its bytes;
    - an argument file with one defeater written into it and nothing else changed: the server holds the new
      text to the old one with the defeater written in as the core writes it — a `fiat` block added after
      one block, and its id added to that block's `defeaters:` — and decides nothing about the argument. The
      reviewer's hold on the new defeater, `raised in review`, is in the same write, as a raise writes the
      two in one step; a defeater sent without it is refused.

    Every file is written where its path leads inside the project, through no link and into no `.git`. A
    file is read without waiting on it: a pipe in the place of a file is refused, and one the snapshot read
    as a file has changed. A file the snapshot read that is gone, or is no longer a file, makes the write a
    change, which the page reads the project again for; and a record file the snapshot saw only as missing
    is appended to only while it is still missing.

    "In one step" holds among inka's own writes, which take the project's lock: no other write of inka lands
    between the check of the state and the write. An editor saving a file takes no lock, so a save that lands
    after the check and before the write, to a file the write does not replace, is not seen: the record is
    written against what the snapshot read. A save before the check is seen, as a change.

  The routes that write sit behind the same checks as a decision: the server's own name, its own page, its
  session token.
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
- The Web UI changes two things and no others. It appends records
  (see [Recording a decision](#recording-a-decision)), and it adds a defeater to the argument: one new block and
  one entry in a `defeaters:` list (see [Raising a defeater](#raising-a-defeater)). Nothing in it edits text that
  is already in the argument, the values, the evidence, or an existing record.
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
  that is now in force here, says which node it was placed on. Holds are not contract content.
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
- The count `inka eval` prints — established nodes out of all nodes — is always visible.
- The review queue's states (not accepted, changed since accepted, accepted by others, on hold, blocked) are the
  same validity function read from the reviewer's side, so a node's status and its place in the queue never
  disagree.

## Contract text

- A description is rendered as CommonMark. Comments, ids and evidence targets are plain text.
- Rendering never hides or alters contract content. Raw HTML in a description is shown as text, not
  interpreted. No remote resource is loaded: an image is shown as its alternative text and destination, and a
  link shows where it leads.
- A reference to a term, a figure or a table (`spec.md`, Terms, figures and tables) is rendered as its display
  name, linked to the item; pointing at it previews the item. The local view of a target shows the items it refers
  to, and a page lists every item with the nodes that refer to it. The image of a figure is a file of the project,
  not a remote resource, and it is fetched by the digest the local view holds: `inka serve` serves the file only
  while its bytes have that digest, and the Web UI opened directly in a browser reads it from the commit the page
  was built from. When the digest no longer matches, the page shows that the image has changed instead of an
  image, and the target cannot be accepted until the page is reloaded. A target that refers to a figure can be
  accepted only once its image is shown: while the image is being fetched the page says so, and when the fetch
  fails it says why and the target cannot be accepted until the page is reloaded. So the image a reviewer sees is
  the one the view they accept holds, and no figure is accepted unseen. It is served with the media type of its
  kind and shown only as an image element, so an SVG can run no script.
- The description's source — the interpolated, normalized text the hash is computed from — is one control away
  from its rendering. Rendering is for reading: every word of the description is on screen in it, but Markdown
  folds whitespace and line breaks, and those are contract content too. The source is where they are inspected,
  and this is the only contract content that takes an interaction to see.
- Text from the argument is never executed or trusted as markup beyond CommonMark; control and bidirectional
  override characters are neutralized as `inka review` neutralizes them.

## Review surface

- The queue is the one `inka review --list` prints: the same targets, grouped by state — not accepted, changed
  since accepted, accepted by others, on hold, blocked — and ordered from the leaves up within each group.
- The queue is the reviewer's own. Every reviewer is entitled to judge every target, so a target that the
  acceptances of others already establish stays in the queue of a reviewer who has not accepted its current
  content, as accepted by others, and leaves it when they do. A read-only server has no reviewer and lists no
  such target.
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
  review session, when it starts.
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
has not abstained on at the head of the walk, one to a screen. One whose own node is gone is named Hold
without a target; one that is still in force somewhere and lost a branch is named Hold that fails the overall
result. Each is shown with who placed it, its comment and the text as it was, and offers three operations.

- Release hold ends it.
- Reattach hold places it on a node the reviewer chooses, among the nodes of the hold's side: a new hold that
  quotes the old one, and a release of the old one that names the new (`spec.md`, Recording). For a hold with a
  lost branch, the node it is still in force on is among the choices; choosing it keeps the hold where it is
  and records its place afresh. The choice is of the node as it read then: once it reads otherwise, is on the
  other side or is no longer among the choices, the page says so and asks for a choice again.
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
   defeater.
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

## Opened directly in a browser

The Web UI opened directly in a browser does what `inka serve` does with a branch on GitHub in place of the
working tree. It needs neither git nor inka on the device, and it assumes a repository on GitHub and a login
with GitHub.

- **Login.** The user authorizes the app on GitHub's page and returns to the page they came from; the token is delivered
  only to the origin registered for the GitHub App. A function on the page's own origin carries the exchange,
  since GitHub's login endpoints accept no call from a page, and the same function is the issuer of
  certificates. It stores and logs no token, name, address or content of an argument — only what the issuer
  keeps (`spec.md`, Identity).
- **One token across tabs.** Tabs of the origin share the token, and one tab at a time renews it. A request the
  token is refused for is retried once with the latest token.
- **Where it is served, and how it logs in.** The application is the bundle `inka serve` serves, built with an
  absolute base (`npm run build:app`) and served from `app/` at `https://app.inka-project.org`, its own origin, under
  a content security policy that lets it talk to that origin, to GitHub's API and to the issuer only. It knows it is
  the application opened directly by the `app-config.json` served beside it (the issuer, the review app's client
  id, the origin), which `inka serve` does not serve. It logs in with inka's review app, a GitHub App the owner of a
  project installs on its repository, by a redirect with PKCE: the code and, every 8 hours, the refresh token are
  exchanged through the issuer, which holds the app's secret (`issuer.md`, Login from the browser). The tokens are
  kept in the browser's IndexedDB, and a Web Lock lets one tab renew them at a time.
- **A key in the browser.** At the first login the browser makes an ed25519 key with WebCrypto, whose private half
  cannot be read out, and keeps it in IndexedDB; the issuer certifies it for the GitHub account, as for
  `inka auth`. The key signs raw bytes, and the core builds what it signs and wraps the signature
  (`spec.md`, One core), so its records are those a device's key signs. The certificate is renewed when a page
  opens with fewer than 7 days of it left, while the login is fewer than 90 days old; past that, the user logs in
  again. A renewed certificate the page's core does not trust (one under an issuer key newer than the bundle
  deployed) does not replace the one held, which is used to its end. A key its owner stopped is replaced by a new
  one at the next login. A login of another GitHub account than
  the one the key was certified for gets a new key too, and the old one is deleted, so that two accounts never share
  a key, which either could stop; the browser asks GitHub whose the login is before the key is certified. One tab at
  a time makes the key, has
  it certified and renews the certificate (a Web Lock), so two tabs never keep one's key with the other's
  certificate. Every record the application writes is signed, with the front end `in the browser`.
- **Read-only until logged in, and a way out.** A visitor who has not logged in gets a read-only page. Logging out
  deletes the tokens, the key, its certificate and what is held, from the browser, and starts the next generation
  of the login in the same write; on a device that is not the user's, the key the browser holds is stopped at the
  issuer first (`issuer.md`, Stopping a key), under the same lock as the deletion, so that no other tab replaces the
  key between the two, and the page warns when the issuer's answer does not name that key. The stop is asked for
  only with a login of the account the key was certified for, which alone may stop it; with another account's
  login, the page says the key was not stopped and how to stop it. The browser is cleared even when the key
  cannot be stopped, and the page says so. A logout also ends what other tabs were doing for the login:
  a token or certificate one of them receives afterwards is not kept, and those tabs show the page logged out.
  A login started before a logout keeps nothing when GitHub sends the user back, and its code is not exchanged.
  A login that finishes starts a generation of its own too: a login begun in another tab before it then keeps
  nothing, a renewal of the older login's tokens does not replace the new ones, the certificate is asked for with
  the token of the login that finished, and the other tabs show the new login. The certificate of the login before
  is deleted in the same write as the new tokens, so that they are never held beside another login's certificate,
  which could be another account's, should the new one not be certified; the key, and the account it was
  certified for, are kept for a login of the same account. A callback, once it has finished or failed, is left for
  the start, so a reload or a login in another tab opens what the browser holds instead of using it again.
  Each request to the issuer gives up after 20 seconds, so a logout waits on another tab at most 20 seconds for
  each request that tab makes holding the lock (a renewal makes two). A browser without Web Locks cannot keep a
  logout from being undone by another tab: the page says it is not supported and keeps nothing of a login. Every
  browser whose WebCrypto has Ed25519 has Web Locks.
  Wherever the page is not signed in but may still hold something of a login — a login that failed or is over,
  or no review app set up — it offers to clear the browser, which needs no login, and leaves a callback page for the
  start. A certificate is used up to its `valid_before`, which it is not valid at. A certificate not valid yet by
  the browser's clock is kept, and the page says the clock seems behind instead of signing in.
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
  for a checkout of that commit, chosen by the core from the listing and `inka.toml`. A link in the tree is not
  followed, so a name of the manifest whose `..` comes after a link, or after a name that is not there, is refused
  and is to be named without `..`, as for a checkout. The tip is the state of the reading. Once the page drops a
  reading, it asks GitHub nothing more for it. What the page remembers of a project is kept per pull request, or
  per branch and directory. A tip read once is not fetched again: each later reading asks for
  the branch, and reads the files again only when it has moved. A branch or repository the account cannot read,
  or that is not there, a directory without `inka.toml`, a tree too large for GitHub to list at once, and GitHub's
  limit on requests are each said as such, in place of the page.
- **The core of the version the project names.** A project that names a version of inka in `[project] inka-version`
  is computed with the core of that version, as that inka computes it (`spec.md`, The version). Every release
  attaches its core built as Wasm, `inka-core-<version>.tar.gz`, and the deploy of the application puts the core of
  every released version at `https://app.inka-project.org/core/<version>/`, checked against the release's
  `SHA256SUMS`; a release's core never changes once it is served. The page loads it from there, from its own
  origin. When no core of the version is served and the bundle's own core is of it, the bundle's is used; otherwise
  the page says that the core of that version is not served, and computes nothing. A project that names no version
  is computed with the bundle's core. Releases made before the core was a release asset have none.
- **The record lines checked against the parent commits.** Each new tip is checked as `inka eval` checks a checkout
  (`cli.md`, Records against the history): the record lines and stored views each parent commit of the tip holds
  must be in the tip, and what the tip holds must be in what the page computes with. The core makes the check, on
  the store of records of the tip and of each parent read from GitHub; a blob read once is not read again. What is
  missing is said above the page in the words of `inka eval`, and the page is shown all the same, as `inka serve`
  shows a working tree whatever its history holds. A parent that cannot be read is said too.
- **Held until sent.** Judgements made and defeaters written are held in the browser until they are sent, as
  signed records, the local views stored with them, and changes to the argument — what the lines not yet
  committed are locally. The page shows the state with them included, and what is not yet sent can be undone.
  The holds that register defeaters when a session starts are held with them.
  - The core decides as under `inka serve`, on the branch with what is held put in; the records it drafts are
    signed with the browser's key, and kept in the browser's storage, per branch, project directory and
    reviewer, until they are sent: a pull request and the branch it is from share what is held. Nothing is
    written to GitHub before.
  - Undoing a held judgement undoes the ones held after it too, which may rest on it: a judgement of a defeater
    a raise wrote. What a sending in any tab is sending cannot be undone until that sending ends; when it
    committed nothing, it can be undone again. A sending renews its claim on its items while it runs, and a
    sending abandoned midway lets them go two minutes later. The branch is moved only if every item sent is
    still held and the sending's claim has not run out, checked in one step with the move, so nothing undone
    meanwhile is published, and a sending whose claim ran out — another tab may have taken the items since —
    publishes nothing. A claim that ran out is not renewed.
  - What a page records and sends is the work of the login it shows: after another login, in any tab, the
    page sends nothing of the login before, with neither login's token, and reads its own again.
  - A record file or a stored view that is a symbolic link on the branch committed onto is not written through,
    nor replaced by a file: nothing is sent.
  - A page computed before another tab of the same browser held work decides nothing: it is read again.
  - When the branch moved since the work was held, the page names the held judgements whose target's content,
    or side, is not what was judged, and those whose files — a stored view, an argument file a raise wrote — the branch
    changed meanwhile.
  - Logging out with work held asks first, since it deletes it.
- **Sending is a commit.** Sending makes one commit of what is held, with the user's own token: onto the
  branch, when the branch of a pull request open from it was open and it is not the default branch;
  otherwise — the default branch, or another branch no pull request is open from — onto the reviewer's branch
  for the branch read — the one with an open pull request into the branch read when there is one, or else a
  new one, with such a pull request opened for it. Which checks of the repository run is up to its workflows'
  triggers: a commit onto a pull request's branch is a push to it, and the reviewer's pull request starts the
  checks that run on pull requests once it is opened. A reviewer's branch whose pull request could not be
  opened starts no checks that run on pull requests.
  - The commit is made through GitHub's Git Data API: the held files as blobs, a tree on the tree of the
    commit's parent, and the commit. Its parent is the tip of the branch it moves: the tip read, or the tip of
    the reviewer's branch a later sending adds to. A file the parent holds keeps its mode, such as an
    executable one's; a new file is a plain one. The branch is then moved to the commit only from that tip,
    in one step, and never forced: GitHub's GraphQL `updateRefs`, with the tip as the branch's value before
    the move. A branch that is anywhere else by then — advanced, or moved back to an earlier commit — is not
    moved. GitHub's REST update of a branch cannot be bound to the tip it moves from. Every write — a blob, a
    tree, the commit, the move of a branch, the pull request — is made with the token of the login the
    sending began under, each under the lock of the login once it is checked that the login has not ended:
    after a logout, or a logout and another login, nothing more is written, also in the middle of making the
    commit.
  - Only the head branch of a pull request open at the sending takes the commit itself, whether it was opened
    as the pull request or as the branch, and never the default branch, also when a pull request is open from
    it. Any other branch — also that of a pull request closed since — is never committed to: the commit goes
    onto the reviewer's branch for it, made from the branch read when it is not there yet —
    `inka/<reviewer>` for the default branch, `inka/<reviewer>-on-<branch>` for another, each name with every
    character but letters, digits and `_` percent-encoded, so that two branches read never share a reviewer's
    branch — and the pull request `review: <reviewer>` into the branch read is opened for it. The default
    branch is never taken for a reviewer's branch, also when it has one of the reviewer's names, and no
    commit is ever put on it directly.
  - No branch is ever replaced, nor taken up. An open pull request into the branch read is looked for under
    every one of the reviewer's names first, by its head and base, and a later sending adds to it. Without one,
    a reviewer's branch is made only under a name no branch holds, so two devices of one reviewer cannot
    overwrite each other. A name held by a branch with no such pull request — left by a pull request merged or
    closed, made by someone for other work, made by another device meanwhile, or made by a sending whose pull
    request could not be opened — is kept as it is, and the next free name, `…-2`, `…-3`, is taken: nothing
    shows that its history is the reviewer's.
  - Two devices of one reviewer sending from one branch at the same moment can open two pull requests: while
    one has made its branch and not yet opened its pull request, the other takes the next name. GitHub cannot
    make a branch and open its pull request in one step, so this is not prevented. Both pull requests carry
    valid judgements: merge both, or close one.
  - When GitHub does not answer the opening of the pull request, or refuses it, the open pull requests from
    the reviewer's branch into the branch read are looked up, and the opening is never asked again: one found
    is the pull request opened. When they cannot be listed either, the page says it is not known whether the
    pull request was opened, and links to GitHub's page for opening it if there is none.
  - The pull request opened is checked to carry the commit: its head is the commit, or holds it. Another
    writer of the repository can replace the reviewer's branch between its making and the opening; a pull
    request that then shows that writer's commits is not taken as sent: nothing is sent, the work stays held,
    and the page names the pull request, to close on GitHub.
  - When the commit is on the reviewer's branch but its pull request could not be opened, the sending ends
    there: the page names the branch and links to GitHub's page for opening the pull request from it. The page
    never opens that pull request later, and a later sending does not add to that branch while no pull
    request from it into the branch read is open; once one is opened on GitHub, a later sending adds to it.
  - The branch is moved, and the pull request opened, under the lock of the login, as the login the sending
    began under and with its token: after a logout, or a logout and another login, the pull request is not
    opened. The token is renewed only outside that lock: a token GitHub refuses is renewed with the lock
    released, and the move made again after its check. Every request of a sending gives up after 20 seconds,
    its answer read whole included, and so does taking the token. A sending GitHub stops answering before
    the move of a branch ends, publishes nothing, and lets its items go; one GitHub does not answer during the
    move is settled by reading the branch again, as below, and may keep its items claimed.
  - When GitHub does not answer the move of a branch, or its answer cannot be read, the branch is read again:
    the work is sent if the branch holds the commit — at its tip, or under commits added on it since — and not
    sent if not. When the branch cannot be read either,
    the page says it is not known whether the work was sent, and the work stays claimed by the sending until
    the claim runs out. The branch is read again under the same 20-second limit. GitHub says a branch is not
    there also when the token can no longer read the repository: a branch found missing is taken as not
    moved only while the repository can be read, and otherwise it is not known.
  - Just before a branch is moved, under the same lock, the repository's default branch is read again, since
    it may have changed while the commit was made: a branch that is the default branch now is not moved, and
    nothing is sent. A branch is moved into an open pull request — the pull request of the branch read, or
    the reviewer's — only while GitHub says, just before the move, that it is still open from that branch
    into the same base; closed meanwhile, nothing is sent and the work stays held. Closed right after the
    move, or when GitHub cannot say, the page names the branch the commit is on and links to GitHub's page
    for opening a pull request from it, and does not say the work is in the closed one. Repositories are
    compared regardless of case, as GitHub reads owners and names.
  - When GitHub refuses the move or the making of the reviewer's branch, the sending looks again, once, only
    if that branch moved or its name was taken meanwhile. A branch GitHub refuses to move where it still is —
    by a rule of the repository, for one — is not said to have moved: nothing is sent, the work stays held,
    and the page gives GitHub's reason.
  - When the reviewer's pull request could not be opened, the reviewer's branch is read again before the page
    says the commit is on it: replaced meanwhile, it does not hold the work, nothing is sent, and the work
    stays held; when it cannot be read, it is not known whether the work was sent.
  - A tree GitHub lists only in part is not sent onto, since a file left out of the listing would be replaced.
    Nothing is published onto a reviewer's branch when the branch read moved while the commit was made.
  - The branch of a pull request from a fork is not sent onto: the page says to send from a branch of the
    repository.
  - A sending starts only once the browser has kept its claim on the items it sends: no tab can undo them
    while it runs. Before it moves a branch, the browser keeps what it may publish — the items, the branch
    and the commit — or else publishes nothing. That is dropped once the move is known not to have been made.
  - Once sent, the items sent are no longer held — what another tab held meanwhile stays, with the changes
    known of it — and the page says where the commit went, or that the branch already held all of it and no
    commit was made. When the browser could not forget the items sent, they stay listed, kept as possibly
    published, also after a reload: they are neither sent again nor undone until GitHub says whether the
    commit is on the branch it was put onto or on the branch read. A reading asks, and forgets the items
    that are there; a sending asks first, and sends nothing while GitHub cannot say. GitHub says it knows no
    such commit or branch also when the token can no longer read the repository: that is taken for "not
    there" only while the repository can be read, and otherwise GitHub cannot say. A sending still running,
    in this tab or another, is not asked about: GitHub asked before its move could say the commit is not
    there, and the move come after. GitHub is asked under the lock of the login, where every move of a
    branch is made, and the claim of a sending is checked under it too: no move is pending while GitHub is
    asked. A record line already on
    the branch committed onto is not added again, and a sending that would change nothing makes no commit,
    after reading the branch again to find it still at the tip read.
- **Not onto a branch that moved.** If the branch is no longer at the commit that was read — advanced past it,
  or moved back — nothing is committed: the page reads the latest content and shows which held judgements are on
  targets whose content changed.
- **One open pull request per reviewer and branch.** Of the pull requests made by sending from a branch, at
  most one per reviewer is open for each branch, but for two devices sending at the same moment; a later
  sending from that branch adds a commit to it. Records
  are appended to one file per reviewer, so two such pull requests would always conflict. A file held whole —
  an argument file a raise wrote — that the branch committed onto holds otherwise than it was judged on, with
  the items held before it put in, is not overwritten: nothing is sent, and the page says to read the branch
  again.
- **What the code served there could do (a known risk).** The origin `app.inka-project.org` holds the user's
  GitHub tokens of the review app and can have the browser's key sign. Code served from it — by a deploy of a
  changed bundle, or with the static token — could read those tokens and sign as the user: it could do on GitHub
  whatever the review app's permissions (contents and pull requests, read and write) allow on the repositories
  where the app is installed and the user has access, not only the one the page shows, and record judgements in
  the user's name. What limits it: the Content-Security-Policy lets the page run only its own scripts and talk only
  to its origin, GitHub's API and the issuer; the application is deployed only by hand, from `main`, in the
  environment `site`, whose deploys its required reviewers approve; and it is deployed with a token of its own,
  without the D1 permission (`issuer.md`, Who can change the issuer). Deploying a good bundle again ends the
  exposure from then on, but revokes no token and undoes nothing done with them. If a bundle that was not
  reviewed was served, in this order:
  1. Revoke the static token in Cloudflare and put a new one in the environment `site`, so that whoever
     deployed with it cannot deploy again.
  2. Since that token could also replace the issuer Worker and change its secrets (`issuer.md`, Who can change the
     issuer), check the issuer Worker's deployments and secrets in Cloudflare; if they changed, deploy the issuer
     again from `main` with `issuer-deploy.yaml` and put its secrets again with `issuer-keys.yaml`.
  3. Deploy a good bundle again.
  4. Revoke the review app's user tokens (GitHub lets the app's owners revoke them, and each user can revoke the
     app's authorization in their settings).
  5. Stop the keys of the browsers that may have been reached, so that no certificate is given to them again
     (`issuer.md`, Stopping a key).

  A page that loaded the bundle before it was replaced keeps running it until it is closed or reloaded:
  deploying again does not end it, and it can still have the browser's key sign. Stopping the key stops new
  certificates for it, but a certificate it already holds still verifies offline until its end, at most 30 days,
  so records signed with it in that time are judged by the public log: the check before a shared branch turns away
  the records of a stopped key, and people decide on the others with `inka eval --signed-by` (`cli.md`). Tell the
  users to close the application's tabs, or reload them.
- **Provided by the inka project.** The inka project provides one set of the application, the login function
  and the GitHub App, and a project uses that set. Running a set of one's own is not offered: the login
  function is the issuer of certificates, and eval trusts only the issuer keys that ship with inka, so the
  records of another issuer would not verify. It comes with a project naming an issuer of its own
  (`open-questions.md`).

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
  node selected in the graph can be opened in the review surface.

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
  origin, the GitHub tokens, the key it signs with, the key's certificate and the work not sent
  ([Opened directly in a browser](#opened-directly-in-a-browser)). Logging out deletes those.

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
- `full-plan.md` capability 2 (review-session upgrades) and capability 10 (visualization)
