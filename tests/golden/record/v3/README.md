# Record vectors for the v3 layout

The record a project of format 3 reads and writes (`spec.md` → Records (v3)):
the record v2 with `v` = 3, `reviewer` in place of `approver`, a `phase` that
is `null` in a project without phases, a `policy_hash` that names a version of
the policy, and records on parts of the policy, whose target is
`policy:<part>` and whose `side`, `ancestors` and `tags` are `null`, `[]` and
`[]`. The vectors are replayed by `crate/inka-core/tests/record_v3.rs` and are
append-only, like everything under `tests/golden`: see the README two levels
up.

Each file is one vector:

- `line`: the record as it is stored, one line of `records/<name>.jsonl`;
- `canonical`: its canonical bytes — the sorted-key compact JSON without `sig`
  and `cert`, absent optional fields as `null`;
- `id`: its identifier, the SHA-256 of the canonical bytes, in the spelling
  `re` names a hold by.

The three values were computed from the text of the specification by a
program other than inka, so the replay holds the implementation to that text.
The files named `node-*` are records on nodes, and those named `part-*` are
records on parts. The view hashes of the records on parts are hashes of parts
of `tests/golden/policy/v1/example.toml`, and the `policy_hash` of the records
on nodes is the version of that policy. `node-release.toml` refers to the hold
of `node-hold.toml`, and `part-release-phases.toml` to the hold of
`part-hold-phases.toml`, by its identifier.
