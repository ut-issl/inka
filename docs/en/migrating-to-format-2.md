# Moving to format 2

> **Format 2 is no longer read either.**
> [Format 3](migrating-to-format-3.md) is the only format, and a project of format 1 moves to it in one go.
> What this page says about the argument still applies: `supporters:` for `children:` (step 3) and the
> registering of the defeaters (step 4).
> The manifest, the phases, the policy and the records are as [Moving to format 3](migrating-to-format-3.md) says.
> Do not write `format = 2`: it is an error.

This page was written when format 2 became the only format inka read
([日本語](https://www.space.t.u-tokyo.ac.jp/inka/ja/migrating-to-format-2/)).
A project that names format 1 in its `inka.toml` is refused with this error, and nothing else is read:

```text
format 1 is no longer read: write `supporters:` where the argument says `children:` (see
https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/), remove the line `format` from [project] in
inka.toml, move [phases] to a policy file, remove the old records under `approvals/` and `records/`, and review
the argument again with `inka review`; see https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/
```

This page says how a project of format 1 moves, and what changed for a project that was already of format 2
when format 1 went.

## A project of format 1

Do the steps in this order: `inka review` reads the manifest, so it runs only once the manifest names no format and
no other version of inka.

1. **Update the version, if the manifest names one.**
   A manifest that names an older release as `[project] inka-version` is refused for that before anything else is
   read: `the project uses inka <old>, and this is inka <new>: …`.
   Set the key to the version of the inka that runs, as `inka --version` prints it.
   A manifest without the key needs no change.
2. **Remove the format, and move the phases.**
   In `inka.toml`, delete the line `format = 1` under `[project]`, and write no other format in its place.
   Move `[phases]` to a policy file, or delete it, as steps 4 and 6 of
   [Moving to format 3](migrating-to-format-3.md#a-project-of-format-2) say.
3. **Rename the list.**
   In every `*.inka` file under `argument/`, write `supporters:` where the argument says `children:`.
   `children:` is a parse error now, so `inka fmt` cannot do this for you; a search and replace on the property name
   does.
   `inka check` then passes, or names what is left.
4. **Register the defeaters, if there are any.**
   A project that already lists `defeaters:` has them registered by the first session of `inka review --as <reviewer>`
   or `inka serve --as <reviewer>`.
   Until then, `inka check` fails on each one.
5. **Review again.**
   The records of format 1 under `approvals/` are not read.
   Their hashes are of the v1 layout, which inka does not compute, so they cannot be carried over.
   Commit the move and, when the project has a policy, accept it first: step 8 of
   [Moving to format 3](migrating-to-format-3.md#a-project-of-format-2).
   Then make the records again under `records/` with `inka review --as <reviewer>`: the walk offers every target,
   in the order of the review.
   A decision given on the command line takes these flags:

   | Format 1 | Now |
   | --- | --- |
   | `<node> --approve` | `<node> --accept` on the pro side, `<node> --resolved` on the con side |
   | `<node> --decline --comment <text>` | `<node> --hold --comment <text>`; then `--release <hold> --comment <text>` |
   | `--key-id <id>` | none: a record made on the command line is unsigned |

6. **Retire `approvals/`.**
   Nothing in inka reads the directory.
   Delete it, or keep it as the history of what was approved under format 1; the git history keeps it either way.

A project that has not moved yet and names its version as `[project] inka-version` keeps working with that version
of inka, which still reads format 1.

## What else changed

These came with the release that removed format 1, for every project, including one that was already of format 2.

- **`inka init`** wrote `format = 2` then. It writes no `format` key now.
- **The experimental warning** of format 2 is gone.
- **The flags** `--approve`, `--decline` and `--key-id` are gone from `inka review`, and `--key-id` from
  `inka serve`.
  `--as` takes a `<REVIEWER>`.
- **The words.** What a project of format 2 called an approval — an accept or a resolved — is an *acceptance*.
  The output says so:

  | Before | Now |
  | --- | --- |
  | `no approval covers the current content` | `no acceptance covers the current content` |
  | `approvals are stale: {X} approved an earlier version` | `changed since accepted: {X} accepted an earlier version` |
  | `approvals no longer count: …` | `acceptances no longer count: …` |
  | `unapproved`, `approved by others` | `not accepted`, `accepted by others` |
  | `Changed since you approved it` | `Changed since you accepted it` |

- **The JSON** of `inka eval --json` and of the page `inka serve` sends uses the same words:

  | Before | Now |
  | --- | --- |
  | cause `missing_approval` | `missing_acceptance` |
  | cause `stale_approval`, with `approvers` | `changed_since_accepted`, with `by` |
  | state `unapproved` | `not_accepted` |
  | state `stale`, with `approvers` | `changed_since_accepted`, with `by` |
  | state `approved_by_others`, with `approvers` | `accepted_by_others`, with `by` |
  | node fields `approved_before`, `changed_since_approved` | `accepted_before`, `changed_since_accepted` |
  | decision labels `approve`, `decline` | `accept` or `resolved` by the side, and `hold` |

  The fields of the page that a project of format 2 had and format 1 did not are always present now.
  There is no `declined` state, group or cause, and the session has no `key_id`.

The records themselves did not change in that release.
Format 3 reads none of them: see [Moving to format 3](migrating-to-format-3.md).

## See also

- [Moving to format 3](migrating-to-format-3.md): the rest of the move.
- [Specification](design/spec.md): the hash, the records and the counting rule.
- [Command line](design/cli.md): `inka review` and its flags.
- `tests/fixtures/review-loop` in the repository: a project that has been through the review once, with what
  `inka eval` says of it.
