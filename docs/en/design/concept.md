# inka — Concept

What inka is and the ideas everything else follows from.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/concept/).

## Problem

Assurance arguments for iteratively developed systems rot. Sign-offs are
ceremonies attached to documents; when something changes, either everything is
treated as invalidated or nothing is; an objection is forgotten once the text it
was raised on is edited; and the records are not machine-checkable.
inka makes the argument, its acceptances, its objections, and their
invalidation *code*: text in a repository, evaluated by a pure function.

## Core ideas

1. **There are only propositions.** A node is a proposition with a
   natural-language contract (its description). It is *discharged* in one of
   three modes, declared as the block keyword: `structure` (decomposed into
   supporters), `bind` (bound to machine-verifiable evidence), or `fiat`
   (accepted without argument; it has no supporters). An argument has one or
   more `objective` roots; each root's wording is itself a contract to be
   accepted — agreement on every root is recorded inside inka like everything
   else. Modes map one-to-one onto the kinds of record targets.

2. **Acceptances bind to the local view.** The local view of a node is its own
   rendered description + deadline annotations + the comments attached to it
   and to its entries + the descriptions of its direct supporters and of its
   direct defeaters — nothing deeper; in format 3 also its tags. Every record
   stores a hash of that view, and an acceptance counts for a node when its
   kind and hash equal the node's. Consequences: editing a description
   invalidates exactly the node's own acceptances and those of the nodes that
   list it, nothing else; adding a defeater to a node invalidates that node's
   acceptances only; renames and reordering invalidate nothing (IDs are not
   part of the contract, and neither are tags before format 3, in which a
   node's tags enter its hash, since a policy selects nodes by them), and two
   nodes with the same local view share their acceptances, though in format 3
   the rules of a policy, which select by id, may count a shared record for one
   of them and not the other; the cost of accepting again is proportional to
   the diff. A comment is a note on the element it is attached to and is shown
   at review, so it is contract content.

3. **Truth and validity are separated.** Whether evidence *passes* is machine
   truth, re-established by re-executing the evidence; eval only reconciles
   recorded results. Whether that evidence is *appropriate* for the proposition
   is human validity — the acceptance of the bind. Assumptions the evidence relies on
   aggregate through interfaces and surface at the evidence boundary.

4. **A counterclaim is a node in the tree.** A node may list *defeaters*:
   propositions that argue against it. A defeater is an ordinary node,
   discharged in the same three modes — asserted as a fiat, shown by evidence
   as a bind, or decomposed as a structure — and it may carry defeaters of its
   own, which answer it. Which way a node points is decided by the list it is
   named in, so every node belongs to exactly one side: the *pro* side, which
   the project wants to hold, or the *con* side, which it wants not to
   hold. A defeater stops the node it hangs from until it is *defeated*.

5. **Judgement semantics.** Four labels state a judgement. `accept` and
   `resolved` both agree to the shape of the argument in the local view, and
   say nothing of whether the nodes it lists are in a good state yet, so a
   node can be judged alone. The shape is the same for every proposition: it
   fails to stand if any one of its defeaters stands, and if any one of its
   supporters is missing. `accept`, on a pro-side node, agrees that the
   claim follows from its supporters taken together. `resolved`, on a
   con-side node, agrees that every ground listed is one the counterclaim
   cannot do without and that every answer listed, once established, answers
   it. The two differ in which way the judgement counts: a claim does not
   stand without an `accept`, while a counterclaim stands with no judgement at
   all and needs a `resolved` to fall. `hold` refuses the agreement, on either
   side. `abstain` states no judgement. A hold is not bound
   to one version of the text: it stays in force until a `release` record ends
   it with a reason, across edits, renames and the removal of the node it was
   raised on. No quorum overrides a hold, and nothing but a release ends one.
   The good state of a node — `established` on the pro side, *defeated* on
   the con side — is a fixpoint over the DAG, decided by one rule: the
   judgement on the node itself (an acceptance, and no hold in force on it) ∧
   the condition on the nodes it lists. That condition is an **and** on the
   pro side — every supporter and every defeater it lists is in a good
   state, and a bind's evidence passes — and an **or** on the con side:
   one ground of the counterclaim defeated, or one answer to it established,
   is enough. The evidence of a bind counts like a supporter on both sides,
   so for a counterclaim that is a bind, evidence that does not pass is
   enough as well. A defeater that lists nothing and has no evidence to fail
   can therefore never be defeated, which is why it stops its claim from the
   moment it is written. eval reads
   the working tree and the git history reachable from HEAD — no clock, no
   network — so the same working tree on the same commit always evaluates
   identically.

   There is deliberately no "any one of these supporters is enough" on the
   pro side. Alternatives of which one is expected to hold are variants of a
   design, and are managed outside inka — on git branches, say, with the
   variant whose binds pass first being merged. A claim that one of several
   things holds however the design changes is a claim of its own, and deserves
   a stricter bind of its own; an "or" also carries little meaning between
   propositions written in natural language. On the con side the same
   need is met without a new rule: grounds either of which is enough against a
   claim are written as separate defeaters of it, and since nodes are referred
   to by id, the structure they share is written once.

6. **Policy is reviewable text.** Which targets need whose acceptances, who
   may release a hold and which holds stop a node is written in a
   [policy language](policy-language.md): selectors (mode × id/namespace/`#tag`)
   and predicates (`any`, `role`, `including`, `owner`, `holder`, `forbidden`)
   joined by `and` and `or`, with filters (`fresh`, `signed`, `frontend`). There
   is no notion of the author of a node: whoever wrote it reviews it like
   everyone else. The policy is itself accepted, part by part, and a version
   becomes formal only under the rules of the version it replaces. Phases have a
   declared total order, in the policy; `fresh` compares recorded phases, never
   timestamps. Deadline annotations let authors declare debt that expires:
   `until: <phase>` on any node, its rationale written as a comment on it, plus
   `promote:` (which only ever accompanies an `until:`) to name the successor
   mode — `structure` or `bind` on a fiat, `structure` only on the objective.
   Expiry is hard — past the deadline no acceptance of the node counts, even
   freshly granted ones — so keeping things as they are requires visibly
   editing the annotation (a contract change), never a silent new acceptance.

7. **Values are contracts too.** `{$var}` in descriptions resolves from a TOML
   file; contracts are hashed *after* interpolation, so changing one requirement
   value precisely invalidates every contract that references it.

8. **Records are auditable.** Records are append-only jsonl, one
   self-contained record per line, carrying the phase at the time of the
   judgement, the front end it was made in, and — when signed — the signature and the
   certificate of the key that made it. A line, once written, is never
   changed or removed: a correction is a further record with a reason, and the
   earlier one stays readable. The local view a record refers to is stored
   beside it, so what was judged can be read without the history. The history
   itself is kept by git: a record line that was in a parent commit and is
   missing now stops the evaluation. A shared record is a line in a commit on a
   shared branch, and its finality rests on git and on the branch protection of
   the hosting service.

9. **Whose judgement it is can be checked, and nothing is kept to check it.**
   A person logs in with GitHub or Google and receives a short-lived
   certificate for a key that stays on their device; a signed record carries
   that certificate, so it can be verified offline against the issuer's public
   key that ships with inka. The repository holds no table of keys, and inka
   does not decide who may be a reviewer: that is left to whoever controls
   what gets into the repository. A record can also be written unsigned, under
   a name that is merely given; it is shown as not verified, and a project's
   policy can say, node by node, that such records do not count — as an
   acceptance, as a hold, or as a release alike. What needs "now" — an expired certificate, a stopped
   key — is checked online, before a shared branch, not by eval.

10. **A review is one thing, whichever front end it is held in.** A reviewer
    operates one of three front ends: a command-line program in a terminal, a
    Web UI served by a server on their own machine, and a Web UI opened
    directly in a browser, which works on a phone that has neither git nor a
    key file. The three use the same core and accept the same operations in
    the same order under the same rules. The Web UI opened directly in a
    browser reads and writes a branch on GitHub as the other two read and
    write the working tree, and what a reviewer decides there reaches the
    author as records on the branch the
    author works on. The author, a person or an LLM, answers by changing the
    argument, and the reviewer then looks again only at what changed.

## Lifecycle

A proposition typically starts `fiat` with `until:` / `promote:` and a comment
saying why (explicit, expiring debt), then becomes `bind` when evidence exists,
or `structure` when decomposed. A structure or bind whose grounds feel weak
carries a commented `until:` as an obligation to revise its supporters or
source by the deadline. Because a node binds only to the descriptions of the
nodes it lists, neither a supporter's mode change nor its annotations ever
invalidate the acceptance of the node that lists it.

An objection follows the same path. It starts as a hold with a free-text
comment. When it is a claim about the system rather than about the wording, it
is written into the tree as a defeater — a fiat at first — and the hold is
released with a comment naming it. The defeater becomes a bind when evidence
shows the counterclaim, and it is defeated when a defeater of its own is
established and the people holding it release their holds.
