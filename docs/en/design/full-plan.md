# inka — Full Implementation Plan (beyond the PoC)

Test evidence follows the [test evidence contracts](test-evidence.md). Producing and delivering
evidence JSON is the responsibility of the source repository and capsula; inka evaluates imported
evidence.

Capability areas that build on the PoC. The ordering below is
dependency-informed, **not a schedule**; nothing here commits to dates or
sequence beyond the stated dependencies.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/full-plan/).

## Capability areas

The areas are written in the terms that came with format 2 (#432) and that format 3, the only format inka reads
since #599, keeps: a node lists its
`supporters:` and `defeaters:`, a reviewer records `accept`, `resolved`, `hold`, `abstain`, `release` or `dismiss`
under `records/`, and an accept or a resolved is an *acceptance*. An area or a part of one that is done says
**Delivered** and names the issues that delivered it.

Format 2 itself came with the revision #406, outside these areas, and is delivered: `supporters:` and `defeaters:`
on every mode, and the side of each node (#408, #409, #410); the hash v2, whose local view holds the direct
defeaters (#411); record v2 under `records/`, with the local view stored beside each record (#412, #413);
acceptances matched by kind and hash, and holds that stay in force until a release ends them (#415, #416); the
counting rule, under which a defeater blocks the node that lists it until it is defeated (#417), and one place that
decides what can be recorded (#418); the check of records against the history (#420, #421); the labels on the
command line, the review walk and the registration of defeaters (#424, #425, #423); writing a defeater from a
review, in a terminal and in the browser (#426, #431); the Web UI of format 2 (#429, #430, #452); and the switch
that made format 2 the only format (#432). Signed records and `inka auth` (#467), the Web UI computing in the
browser (#468) and the Web UI opened directly in a browser (#469) are the parts of #406 still to come.

1. **Policy language.** A `.inkapolicy` file named by `inka.toml`, with roles,
   phases and rules: selectors (mode × id/namespace/`#tag`), predicates (`any`,
   `role`, `including`, `owner`, `holder`, `forbidden`) joined by `and` and
   `or`, and filters (`fresh`, `signed`, `frontend`). The policy is accepted in
   parts; `policy_hash` in a record on a node names the version it was made
   under, and in a record on a part the version it replaces (none for a first
   version or a restart), and the roles of its reviewer are read from it; a
   selector naming a tag no node carries warns (the tag-typo detector).
   Replaces the built-in `any(1)`
   ([Policy language](policy-language.md)). **Delivered** (#34): the language
   with its parser, formatter and editor support (#601); format 3 and the
   policy in the evaluation (#602); the review of the policy in the terminal
   and the Web UI (#605); `only: signed`, members named by `id(...)` and the
   conversion of names to accounts (#606); and format 3 as the only format
   (#599). Selectors that name a namespace, such as `power::*`, are not
   delivered (#600).
2. **Review-session upgrades.** Diff against the local view the reviewer last
   accepted; reviewer-side `until:` enforcement; a review session in the
   browser, served by `inka serve`, that presents each target as `inka review`
   does and records the same record ([Web UI](web-ui.md)). The
   no-subtree-expansion rule holds in any UI. **Delivered:** the review session
   in the browser (#340), brought to format 2 with the review walk, holds and
   defeaters (#406: #429, #430, #431, #452); the diff, from the local view stored beside each
   record (#406: #413, #425, #429). Reviewer-side `until:` is not delivered
   (#35).
3. **What-if evaluation.** `--forecast <phase>`, `--margin`,
   `--without-reviewer`, `--as-of`, `--diff-acceptances` — all thin wrappers
   that re-run the pure eval with substituted inputs. Not delivered (#36).
4. **LSP.** Workspace split (core / cli / lsp; core stays sync, no tokio);
   `lsp-server` + `lsp-types`; diagnostics, hover, inlay hints (the
   descriptions of supporters and defeaters at reference sites, and each
   block's side), read-only code lenses (established or not),
   goto/references, rename (the zero-invalidation demo). Semantic tokens
   supply rich description highlighting: the server parses each description
   range with a real CommonMark parser and emits tokens, superseding the
   deliberately simple TextMate grammar inside the editor. **Delivered**
   (#37); under format 2 the side as an inlay hint (#406: #435) and a rename
   that rewrites no record line (#406: #422); a rename of a block in a
   namespace, which changes the last segment of its id and rewrites each
   reference in the form it was written in (#618).
5. **Signatures and integrity.** A record signed over its canonical bytes by
   a key on the device, carrying the certificate of that key, and verified
   offline (`spec.md`, Identity); removed or changed record lines detected;
   phase transitions as accepted events (an accepted edit of
   `current` in the policy; an `eval-clean` predicate that requires a clean
   evaluation first is planned, and its meaning is open).
   **Delivered:** the check of record lines against the git history, by
   `inka eval` for one step and by `inka eval --since <commit>` for a range
   (#406: #420, #421). Signed records and `inka auth` are not delivered
   (#406: #467); nor is `eval-clean` (#474).
6. **Evidence-provider extensions.** Function-granularity test evidence
   (source-side adapter collection; reviewable source with CRLF-only normalization);
   execution-closure hashing recorded per evidence item, surfacing
   effective-content changes behind a stable interface as an eval warning,
   with an opt-in `closure-fresh` policy predicate for selective strictness.
   Signed CI attestations (OIDC/Sigstore) attach through the signature
   machinery.
7. **veriq integration.** A Python-side export (graph, statements, `assumes`
   references, contract hashes from normalized ASTs); the shared-assumption
   registry; identity-based aggregation of the total assumption set through
   interfaces; the bind hash's assumption slot filled; assumption-set diffs
   presented when a bind is accepted. Rust never parses Python — the JSON
   adapter is the entire seam.
8. **LLM lint.** A version-controlled prompt template; local-view-only review
   ("does the claim follow from its supporters taken together?", "what
   presupposes knowledge outside the view?"); `llm:<model>` attestations
   recording template hash and model id; an objection of the lint resolvable
   by a single human override with a logged reason. Not delivered (#41).
9. **Cross-project reuse.** Export/import of bundles (nodes + attestations +
   originating policy); trust clauses on the importing side; portability rules
   (structure acceptances travel; fiat must be accepted again; bind must be
   re-bound and accepted again). Depends on signatures. Not delivered (#42).
10. **Visualization.** The graph surface of the [Web UI](web-ui.md): the
    argument as cards carrying description and evaluation status, explored by
    expanding and collapsing from the objectives down; layout delegated to an
    existing JS graph library. The graph itself records nothing — a decision is
    only ever taken on a node's local view, under the Web UI's recording
    conditions. **Delivered** (#340, #348); under format 2 a defeater is drawn
    apart from a supporter (#406: #430).

## Standing technology choices

Hand-written recursive descent (no parser generator);
`lsp-server` + `lsp-types` (sync); `ed25519-dalek` + `ssh-key`; `ureq` for any
batch HTTP; `similar` for diffs; `insta` + `proptest` + `cargo-fuzz` for
testing. Deliberately absent: incremental-computation frameworks (full
recomputation until measured otherwise), async in core, and any binary format
— everything stays text.

## Discipline

- The dogfood argument is updated as each capability lands, and the review
  loop is re-run on it — the tool's own argument stays its first user.
- Golden-vector directories stay append-only; incompatible layout changes ship
  as a parallel v2, never in place.
- Fuzz the parser and normalizer early (malformed UTF-8, huge inputs, deep
  reference chains).
