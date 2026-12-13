# View-hash vectors for the v3 layout

The layout a project of format 3 hashes under (`spec.md` → Hashing (v3)). The
vectors are replayed by `crate/inka-core/tests/golden_v3.rs` and are
append-only, like everything under `tests/golden`: see the README two levels
up.

Each file is one vector, in the form of the v2 vectors with one more key:
`tags`, the tag names of the node without `#`, in the order the block writes
them. The layout sorts them; every vector has the key, empty when the node has
no tags.

No vector refers to an item (a term, a figure or a table): the item table and
the positions of the description are framed, both empty. A vector that refers
to items is added beside these when items are read.

The recorded hashes were computed from the text of the specification by a
program other than inka, so the replay holds the implementation to that text.
