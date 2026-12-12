# Test evidence contracts

Japanese translation: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/test-evidence/).

## Responsibility boundary

Define the project repository as the repository holding the inka project, and
the source repository as the repository holding the tests used as inka
evidence. They may be the same repository.

The source repository selects tests and executes them in its own environment.
Using an adapter such as the inka CLI or a GitHub Action, the source repository
emits an evidence JSON file that the inka project can recognize as test
execution results.

Capsula owns storage and delivery of execution results. The source repository
executes tests as a capsula run and stores the evidence JSON as a run artifact.
Capsula's directory vault and server storage (push/pull) also serve as delivery
to the project repository side. Inka does not implement this storage and
delivery machinery and takes no responsibility for it.

The inka project reads evidence assuming the latest evidence JSON is present at
a configured path. Whether that JSON is current is the responsibility of the
delivery machinery from the source repository. Inka does not interpret
capsula's vault layout; it handles only the evidence JSON file path. Evaluation
runs offline against the imported version and needs no source checkout,
compiler, test runner or network.

The JSON records only the tests the source repository provides and their
execution results. Whether they correspond to an inka proposition is judged by
review of the bind node (a human's acceptance).

## Evidence JSON for binds

A bind references evidence with `test: "<test-id>"`. The test-id is an opaque
identifier assigned by the source side. Whether it starts with a file name or
contains a repository prefix is internal structure inka does not interpret:
inka only needs the evidence to be uniquely identifiable. Duplicate test-ids in
loaded evidence are an input error.

The evidence JSON follows `schemas/test-evidence-v1.schema.json` at the
repository root. For each test-id it records:

- **id** — the test-id binds reference.
- **body** — the human-reviewable source string of the test (nonempty UTF-8).
  How much to include (attributes, decorators, parameters) is the source-side
  adapter's extraction responsibility; inka never parses or executes
  language-specific syntax.
- **executions** — the declared executions required for this test to pass,
  with their results. The whole list is the required set; an entry whose
  `outcome` (pass / fail / skip / cancelled) is omitted is a declared
  execution whose result is missing. Each entry is identified by its `case`.
  At least one entry is required, and duplicate case IDs are an input error.

The file-level **provenance** object records descriptive metadata such as the
tested source revision or the capsula run ID. It is not part of the contract a
reviewer accepts, and inka ignores unknown keys.

```json
{
  "v": 1,
  "provenance": {
    "source_revision": "4f2a1c9",
    "capsula_run_id": "01K8WSYC91YAE21R7CWHQ4KYN2"
  },
  "tests": [
    {
      "id": "example-repo/tests/hash_props.rs::roundtrip",
      "body": "#[test]\nfn roundtrip() { /* ... */ }",
      "executions": [{ "case": "default", "outcome": "pass" }]
    }
  ]
}
```

The contract body is included in reviewable form, not only as a digest. Inka
presents it at review. The evidence JSON carries no declared
digest: inka computes the interface hash at load time, and verifying content
in transit is capsula's responsibility.

The required execution set is declared by the evidence JSON itself. It must not
be inferred from successful results alone, shrunk by an aborted run, or
assembled from successes across different runs.

## Content hashing and accepting again

The interface hash covers the test-id, the contract body and the required
case-ID set. Body normalization replaces CRLF with LF only; comments,
Unicode normalization state, indentation and trailing whitespace remain
content. Framing uses the same rules as the view hash in the
[specification](spec.md) (`field` / `list` with u64-LE length prefixes).

```text
preimage = field("inka:test-evidence:v1") ‖ field(test-id)
           ‖ field(normalized body) ‖ list(required case IDs)
interface_hash = SHA-256(preimage)
```

Required case IDs are sorted bytewise: reordering `executions` is not an
edit. Outcomes do not enter the hash.

The bind view hash has the v2 layout of the [specification](spec.md): the
proposition description, annotations and comments, the raw interface digest,
the currently empty assumption list, and the defeater entries. Run IDs,
outcomes and environment metadata do not enter the contract a reviewer accepts.

Changing the contract body, the test-id or the required execution set requires
a fresh acceptance: silently dropping a failing case from the required set
cannot keep looking like a pass under the existing acceptance. A new result for
the same interface can be evaluated with the existing acceptance.
A contract changed since accepted and an execution failure are reported as
independent causes: do not call a changed contract an execution failure, or ask
for a new acceptance just because a test with the same contract body started
failing.

Provenance is descriptive metadata in this unsigned protocol. Recomputing a
digest detects inconsistent content; it does not authenticate who ran the test
or prove that every execution was reported. Signatures are a separate
authentication mechanism.

## Bind evaluation

Assuming the node is not expired and no hold is in force on it, a pro-side bind
is established when both an acceptance that counts and passing evidence exist.
The rules of the specification for policy, holds and expiry apply unchanged.

| Observed state | Meaning for the bind |
| --- | --- |
| Every required execution passed | Evidence may establish the bind |
| Any required execution failed | Evidence does not establish the bind |
| A required execution skipped or was cancelled | Evidence does not establish the bind |
| A required execution has no result | Evidence does not establish the bind |
| The referenced test-id is absent from the evidence | Missing evidence; not established |
| The project names no evidence file | No evidence configured; not established |
| Conflicting/duplicate records for one execution | Malformed input; abort evaluation |

A bind without its evidence is one of two things, and the two are told apart, in both formats. Evidence that lacks
the test is usually a wrong or renamed test-id: ``no imported test evidence provides `<test-id>` ``, the cause
`missing_evidence`. A project whose `[evidence]` section names no file, or that has none, has not set evidence up:
``the project imports no test evidence: nothing provides `<test-id>` ``, the cause `no_evidence_configured`. Every
place the reason is given uses these words — `inka eval`, the blocked reason and the evidence-not-there state of the
review, the refusal of a record — and the data for a program, `inka eval --json` and the page, carries the cause. A
configured evidence file that is missing or does not parse is neither: it stops every command with its own error.

| Imported evidence and acceptances | Evaluation |
| --- | --- |
| Contract body A, matching acceptance, all required executions pass | Established |
| Matching acceptance, a required execution fails | Unestablished; evidence failure |
| Passing evidence, no acceptance | Unestablished; missing acceptance |
| Body B imported; only A was accepted | Unestablished; changed since accepted |
| Same body A, new passing execution | Acceptance stays valid; established |
| Same body A, new failing execution | Acceptance stays valid; unestablished |
| Source repository edited; imported body is still A | Same result as before the edit |
| Same body under a different test-id | Unestablished until the changed interface is accepted |
| Same body, changed required execution set | Unestablished until the changed interface is accepted |

## Delivery through capsula

How to carry evidence from a source repository to a project repository.
Requires a capsula with `capsula pull` (newer than release 0.14.0).

### Source side

1. In `capsula.toml`, store the evidence file as a run artifact:

   ```toml
   server = "https://capsula.example.com"

   [vault]
   name = "telemetry-ci"

   [[post-run.hooks]]
   id = "capture-file"
   glob = "evidence.json"
   mode = "copy"
   ```

2. Run the adapter inside `capsula run` (the exported `CAPSULA_RUN_ID`
   then fills the evidence's `capsula_run_id` automatically) and push:

   ```console
   $ capsula run -- inka-evidence-rust --output evidence.json \
       --provenance source_revision=$(git rev-parse HEAD)
   $ capsula push <RUN_NAME>
   ```

   `capsula run` prints the run's ULID (`<RUN_ID>`) and its generated
   name (`<RUN_NAME>`). When using the `capture-git-repo` hook, commit or
   ignore everything the test build creates (`evidence.json`, lockfiles):
   the hook aborts on a dirty tree.

### Project side

1. Pull the run and copy the artifact to the path `inka.toml` configures:

   ```console
   $ capsula pull <RUN_ID>
   $ cp "$(capsula run-dir <RUN_NAME>)/post-0-capture-file/evidence.json" \
       evidence/test-evidence.json
   ```

   ```toml
   [evidence]
   files = ["evidence/test-evidence.json"]
   ```

2. Check that the delivered file belongs to the pulled run:

   ```console
   $ jq -e --arg run "<RUN_ID>" '.provenance.capsula_run_id == $run' \
       evidence/test-evidence.json
   ```

`inka eval` then reads the configured path as usual.

### Merging run configurations

To require several configurations (platforms, feature sets) of the same
tests, merge their evidence files into one before pushing:

1. Emit one evidence file per configuration. Give each run a distinct
   case label where the adapter has a free case axis (`--case linux` on
   the Rust adapter, `case` on the Vitest reporter).

2. Merge them with `inka-evidence-merge` (shipped with the Rust adapter;
   also `python -m inka_evidence.merge_cli` and the npm package's
   `inka-evidence-merge`):

   ```console
   inka-evidence-merge --output evidence.json ev-linux.json ev-macos.json
   ```

   Where the case axis is already taken (pytest's parametrizations),
   label the inputs instead; `label=file` prefixes that file's case ids
   as `label/case` (a segment containing a path separator is read as a
   file name, so write a file whose name contains `=` as `./odd=name`):

   ```console
   inka-evidence-merge --output evidence.json \
       linux=ev-linux.json macos=ev-macos.json
   ```

3. Push the merged file's run as in the steps above.

The merge unions each test-id's executions into one declared set — so the
bind requires every configuration — and fails explicitly on differing
bodies, duplicate cases or disagreeing `source_revision` entries. A test
present in only some inputs keeps exactly its declared cases. The
merged file's provenance is the merge's own (`--provenance`, the
`CAPSULA_RUN_ID` of the merge run), plus `source_revision` when all
inputs agree on it.

## Out of scope / follow-up work

- Environment metadata (such as lockfile hashes) and warning/error policies for
  environment changes.
- Signed attestations authenticating executors.
