# inka — Policy Language

A project states, as text that is reviewed, whose agreement each part of the argument needs. When eval reports
the argument as established, the people so named have agreed. The statement cannot loosen unseen, and its own
text cannot make it impossible to change. It replaces the built-in rule, under which every target needs one
acceptance from anyone.

A project names its policy in `inka.toml` (see the [specification](spec.md), Project layout). Japanese version:
[日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/policy-language/).

## Why a language

Most of a policy is declarations. The requirement of a rule is not: it is an expression, such as
`any(2) and role(power-lead)`. Written as a string inside a configuration file, an error in it would be found
late and reported inside the string. A grammar of its own lets `inka check` and the language server report every
mistake with a file, a line and a column, and complete the names of roles, phases and tags. A policy is reviewed
like the argument, so it reads like the argument: the same comments, identifiers, `#tag` and `::` notation.

## The file

- One file per project, with the extension `.inkapolicy`, named in `inka.toml` by `file` in the `[policy]` table:

  ```toml
  [policy]
  file = "project.inkapolicy"
  ```

  The extension tells an editor and a hosting service, by itself, that the file is an inka policy.
- The path is taken from the project directory, and names one file outside `records/`. `inka check`, and every
  command that loads the project, reports an error of `inka.toml` for a path that is absolute, has a `..`
  component, is under `records/`, or names a directory. The error names the path and says why: the check against
  the history (Reviewing the policy) reads the policy file of a commit as one file beside the records. A path is
  read from a commit with everything under it, and a reading fails when one file of it is not in the repository,
  as in a partial clone. A policy file among the records would so leave the record lines uncompared, and a
  directory, or a name that a `..` steps back over, would leave the versions unchecked, for one missing file.
- The lexical rules are those of the argument: `//` line comments, identifiers matching
  `[A-Za-z_][A-Za-z0-9_-]*`, `::` for namespaces, and tags written as in the argument. Indentation and line
  breaks carry no meaning.
- A project without a `[policy]` table has no policy: every target needs `any(1)`, anyone may
  release a hold, every hold counts, and the project has no phases, so `until:` cannot be used.
- There is no notion of the author of a node. An argument is simply there, and the person who wrote a node
  reviews it and records a judgement like everyone else. A project that wants a second person asks for one with
  `any(2)`. Two reviewers are two people only as far as reviewers can be told apart (`spec.md`, Recording): an
  unsigned record carries a name that is merely given, so one person can count twice under two names. A project
  that relies on `any(2)` for two people writes `only: signed` as well.

## Example

```text
// Who holds which role. A role can be in charge of tags.
role power-lead for #power { alice, bob }
role thermal-lead for #thermal { "carol@example.com" }
role safety { erin, id(github:583231) }
role chief { dave }

phases { draft, pdr, cdr, qualified }
current pdr

// Every part of this policy is accepted by the chief.
accept policy {
    require: role(chief)
}

// Who the power leads are is settled by the chief together with a power lead.
accept policy role power-lead {
    require: role(power-lead)
}

// Advancing the phase needs a clean evaluation, the chief and the safety role.
accept policy current {
    require: eval-clean and role(chief) and role(safety)
}

// Two reviewers, one of them a power lead, for every structure tagged #power except the heritage design.
accept structure * #power except heritage_bus {
    require: any(2) and role(power-lead)
}

// A node joining two subsystems is accepted by either of them.
accept * #power #thermal {
    require: role(power-lead) or role(thermal-lead)
}

// From CDR on, every node carries an acceptance given at CDR or later, signed and made while looking at a page.
accept * when phase >= cdr {
    require: any(1)
    only: fresh(cdr), signed, frontend(browser, serve, review)
}

// No fiat is accepted from CDR on.
accept fiat * when phase >= cdr {
    require: forbidden
}

// A defeater on a #safety node is resolved, or dismissed, by the safety role.
resolved * #safety {
    require: role(safety)
}

// A hold is released by the reviewer who placed it, by whoever is in charge of a tag of a node it is in force
// on, or by whoever is in charge of a tag it was recorded with.
release * {
    require: holder or owner(node) or owner(hold)
}

// An unsigned hold does not stop a #safety node.
hold * #safety {
    only: signed
}
```

## Declarations

A policy is a sequence of declarations, in any order.

### `role`

`role <name> [for #tag ...] { <member>, ... }` names a set of reviewers, and optionally the tags the role is in
charge of. A role is declared once.

- A member is a reviewer name — an identifier, or a double-quoted string when it does not fit the identifier
  grammar, as an email address does not — or an account, `id(<provider>:<number>)`, as in `id(github:583231)`.
  The provider and the number are those a certificate carries (`spec.md`, Identity). The provider is `github` or
  `google`: no certificate names another, so another is an error, in a role and in `including(...)` alike.
- A name, written either way, must be one a record can carry as its reviewer name: ASCII letters, digits and `.`,
  `_`, `-`, `+`, `@`, with no `.` at either end, and not the name of a device on Windows such as `con`. A string
  such as `"Alice Smith"` matches no record, so it is an error, in a role and in `including(...)` alike.
- A member named by name is matched by the reviewer name of a record. A login name that was freed can be taken by
  another person, who then holds the role. A member named by `id(...)` is matched only by signed records whose
  certificate names that provider and that number, so it survives a change of name and cannot be taken over. The
  number is compared as it is written, digit for digit.
- A member named by `id(...)` is one reviewer of the role. An account that signs under two names, having changed
  its login name, holds the role once, where the counting otherwise tells the two names apart (`spec.md`,
  Identity). So does an account that the role names both by `id(...)` and by its name. An unsigned record under
  that name is from another reviewer, as it is everywhere. Where records of one account hold the role by name
  under one version of the policy and by `id(...)` under another, the account adds no reviewer to those counted
  by name, and takes none away: a record added never lowers the number.
- The roles a reviewer holds are read from the version of the policy their record was made under (see
  [Reviewing the policy](#reviewing-the-policy)).

### `phases` and `current`

`phases { <phase>, ... }` declares the phases in their total order, and `current <phase>` the phase the project is
in. Both appear at most once, and a policy that has one has the other. A project declares its phases nowhere
else (`spec.md`, Project layout).

- The `until:` of a block, the `when` of a rule and `fresh(p)` name phases of `phases`. A project without a policy
  has no phases, and `check` rejects an `until:` in its argument.
- The `phase` of a record is the `current` of the policy when it was written.
- Advancing the phase is an edit of `current`, accepted like any part of the policy. The order and the current
  phase are separate parts, so different people can be asked to accept each. A rule on `current` can also ask
  that the argument is established before the phase advances ([`eval-clean`](#eval-clean)).

### Rules

```text
<label> <selector> [held #tag ...] [when phase <op> <phase>] {
    require: <expression>
    only: <filter>, ...
}
```

- **Label.** `accept` rules apply to nodes of the pro side and `resolved` rules to nodes of the con side.
  `release` rules apply to holds and say who may end them. `hold` rules apply to holds and say which of them stop
  a node. `accept policy <part>` rules apply to the parts of the policy (see
  [Reviewing the policy](#reviewing-the-policy)).
- **Selector.** An optional mode (`objective`, `structure`, `bind`, `fiat`), then a pattern, then any number of
  tags, then an optional `except` with patterns. A pattern is `*`, every node, a full id, or a namespace followed
  by `::*`: `power::*` is every node under the namespace `power`, nested ones included. A namespace is written in
  full from the root and compared by whole segments, as the ids of the argument are: `power::*` matches
  `power::bus` and `power::heritage::cell`, and neither `powerful::bus` nor a node `power` at the root. A node
  matches when the mode and the pattern match, it carries every tag listed, and it matches no pattern after
  `except`.
- **Exemption.** An exemption is written on the rule it narrows, with `except`, and only by pattern: an id takes
  out that node, and a namespace, as in `except power::heritage::*`, every node under it. Each rule
  states its whole scope by itself: what a rule asks of a node is read from that rule alone. An exemption by tag
  is not offered, since adding a tag would then take a node out of a rule.
- **`held`.** In a `release` rule, `held #tag ...` selects holds whose record carries every tag listed — the tags
  of the node the hold was placed on, at that time.
- **`when`.** `when phase <op> <phase>`, with `<`, `<=`, `==`, `>=` or `>`, compared in the order of `phases`
  against `current`. A rule whose condition is false does not apply.
- **`require`.** The expression of [Requirements](#requirements). Required, except in a `hold` rule, which has
  none.
- **`only`.** Filters that narrow the records the rule counts (see [Filters](#filters)).
- **Heading.** The label, the selector, `held` and `when` are the heading of a rule. A rule is told apart by its
  heading, so two rules with the same heading are an error: what one heading asks is written in one place.

## Requirements

An `accept` or `resolved` rule is evaluated over a set of reviewers: those of the acceptances that count for the
node (`spec.md`, Evaluation semantics), after the filters of `only`. A `resolved` rule counts both `resolved` and
`dismiss`, since a dismiss counts as a resolved does. For a `release` rule the set is the reviewers of the
counting releases that refer to the hold. Reviewers are told apart as `spec.md`, Recording, defines the same
reviewer. A reviewer who released a hold more than once is one reviewer of the set, and satisfies a predicate by
any one of those releases: each carries the roles of the version it names, so a release made before joining a
role does not hide one made since, and one made in a role still counts after leaving it.

| Predicate | Satisfied when |
| --- | --- |
| `any(n)` | the set has at least `n` reviewers |
| `role(r)`, `role(r, n)` | at least `n` of them hold role `r`; `n` defaults to 1 |
| `including(a)` | the member `a` (a name or an `id(...)`) is in the set |
| `owner(node)` | one of them holds a role in charge of a tag the node carries |
| `owner(hold)` | one of them holds a role in charge of a tag the hold was recorded with; `release` rules only |
| `holder` | the reviewer who placed the hold is in the set; `release` rules only |
| `forbidden` | never |
| `eval-clean` | the evaluation passed when an acceptance of the set was recorded; rules on the part `current` only |

- Predicates combine with `and` and `or`. `and` binds tighter, and parentheses group. `or` says that either of two
  subsystems may answer.
- There is no `not`. A requirement is therefore monotone: one more reviewer never turns a satisfied requirement
  into an unsatisfied one.
- One reviewer may satisfy several predicates. `any(2) and role(power-lead)` asks for two reviewers of whom one is
  a power lead, not for three.
- In a `release` rule, `owner(node)` looks at the nodes the hold is in force on, and is satisfied by a role in
  charge of a tag of any one of them.
- `eval-clean` is the one predicate on the evaluation, and is asked of the part `current` alone (below).

### `eval-clean`

`eval-clean` lets a policy ask that the argument is established before the phase advances. It is written in the
requirement of a rule on the part `current`, as in `accept policy current { require: eval-clean and role(chief) }`,
and means: the evaluation passed when the acceptance of the new `current` was recorded.

- **Passes.** The evaluation *passes* when, with the replaced version in the place of the policy in the file,
  every node is in a good state, no hold fails the overall result, and that version is formal: what `inka eval`
  reports with the exit code 0.
- **Under which rules.** The replaced version is the formal version the acceptance names as its `policy_hash`.
  The argument is evaluated under its rules, in its `current` phase, the reviewers holding the roles their
  records give them. It is not evaluated under the version being accepted: the requirement would then depend
  on what it decides, and a version could loosen the rules it is held to. So the argument is established under
  the rules in force, in the phase that is being left: an `until:` that names that phase still counts, and a
  rule that applies only from the new phase on is not asked yet. A record on a node written while the proposed
  version is in the file names that version, which is not formal yet, and holds no role. So where a rule asks
  for a role, the nodes are accepted under the version in force, before the change of `current` is put in the
  file.
- **At recording.** An acceptance of `current` that names a version whose rule on `current` asks `eval-clean`
  is recorded only while the evaluation passes: the argument as it stands in the working tree, with the
  records of the store. Otherwise nothing is written, and the refusal says that the rule asks for a clean
  evaluation and what is not established, in the lines of `inka eval`. The version named is read from the
  policy in the file when it is that one, as on a part of a version that is formal already, whether or not
  the store holds its copy. Every such acceptance is held to it,
  whoever gives it and whatever else the requirement asks: under `eval-clean or role(chief)` the acceptance of
  the chief is refused too while the evaluation fails. A hold, an abstain, a release, and an acceptance of
  another part are not held to it.
- **At evaluation.** The evaluation is not made again. `eval-clean` is satisfied when the set has an
  acceptance: each acceptance of `current` that names the replaced version was recorded while the evaluation
  passed. The other predicates are asked of the same set as everywhere, so `eval-clean and role(chief)` is
  satisfied once the chief has accepted. An edit of the argument made later, or a record added later, takes
  nothing back: the phase that was advanced stays advanced, the policy stays formal, and the argument is
  reported as not established like any other.
- **Against the history.** The evaluation trusts the record, and a record is data that anyone who can write to
  the repository can add. The check against the history verifies it: the commit that adds such an acceptance
  is evaluated, and the step fails when it does not pass ([Reviewing the policy](#reviewing-the-policy), the
  check against the history). A record written by hand, or by a tool that did not evaluate, so fails the
  checks of its pull request.
- **Where it is written.** Only in a rule that selects the part `current` and no other: `accept policy
  current`. In a rule on nodes or on holds, and in a rule on the policy with no part or with another part, it
  is an error of `inka check` at the predicate, and the evaluation reads such a rule as met by nothing. What
  the predicate is asked of is so read from the heading of its rule.
- **Where nothing is asked.** A first version and a restart replace no version, so no rule is asked of their
  `current`. A version whose rules do not ask `eval-clean` holds the acceptances that name it to nothing,
  whatever the version being accepted asks: that version asks it of the change after it.

## Filters

`only` lists filters. A record the filters of a rule leave out counts for nothing under that rule, whatever its
label.

| Filter | Keeps a record when |
| --- | --- |
| `fresh` | its recorded phase is the current phase |
| `fresh(p)` | its recorded phase is `p` or later |
| `signed` | its signature is verified (`spec.md`, Identity) |
| `frontend(f, ...)` | it was made in one of the front ends listed: `browser`, `serve`, `review`, `review-args` |

`until:` and `fresh` both speak of phases, from opposite ends. `until:` is written bottom-up, in the argument, on
one node: this is provisional, and stops counting after the phase named. `fresh(p)` is written top-down, in the
policy, over every node selected: each has been confirmed at `p` or later. A record whose phase `phases` no longer
lists, as after a phase was renamed or removed, cannot be shown to be at `p` or later, so `fresh(p)` leaves it out.

A reviewer can put an `until` on their own accept, resolved or dismiss as well (`spec.md`, Records): that one
record stops counting after the phase named, as the acceptances of a node do after its `until:`. It is not a
filter and no rule writes it, but a record it leaves out is said with those the filters leave out, with its
`until` and the current phase as the reason. A record whose `until` names a phase `phases` no longer lists
cannot be shown to be within it, and is left out as `fresh(p)` leaves out a record whose phase is not listed.

Which records count is decided per node and rule, not once for the whole project. eval and the review show how
many records the filters left out; with `--verbose` they list each, with the reason. Leaving records out only
ever reduces what counts, so the full list is an option.

- **What is counted.** A record is counted once for each node it is left out on, or, for a release, once for
  the hold it refers to: an acceptance the filters of an `accept` or `resolved` rule applying to its node leave
  out, a hold the `hold` rules of a node it is in force on leave out, and a release of a hold in force the
  filters of a `release` rule on the hold leave out. A record one rule leaves out and another keeps is counted,
  with the rule that leaves it out. An acceptance is counted whatever else stands on its node; a release of a
  hold that has ended is not.
- **How it is said.** Without `--verbose`, one line after the blame and the holds:
  `records left out by the policy: 3 (--verbose lists them)`, and nothing when there is none. With it, each
  record with the rules that leave it out and the filters it does not pass:
  `` accept by ? bob in inka review on cell: left out by the rule `accept fiat *` of the policy: not
  frontend(browser), signed ``; a release reads `release by … of hold sha256:…: …`. `inka eval --json` always
  gives them as `left_out`. The commands are described in `cli.md` (Records left out by the policy), the page in
  `web-ui.md` (The local view).

## Holds

- **Who may release.** A hold ends when the counting releases that refer to it meet every `release` rule on the
  hold. Until they do, the hold stays in force, and the blame says which rule is not met: after what it says of
  the hold, `` ; the releases do not meet the rule `release *` of the policy ``, once for each such rule, and nothing
  while no release refers to the hold. With no `release` rule on a hold, any one counting release ends it.
- **Which rules are on a hold.** A `release` rule is on a hold when its `when` holds, the hold was recorded with
  every tag after `held`, and its selector selects a node the hold is in force on. A hold in force on no node is
  selected by the node it was placed on, as its record describes it: its kind, its id, and the tags it was
  recorded with.
- **Who may reattach.** Reattaching a hold writes a new hold and a release of the old one (`spec.md`, Recording).
  It is refused, and nothing is written, when a `release` rule on the old hold would never count that release:
  the filters of the rule leave it out, no predicate of its requirement counts its reviewer, or the rule has no
  `require:` and so lets no one release. A predicate
  counts a reviewer when they are one of those it asks for, whatever its number: `any(n)` counts everyone,
  `role(r, n)` whoever holds `r`, `including(a)` the member `a`, `owner(node)` and `owner(hold)` whoever holds a
  role in charge of such a tag, `holder` the reviewer who placed the hold, and `forbidden` no one.
  - `and` and `or` are not told apart: under `any(2) and holder` a second reviewer is needed as the holder is,
    and either reattaches. A release that no predicate counts leaves every predicate as it was, whoever else
    releases, so it could never help to end the hold, and the reattachment would only add a hold.
  - A release that a predicate counts is recorded, also where the rule is not met yet: under `any(2)` or
    `role(r, 2)` it is one of the releases the rule needs, and the old hold stays beside the new one until the
    others are recorded. The test asks about each predicate alone and so errs toward recording: under
    `any(1) and holder` the reattachment of another reviewer is recorded, though the holder's release alone
    would end the hold.
  - The release is judged as the record it would be: with the roles of the version of the policy it names, the
    current phase, the front end and the signature of the session, and the hold where it is in force now. A
    session whose device has only a certificate is judged as the record its key will sign, as a registration
    is (Defeaters, below).
  - The refusal names each such rule, in the order of the file, and says why:
    `` the hold sha256:… is not reattached by `dave`: reattaching releases it, and the rule `release *` (no
    predicate of `holder` counts this reviewer) of the policy would never count that release, whoever else
    releases the hold ``; for a filter, `` `release *` (only: signed leaves the release out) ``.
  - With no `release` rule on the hold, and without a policy, anyone reattaches. A release on its own is not
    refused in this way: it adds no hold, and is recorded as before.
- **Which holds stop.** A `hold` rule selects nodes and filters the holds on them with `only`. A hold left out
  stops nothing. With no `hold` rule on a node, every hold on it counts. A hold counts only when it passes every
  `hold` rule on its node.
- **A hold left out is still listed.** It stays wherever the holds in force are listed, marked on each node it is
  left out on with the rule that leaves it out: `` left out by the rule `hold * #power` of the policy: it
  stops nothing here ``. Whether it fails the overall result is decided as for any hold, by where it is in force.
- **Defeaters.** The registration of a defeater is a hold on it, so it follows the `hold` rules of the defeater. A
  defeater whose only holds are left out is not registered. A session does not write a registration hold that
  those rules would leave out, since it would register nothing and another would be written at every start; it
  says so instead, with the rule and the filters the hold would not pass, and the defeater waits for a session
  whose hold the rules keep. Where the device of the session has only a certificate, and the key signs the
  hold after the core drafts it, as under a page, the hold is judged as the record that key will sign: `signed`
  keeps it (`spec.md`, Recording).
- An acceptance rule asks for more the more rules there are. A `hold` rule asks for less: it reduces the holds that
  count. It is a part of the policy like any rule, so adding one changes the list and needs its acceptance (see
  [Reviewing the policy](#reviewing-the-policy)).

## How rules combine

- Every rule that matches a target and whose `when` holds applies, and the target is satisfied when all of them
  are. There is no order between rules, and no rule overrides another.
- A node of the pro side to which no `accept` rule applies — none matches it, or none whose `when` holds — needs
  `any(1)`; so does a node of the con side to which no `resolved` rule applies.
- A policy replaces only the test of whether a target has the acceptances it needs, and which holds count. The match
  on the view hash, the expiry of `until:`, evidence, and the force of a counting hold are unchanged.
- The evaluation reads only the repository: the policy in the file, the versions stored beside the records, and
  the records. It reads no clock and no network.

## Reviewing the policy

A policy is accepted like the argument, part by part, and its acceptances are records (`spec.md`, Records). One
acceptance of the whole file would invite accepting without reading.

- **Parts.** A part is one declaration — a role, `phases`, `current`, or a rule — or the *list*: the headings of
  all declarations, without their bodies. The heading of a role is its name. Editing the body of a declaration
  changes the hash of that declaration only. Adding or removing a declaration, or changing a heading, changes
  the list. A reviewer is asked about the parts that changed, and removing a rule, which loosens the policy,
  cannot go unseen.
- **Who accepts which part.** `accept policy [<part>] { ... }`, where `<part>` is `role <name>`, `role *`,
  `phases`, `current`, `list`, or `rule` with an optional pattern and tags. `rule` alone selects every rule;
  with a pattern or tags it selects the rules whose pattern lies within it and whose selector names every tag
  given. Every pattern lies within `*`, an id within itself, and within a namespace the ids under it, the
  namespace itself and the namespaces nested in it. With no part, the rule applies to every part. Rules on the
  policy combine as all rules do, and with none applying, `any(1)` applies.
- **Versions.** Each canonical form is a *version* of the policy, named by its hash. Recording on a part stores
  the canonical text of the version under `records/policies/`, so every version that was ever accepted can be
  read without the history.
- **What the evaluation reads.** The policy in the file, the stored versions and the records, and nothing else.
  Nothing is compared by time or by order. A record is data that anyone who can write to the repository can add,
  so what follows holds for any set of well-formed records.
- **Formal versions.** A version V is *formal* exactly when there is a replaced version P — none, or a version
  that is itself formal — that an acceptance on a part of V names, such that every part of V either is in P with
  the same hash, or has acceptances that name P and meet P's `accept policy` rules, with P's roles. With no P,
  `any(1)` is asked of every part. The formal versions are the least set this gives, starting from none: versions
  that name each other in a circle are never formal by that alone. A version therefore cannot loosen the terms
  on which it becomes formal. A hold in force can keep a version from being formal (Holds on parts, below).
- **The replaced version.** A record on a part names, as its `policy_hash`, the version the policy in the file
  replaces. Whoever records states it. The core checks only that the version named is formal, and refuses the
  record otherwise. `null` is stated for a first version or a restart. On a part of a version that is already
  formal, a record names that version itself.
- **What the evaluation does not do.** It does not find a latest version, does not put branches in an order, and
  does not decide which of several formal versions a change should replace. Choosing the replaced version is the
  reviewer's act. Proposing one, such as the version of the policy in the parent commit, is a front end's.
  What holds the choice to the parent commit is the check against the history, below.
- **Cases.** Each follows from the above, with nothing added for it.
  - *A first version.* No version is formal. Its records name `null`, and it is formal once every part has an
    acceptance.
  - *A restart.* Records name `null` while a version is formal. The version becomes formal as a first version
    does. The check against the history fails the pull request that contains it.
  - *Two branches that replace the same version.* The records of each name that version, and after a merge both
    are formal. The merge keeps the version of the branch it is made on, and a later change replaces that one: the
    check against the history fails a step that puts the other in the file.
  - *A part taken back to an earlier text.* The acceptance of that part names the version being replaced. It is
    also on a part of the earlier version, which is formal already and does not need it. It counts for every
    version that has the part with that text and replaces the version named, so one acceptance can make more
    than one such version formal.
  - *A record written by hand.* It counts only toward replacing the version it names, under the rules and roles
    of that version, and only when that version is formal. One that names a version that is not formal counts
    for nothing and holds no role.
  - *A hold placed by hand.* It can keep versions from being formal and can make none formal, and only a release
    ends it (Two holds on one part, below). One that names no formal version, on a part a formal version has,
    fails the check against the history in the step that adds it.
- **What counts for a part.** Of the judgements on a part that name the replaced version, each reviewer's last one
  counts, when it is an accept. A later judgement of the same reviewer that names another version does not take
  back an acceptance that names this one. A stored version whose text does not read as a policy is never formal,
  and a stored version whose text does not hash to its name stops every reading of the records, as a broken
  record line does.
- **Holds on parts.** A reviewer can hold a part, as a node, to stop a version they object to. A hold names, as
  every record on a part does, the version that is being replaced, or the version in the file itself once that
  one is formal. While the hold is in force, the version it names and the versions that one rests on — the
  version it replaced, the one that one replaced, and so on — stay formal, and every other version that has the
  part with that hash is kept from being formal, whether the part changed or not. So a version that was formal
  when the hold was written stays formal, and eval reports the hold; a hold that names no version, or one that
  is not formal, keeps every version that has the part from being formal, and where a formal version has that
  part the check against the history fails the step that adds it. A version does not rest on one that is
  formal only with it: the acceptance of a part taken back names the later version and is on a part of the
  earlier one, and a hold that names the earlier version does not let the later one stay. Nothing here compares
  versions in time. `hold` and `release` rules select nodes, so on a part every hold counts and any one counting
  release ends it.
- **Two holds on one part.** Each hold in force is read alone, and a version that one hold lets stay is still
  kept out by another that does not. Two branches that each adopted a version and each placed a hold on the same
  unchanged part therefore keep out, once merged, each other's version: neither is formal, the version both
  replaced stays formal, and the records that name either hold no role until a release. Eval reports the policy
  as not accepted and names both holds; releasing one makes the version the other names formal again. Stopping
  wins because a hold is ended only by a release. Nothing orders two holds from two branches, so neither can be
  said to have been placed after the version the other names was formal. And if staying won, a hold could be
  undone without a release, by placing a second hold that names the version it stops.
- **Rules from now, roles from then.** What a target needs is read from the policy in the file. The roles an
  reviewer holds are read from the version named by the `policy_hash` of their record. An acceptance by someone who
  was the chief stays the chief's acceptance after they leave the role, and an acceptance given before joining a role
  does not count for it. A record that names a version that never became formal holds no role. To have a role
  confirm again from a phase on, a rule uses `fresh(p)`: records made before `p` no longer count, and those made
  since carry the roles their reviewers held when they made them. A rule cannot ask for the roles of the present
  version instead.
- **A policy that is not formal.** eval computes with the policy in the file, reports that the policy is not
  accepted, and does not report the argument as established. It reports what the version in the file lacks to
  replace each version that an acceptance of one of its parts names, when the version named does not have that
  part with that hash: the parts whose acceptances are missing, and the rules they do not meet. It reports the
  same under no policy when an acceptance that names no version is on a part that no formal version has with
  that hash. When a version so named is not formal itself, eval says so, with the holds that keep it out: those
  on its own parts, and, apart from them, those on the parts of each version it rests on that a hold keeps out,
  under that version. When there is none to report, it says that no acceptance of a part names a version to
  replace yet. The holds in force on the parts of the version in the file come last. Records on nodes written
  meanwhile name that version, and hold its roles once it is formal.
- **The first version and a restart.** The first version is accepted under no policy: the acceptances of its parts
  carry `null`, and `any(1)` applies. Who may start a policy is decided, as who may be a reviewer is, by the
  permissions of the place that hosts the repository. When everyone the rules ask for has left, the policy can be
  accepted again in the same way, as a *restart*. Records that name earlier versions keep the roles of those
  versions. An earlier acceptance with `null` of a part whose text is unchanged counts for the restart as well:
  under `any(1)` anyone who is still there could give it again, so asking for it again would protect nothing.
  What guards a restart is the check against the history below.
- **The check against the history.** The check of record lines against the parent commits (`spec.md`, Evaluation
  semantics) also checks versions. It holds each commit to its parents: the record lines the commit adds, and the
  policy in its file, against how the versions stand in the commit and in each parent. From one commit alone, a
  record that names an old version because it is old cannot be told from one written today under that name by
  someone who has left a role; a step can tell, since it has the line in the commit and in no parent. This is where
  the choice of the replaced version is held to the parent commit, and it is the only guard against a restart,
  against a formal version of another branch put in the place of the one in force, and against a record that
  names a formal version that was replaced already.
  - *What a state gives.* A commit gives two facts by itself, read from its policy file, its stored versions and
    its records on parts as the evaluation reads them from the working tree. The first is which versions are formal
    in it, the holds in force counted. The second is which versions a version *rests on*: the version it replaced,
    the one that one replaced, and so on, read from the acceptances without the holds. No state says which version
    is the latest, and no rule below asks for one.
  - *Replaced.* A version has been *replaced* in a state when a formal version of that state, other than itself,
    rests on it. The version in the file of the state, when it is formal there, is the exception: it is the policy
    of that state, whatever rests on it.
  - *A record on a node.* An added line fails when the version it names has been replaced both in the commit and
    in the parent. A pull request that replaces P by Q, squashed into one commit, may carry records written under
    P: P has not been replaced in the parent, and the pull request passes.
  - *A record on a part.* An added line fails when the version it names has been replaced in the parent. The
    acceptances that replace P by Q name P, which has not been replaced in the parent, and pass. A record on a part
    of a formal version names that version itself, and passes only when no parent marks that version as replaced:
    being formal is not enough, since a version that Q replaced stays formal as a stored version, and a new record
    on a part of it fails. An acceptance that names P and arrives after Q is formal in the parent fails, and is
    recorded again with a version that has not been replaced. So someone who has left a role cannot state the
    version in which they held it as the one a new change replaces: the evaluation alone would count their
    acceptance, and this step fails.
  - *A hold on a part.* An added hold fails when it names no version, or a version that is not formal in the
    commit, while a version that is formal in the commit or in a parent of it has a part of that name. Whether
    the version the hold names is formal is read as the evaluation reads a hold, without the holds; which
    versions have the part is read with the holds counted, and in the parents too, since the hold itself keeps
    the versions that have the part with that hash from being formal in the commit. Such a hold lets no version
    stay: it keeps the version in the file from being formal, and the version that one replaced would count as
    not replaced, so that a record on a node by someone who has left a role, naming that version, would pass.
    But for a restart, the recording never writes one where a formal version has the part: there it names the
    version being replaced, or the version in the file once that one is formal. A hold is added when no parent
    has the record: a line that writes again a record a parent has is not one. Three holds pass: one that names a formal
    version; one on a part that no formal version has, as while a first version is founded, or on a new part;
    and a release or an abstain of a hold, which keeps nothing out. A hold placed while a restart is reviewed
    names no version and is on parts the formal versions have, so it fails the step that adds it, as the
    restart fails the step that makes it.
  - *An acceptance of `current` under `eval-clean`.* An added acceptance of the part `current` fails when it
    names a version, stored in the commit, whose rule on `current` asks [`eval-clean`](#eval-clean), and the
    commit does not pass the evaluation under that version. What is evaluated is the commit that adds the line,
    and nothing of the working tree: its argument under `argument/`, the values and evidence files its
    manifest names, its records and its stored versions, with the version the acceptance names in the place
    of its policy file. The recording evaluated the working tree before the line was written. The commit
    holds that line and whatever else it adds: the records written since count, and those that name the
    proposed version hold its roles once the commit makes it formal. Which commit adds the line is read from
    the history as it is: after a squash or a rebase it is the new commit, evaluated with what that one holds.
    An acceptance a parent holds already, written again on a line of its own, is not evaluated again: a record
    an earlier commit added is trusted as every earlier commit is, since the step that added it is where it
    was checked. The commit is evaluated by the inka that runs, whichever `inka-version` its manifest names,
    as every part of this check reads a commit.
    The argument, the values and the evidence are read from a commit for such a step only. Where they cannot
    be read, the step is reported as not checked, as a step whose records cannot be read is: a file that is
    not in the repository, a symbolic link or a submodule where one of them goes, a values or evidence file
    named by an absolute path or with `..`, evidence the commit does not hold, or files that do not load as a
    project. A project that advances its phase under `eval-clean` therefore keeps in the repository what its
    evaluation reads.
  - *A restart.* A step fails when the version in the file of the commit is formal, the parent has a formal
    version, and the version in the file is not formal in the parent and rests on no version that is formal in the
    parent. A first version passes, since the parent has no formal version. The holds are counted on both sides, so
    a restart that a hold keeps from being formal is made by the step that releases the hold, and fails that step
    alone.
  - *A version put back.* A step fails when the version in the file of the commit is formal and has been replaced
    in the parent.
  - *The version in force.* The version in force in a state is the version in its file, when it is formal there. A
    step fails when the version in the file of the commit is formal and is neither the version in force in the
    *first parent* of the commit nor based on it, that is, resting on it by the acceptances the commit itself
    holds. So with a version A in the file, a step cannot put in the file a formal version B that replaced the
    same version as A did: nothing was accepted under A, and the rules of A would be dropped by the reviewers of B
    alone. Which parent is the first is read from the structure of the commits, and no time is compared. A version
    that is not formal yet is a proposal and passes, and the step that makes it formal is held to this rule. Where
    the version in the file of the first parent is not formal, or the first parent has no policy file, the formal
    versions of the first parent that have not been replaced count as in force, and the version in the file of the
    commit must be one of them or be based on one. A first parent that has no formal version, or no policy, says
    nothing. A step that is a restart, or that puts a version back, is reported as that alone. To resolve a
    failure, the change of the branch is made again on top of the version in force: the policy is written from
    that version, and its changed parts are accepted in records that name that version as the one replaced.
  - *A removed policy.* A step fails when it takes the policy away where the parent has a policy and a formal
    version: it has no manifest, or its manifest names no policy.
  - *After a restart.* In a state whose version in the file is formal, a version that is formal by its acceptances
    and has nothing in common with the version in the file counts as replaced: neither rests on the other, and
    they rest on no same version. Such a version was formal before the restart. So a record added later that names
    one fails, and so does a step that puts one back in the file; the records that were there already keep the
    roles of their versions. No mark says which versions those are.
  - *A merge.* A line is added by a merge when no parent has it. Where a rule above says replaced in the parent,
    any one parent is enough to fail. The first parent alone says which version is in force: a merge has the version
    of the branch it is made on, or a version based on it, whichever branch is merged into it. So of two branches
    that each replaced the same version, the merge keeps the version of the branch it is made on, with the records
    and the stored versions of both, and a merge that takes the version of the merged branch fails. A merge with
    an old commit brings no old version back. A restart is read against every parent: the version in the file of a
    merge is none when it is formal in, or rests on a formal version of, at least one of the parents that have a
    formal version.
  - *What fails.* Each of these fails the step that makes it and no step after it. So only the pull request that
    contains a restart, a version put back, a version that does not continue from the one in force, a removal,
    such a hold or such an acceptance fails its checks, and whether it is merged is decided by the repository.
    `inka eval --since <base>` on a pull request checks the merge result when CI checks out the merge commit:
    its first parent is the base branch, so the version of the pull request is held to the version in force
    there.
  - *What the check does not claim.* It holds a step to its parents and to nothing earlier, and does not check an
    earlier step again: a line that passed in the step that added it is not looked at afterwards. A record that names
    a version that has not been replaced passes, whichever version it is. It may be a formal version beside the
    one in the file, as after two branches that each replaced the same version. It may be a hash the state does
    not know. Of the version a change replaces, the check says only that the result continues from the version in
    force in the first parent.
  - *A hold that was added before.* The rule on holds is held of the step that adds the hold, as every rule
    here. A hold that names no formal version and is in the history already, from a step that was not checked
    or from before this rule, is not failed again: the steps after it pass, and while it is in force the
    evaluation reports the policy as not accepted and names the hold. In a commit that has it, the version the
    policy in the file replaced has not been replaced, and a record on a node that names that version passes.
    A release ends it.
  - *Known limits.* Three things are not failed. Each follows from reading each state by itself and one step
    at a time; closing it would need a mechanism the check does not have; and each arises only from a record
    written by hand or after a rare branch, where the review of the pull request sees the choice.
    - *A proposal made while two formal versions are not replaced.* A first parent whose version in the file
      is not formal may have several formal versions that have not been replaced: after a merge of two
      branches that each replaced the same version, or after a restart. Which of them the proposal was made on
      is not read from that state, and the step that makes the proposal formal passes when it is based on any
      one of them. Where there is one such version, as in a history without such a merge, that one is in
      force. An exact answer walks the first-parent line back to the last commit whose version in the file was
      formal, and the check reads one step. What the reviewer of the pull request sees: the acceptances the
      pull request adds name the version they replace as their `policy_hash`, and where several choices remain
      no front end proposes one, so a reviewer stated it (Settling the replaced version, below).
    - *After a restart, while a later change is proposed.* The versions a restart left behind are known only
      while the version in the file is formal. While it is not — a later change is proposed, or a hold that
      names a formal version keeps it out — a version that was formal before the restart, and that no formal
      version rests on, has not been replaced in that state. A record that names it passes: on a node when
      the commit or the parent is such a state, on a part when the parent is. Acceptances that pass so can
      make the proposed change formal on top of that version, and the restarted version is then the one left
      behind. Telling such a version apart needs a mark of the restart in the store, and no file, lock or
      field of a record marks one. What the reviewer of the pull request sees: the restart failed the check of
      the pull request that made it, so it was merged knowingly; and the record lines the later pull request
      adds name, as their `policy_hash`, a version that is not the one the restart put in force.
    - *A record on a part left without its stored version.* A write that fails, and whose undo fails too, can
      leave a record on a part in the store without the version it was written on (`spec.md`, Records).
      The same decision made again with `inka review --policy` stores the version while the record it would
      write is the one that is there. Once the version in the file has become formal, the same decision is
      another record, which names that version itself, and stores the version as any record on a part does;
      once the file has moved on to another text, the version is put back by hand. The page of the Web UI and
      a recording `inka serve` do not complete the repair (`web-ui.md`, The policy page). A general repair
      needs the record to name the version it was written under, which would be a new version of the record.
      What the reviewer of the pull request sees: the write that failed named the files it left, and the pull
      request adds a record on a part and no file under `records/policies/` for it. Until the version is
      stored, it is not read once the file holds another text, and so is not formal. The record itself is
      still read: an acceptance counts, as any does, for every other version that has the part with that text
      and replaces the version the record names.
- **Where.** The parts of a policy are reviewed apart from the argument: with `inka review --policy`, and on a page
  of their own in the Web UI. Each changed part is shown with the difference of the canonical forms from the
  replaced version, and with what its acceptances lack: the rules of the replaced version they do not meet,
  and, where one of those asks `eval-clean` of `current` and no acceptance it counts is recorded, that
  `eval-clean` is not met. For a rule, the review also shows the number of nodes it selects and the nodes whose
  requirement changes; opened, each shows its id, the opening of its description, and the requirement before and
  after.
- **Settling the replaced version.** A front end settles the replaced version before it shows the parts or
  records on one, from the store alone: the policy in the file, the stored versions and the records. It reads no
  git history. The core says what the store gives. Where the acceptances of the parts of the policy in the file
  name one version already, that one is proposed. Where they name none and one formal version has not been
  replaced, that one is proposed. Where no version is formal, no version is proposed: a first version. Among the
  versions the acceptances name, only formal versions that have not been replaced count, since an acceptance of
  a part that an earlier change brought names the version that change replaced. Where several choices remain, as
  after a merge of two branches that each replaced the same version, none is proposed and the reviewer is asked.
  A restart is never proposed, also when an acceptance names it already: the reviewer states it explicitly. The
  reviewer confirms or changes what is proposed before anything is written, and can state any formal version.
  What holds the choice to the parent commit is the check against the history, not the front end.
- **What a rule changes.** The core computes it from the argument as it reads now and the two versions, and reads
  no record: it says what is asked, not whether it is met.
  - A rule is told apart by its heading, which carries its selector. A rule whose selector was edited is therefore
    one rule removed and one added. A rule is *added* when the replaced version has none with its heading,
    *removed* when the version in the file has none, and *changed* when both have it and its canonical text
    differs, a comment included. The rules of the file come in canonical order, then the removed ones.
  - A rule *selects* the nodes its selector matches on the side its label is about: the pro side for `accept`,
    the con side for `resolved`, and either for `release` and `hold`, which are about the holds on a node. A
    removed rule selects what it selected, in the argument as it reads now. An `accept policy` rule selects no
    node; the parts of its own version it selects are given instead.
  - A rule *applies* to a node it selects while its `when` holds under the `current` of its version. The
    requirement of a node *changes* under a rule when the rule applies to it in one version and not in the
    other, or applies in both and asks something else: another `require`, or other filters. A rule whose comment
    alone changed is a changed part that changes no requirement. A rule whose text is the same can change one
    when `current` moved: its `when` holds in one version only, or it has the filter `fresh`, which keeps the
    records of the current phase and so of another phase in each version. The phase `fresh` is read against is
    given with what the rule asks; `fresh(p)` names its phase and does not move.
  - For each such node, the requirement before and after is every rule of the same label that applies to it in
    that version, each with its heading, its `require` and its filters in canonical form — `role(lead)` reads
    `role(lead, 1)`. With none applying, the built-in requirement is asked (`any(1)` for an acceptance and for
    a release; every hold stops), and the list is empty.
  - The opening of a description is its first line that is not empty, cut to 80 characters with `…` at the end
    when it is longer.
  - With no version replaced, as for a first version or a restart, every rule is added, and what was asked before
    is the built-in requirement.

## Names and accounts

`inka policy accounts` rewrites the names in a role as `id(...)` (`cli.md`, Converting names to accounts), and
the policy page of the Web UI offers the same under an `inka serve` that records, with the same file as its
result (`web-ui.md`, The policy page). The conversion keeps the policy from being abused:

- It only edits the policy file, and writes no record. The role's declaration must be accepted again before the
  version is formal: a correct conversion cannot skip it, or a substitution called a conversion would pass too.
- The number is taken from the certificate of a record signed under that name in the repository when there is
  one, and otherwise asked of the provider. GitHub returns the number of a login without a token. Google
  documents no way to find an account number from an email address without that person's sign-in, so a Google
  member is converted only from a record.
- The provider is asked only with `--online`: without it the command does not use the network, and a name
  without a signed record is left as it is, with the reason. With it, every GitHub name being converted is
  asked, also one with a record. On the page it is a checkbox that says the names are sent to GitHub, and it
  is off until the reviewer ticks it.
- When the number in the repository's records and the provider's differ, the name has passed to another person:
  the conversion leaves the name as it is and shows both numbers. So it does when the records alone hold two
  accounts under one name. The other names are converted all the same.
- The original name is kept as a comment on the line above the `id(...)`. The file is written in the layout of
  [Formatting](#formatting), in which a role with a comment on a member has one member per line. A comment
  proves nothing, so the review of a role shows, for each `id(...)`, the name of the account found from the
  records or the provider, and shows a mismatch with the comment (`cli.md`, Who each account is). The names
  from the records are the reviewer names of the signed records of that account, all of them when it changed
  its name. The provider is asked only by `inka review --policy --online`, and only GitHub; the page of the
  Web UI reads the records. The name of the comment is its last line, and it is a mismatch only when that is
  none of the names found.
- eval never converts names: names are matched with reviewer names, and `id(...)` with certificates.

## What `inka check` reports

A `file` under `[policy]` that does not name one file beside the records (The file, above) is an error of
`inka.toml`, and nothing of the policy is read.

Errors, each with its position in the file:

- A syntax error, an unknown predicate, filter, mode or front end, or a count below 1.
- A role that is not declared or is declared twice; a phase that `phases` does not list; `phases` without
  `current` or the reverse; an `until:` in a project without a policy.
- `holder`, `owner(hold)` or `held` outside a `release` rule; `require` in a `hold` rule; `owner(...)`, `held` or
  `when` in a rule on the policy.
- `eval-clean` in a rule other than one on the part `current` alone, at the predicate: `` only a rule on the
  part `current` of the policy (`accept policy current`) can ask for `eval-clean`: it asks that the evaluation
  passed when the acceptance of a new `current` was recorded ``.
- `fresh` without a phase in a rule on the policy: a record on a part is written in the phase of the version it
  accepts, which cannot be compared with the current phase of the version that is replaced. `fresh(p)` can be
  used, and is read as on a node. The evaluation reads a rule with such a `fresh` as met by nothing.
- Two rules with the same heading.
- A member named by a name that no record can carry as its reviewer name, in a role or in `including(...)`. The
  error is at the name and gives the record's reason: `` no record can carry the name `"Alice Smith"` as its
  reviewer: it contains ` `; a name is ASCII letters and digits and `.`, `_`, `-`, `+`, `@` ``.
- A part of the policy that no one could ever replace (see below).

Warnings:

- A selector that matches no node. An id that no node has and a namespace that no node is under are reported at
  the pattern.
- An `except` pattern that takes out nothing: no node has that id or is under that namespace, or the rest of the
  selector selects no node it names.
- A tag that no node carries, in a selector or after `for` in a role (the tag-typo detector), and a tag in
  `accept policy rule ... #tag` that no rule's selector names. The tags after `held` are those of the node when
  the hold was recorded, so they are not checked.
- A role no rule uses: no `role(r)` asks for it, and `owner(...)` does not reach it, since it is in charge of no
  tag or no rule asks for `owner(...)`. Naming it in `accept policy role r` is no use.
- A `role(r, n)` with `n` above the number of members; `owner(...)` where no role is in charge of a tag.

### Whether the policy can still be changed

A version is replaced under its own rules and roles, so a version could lock itself: a rule asking for
`role(chief, 2)` with one chief, an empty role, `forbidden` on a part. `check` decides this from the policy alone,
before the version becomes formal.

- Since a requirement is monotone, some set of reviewers meets it exactly when it is met with each predicate
  replaced by whether it can be met at all: `any(n)`, `including(a)` and `holder` always, since anyone may log in
  and record; `eval-clean` always, since the argument can be brought to pass the evaluation, so it leaves
  `current` changeable and hangs on no one; `forbidden` never; and `role(r, n)` when the role can be held by
  `n` reviewers, told apart as the counting tells them apart. A member named by `id(...)` is one reviewer. A
  member named by name is matched by any record with that name, signed by any account or unsigned, so it can
  be more than one: `role(r, n)` can be met
  when the role has a member named by name, or `n` members named by `id(...)`. A rule with `only: signed` still
  lets a name be held by more than one account, so the number of members is never an upper bound. The rules
  that apply to one target are asked together, and for monotone requirements the conjunction can be met exactly
  when each can. One evaluation per part is enough, and no search over sets of reviewers is needed.
- The filters of a rule count too: a rule whose filters admit no record cannot be met, whatever its requirement.
  Filters are joined, so two `frontend(...)` filters with no front end in common admit none. The check is made at
  the `current` phase of the version: a rule whose `when` does not hold there does not apply, and in a rule on
  nodes or holds `fresh(p)` with `p` later than `current` admits no record, since no record can be made in a
  phase not yet reached. `fresh`, `fresh(p)` with `p` not later than `current`, and `signed` admit some record,
  since a reviewer can still sign and record in the current phase. In a rule on the policy, `fresh(p)` admits
  some record for every phase `p` of `phases`: a record on a part is written in the phase of the version it
  accepts, and a later version can advance `current` to `p`.
- A part of the policy whose `accept policy` rules cannot be met is an error: once such a version were formal, no
  later version could be. Every formal version having passed, there is always, by the text, a next version that
  could become formal.
  The error is at the heading of the rule, and names the parts it selects:
  `` the rule `accept policy role chief` can never be met, so no later version of the policy could change role
  `chief`: `role(chief)` asks for role `chief`, which has no member ``.
- With `inka check --single-points`, the same evaluation is made with each named member left out in turn: each
  member of a role, and each reviewer `including(...)` names, names told apart regardless of ASCII case as the
  counting tells them apart. Without a member named by name, a role falls back to its other members, so it may be
  left with its members named by `id(...)` alone. A rule on the policy that could then not be met is a warning at
  its heading: `` the rule `accept policy role chief` could not be met without `dave`, so a later version could
  change role `chief` only with them ``. A rule that cannot be met at all is the error above, and is not warned
  of again. A name that no record can carry is an error where it is written, so it is not left out in turn, and
  neither evaluation says more of the rules that read it.
- With the same option, a rule on nodes or holds that no set of reviewers can meet other than by `forbidden` is a
  warning: `forbidden` is read as met, since it says on purpose that a target cannot be accepted, and the warning
  gives what stands in the way besides it, in the words of the error: `` no set of reviewers can meet the rule
  `accept fiat *`: `role(board)` asks for role `board`, which has no member ``. The nodes a rule selects are
  those the counting applies it to: an `accept` rule the nodes on the pro side, a `resolved` rule those on the
  con side, and a `release` rule the nodes of either side, since it selects holds. A node on no single side is an
  error or a warning of the argument, and is selected by neither an `accept` nor a `resolved` rule. A `hold` rule
  asks for no reviewer, and a rule that selects no node applies to nothing, so neither is read. Here
  `owner(node)` can be met when some role in charge of a tag that a node the rule selects carries has a member,
  and `owner(hold)` when some role in charge of any tag has a member, since the tags of a hold are known only
  when it is recorded.
- What the check cannot know is whether the people named are still there. That case is the restart.

## Canonical form

The canonical form is a text computed from the parsed policy. Two files with the same canonical form mean the same
and carry the same comments.

- Comments are kept. A policy is accepted, so its comments are contract content, as in the argument. A comment
  attaches to a declaration, a property or a list entry by the rules of `spec.md`, Comments, and moves with what it
  is attached to. A file comment is not part of it.
- Declarations are ordered: roles by name, then `phases` and `current`, then rules by their canonical text,
  bytewise.
- Every list whose order carries no meaning is sorted bytewise: the tags and members of a role, the tags of a
  selector, the patterns of `except`, the tags of `held`, the filters and the front ends. A pattern is sorted
  by its text as written, so `*` comes first and `power::*` before `power::bus`. The order of `phases` carries
  meaning and is kept.
- A pattern is printed as written: a namespace keeps its `::*`, and a pattern that another one of the same
  selector covers is kept.
- Defaults are written out: `role(r, 1)`.
- Expressions are flattened and sorted: `and` inside `and` and `or` inside `or` become one list, the operands are
  sorted bytewise by their canonical text, and only the parentheses the precedence needs are kept.
- Names are written as identifiers where they fit the grammar and as strings otherwise.
- The text is laid out as the formatter lays it out, in UTF-8 with LF line ends.

`inka policy canon` prints it.

## Hashes

- The hash of a part is `sha256:` and the SHA-256 of the domain tag `inka:policy-part:v1` followed by the
  canonical text of the part, each as a u64-LE length-prefixed field. The hash of the list is computed in the
  same way from the canonical text of the list.
- The hash of a version is computed in the same way with the domain tag `inka:policy:v1`, from the canonical form
  of the whole policy.
- Golden vectors under `tests/golden/policy/canonical/` fix both. The domain tags are fixed strings of the hash
  input, hashed byte for byte.

## Formatting

`inka fmt` and the formatting request of the language server lay out a policy file as they lay out the argument
([Formatting](formatting.md)). The formatter changes layout only: it keeps comments, the order of declarations and
the order inside lists, so that the grouping in the file survives. Sorting belongs to the canonical form.

- Four spaces of indentation, and one blank line between declarations.
- A role, `phases` and `current` on one line when the line is at most 120 bytes of UTF-8, otherwise one member per
  line. The width is fixed, and not a setting, since the canonical form, and so every hash, follows this layout.
  Unlike the argument, whose lines are never wrapped, a policy is broken at this width.
- `require:` and `only:` each on a line of their own. An expression that does not fit in that width is broken
  before `or`, then before `and`.
- A comment stays with the declaration, property or list entry that follows it, as in the argument.

## Grammar

```text
policy     = { role | phases | current | rule } ;
role       = "role" ident [ "for" tag { tag } ] "{" [ member { "," member } [ "," ] ] "}" ;
member     = name | account ;
account    = "id" "(" ident ":" digits ")" ;
phases     = "phases" "{" ident { "," ident } [ "," ] "}" ;
current    = "current" ident ;
rule       = label target [ "held" tag { tag } ] [ "when" "phase" compare ident ] "{" body "}" ;
label      = "accept" | "resolved" | "release" | "hold" ;
target     = selector | "policy" [ part ] ;
part       = "role" ( ident | "*" ) | "phases" | "current" | "list" | "rule" [ pattern ] { tag } ;
selector   = [ mode ] pattern { tag } [ "except" pattern { "," pattern } ] ;
mode       = "objective" | "structure" | "bind" | "fiat" ;
pattern    = "*" | ident { "::" ident } [ "::" "*" ] ;
tag        = "#" tag-name ;
compare    = "<" | "<=" | "==" | ">=" | ">" ;
body       = [ "require" ":" expr ] [ "only" ":" filter { "," filter } ] ;
expr       = term { "or" term } ;
term       = atom { "and" atom } ;
atom       = "any" "(" int ")" | "role" "(" ident [ "," int ] ")" | "including" "(" member ")"
           | "owner" "(" ( "node" | "hold" ) ")" | "holder" | "forbidden" | "eval-clean"
           | "(" expr ")" ;
filter     = "fresh" [ "(" ident ")" ] | "signed" | "frontend" "(" ident { "," ident } ")" ;
name       = ident | string ;
```

A selector of one word is a pattern; a mode is read only when a pattern follows it. `policy` after a label is the
policy, not a pattern, so a node with that id is selected with a mode before it. Only the `accept` label takes
`policy`. `tag-name` is a tag name as the argument writes one. `eval-clean` is one word: a `-` is part of an
identifier.
