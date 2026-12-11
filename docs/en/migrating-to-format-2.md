# Moving to format 2

Format 2 is now the only format inka reads ([日本語](https://www.space.t.u-tokyo.ac.jp/inka/ja/migrating-to-format-2/)).
A project that names format 1 in its `inka.toml` is refused with this error, and nothing else is read:

```text
format 1 is no longer read: write `format = 2` in inka.toml, write `supporters:` where the argument says
`children:`, and make the records again under `records/` with `inka review`; …
```

This page says how a project of format 1 moves, and what changes for a project that was already of format 2.

## A project of format 1

Do the steps in this order: `inka review` reads the manifest, so it runs only once the manifest names format 2 and no
other version of inka.

1. **Update the version, if the manifest names one.**
   A manifest that names an older release as `[project] inka-version` is refused for that before anything else is
   read: `the project uses inka <old>, and this is inka <new>: …`.
   Set the key to the version of the inka that runs, as `inka --version` prints it.
   A manifest without the key needs no change.
2. **Name the format.**
   In `inka.toml`, set `format = 2` under `[project]`.
   A manifest without the key is of format 2 as well, but naming it says what the project expects.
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
   Their hashes are of the v1 layout, which format 2 does not compute, so they cannot be carried over.
   Make the records again under `records/` with `inka review --as <reviewer>`: the walk offers every target, in the
   order of the review.
   A decision given on the command line takes the flags of format 2:

   | Format 1 | Format 2 |
   | --- | --- |
   | `<node> --approve` | `<node> --accept` on the pro side, `<node> --resolved` on the con side |
   | `<node> --decline --comment <text>` | `<node> --hold --comment <text>`; then `--release <hold> --comment <text>` |
   | `--key-id <id>` | none: a record made on the command line is unsigned |

6. **Retire `approvals/`.**
   Nothing in inka reads or mentions the directory.
   Delete it, or keep it as the history of what was approved under format 1; the git history keeps it either way.

A project that has not moved yet and names its version as `[project] inka-version` keeps working with that version
of inka, which still reads format 1.

## What else changed

These apply to every project, including one that was already of format 2.

- **`inka init`** writes `format = 2`.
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

The records themselves do not change: a record of format 2 made before this release reads as it did.
Its field `approver` keeps its name.

## See also

- [Specification](design/spec.md): the hash, the records and the counting rule of format 2.
- [Command line](design/cli.md): `inka review` and its flags.
- `tests/fixtures/review-loop` in the repository: a project that has been through the review once, with what
  `inka eval` says of it.
