# inka — PoC Implementation Plan

Test evidence follows the [test evidence contracts](test-evidence.md). Producing and delivering
evidence JSON is the responsibility of the source repository and capsula; inka evaluates imported
evidence.

The smallest implementation with which one person can experience the inka
system end to end.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/poc-plan/).

**Delivered.** The PoC was built under format 1, which format 2 replaced (#406, made the only format by #432).
This page describes the PoC in the terms of format 2 and says where format 1 differed, as history. The current
design is in the [specification](spec.md) and the [command line](cli.md).

## Goal

The following loop runs against the dogfood project
(`tests/fixtures/dogfood`):

1. Write the argument → `inka check` passes
2. Accept it yourself with `inka review` → `inka eval` is clean
3. Edit a contract (description or a value) → exactly the affected acceptances
   stop counting and appear in blame as changed since accepted
4. Accept again → clean again
5. **One real CI bind becomes established**: `hash_vectors_replay` names the
   test that replays the frozen hash golden vectors, and its evidence is what
   the Rust adapter emitted from a test run and capsula delivered (#75).
   Changing the test's contract body, its test-id or its required cases
   invalidates the acceptance of the bind, while a new result for the same
   interface, as after a change to the implementation only, keeps it and lets
   CI re-decide truth. The plan first named `local_view_hash_sound`, bound to a
   proptest file; that broad claim stays a fiat, and the bind is a narrow slice
   of it

Step 5 is the proof of concept for bind (machine truth / human validity).

## Scope

- **Loading**: lexer + recursive-descent parser for the decided syntax;
  `inka.toml`; the `argument/` convention (flat layout only — namespace
  resolution is out); `{$var}` interpolation before anything else consumes
  descriptions.
- **`inka check`**: graph construction (interning, adjacency, toposort,
  reachability) and the structural diagnostics; non-zero exit on error.
- **Hashing**: normalization + the four view-hash kinds (objective / structure /
  bind / fiat). The bind hash uses
  the evidence interface hash with an empty assumption slot. A minimal
  golden-vector set freezes the layout before real records are written. Format 2
  replaced this hash with the hash v2, whose local view holds the direct
  defeaters (#411).
- **Records**: a schema with `sig` left empty; jsonl read/write; the
  canonical-signing-bytes function (no signing yet). In format 1 these were
  the v1 records under `approvals/`; format 2 writes record v2 under
  `records/` (#412).
- **`inka review` (CLI, no TUI)**: queue of targets in five groups: not
  accepted, changed since accepted, accepted by others, on hold, and blocked;
  a per-target decision under `--as <reviewer>`,
  interactively or by a flag on a single target; append-only record writing.
  The queue and eval share one validity function. Format 1 had two labels,
  approve and decline (comment required); format 2 has `accept`, `resolved`,
  `hold`, `abstain`, `release` and `dismiss` (#424).
- **Policy**: built-in default only — every target needs `any(1)`. No policy
  language. An objection blocks: in format 1 a decline vetoed; in format 2 a
  hold stays in force until a release ends it (#416).
- **`inka eval`**: established fixpoint (each objective requires its own
  acceptance); detection of acceptances changed since accepted; the block of
  an objection; hard node-side `until:` expiry against the declared phase
  order (acceptances given after the deadline do not count either); blame
  output with per-cause reasons; non-zero exit when not clean.
- **Test evidence provider**: `test: "<test-id>"`; receive evidence JSON produced by source
  repositories and delivered through capsula, and evaluate imported evidence offline. Migrate and
  retire `ci:`. The [test evidence contracts](test-evidence.md) define the responsibility boundary.

## Explicitly out of scope

Signatures and anchoring; veriq integration; the policy language; TUI; LSP;
what-if evaluation flags; visualization; import/bundles; LLM lint; namespace
resolution; reviewer-side `until:` enforcement; diff display when deciding;
closure hashing.

Delivered since: the LSP (#37); visualization (#340); diff display when deciding (#406: #413, #425, #429).

## Testing the PoC itself

- Fixtures: dogfood (the loop's target) and aocs (parser/check load test;
  its binds stay unestablished without an export, which is correct).
- Broken-fixture suite firing each diagnostic once, snapshot-fixed (insta).
- Hash: golden vectors + property tests (idempotence; indent/trailing-space/
  CRLF invariance; newline and single-character sensitivity; supporter-order
  invariance for structure).
- Scenario tests: accept → edit → changed since accepted; value change → only
  referencing contracts changed; test-file change → bind invalidated; an
  objection → not established (a decline in format 1, a hold in format 2).

## Module layout (single crate)

```text
src/
  syntax/    // lexer, parser, AST, span
  model/     // graph, ID interning
  hash/      // normalization and view_hash (frozen)
  record/    // records (frozen)
  eval/      // established fixpoint, blame, built-in policy
  evidence/  // manifest-configured test evidence reading
  cli/       // check / hash / review / eval
tests/
  golden/    // hash and record vectors (append-only)
  fixtures/  // dogfood, aocs, broken variants
```
