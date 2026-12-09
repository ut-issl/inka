# inka — Command line

What the command line fixes about a review: the arguments `inka review` takes, what it prints and what it
refuses. The rules of what may be recorded are those of `spec.md` (Recording), and the words are those of
`web-ui.md` (Words); this page says how the terminal spells them. It is written as the command line is built,
and holds only what is built.
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/cli/).

## Foundation

- The terminal is a front end like the others (`spec.md`, Front ends). It reads a page and records a decision
  through the pair of functions the core exposes for a review, and through nothing else: no rule about what
  may be recorded, and no state of a node or of the queue, is decided in the command line.
- Every write goes through the storage of the project and is conditional on what was read for that decision.
  A decision that finds the project changed writes nothing.
- A decision that is refused writes nothing, prints `error:` and the reason on standard error, and exits
  with 1. Arguments that cannot be told apart at all — a node with no flag of a decision, two decisions at
  once — are a usage error, which exits with 2 before the project is read.

## One decision on the command line

`inka review --as <approver>` with the flag of a decision records that one decision and exits. No page is
shown for it, and the record says so: its `frontend` is `review-args`, the value of the one front end in
which a record can be made without a person looking at a page (`spec.md`, Identity).

### Flags follow the format of the project

| Format | Decision | Arguments |
| --- | --- | --- |
| 1 | Approve | `<node> --approve [--comment <text>]` |
| 1 | Decline | `<node> --decline --comment <text>` |
| 2 | Accept | `<node> --accept [--comment <text>]` |
| 2 | Mark resolved | `<node> --resolved [--comment <text>]` |
| 2 | Place hold | `<node> --hold --comment <text>` |
| 2 | Abstain, on a node | `<node> --abstain [--comment <text>]` |
| 2 | Abstain, on a hold | `--abstain --on <hold> [--comment <text>]` |
| 2 | Release hold | `--release <hold> --comment <text>` |
| 2 | Reattach hold | `--reattach <hold> --to <node> [--comment <text>]` |

- A project of format 1 takes `--approve` and `--decline`, as it always has. A project of format 2 takes the
  other flags and only those.
- A flag of the other format is refused in one sentence, the same for every such flag, and nothing is written:
  `` `--approve` is a flag of format 1; this project is of format 2 ``. No flag is translated into one of the
  other format.
- `--hold` only ever places a hold. A hold that already exists is named by the flag of what is done with it:
  `--release <hold>`, `--abstain --on <hold>`, `--reattach <hold>`. A decision about a hold names no node.
- A hold on a node whose text stands in other places — nodes of the same kind and view hash under other
  nodes — is recorded as a hold for each place (`spec.md`, Recording). A line is printed for each record,
  and one more says why there are several:
  `recorded 2 holds, one for each place this text stands`. Each is in force on every node of the text, so
  each of those nodes shows them all, and each is released on its own.
- The label is not chosen apart from the side of the node. `--accept` on a node of the con side, and
  `--resolved` on a node of the pro side, are refused; the message says which side the node is on and which
  flag a node of that side takes.
- A comment the rules require is asked for by the rules, not by the parser: `--hold` or `--release` without
  `--comment` is refused with the rule's sentence and exits with 1, like every other refusal. So is any
  further record on a target the approver has already judged: a decision can be changed, and the reason is
  kept.

### Naming a hold

- A hold is named by the identifier of its record: `sha256:` and 64 hex digits, as `inka eval` and
  `inka review --list` print it.
- The first 8 or more of the digits name it as well, with or without `sha256:` in front, when they are the
  start of the identifier of one recorded hold only. When they are the start of several, the decision is
  refused and the holds are listed, each with who placed it and on what, so that one can be named by more
  digits. When they are the start of none, the decision is refused.
- A prefix is looked up among every recorded hold, released ones included, so a prefix of a released hold is
  answered by the rule: the hold is already released.

### What is printed

- One line for each record written, on standard output:
  `recorded <label> of <kind>:<id> in <store>/<file>.jsonl`. The file is the one the record is in, which may
  spell the approver's name in another case than it was given in (`spec.md`, Records).
- A record about a hold names the hold, and in brackets what the hold was placed on:
  `recorded release of <hold> (on <kind>:<id>) in <store>/<file>.jsonl`. An abstain on a hold reads the same
  way, with `abstain`.
- Reattaching prints two lines, for the two records it writes together: the new hold on the destination, then
  the release of the old hold.
- After the release of a hold that was in force on a node of the con side that still stands, one more line
  says how many holds remain on that node and whose they are: `2 holds remain on fiat:doubt: by bob, carol`.
  When none remains it says so, and that the node can be removed:
  `no hold remains on fiat:doubt: it can be removed`. Such a node can be taken out of the argument without
  leaving a hold without a target only once every hold on it is released.

### Reattaching a hold

- `--reattach <hold> --to <node>` places a hold that fails the overall result on the node named: a new hold
  there, and a release of the old one, written in one write or not at all.
- Only a hold that fails the overall result is reattached: one that is in force on no node, and one that
  lost a path of its climb, also while it is still in force on another node. A hold that does not fail the
  overall result is released instead, and the refusal says so. A destination on the other side than the hold
  was placed on is refused.

### Signing

- A record made on the command line is unsigned, under the name given with `--as`. Signing with the
  certificate on the device (`spec.md`, Identity) is not built yet; when it is, a device that holds a valid
  certificate signs, and `--as` is what a device without one records under.

## Not invariant

- Colours, and the exact wording of a usage error, which is the argument parser's.

## References

- `spec.md` Records (the record a decision appends), Recording (what may be recorded), Identity (the
  `frontend` value, signing), Front ends (one core, one pair of functions) and Evaluation semantics (a hold
  that fails the overall result)
- `web-ui.md` Words (the names of the operations) and Recording a decision
