# inka

Structured argumentation with accountable acceptances. Text-based, LSP-powered, built for iterative development.

## Install

Every [GitHub Release](https://github.com/ut-issl/inka/releases) ships the same version of every package, for x86_64 and
aarch64 Linux, x86_64 and aarch64 macOS, and x86_64 Windows.

- **Command line.** Download `inka-v<version>-<target>.tar.gz` (`.zip` on Windows) from the release and put `inka`,
  `inka-lsp`, `inka-evidence-rust` and `inka-evidence-merge` on your `PATH`. With a Rust toolchain,
  `cargo binstall inka-cli` fetches the same archive, and `cargo install --locked inka-cli` (or `inka-lsp`,
  `inka-evidence-rust`) builds from [crates.io](https://crates.io/crates/inka-cli).
- **VS Code.** Install `inka-project.inka-vscode` from the
  [Marketplace](https://marketplace.visualstudio.com/items?itemName=inka-project.inka-vscode) or
  [Open VSX](https://open-vsx.org/extension/inka-project/inka-vscode); it bundles `inka-lsp`. The release also carries the
  `.vsix` for *Install from VSIX…*.
- **Web UI.** Built into `inka`: `inka serve` needs nothing else. `--assets <DIR>` serves a bundle you built
  yourself instead.
- **Test evidence adapters.** `pip install inka-evidence` (pytest, [PyPI](https://pypi.org/project/inka-evidence/)) and
  `npm install --save-dev @inka-project/inka-evidence` (Vitest, [npm](https://www.npmjs.com/package/@inka-project/inka-evidence));
  the Rust adapter `inka-evidence-rust` is in the command-line archive.

`SHA256SUMS` on the release lists every asset, and each asset carries a GitHub build provenance attestation
(`gh attestation verify <file> --repo ut-issl/inka`). [RELEASING.md](RELEASING.md) describes how releases are cut.

## QuickStart

An inka project is a directory holding `inka.toml` and an `argument/` directory of `*.inka` files.
This repository ships three of them, so everything below runs as written from the repository root:
`tests/fixtures/aocs` (a satellite attitude-control argument), `tests/fixtures/dogfood` (inka's
argument for itself) and `tests/fixtures/review-loop` (an argument that has been through the review of step 6
once).

You need a Rust toolchain for the commands, and Node.js for the Web UI in step 3.

### 1. Check an argument

`check` loads a project and reports every structural problem in it — undefined references, duplicate
ids, dependency cycles, a missing objective, nodes no objective reaches, a defeater no hold registers yet.
A clean project says nothing and exits 0.

```console
cargo run -p inka-cli -- check tests/fixtures/aocs
```

Findings are printed as annotated source snippets. Errors exit 1; warnings alone still exit 0.

To get an `inka` binary on your PATH instead of typing `cargo run -p inka-cli --` every time:

```console
cargo install --locked --path crate/inka-cli
```

The rest of this section uses that binary.

### 2. Export the argument

`export` writes the argument to standard output as cytoscape.js `elements` JSON — inka's machine
interface to the graph. Anything that reads JSON can consume it, so the built-in Web UI is never the
only way to read an argument.

```console
inka export tests/fixtures/aocs > aocs.elements.json
```

Each node carries its id, discharge mode, namespace, interpolated description, tags, whether it is
an objective root, evidence target, deadline and attached comments. Each edge is one entry of a
`supporters:` or `defeaters:` list, from the block that lists it to the block it names, and carries that
entry's comment; an edge to a defeater has `"kind": "defeater"`. The terms, figures and tables of the
argument follow as elements with `item`, and each reference to one as an edge with `"kind": "reference"`;
`inka items` lists them with the nodes that refer to each. The output is deterministic, so
it diffs cleanly between runs. An argument that does not load, or whose graph has errors, exports nothing;
what only `check` looks at, such as a defeater not registered, does not stop it.

### 3. Build the Web UI

The Web UI is a static front-end bundle under [`web/`](web/README.md) that `inka` embeds at compile time, with
the core built as Wasm (`npm run core`, which needs Rust and wasm-pack). Build it once, then build `inka` again
so it picks the bundle up:

```console
cd web
npm install
npm run core
npm run build
cd ..
cargo build -p inka-cli
```

This writes `crate/inka-cli/web-dist`, which the crate's build script compiles into the binary (so run
`cargo install --locked --path crate/inka-cli` after this step, not before, to get an `inka` with the Web UI). A
release binary already carries it.

### 4. Review and explore in the browser

`serve` hosts the Web UI and feeds it the argument. Started like this it is read-only: nothing it serves
can change the argument, the records, or any other state. (On a device that holds a valid certificate from
`inka auth`, it instead records as the certificate's reviewer, signed, and says so as it starts. `inka auth`
logs in with GitHub, by a code shown in the terminal, and stores the certificate on the device; inka renews
it without asking while the login is less than 90 days old.) Every page load reads the project again, so an
edit or a new record shows on reload without restarting the server; a project that fails `check` is shown as
its findings until it is fixed.

```console
inka serve tests/fixtures/aocs
```

Open <http://127.0.0.1:8080>. There are two surfaces, and a sidebar on both that lists the review
queue and every node and searches them by id and description:

- **Review** walks the queue `inka review --list` prints, one target at a time. Each target is shown
  as its local view — its description, its evidence reference, the descriptions of its supporters and
  defeaters and its deadline, each with the comments attached — with descriptions rendered as Markdown, and
  with the holds in force on it.
- **Graph** shows the whole argument as cards carrying each node's mode, id, status and description.
  It opens with the objectives and the nodes they list; expand a card to go deeper, click one to
  read its local view beside the graph, and press `Esc` to close it.

Every node shows the verdict `inka eval` gives it, and the count `established n/m` is always in sight.

To review in the browser, start it with a reviewer:

```console
inka serve tests/fixtures/dogfood --as iwata
```

The review surface then takes each target as `inka review` does: first the judgement on the node — Accept,
Place hold, Abstain, Raise defeater on the pro side; Mark resolved, Not resolved, Answer defeater on the con
side — then each hold in force on it, with Release hold, Abstain and Turn into defeater. A decision appends the
same record `inka review --as iwata` would, to `records/iwata.jsonl`, and a defeater raised there is written
into the argument with a hold on it. On the policy page, when the reviewer asks for it, a recording server also
rewrites the names in the roles of the policy file as accounts, as `inka policy accounts` does. Those are the
only things the server can change. Who decisions are
recorded as is fixed when the server starts; the page of a recording server registers the defeaters no hold
registers yet when it is opened, the server listens on a loopback address only and accepts a decision only from
its own pages; and a decision is recorded only if the target still has the content that was on screen.

Useful flags: `--port` (default 8080), `--host` (loopback by default, so an argument under review is
not published to the network), and `--assets <DIR>` to serve a bundle from disk instead of the
embedded one; a page records only when the core in its bundle is of the server's version. The
cytoscape JSON of step 2 comes from `inka export` only; the server does not serve it.

### 5. Start your own project

`init` lays out a new project: an `inka.toml`, an empty `values.toml`, and a starter
argument in `argument/objective.inka` — an objective resting on one fiat, which `check` and `fmt --check` accept
as it stands.

```console
inka init my-argument
```

The directory is created if it is missing. The name defaults to the directory's name (`--name`
overrides it). `init` only ever adds files: it fails without writing anything when any file it would
create already exists.

Such a project has no phases and no policy: every target needs one acceptance, from anyone. With
`--phases BBM,EM,FM`, `init` also writes a policy file, `project.inkapolicy`, which declares the phases with
the first as the current one, and names it under `[policy]` in `inka.toml`. A policy is reviewed like the
argument: accept its parts with `inka review --policy --as <reviewer>`, run in the project directory, since the
argument is not established while its policy is not formal. The policy is also where a project says whose
acceptance a node needs; see
[Policy language](docs/en/design/policy-language.md).

An argument can define the terms, figures and tables its descriptions use — *items* — once, and refer to
them with `{@id}`, which reads as the display name of the item. The aocs example does, in
`argument/items.inka` and `argument/pointing.inka` (the description is cut short here):

````text
term rw #actuator {
    ```
    A reaction wheel: a flywheel whose speed is changed to exchange angular
    momentum with the body.
    ```
    name: "reaction wheel"
}

bind actuator_authority_ok {
    ```
    Each {@rw} in {@wheel_layout} carries a torque and momentum margin of at least {$wheel_momentum_margin} …
    ```
    veriq: "aocs.verify_momentum_budget"
}
````

A `figure` also names an image file of the project with `file:`, and a `table` holds its rows in its body.
An item is not a node: nothing is accepted on it. It is part of what an acceptance of each node that refers
to it covers, so changing its display name, its body, the comment on it or its image makes those acceptances
stale, as changing a value does. `inka items` lists the items with the nodes that refer to each:

```console
inka items --path tests/fixtures/aocs
```

`init` also writes a `.gitattributes` with three lines, `records/*.jsonl -text`,
`records/views/** -text` and `records/policies/** -text`. Records are compared with the git history
byte for byte, so git must not convert their line endings on checkout, which it does on a machine
with `core.autocrlf` set. A `.gitattributes` that is already there is left as it is, and `init` says
which lines to add. It is the one git rule inka writes: `.inka.lock` is not ignored for you.

A project that was made without these lines and is checked out with CRLF stops at `inka eval`, which
names the files. Nothing is missing from them; they have to get their LF line endings back:

```console
inka fmt my-argument
```

`fmt` takes away the carriage return before each line feed in the record files and changes nothing
else; a file that was committed with CRLF is left as it is. It runs git only to read HEAD, stages
and commits nothing, and a record you have not committed yet stays in its file.
Then put the lines `inka eval` names in `.gitattributes` in the project directory, so that git does
not convert the files again.

- Do not stage or commit a record while a file has CRLF: with the conversion off, git stores the CRLF
  lines as they are, and every committed line is rewritten. Do not delete `records/` to check it out
  again either: that loses the record files git does not track or ignores.
- When `inka eval` reports a missing line or a changed view as well, put that back first.

Run `inka eval` again; when it no longer names a file, commit as usual.

### 6. Evaluate and review

`check` asks whether the argument is well-formed; `eval` asks whether it currently holds. It
reports how many nodes are established and, for each one that is not, why not. It exits 0 only when
every node is established, and `--json` writes the same result for other tools.

```console
inka eval my-argument
```

A fresh project establishes nothing, because no one has accepted it yet:

```text
established 0/2
blame:
  objective:goal: no acceptance covers the current content
  fiat:premise: no acceptance covers the current content
```

`review` shows the targets waiting for a decision and records decisions on them, as the reviewer named by
`--as`:

```console
inka review --path my-argument --as alice --list
inka review --path my-argument --as alice premise --accept
inka review --path my-argument --as alice goal --accept
```

Without `--list` or a target, `review` walks the queue interactively. The queue runs from the leaves
up, one subtree at a time, so a block comes after everything below it. A block that cannot take a decision —
its deadline has passed, or no objective reaches it — is listed with why, and is not offered. A target shows
each node it lists with the status `inka eval` gives it, and the reasons when that node is blamed.

Every decision is appended to `records/<reviewer>.jsonl`, the local view it was given on is stored under
`records/views/`, and nothing is ever rewritten. An accept on the pro side, or a resolved on the con side, is
an *acceptance*, and it covers the content it was given for: editing a block makes its acceptance changed
since accepted, and that of the blocks whose local view shows its text. Each such block goes back in the queue.

Recording a decision leaves an empty file, `.inka.lock`, in the project directory: inka locks it
while it writes and never removes it. It holds no data. Add `.inka.lock` to the project's
`.gitignore` if you do not want git to show it.

The queue is the one of the reviewer named by `--as`. Everyone may review every block, so a block
someone else has accepted is still offered, as accepted by others, until you accept its current
content yourself.

A reviewer who objects places a hold, which must say why. It stays in force until a release names it:
neither an acceptance nor an edit ends it.

```console
inka review --path my-argument --as bob premise --hold --comment "cite the source of this claim"
inka eval my-argument
```

```text
established 0/2
blame:
  fiat:premise: on hold by bob, placed on fiat:premise: cite the source of this claim
holds:
  sha256:abde1d21… by bob on fiat:premise: cite the source of this claim (in force on premise)
```

A release names the hold by the identifier `inka eval` and `inka review --list` print, or by the first 8 or
more of its digits, and must say why as well. After it, `inka eval` reports `established 2/2`:

```console
inka review --path my-argument --as bob --release abde1d21 --comment "the source is cited now"
```

An objection that is a claim of its own is written as a defeater: a block listed in the `defeaters:` of the
node it argues against. A defeater is on the con side, and while it stands it stops that node.

````text
fiat premise {
    ```
    A claim taken as given until structure or evidence supports it
    ```
    defeaters: doubt
}

fiat doubt {
    ```
    The claim was only checked at room temperature
    ```
}
````

`inka check` then fails with ``defeater `doubt` is not registered``. The first session registers it with a
hold of its own — `inka review --as alice` with no decision, or `inka serve --as alice` — and says so:
`registered fiat:doubt from source: recorded a hold on it in records/alice.jsonl`. A defeater is answered by a
node hung from it, in its own `defeaters:`; `answer [d]efeater` in the walk writes one. Here `doubt` lists
`thermal_test`, a block that says the thermal vacuum test covers the whole temperature range, and the next
session registers it too. A defeater is defeated when it is resolved, nothing holds it, and its answer is
established:

```console
inka review --path my-argument --as alice --release <hold on thermal_test> --comment "the report is attached"
inka review --path my-argument --as alice thermal_test --accept --comment "test report TV-12 read"
inka review --path my-argument --as alice --release <hold on doubt> --comment "answered by thermal_test"
inka review --path my-argument --as alice doubt --resolved --comment "the thermal test answers it"
inka review --path my-argument --as alice premise --accept
inka eval my-argument
```

`premise` takes a new accept because it now lists `doubt`, which changed its local view; the accept of
`thermal_test` says why because alice already has a record on it, the hold that registered it. `inka eval`
then reports `established 4/4`. `tests/fixtures/review-loop` has been through this loop with three
reviewers, and its README shows what `inka eval` says of it.

The other decisions: `--abstain` records that no judgement is made, on a node or, with `--on <hold>`, on a
hold; `--reattach <hold> --to <node>` places a hold whose node is gone on another node; and `--dismiss` sets
aside a bind of the con side whose evidence cannot be gathered. `--until <phase>` gives an `--accept`, a
`--resolved` or a `--dismiss` until a phase of the policy: once the project is past it, that record no longer
counts, and `inka eval` says so among the records left out. `--all` walks every target, those already
judged among them. `--tag`, `--state` and `--namespace` narrow the list and the walk to the targets that
carry a tag, are in a review state, or are in a namespace, and `--order` lists and walks them `leaves-up`,
`roots-down`, by `file` or by `id`.

`eval` also holds the records against the git history: a record line that
a commit has and that is gone stops it. That covers the last commit. `--since <commit>` makes the
check for every commit after the given one, which is how a shared branch is protected in CI: run it
over the commits of each pull request, on a clone that has the whole history.

```yaml
- uses: actions/checkout@v7
  with:
    fetch-depth: 0
- run: inka eval my-argument --since ${{ github.event.pull_request.base.sha }}
```

The check compares the commits that are there. A branch rewritten by a rebase or a force push no
longer has the commits it had, and nothing is compared with them: keep a shared branch from being
rewritten with the branch protection of the hosting service.

### 7. Format and edit

`fmt` rewrites every argument file in the canonical layout, and `fmt --check` lists the files it
would change and fails if there is one, which suits CI. It also gives the
record files back the LF line endings git's conversion took from them, as step 5 says.

```console
inka fmt my-argument
```

For editing, the [VS Code extension](editors/vscode/README.md) runs `inka-lsp`. It gives diagnostics
as you type, completion, hover, go to definition, find references, rename, inlay hints, code
lenses with each block's state, and formatting with exactly the output of `inka fmt`.

### Next

- [`docs/`](docs/en/index.md) — the concept, the specification, and the design of each output
- [`web/README.md`](web/README.md) — the Web UI's contract with `inka serve`, and how to develop it
- `inka <command> --help` — every flag of a command

## Pre-commit Setup

This repository uses [prek](https://prek.j178.dev), a faster drop-in replacement for [pre-commit](https://pre-commit.com).

```console
prek install --hook-type pre-commit --hook-type pre-push
```

If you prefer `pre-commit`, substitute `pre-commit` for `prek` in the command above.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
