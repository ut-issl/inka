# inka — Web UI

Invariants the Web UI holds. It is one application with two surfaces, built on the same shared model as every
other output: a **review surface**, where an approver walks the review queue and records decisions as
`inka review` does, and a **graph surface**, where the whole argument is explored.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/web-ui/).

## Screens

![Review surface: the queue in the sidebar, and one target's local view with the controls that record a decision under it.](assets/web-ui/review.png)

![Graph surface: the argument as cards, expanded from the objective down; collapsed cards say what lies below them.](assets/web-ui/graph.png)

![A selected card: its local view opens beside the graph, which stays in place.](assets/web-ui/graph-selected.png)

## Foundation

- The Web UI shows the shared argument view — the same projection every other output is built on — together
  with the review queue and the evaluation the core derives from it.
- Meaning is decided in Rust, once. The front end never parses the argument and derives nothing that carries
  meaning: no hash, no review state, no verdict, no queue order, no ordering or grouping of nodes. Those come
  from the core, through the server, exactly as `inka review` and `inka eval` read them. The front end decides
  only where things are drawn and what the viewer has open — layout, expansion, selection, search text.
- The data the server sends has one definition, in Rust. The front end's types are generated from it; the bundle
  holds no hand-written copy that could drift.
- The server keeps no state of its own. Every answer is derived from the repository's files at the time of the
  request, so the page and the command line never disagree about what the project says. A project that fails
  `check` is shown as its diagnostics, never as a partial argument.
- The Web UI changes two things and no others. It appends records
  (see [Recording a decision](#recording-a-decision)), and it adds a defeater to the argument: one new block and
  one entry in a `defeaters:` list (see [Raising a defeater](#raising-a-defeater)). Nothing in it edits text that
  is already in the argument, the values, the evidence, or an existing record.
- The argument is a DAG. Every node appears exactly once in the graph; a node with multiple parents is shown
  through edges, never by duplication.
- Rendering is deterministic: identity and ordering derive from the view's sorted block-ID order and from the
  queue's order, so the same repository content always renders the same pages.
- Implementation: the renderer is a single TypeScript front-end bundle (`web/`, the one source of these
  invariants), served by `inka serve` (Rust). The graph library is vendored into the bundle, not part of inka.

## The local view

The local view is the unit both surfaces present a node in. It is what an approval binds to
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
  content — no approval binds to it — and it is set apart from the description.
- A listed structure that is on hold says who holds it and not why. The comment on such a hold argues about how
  the structure is built from the nodes it lists, which the parent's local view does not show; quoted there it
  would read as a remark on the parent's content. It is read in the structure's own local view.
- The holds in force on the node itself are shown with the local view and apart from it: who placed each one,
  its comment, and the text as it was when the hold was placed. A hold whose own node is gone, and that is now
  in force here, says which node it was placed on. Holds are not contract content.
- A node the reviewer approved in an earlier version shows what has changed since the text they approved.
- Everything that enters the view hash is on screen without a hover, a click or a scroll inside a nested box:
  no contract content is reachable only through an interaction. The one exception is the exact spacing of a
  description — the whitespace and line breaks that rendering it as Markdown folds — which is read in the
  description's source (see [Contract text](#contract-text)).
- The header names the target (`<mode>:<id>`), its side — claim or defeater — and its
  [status](#node-status), and, for a queued target, its review state.
- The side of the node under judgement cannot be missed: besides the word in the header, the local view of a
  defeater-side node has a different background from that of a claim-side node. What Accept, Mark resolved and a
  hold mean depends on the side, so a reviewer must not have to work it out. The word carries it; the colour
  repeats it and never carries it alone. `inka review` does the same on the command line: the side is printed in
  the header, and coloured when the output is coloured.

## Node status

- Every node carries the verdict `inka eval` gives it. A claim-side node is Established or Not established. A
  defeater-side node is Defeater standing or Defeater resolved: whether it still stops the node it hangs from.
- A node that is not established is one of two things, and the two are told apart: *blamed* — it fails through a
  cause of its own, named as `inka eval` names it (no approval, Changed since accepted, On hold, Defeater
  standing, `until:` expired, evidence missing, evidence failed) — or unestablished only because something
  below it is.
- A hold whose own node is gone is named Hold without a target, wherever it is listed.
- A hold fails the overall result when it is in force on no node, or when one of its branches was lost: the
  node that listed the held node is gone and nothing recorded above it survives (`spec.md`, Evaluation
  semantics). Every node still carries its status, but the argument is not shown as established, and the page
  says which holds are the cause and, for a lost branch, which node it ended at. Such a hold stays listed until
  it is released or reattached, also after a reviewer has abstained on it.
- This status is what is shown wherever a node is named with a state: a card, a local view's header, a listed
  node in the local view of the node that lists it, a sidebar entry, a hover preview. It is always spelled out;
  colour repeats it and never carries it alone.
- The count `inka eval` prints — established nodes out of all nodes — is always visible.
- The review queue's states (unapproved, stale, approved by others, on hold, blocked) are the same validity
  function read from the approver's side, so a node's status and its place in the queue never disagree.

## Contract text

- A description is rendered as CommonMark. Comments, ids and evidence targets are plain text.
- Rendering never hides or alters contract content. Raw HTML in a description is shown as text, not
  interpreted. No remote resource is loaded: an image is shown as its alternative text and destination, and a
  link shows where it leads.
- The description's source — the interpolated, normalized text the hash is computed from — is one control away
  from its rendering. Rendering is for reading: every word of the description is on screen in it, but Markdown
  folds whitespace and line breaks, and those are contract content too. The source is where they are inspected,
  and this is the only contract content that takes an interaction to see.
- Text from the argument is never executed or trusted as markup beyond CommonMark; control and bidirectional
  override characters are neutralized as `inka review` neutralizes them.

## Review surface

- The queue is the one `inka review --list` prints: the same targets, grouped by state — unapproved, stale,
  approved by others, on hold, blocked — and ordered from the leaves up within each group.
- The queue is the reviewer's own. Every reviewer is entitled to judge every target, so a target that the
  approvals of others already establish stays in the queue of a reviewer who has not approved its current
  content, as approved by others, and leaves it when they do. A read-only server has no reviewer and lists no
  such target.
- A target on hold is listed for everyone with what resolves it: an approval does not end a hold, a release
  does. It stays in the queue of a reviewer who has neither released nor abstained on each hold in force on it.
- A session walks the targets that can take a decision — unapproved, stale, approved by others, and those on
  hold that the reviewer has yet to deal with — one local view at a time, in queue order. Blocked targets are
  listed with what resolves them and offer no decision.
- A stale target names who approved the earlier content; a target approved by others names who approved the
  current content; one on hold names who holds it.
- Any queued target can also be opened directly; the queue's order is a recommendation, not a gate.
- Progress — the position in the queue and what remains — is always visible.

### Holds without a target come first

A hold that fails the overall result — in force on no node, or with a lost branch — is not dealt with in any
one target's local view, so a session starts with them. Each is shown with who placed it, its comment and the
text as it was, and offers three operations.

- Release hold ends it.
- Reattach hold places it on a node the reviewer chooses, among the nodes of the hold's side: a new hold that
  quotes the old one, and a release of the old one that names the new (`spec.md`, Recording). For a hold with a
  lost branch, the node it is still in force on is among the choices; choosing it keeps the hold where it is
  and records its place afresh.
- Abstain leaves it in force. The session goes on to the queue, since the evaluation still runs, and the
  reviewer is not asked about that hold again; it stays in the list.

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
   was on screen when it was given.

### Words

The words say what an operation means in the place it is offered.

| Situation | Offered |
| --- | --- |
| A claim-side node | Accept, Place hold, Abstain |
| A defeater-side node that lists nothing yet and is not a bind | Place hold, Abstain, Answer defeater |
| A defeater-side node that lists a supporter or a defeater, or is a bind | Mark resolved, Not resolved, Abstain |

- Mark resolved is not offered on a defeater-side node that lists nothing and is not a bind: with nothing hung
  from it and no evidence to fail, it cannot be defeated. Otherwise Mark resolved records the judgement. The
  node is defeated when that judgement stands with no hold in force on the node, and one thing it rests on or
  is answered by is settled against it: a ground of it defeated, an answer to it established, or, for a bind,
  its evidence not passing.
- Not resolved records a hold; Mark resolved records a `resolved`; Accept records an `accept`.
- The other operations are named Change decision, Release hold, Raise defeater (write a defeater on this node),
  Answer defeater (hang a defeater from a defeater), Turn into defeater (write a defeater from a hold and
  release the hold) and Reattach hold (place a hold without a target on a chosen node).
- A target the reviewer has already judged offers Change decision, which asks for the reason and appends a
  further record.
- Release hold on a defeater that is not defeated says what the release leads to: the defeater can be removed
  from the argument without leaving a block behind only once every hold on it has been released, and the page
  says how many others remain and whose they are.

## Recording a decision

A decision recorded in the browser is the record `inka review` writes: the same fields, the same file, appended
by the same code path. Nothing in the record tells the two apart.

- **Opt-in.** Recording exists only when the server was started with an approver (`inka serve --as <approver>`).
  Without one the server offers no route that writes, and the Web UI is read-only throughout.
- **Identity is the server's.** The approver, and the key that signs, are fixed when the server starts, and the
  key must be the one registered for that approver; otherwise recording is refused at startup. The page shows
  who it records as at all times and cannot choose or change it.
- **Loopback only.** A server that records listens on a loopback address; asking for recording on any other
  address is refused at startup.
- **Own pages only.** A decision is accepted only from a page this server served for this run — another site
  open in the same browser cannot cause a record to be written.
- **The hash on screen.** A decision names the view hash of the local view that was displayed. The server
  records it only if that is still the target's current hash; otherwise nothing is written and the page shows
  the current content. An edit made while the page is open can never be approved unseen.
- **The whole local view.** A judgement is offered only on a local view shown in full, for a target that can
  take a decision. No control anywhere else — a graph card, a list entry, a hover — records anything.
- **The same rules.** What may be recorded is decided by the rules of `spec.md` (Recording), through the
  function the command line uses. A decision they refuse writes nothing, and the page says what is missing.
- **A reason where one is required.** A hold, a release, and a change of a decision already recorded each
  require a comment; a first accept or abstain may carry one.
- **Append-only.** One decision appends one record. No retraction, edit or deletion of a record is offered:
  changing a decision appends a further record, and a hold ends by a release, not by removing it.

## Raising a defeater

Raise defeater, Answer defeater and Turn into defeater write to the argument, under the same conditions as a
decision: opt-in, loopback, own pages, and a current view of the block being written next to.

- The new defeater is written directly after the block it argues against, and its id is added to that block's
  `defeaters:`. Nothing else in the source changes, and the result is in the canonical layout.
- The reviewer's hold on the new defeater is recorded in the same step, with the comment `raised in review`.
- Turn into defeater writes the defeater from a hold and releases that hold in the same step; the release's
  comment names the defeater.
- The write is what `inka review` makes: the same block, the same records, by the same code path.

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
- An edge whose list entry carries a comment shows that it does; the comment itself is read in the listing
  node's local view.

### Exploring

- In this section a node's *children* are the nodes it lists, supporters and defeaters alike.
- The graph hangs from its roots: the nodes no other node lists. They are the objectives the
  argument rests on and, when `inka check` warns of nodes no objective reaches, the topmost of those. Every node
  lies below at least one root, so none is left out of the graph.
- A root that no objective reaches is set apart from the objectives and marked as unreachable, as the warning
  says; it and everything below it are otherwise drawn and explored like the rest.
- The graph opens collapsed: the roots and their direct children are visible.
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
- The local view lists the node's parents as supplementary navigation, set apart from the content the approval
  binds to.
- Esc, or a tap on the empty background, clears the selection.

## Supplementary information

Context that helps a reviewer but is not part of what an approval binds to. It is always visually separate from
the local view's contract content.

- **Sidebar.** On both surfaces a sidebar lists the review queue and every node of the argument, and finds
  nodes by id and by description text. An entry shows the node's mode and status; choosing one opens the node.
- **Hover.** Hovering a reference to a node — a listed node in a local view, a parent, a sidebar entry, a
  clipped card — previews that node's mode, id, status and description. A preview never offers a decision, and
  nothing is reachable only through one.
- **Holds by tag.** The holds in force can be listed by the tags their nodes carried when they were placed.
- **Namespace.** A node's namespace is shown with its id wherever the node is named. Until namespace resolution
  lands, a node's namespace is its argument-file stem.
- **Links between surfaces.** A local view on the review surface can be located in the graph, and a queued
  node selected in the graph can be opened in the review surface.

## Not invariant

- Colours, card dimensions, how many lines a card shows before clipping, spacing, zoom behaviour, sidebar
  layout and keyboard shortcuts are presentation parameters, tuned freely; they are not invariants.

## References

- `concept.md` core idea 1 (the four discharge modes the cards make visible), core idea 2 (the local view an
  approval binds to), core idea 4 (defeaters and sides) and core idea 5 (the labels, and a hold that stays)
- `spec.md` Comments (presentation at review), Sides, Records (the record a decision appends), Recording (what
  may be recorded and when), Evaluation semantics (established, defeated and blame)
- `full-plan.md` capability 2 (approval-session upgrades) and capability 10 (visualization)
