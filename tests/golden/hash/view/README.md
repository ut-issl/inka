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
- `[[items]]`: the item table of the node, in the order of the walk, each
  entry with its `kind` (`term`, `figure` or `table`), its display `name` as
  written, its `body` after interpolation, the `comment` on the item, for a
  figure the text of its file as `image` and the SHA-256 of those bytes as
  `image_hash`, and `references`, the positions in the table its body refers
  to; and `references` at the top: the positions the description refers to.
  A vector without them is of a node that refers to no item: the table and
  the positions are framed, both empty;
- `view_hash`: the resulting hash.

The vectors recorded before items were read refer to none, and hold as they
are. Those that refer to items: `fiat-term.toml`, `structure-figure.toml`,
`bind-table.toml`, `objective-item-through-item.toml`,
`fiat-item-twice.toml`, and the pair `fiat-same-name-first.toml` and
`fiat-same-name-swapped.toml`, two items of one display name in either
order.

The recorded hashes were computed from the text of the specification by a
program other than inka, so the replay holds the implementation to that text.
