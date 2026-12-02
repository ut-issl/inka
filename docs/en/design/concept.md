# inka — Concept

What inka is and the ideas everything else follows from.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/concept/).

## Problem

Assurance arguments for iteratively developed systems rot. Approvals are
ceremonies attached to documents; when something changes, either everything is
treated as invalidated or nothing is; an objection is forgotten once the text it
was raised on is edited; and the records are not machine-checkable.
inka makes the argument, its approvals, its objections, and their invalidation
*code*: text in a repository, evaluated by a pure function.

## Core ideas

1. **There are only propositions.** A node is a proposition with a
   natural-language contract (its description). It is *discharged* in one of
   three modes, declared as the block keyword: `structure` (decomposed into
   supporters), `bind` (bound to machine-verifiable evidence), or `fiat`
   (accepted without argument; it has no supporters). An argument has one or
   more `objective` roots; each root's wording is itself an approvable
   contract — agreement on every root is recorded inside inka like everything
   else. Modes map one-to-one onto approval targets.

2. **Approvals bind to the local view.** The local view of a node is its own
   rendered description + deadline annotations + the comments attached to it
   and to its entries + the descriptions of its direct supporters and of its
   direct defeaters — nothing deeper. Every record stores a hash of that view,
   and an approval counts for a node when its kind and hash equal the node's.
   Consequences: editing a description invalidates exactly the node's own
   approvals and those of the nodes that list it, nothing else; adding a
   defeater to a node invalidates that node's approvals only; renames and
   reordering invalidate nothing (IDs and tags are not part of the contract),
   and two nodes with the same local view share their approvals; re-approval
   cost is proportional to the diff. A comment is a note on the element it is
   attached to and is shown at review, so it is contract content.

3. **Truth and validity are separated.** Whether evidence *passes* is machine
   truth, re-established by re-executing the evidence; eval only reconciles
   recorded results. Whether that evidence is *appropriate* for the proposition
   is human validity — the bind approval. Assumptions the evidence relies on
   aggregate through interfaces and surface at the evidence boundary.

4. **A counterclaim is a node in the tree.** A node may list *defeaters*:
   propositions that argue against it. A defeater is an ordinary node,
   discharged in the same three modes — asserted as a fiat, shown by evidence
   as a bind, or decomposed as a structure — and it may carry defeaters of its
   own, which answer it. Which way a node points is decided by the list it is
   named in, so every node belongs to exactly one side: the *claim* side, which
   the project wants to hold, or the *defeater* side, which it wants not to
   hold. A defeater stops the node it hangs from until it is *defeated*.

5. **Judgement semantics.** Four labels state a judgement. `accept` and
   `resolved` both say "here the project is in a good state": `accept` on a
   claim-side node, `resolved` on a defeater-side node, where it means that the
   defeaters hung from the counterclaim have answered it. `hold` says the
   opposite, on either side. `abstain` states no judgement. A hold is not bound
   to one version of the text: it stays in force until a `release` record ends
   it with a reason, across edits, renames and the removal of the node it was
   raised on. No quorum overrides a hold, and nothing but a release ends one.
   The good state of a node — `established` on the claim side, *defeated* on
   the defeater side — is a fixpoint over the DAG, decided by one rule: the
   judgement on the node itself (an approval, and no hold in force on it) ∧
   the condition on the nodes it lists. That condition is an **and** on the
   claim side — every supporter and every defeater it lists is in a good
   state, and a bind's evidence passes — and an **or** on the defeater side:
   one ground of the counterclaim defeated, or one answer to it established,
   is enough. A defeater that lists nothing can therefore never be defeated,
   which is why it stops its claim from the moment it is written. eval reads
   the working tree and the git history reachable from HEAD — no clock, no
   network — so the same working tree on the same commit always evaluates
   identically.

6. **Policy is reviewable text.** Which targets need whose approvals, and who
   may release a hold, is written as selectors (mode × id/namespace/`#tag`) and
   predicates (`any`, `role`, `including`, `not-author`, `fresh`, `forbidden`,
   `holder`, …). Phases have a declared total order; `fresh` compares recorded
   phases, never timestamps. Deadline annotations let authors declare debt that
   expires: `until: <phase>` on any node, its rationale written as a comment on
   it, plus `promote:` (which only ever accompanies an `until:`) to name the
   successor mode — `structure` or `bind` on a fiat, `structure` only on the
   objective. Expiry is hard — past the deadline no approval of the node
   counts, even freshly granted ones — so keeping things as they are requires
   visibly editing the annotation (a contract change), never silent
   re-approval.

7. **Values are contracts too.** `{$var}` in descriptions resolves from a TOML
   file; contracts are hashed *after* interpolation, so changing one requirement
   value precisely invalidates every contract that references it.

8. **Records are auditable.** Records are append-only jsonl, one
   self-contained record per line, signed with the approver's key and carrying
   the phase at the time of the judgement. A line, once written, is never
   changed or removed: a correction is a further record with a reason, and the
   earlier one stays readable. The local view a record refers to is stored
   beside it, so what was judged can be read without the history. The history
   itself is kept by git: a record line that was in a parent commit and is
   missing now stops the evaluation. A shared record is a line in a commit on a
   shared branch, and its finality rests on git and on the branch protection of
   the hosting service.

## Lifecycle

A proposition typically starts `fiat` with `until:` / `promote:` and a comment
saying why (explicit, expiring debt), then becomes `bind` when evidence exists,
or `structure` when decomposed. A structure or bind whose grounds feel weak
carries a commented `until:` as an obligation to revise its supporters or
source by the deadline. Because a node binds only to the descriptions of the
nodes it lists, neither a supporter's mode change nor its annotations ever
invalidate the parent's approval.

An objection follows the same path. It starts as a hold with a free-text
comment. When it is a claim about the system rather than about the wording, it
is written into the tree as a defeater — a fiat at first — and the hold is
released with a comment naming it. The defeater becomes a bind when evidence
shows the counterclaim, and it is defeated when a defeater of its own is
established and the people holding it release their holds.
