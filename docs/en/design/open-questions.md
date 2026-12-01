# inka — Open Questions

Undecided items, with the current tentative stance and the work that will
settle each. Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/open-questions/).

## DSL and semantics

- **Multiset vs. set entries.** No example has wanted the same node twice in a
  `supporters:` or `defeaters:` list. Tentative: a set, with duplicates as an
  error. Revisit only if a real argument needs multiplicity.
- **Values typing and units.** Values accept any TOML value, rendered with its
  TOML spelling (`"0.05 deg (3σ)"`, `42`, `[1.5, 2.0, 3.25]`), so numeric
  parameters and vectors need no quoting. Whether units deserve structure is
  open. Guard: values are for shared literal constants — anything computed or
  verified belongs to an evidence provider, so values must not grow into a
  shadow one.

## Policy

- **Policy file format and location.** A dedicated file referenced from
  `inka.toml` is the leading option; format undecided. Settled by the policy
  language work.
- **Tag vocabulary.** Tags are free vocabulary today. Whether teams may declare
  a closed vocabulary (making unknown tags an error rather than relying on
  selector-side warnings) is open.
- **Who may release a hold.** The predicates are decided (`spec.md`,
  Recording), but they wait for the policy language. Until it exists the
  built-in rule applies: anyone may release.

## Evidence

- **bind description vs. statement duplication.** The description (human-side
  contract) tends to restate what the evidence claims. By design both are
  presented at approval; recorded as a writing-experience observation to watch.
- **veriq contract-hash scope.** How much of a Python function's context enters
  its contract hash. Settled by the veriq integration.
- **Environment-node granularity.** External libraries are currently imagined
  as a single lockfile-hashed environment node; whether finer granularity is
  needed is open.
- **Closure-hash limits.** Runtime-traced closures reflect executed paths only;
  native extensions are opaque (covered by the environment hash); data files
  read by evidence need explicit inclusion. Start without data-file capture and
  record it as a limitation.
- **graphcal as an input.** Whether [graphcal](https://graphcal.org/docs/) — a
  unit-aware, DAG-based reactive calculation language (`.gcl`) — can be chosen
  as an input to inka is an option under consideration. Nothing is decided:
  neither adoption nor the integration shape (an evidence provider alongside
  `veriq:` / `test:`, a source of shared values, or something else). If inka's
  operating discipline needs capabilities on the graphcal side (e.g. stable
  interface hashes or a machine-readable export), proposing them upstream as
  graphcal PRs is part of the option space.

## Audit and operations

- **Anchoring strength.** A record line removed after it was committed is
  detected against the git history, and finality rests on git and branch
  protection. Whether anything stronger is needed — a transparency log — is a
  reserved extension point, adopted if certification demands it.
- **How git history is read.** eval reads the parent commits of HEAD. Whether
  it does so through a library or by calling `git` is undecided; settled by
  the work that implements the check.
- **`--as` and the signing key.** The approver name must be the one the signing
  key is registered under. Tentative: `--as` stays and is checked against the
  key. Deriving the name from the key and dropping the flag is the
  alternative; settled by the signature work.
- **LLM-lint override UX.** A human override with a logged reason exists as a
  concept; its concrete interface is undecided.
- **Large assumption sets at approval time.** How to present a large aggregated
  assumption set in the approval UI (grouping, diff-only views) — build the
  naive version first and decide from use.
