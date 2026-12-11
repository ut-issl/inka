# Record vectors for the v2 layout

The record a project of format 2 reads and writes (`spec.md` → Records (v2)).
The vectors are replayed by `crate/inka-core/tests/record_v2.rs` and are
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
`release.toml` and `abstain-on-a-hold.toml` refer to the hold of `hold.toml`
by its identifier, and `accept-signed.toml` and `accept-signed-renewed.toml`
are one record under two certificates. The approver of `accept-by-email.toml`
is an email address. `dismiss.toml` is a dismissal, on the hash a bind has while
its evidence is not imported (`hash/v2/bind-without-test-evidence.toml`).
