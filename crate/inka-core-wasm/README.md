# inka-core-wasm

The inka core built as Wasm: the page and the decision of a review, computed from a project's files by the same code
`inka review` and `inka serve` run (`inka_core::files`). The Web UI's bundle is to carry it (#446). It is not
published.

## API

```ts
import init, {
  page, preview, decide, start, policyPage, decideOnPart,
  recordToSign, recordWithSignature, publicKeyLine, signedData, sshsig,
} from "./pkg/inka_core_wasm.js";

await init(); // or initSync({ module: bytes }) where the bytes are at hand, as in Node

const files = new Map<string, Uint8Array>([["inka.toml", ...], ["argument/root.inka", ...]]);
const pageJson: string = page(files, "alice"); // the JSON `inka serve` sends for the page
page(files, undefined, certificateLine); // the page of the session that signs under the certificate
page(files, "alice", undefined, '{"state":["on-hold"],"order":"id"}'); // the queue as chosen
preview(files, "A text with {$value}"); // the JSON of the text as a new block would read
const decided = decide(files, "alice", requestJson, "2026-12-15T09:00:00Z");
decided.response; // the JSON of the answer
decided.writes; // Map of the files the decision created or changed, with their whole new content
decide(files, "iwata", requestJson, "2026-12-15T09:00:00Z", certificateLine); // records for the key to sign
const started = start(files, "alice", "2026-12-15T09:00:00Z"); // what a session does when it starts
started.started; // the JSON of the holds placed on unregistered defeaters and uncovered places, and why it stopped
started.writes; // Map of the files the start created or changed
policyPage(files, "alice"); // the JSON of the review of the parts of the policy, as `inka review --policy` shows it
policyPage(files, "alice", undefined, '{"kind":"version","version":"sha256:…"}'); // against the version stated
decideOnPart(files, "alice", partRequestJson, "2026-12-15T09:00:00Z"); // a record on a part, and the stored version

// A key held outside the core, as a browser holds one in WebCrypto, signs raw bytes:
const toSign: Uint8Array = recordToSign(draftLine); // what the key signs for a record whose `sig` is `-`
const signedLine: string = recordWithSignature(draftLine, rawSignature); // the signed record, verified
publicKeyLine(rawPublicKey); // the OpenSSH line of the key's 32 public bytes
signedData(namespace, message); // what the key signs for the sshsig of `message` under `namespace`
sshsig(rawPublicKey, namespace, message, rawSignature); // that sshsig, base64, as the issuer reads it
```

- A path is relative to the project's directory and written with `/`. A path that leaves the project is refused.
- Nothing is read or written, no `git` is run and no clock is read: the caller reads the files, writes back
  `writes`, and gives the timestamp. No history is read, as for a project in no git repository.
- No record is signed here: the key that signs stays where it is kept. Without a certificate a record is written
  unsigned. With one, the certificate's session decides — it owns the signed records of its reviewer, as on the
  disk — and each record is written with the `key_id` and the `cert` its signature will carry and `-` for `sig`
  (`inka_core::identity::UNSIGNED_SIG`). Its identifier is already the signed record's; the key fills `sig` in.
- A key that signs raw bytes only, as one a browser keeps in WebCrypto, fills `sig` in through `recordToSign` and
  `recordWithSignature`, and proves itself to the issuer through `signedData` and `sshsig`: the format of an sshsig
  and of a signed record lives in the core (`inka_core::identity::outside`), and what comes out is byte for byte what
  a key the core holds makes.
- A record on a part of the policy is drafted as a record on a node is: under a certificate `decideOnPart` hands
  back the draft, its `sig` `-`, with the version of the policy it stores. The key on the device of `inka serve`
  signs it (`POST /api/sign`); `recordToSign` and `recordWithSignature`, through which a key a browser keeps
  signs, take a record on a node only. `policyPage` answers `records_nothing` as `null`. The version replaced
  is JSON text, `{"kind": "no_version"}` or `{"kind": "version", "version": "sha256:…"}`.
- The queue choice is JSON text with the lists `state`, `tag` and `namespace` and the name `order`, spelled as
  `inka review --state`, `--tag`, `--namespace` and `--order` take them.

## Build and test

```sh
npm ci
npm run build   # pkg/: the package the Web UI loads (wasm-pack, --target web)
npm test        # pkg-test/ with the golden replays, then vitest
```

The package is built with `--target web`, which a bundler such as Vite loads and Node loads through `initSync`, so
one build serves both. `npm test` builds `pkg-test/` with the features `golden`, which adds the exports
`replayViewHash`, `replayRecord` and `replayPolicy` for the tests only, and
`test-issuer`, which trusts the test issuer keys beside the shipped ones so that a session signing under a test
certificate is compared.

The vitest suites (`tests/`):

- `native.test.ts`: before the run, the native build (`examples/native.rs`) writes what it computes from the fixtures
  — the pages for no reviewer, for `e2e`, for a session signing under a test certificate and for `e2e` with a chosen
  queue; a preview; the start of a session, unsigned and signing; and a decision that is recorded or refused, the same
  decision of the signing session and of a session holding the key itself, and one on an outdated hash — into
  `tests/native/`. Beside the fixtures it makes
  `holds-new-defeater`, `holds` with a defeater no record registers, so that a start places a hold. The Wasm
  build is handed the same files and requests and must answer the same bytes.
- `golden.test.ts`: every vector of `tests/golden/hash/view`, `tests/golden/record/version-3` and
  `tests/golden/policy/canonical` replays under the Wasm build, through the replays the native build runs too
  (`inka_core::golden`).
- `api.test.ts`: what is refused.
- `outside.test.ts`: a key imported into Node's WebCrypto signs the drafts of the signing session, and the records
  `recordWithSignature` makes are those the native build writes with the key itself (`decide-keyed`), byte for byte;
  a signature by another key or over other bytes is refused; and the sshsig of a request to the issuer is built.
  The draft of a record on a part of the policy is the native one, byte for byte, and is the record the session
  holding the key writes but for its signature.

That the unsigned record, signed with a device key, is the record that key writes — and that the record a session
under a certificate alone writes, once the key fills `sig` in, is the record the device writes — is tested natively,
in `crate/inka-core/tests/files.rs`.
