# inka-core-wasm

The inka core built as Wasm: the page and the decision of a review, computed from a project's files by the same code
`inka review` and `inka serve` run (`inka_core::files`). The Web UI's bundle is to carry it (#446). It is not
published.

## API

```ts
import init, { page, decide } from "./pkg/inka_core_wasm.js";

await init(); // or initSync({ module: bytes }) where the bytes are at hand, as in Node

const files = new Map<string, Uint8Array>([["inka.toml", ...], ["argument/root.inka", ...]]);
const pageJson: string = page(files, "alice"); // the JSON `inka serve` sends for the page
const decided = decide(files, "alice", requestJson, "2026-12-15T09:00:00Z");
decided.response; // the JSON of the answer
decided.writes; // Map of the files the decision created or changed, with their whole new content
```

- A path is relative to the project's directory and written with `/`. A path that leaves the project is refused.
- Nothing is read or written, no `git` is run and no clock is read: the caller reads the files, writes back
  `writes`, and gives the timestamp. No history is read, as for a project in no git repository.
- A record is written unsigned. The key that signs it stays where it is kept.

## Build and test

```sh
npm ci
npm run build   # pkg/: the package the Web UI loads (wasm-pack, --target web)
npm test        # pkg-test/ with the golden replays, then vitest
```

The package is built with `--target web`, which a bundler such as Vite loads and Node loads through `initSync`, so
one build serves both. `npm test` builds `pkg-test/` with the feature `golden`, which adds the exports
`replayHashV2` and `replayRecordV2` for the tests only.

The vitest suites (`tests/`):

- `native.test.ts`: before the run, the native build (`examples/native.rs`) writes what it computes from the fixtures
  — the pages for no reviewer and for `e2e`, and a decision that is recorded or refused and one on an outdated hash —
  into `tests/native/`. The Wasm build is handed the same files and requests and must answer the same bytes.
- `golden.test.ts`: every vector of `tests/golden/hash/v2` and `tests/golden/record/v2` replays under the Wasm build,
  through the replays the native build runs too (`inka_core::golden`).
- `api.test.ts`: what is refused.

That the unsigned record, signed with a device key, is the record that key writes is tested natively, in
`crate/inka-core/tests/files.rs`.
