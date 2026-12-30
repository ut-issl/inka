# inka web UI

The Web UI of an inka argument: a review surface that walks the review queue one local view at a time, a
graph of the whole argument, and, for a project with a policy, a page where the parts of the policy are
reviewed. Read-only unless `inka serve` was started with a reviewer; then the review
surface, and the local view beside the graph, record decisions and write the defeaters raised in them, the
policy page records on the parts of the policy, signed by the server when the session signs, and
those are the only things the Web UI can change.
This bundle is the single implementation of the Web UI invariants in
[`docs/design/web-ui.md`](../docs/en/design/web-ui.md) — behaviour described
there is decided here, and nowhere else.

Vite + React + TypeScript. What a library already does is left to it: descriptions are parsed and rendered by
`react-markdown`, routing between the surfaces is `react-router`'s, the graph's canvas — pan, zoom, edges,
cards as DOM elements — is React Flow's (`@xyflow/react`), the layout is computed by `elkjs`, the hover
previews are opened, closed and placed by Radix (`@radix-ui/react-hover-card`), and the graph surface's panes
are resized by `react-resizable-panels`. All are
vendored into the bundle, with the Inter typeface, so text measures the same on every machine.
`inka serve` ([#43](https://github.com/ut-issl/inka/issues/43)) serves the built
files and the project's files; the page is computed in the browser by the inka core built as Wasm
(`crate/inka-core-wasm`), and the server only reads, signs and writes. Nothing here parses or mutates the
argument: on a server that records, the UI writes only what the core wrote. Opening a recording page starts the
session: when the project has a defeater no reviewer registered, or a place no hold of the reviewer covers, the
core writes the registrations and the covering holds before any decision. A decision then writes its record, or
a defeater with its hold.

## Getting started

The bundle is always developed against a real `inka serve`: the dev server forwards `/api` to it and answers
nothing about the argument itself. Start one from the repository root, then the dev server:

```sh
# In one terminal, from the repository root:
cargo run -p inka-cli -- serve tests/fixtures/aocs   # http://127.0.0.1:8080

# In another, from web/ — as every npm command below:
npm install
npm run core                     # the core built as Wasm, which the page computes with (needs Rust)
npm run dev                      # http://localhost:5173
INKA_SERVE=http://127.0.0.1:9000 npm run dev   # when `inka serve` listens elsewhere
npm test                         # unit and component tests
npm run coverage
npm run e2e                      # browser tests (needs `npx playwright install chromium`)
npm run build                    # static bundle in ../crate/inka-cli/web-dist/, embedded by `inka`
```

Edit the project `inka serve` points at and reload the page: the page reads it again on every load.
`npm run e2e` starts its own servers, each on a port of its own, and never reuses one that is already running:
a read-only `inka serve` on the aocs fixture, a recording one on a throwaway copy of it, a recording one on a
throwaway copy of `e2e/fixtures/holds`, and a dev server in front of each. A fourth `inka serve` has no dev
server in front of it: it serves a bundle built for the run,
under the content security policy `inka serve` sets, on a throwaway copy of `e2e/fixtures/hostile` — a project
whose descriptions and comments try to run script and load outside resources.

## The interface with inka

The viewer consumes one payload: the **page**, which the core built as Wasm computes in the browser from the
files `inka serve` answers `GET ./api/files` with (`src/model/project.ts`). Its definition is in Rust —
`crate/inka-core/src/wire.rs` — and nowhere else. A page is either the argument or, for a project that fails
`inka check`, the findings that rejected it:

```jsonc
{ "kind": "argument",
  "established": 0, "total": 17,
  "nodes": [
    { "id": "detumble_ok", "mode": "structure", "namespace": "safety", "tags": ["safety"], "root": false,
      "parents": ["aocs_ok"],
      "children": ["detumble_convergence_ok", "mtq_authority_ok", "rate_sensor_available"],
      "below": 3, "blamed_below": 3,
      "status": { "state": "blamed", "reasons": [{ "cause": "missing_acceptance" }] },
      "review": { "state": "not_accepted" },
      "view_hash": "sha256:…",
      "local": { "description": "…", "children": { "comment": null, "entries": [ … ] },
                 "defeaters": null, … },
      "side": "pro", "situation": "pro", "holds": [] }
  ],
  "roots": ["aocs_ok"],
  "unreachable_roots": [],
  "order": ["aocs_ok", "detumble_ok", … ],
  "queue": { "walk": [ … ], "groups": [{ "state": "not_accepted", "targets": [ … ] }] },
  "unregistered": [], "uncovered": [], "failing_holds": [],
  "warnings": [], "deadlines": { … } }
```

```jsonc
{ "kind": "rejected",
  "findings": [{ "severity": "error", "message": "…",
                 "location": { "path": "argument/a.inka", "line": 3, "column": 5 } }] }
```

Everything that carries meaning arrives worked out: each node's parents, the parents-first `order`, the
verdict of `inka eval`, each node's side and the judgements it takes, the holds in force on it, the review
queue, and each node's local view. The bundle indexes
and draws; it derives none of it. Descriptions arrive interpolated; no `{$var}` reaches the viewer.

The page is computed on load from files read then, never cached or embedded in the served HTML: it is a
reading of the repository at the time of the request.

The page may be asked for with how the queue is narrowed and ordered, each value a list separated by commas:
`page?state=on-hold,blocked&tag=mass&namespace=power&order=roots-down`, which the core is handed as its queue
choice. The core arranges `queue` (and, under a filter by tag or namespace, `order`) and adds `listing`: what
was chosen, whether a filter is active, and the size of the whole queue. A choice it cannot read fails. The
bundle holds the choice and nothing else: it filters and orders no target.

### Recording a decision

`GET ./api/session` says who the server records as: `{ "reviewer": null }` on a read-only server, or the
reviewer — in the field `approver`, the name the record keeps — a session token, and, on a server that signs,
the certificate it signs under. On such a server the core in the page makes the decision on the files it read:

```jsonc
// The decision, as the core takes it:
{ "target": "detumble_ok", "view_hash": "sha256:…", "side": "pro",
  "decision": { "label": "accept", "comment": null } }
// → { "outcome": "recorded", "records": [ … ] } | { "outcome": "changed" }
//   | { "outcome": "refused", "message": "…" } | { "outcome": "failed", "message": "…" }
```

What it wrote is sent back, with the token in `X-Inka-Session`: on a server that signs, its new records to
`POST ./api/sign` first, then every file to `POST ./api/write` with the state of the snapshot it was computed
from. The server writes only if that state still holds; otherwise nothing is written and the outcome is
`changed`.

One thing the page asks the server to compute: on the policy page, the names in the roles of the policy
converted to accounts, as `inka policy accounts` converts them. It is `POST ./api/accounts`, with the token, the
state of the snapshot, the roles and whether GitHub is asked; the server writes the policy file only if it is
still what the page read (`docs/en/design/web-ui.md`, The policy page).

The label is one of `accept`, `resolved`, `hold`, `abstain`, `release`, `dismiss`, `reattach` and `raise`, the
last of which writes a defeater. A release, and an abstain on a hold, name the hold and no node. `view_hash` is
the hash of the local view that was on screen, and `side` the side the target was shown on; `changed` means
the target no longer has that content or is no longer on that side, so nothing was written and the page asks
for the current one. The request cannot say who is deciding.
The server refuses a request that is not addressed to it or does not come from one of its own pages, so in
development the proxy in `vite.config.ts` addresses requests to the real server and names it as their origin.

### Generated from Rust

Three things here are generated from the Rust definition and never edited:

- `src/generated/*.ts` — the TypeScript types of the page, one file per Rust type. The bundle is embedded in
  the `inka` that answers it, so the two always match, and nothing in `src/` re-states or re-validates the
  shape.
- `src/generated/standIns.ts` — the characters drawn as a stand-in instead of as written, from the one list in
  `crate/inka-core/src/stand_in.rs`.
- `fixtures/*.page.json` — the page for each of the two example projects, which the unit tests read.
  `src/model/fixtures.test.ts` holds them to what the viewer relies on.

`cargo test -p inka-core` fails when any of them is out of date. Regenerate them from the repository root:

```sh
INKA_UPDATE_GENERATED=1 cargo test -p inka-core
```

## Layout

```text
src/
  generated/  the page's types and the list of stand-ins, generated from Rust
  model/      the page, independent of any rendering
    view      the page's nodes by id
    modes     the order the discharge modes are listed in
    core      the core built as Wasm, loaded once
    project   the project's files, the page and a decision computed from them, signed and written
    source    the page, as the surfaces ask for it
    session   who the server records as, and recording a decision
    policy    the review of the parts of the policy, and recording on a part
    remembered what the viewer had open, kept in the browser per project
    queueChoice what the viewer chose for the queue, sent with the request for the page
    wording   how a status and a review state are spelled out
  text/       text from the argument as it is drawn: the stand-ins of the characters not drawn as written
  review/     the review surface: the queue, the walk over it, the decision controls
  policy/     the policy page: the version replaced, the parts that changed, the holds on parts
  graph/      the graph surface
    visibility which nodes are shown, given what is expanded
    layout     where the cards go: the question put to ELK, and its answer
    Card, CardGraph, GraphSurface
  components/ the local view, descriptions (Markdown and source), status pills,
              the sidebar (queue, all nodes, search), node references with their previews
  paths       where a node is found on each surface
  hooks/      the page and the session
e2e/          the same invariants, in a real browser
```

What the argument *is* and in what order it is presented is decided in Rust and arrives in the page.
Two things are decided here, both view state, both pure functions tested without a browser:
`graph/visibility.ts` says which nodes are on screen for a given set of expanded nodes, and
`graph/layout.ts` says where the cards go for given sizes.

## How the invariants are covered

Two suites, split by what each can see. Vitest covers everything that does not need a real layout engine: the
models, the review surface, and the two graph functions above. The graph's canvas needs a browser to measure
its cards, so Playwright covers it — and because the cards are DOM elements it asserts geometry (no two cards
overlap, a child is below its parent), never pixels.

| Invariant | Where it lives | Covered by |
| --- | --- | --- |
| Local view: what `inka review` prints, nothing deeper | `components/LocalView.tsx` | `LocalView.test.tsx` |
| Markdown hides nothing: raw HTML as text, no remote resource | `components/Markdown.tsx` | `Markdown.test.tsx` |
| Text becomes markup in one function; all other text is a text node | `components/Markdown.tsx` | `markup.test.ts` |
| Text from the argument or a record runs nothing, loads nothing | `components/Markdown.tsx` | `test/hostile.ts` |
| The same in a browser, on both surfaces, under the served policy | `e2e/fixtures/hostile` | `hostile.spec.ts` |
| Served under a policy with no inline script and no other origin | `serve.rs` | `serve.rs`, `hostile.spec.ts` |
| A description's source is one control away | `components/Description.tsx` | `LocalView.test.tsx` |
| Control and bidirectional characters drawn as code points | `text/shown.tsx` | `shown.test.tsx`, `standIn.test.ts` |
| Queue as `inka review --list`; walk in queue order | `review/ReviewSurface.tsx` | `ReviewSurface.test.tsx` |
| Status and review state spelled out, never colour alone | `model/wording.ts` | `LocalView.test.tsx` |
| A child says where it stands, and why when it is blamed | `components/LocalView.tsx` | `LocalView.test.tsx` |
| Decisions only on a recording server, on a whole local view | `review/ReviewSurface.tsx` | `ReviewSurface.test.tsx` |
| A decision names the hash on screen; identity is the server's | `model/session.ts` | `session.test.ts`, `serve.rs` |
| A hold needs a reason; one decision is one append | `review/Steps.tsx` | `recording.spec.ts` |
| Policy page: what `inka review --policy` shows and writes | `policy/PolicySurface.tsx` | `PolicySurface.test.tsx` |
| A record on a part is written with its stored version | `model/project.ts` | `projectPolicy.test.ts`, `serve.rs` |
| A signing session has a record on a part signed first | `model/project.ts` | `projectPolicy.test.ts`, `serve.rs` |
| Deterministic identity and ordering | `inka-core` `wire.rs` | its Rust tests; `fixtures.test.ts` |
| One card per node; a multi-parent node appears once | `graph/visibility.ts` | `visibility.test.ts`, `graph.spec.ts` |
| Visible iff a root or a child of an expanded, visible node | `graph/visibility.ts` | `visibility.test.ts` |
| Unreachable nodes drawn from roots of their own | `graph/visibility.ts`, `wire.rs` | `visibility.test.ts` |
| Layout is a function of sizes and edges; no overlap | `graph/layout.ts` | `layout.test.ts`, `graph.spec.ts` |
| Top-down: every child below its parent | `graph/layout.ts` | `layout.test.ts`, `graph.spec.ts` |
| A card carries mode, id, status and description | `graph/Card.tsx` | `graph.spec.ts` |
| A collapsed node says what lies below it | `graph/Card.tsx` | `graph.spec.ts` |
| A card records nothing | `graph/Card.tsx` | `graph.spec.ts` |
| The local view beside the graph takes the same steps | `graph/GraphSurface.tsx` | `GraphSurface.test.tsx` |
| After a decision there, the node stays selected | `graph/GraphSurface.tsx` | `recording.spec.ts` |
| Selecting a card opens its local view beside the graph | `graph/GraphSurface.tsx` | `graph.spec.ts` |
| Esc and a background tap clear the selection | `graph/GraphSurface.tsx` | `graph.spec.ts` |
| The panes' widths are dragged, and remembered | `graph/GraphSurface.tsx` | `graph.spec.ts` |
| Expansion, pan and zoom survive the review and a reload | `graph/GraphSurface.tsx` | `graph.spec.ts` |
| One search for both surfaces, remembered | `components/Sidebar.tsx` | `Sidebar.test.tsx`, `graph.spec.ts` |
| A draft only under its hash, gone once recorded or stale | `hooks/useDraft.ts` | `ReviewSurface.test.tsx` |
| Remembered per project; ids the page lacks are dropped | `model/remembered.ts` | `remembered.test.ts`, `serve.rs` |
| Revealing a node expands a path from a root down to it | `graph/visibility.ts` | `visibility.test.ts` |
| Parents are navigation, set apart from contract content | `components/LocalView.tsx` | `ReviewSurface.test.tsx` |
| Sidebar: queue, every node, search by id and description | `components/Sidebar.tsx` | `Sidebar.test.tsx` |
| Filters and order chosen here, applied by the core | `components/QueueControls.tsx` | `App.test.tsx`, `wire.rs` |
| A filter says so, with the size of the whole queue | `components/QueueControls.tsx` | `Sidebar.test.tsx` |
| The CLI and the page list the same for the same choice | `inka-core` `queue.rs` | `tests/wire.rs` |
| A preview offers no decision | `components/NodeReference.tsx` | `NodeReference.test.tsx` |
| Each surface leads to the same node on the other | both surfaces | `graph.spec.ts` |
| Read-only without `--as` | everywhere | `ReviewSurface.test.tsx`, `graph.spec.ts`, `review.spec.ts` |
