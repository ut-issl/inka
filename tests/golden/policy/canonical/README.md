# Policy vectors

The canonical form of a policy and the hashes of its parts and of the whole (`policy-language.md` → Canonical
form, Hashes). A record on a part of a policy names the hash of that part, and the `policy_hash` of a record names
the hash of a version, so these layouts are frozen like the view hashes. The vectors are replayed by
`crate/inka-core/tests/golden_policy.rs`, and through `inka_core::golden` natively and under the Wasm build. They
are append-only, like every vector under `tests/golden`: see the README two levels up.

Each file is one vector:

- `policy`: the text of a policy file, as written;
- `canonical`: its canonical form;
- `version`: the hash of the version, over the domain tag `inka:policy:v1` and `canonical`;
- `[[parts]]`: each part in canonical order, the list last, with its `name` (as a record on it names it), its
  canonical `text`, and its `hash` over the domain tag `inka:policy-part:v1` and `text`.

The domain tags are fixed strings of the hash input. Every hash is `sha256:` and the SHA-256 of the domain tag and
the text, each as a field of `u64-LE(length) ‖ bytes`. The recorded hashes were computed from that rule by a
program other than inka, from the recorded texts.
