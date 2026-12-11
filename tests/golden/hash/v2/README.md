# View-hash vectors for the v2 layout

The layout a project of format 2 hashes under (`spec.md` → Hashing (v2)). The
vectors are replayed by `crate/inka-core/tests/golden_v2.rs` and are
append-only, like everything under `tests/golden`: see the README two levels
up.

Each file is one vector, in the form of the v1 vectors with two differences:
the entries of `supporters:` are under `[[supporters]]`, where v1 has
`[[children]]`, and the entries of `defeaters:` are under `[[defeaters]]`. The
keys of `[comments]` are the anchor names the layout hashes, so the comment on
the `supporters:` property is `supporters`.

A bind whose evidence is not imported has no `interface_hash`: its vector has
an `[evidence]` table instead, with the `kind` of its reference (`test` or
`veriq`) and the `reference` string, which the layout hashes in place of the
interface (`bind-without-test-evidence.toml`, `bind-without-veriq-evidence.toml`).

The recorded hashes were computed from the text of the specification by a
program other than inka, so the replay holds the implementation to that text.
