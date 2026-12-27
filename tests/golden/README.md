# Golden vectors

Frozen answers for the layouts that recorded acceptances depend on.

A record names a `view_hash`. Evaluation counts that record only while the
hash still equals the one recomputed from the current argument, so the byte
layout behind the hash is part of the record's meaning. If the layout ever
shifted — a reordered field, a dropped length prefix, a normalization step
that composed one character differently — every acceptance anyone had recorded
would stop matching content nobody edited, and the audit trail would be worth
nothing. The same holds for the bytes a record is identified and signed by,
and for the hashes of a policy that records name.

The vectors here are what stops that happening. They are replayed on every
run, natively and under the Wasm build, and the vector files are
**append-only**, enforced in CI (`check-golden-vectors` in
`.github/workflows/repository-check.yaml`): a vector may be added, never
edited, renamed, or removed.

## Layout

```text
hash/view/              // view hashes (`spec.md` → Hashing)
hash/test-evidence-v1/  // interface hashes of test evidence v1 (`test-evidence.md`)
record/version-3/       // records of record version 3 (`spec.md` → Records)
policy/canonical/       // the canonical form and the hashes of a policy (`policy-language.md`)
```

Each file is one vector. Whitespace that a checkout or an editor could
rewrite — CR, trailing spaces, decomposed characters — is written as a TOML
escape rather than as a literal, so a well-meaning formatter cannot quietly
change what is being frozen.

A directory of vectors that is added is added to the list of the check in
CI, which fails while a file under `tests/golden` other than a `README.md` is
in no directory of the list. The list says where a vector may be; it does not
say what is compared: the check compares everything under `tests/golden` but
the `README.md` files, so a directory taken out of the list is still held to
what it was.

## When a vector fails

Do not update the file. A failure means that the change under test is wrong,
and should be fixed. A layout does not change within a major version of inka:
a change of one is a new major version, decided as such, and never an edit
of a recorded vector.
