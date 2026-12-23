# View-hash vectors

The layout a project hashes its local views under (`spec.md` → Hashing). The
vectors are replayed by `crate/inka-core/tests/golden_view_hash.rs`, and
through `inka_core::golden` natively and under the Wasm build. They are
append-only, like every vector under `tests/golden`: see the README two
levels up.

Each file is one vector:

- `kind`: `objective`, `structure`, `bind` or `fiat`;
- `description`: the description of the node, as written, and `normalized`:
  the normal form it reduces to;
- `tags`: the tag names of the node without `#`, in the order the block
  writes them. The layout sorts them; every vector has the key, empty when
  the node has no tags;
- `[[supporters]]` and `[[defeaters]]`: the entries of each list, with the
  `description` of the listed node and the `comment` on the entry;
- `interface_hash` for a bind whose evidence is imported, or `[evidence]`
  with the `kind` and the `reference` for one whose evidence is not;
- `[annotations]`: the deadline annotations, and `[comments]`: the comments
  on the node and on its properties, by anchor;
- `view_hash`: the resulting hash.

No vector refers to an item (a term, a figure or a table): the item table and
the positions of the description are framed, both empty. A vector that refers
to items is added beside these when items are read.

The recorded hashes were computed from the text of the specification by a
program other than inka, so the replay holds the implementation to that text.
