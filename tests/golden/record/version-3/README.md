# Record vectors, record version 3

The record a project reads and writes (`spec.md` → Records), on nodes and on
parts of the policy. The record has a version, which a line carries in `v`;
these are the vectors of version 3, and the directory is named after it. The
vectors are replayed by `crate/inka-core/tests/records.rs`, and through
`inka_core::golden` natively and under the Wasm build. They are append-only,
like every vector under `tests/golden`: see the README two levels up.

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
of `tests/golden/policy/canonical/example.toml`, and the `policy_hash` of the
records on nodes is the version of that policy. `node-release.toml` refers to
the hold of `node-hold.toml`, and `part-release-phases.toml` to the hold of
`part-hold-phases.toml`, by its identifier.
