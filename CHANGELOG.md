# Changelog

Release notes for inka ([日本語](CHANGELOG.ja.md)).
Each `## v<version>` section becomes the body of its GitHub Release, and `CHANGELOG.ja.md` has the same section in Japanese.
GitHub Releases keep line breaks, so write one sentence per line.
See [RELEASING.md](RELEASING.md) for how a release is cut.

## v0.0.10

This release brings format 2 to the command line, as an opt-in.
Format 2 adds counterclaims (`defeaters:`), sides, and holds that stay in force until they are released.
Its records follow a node by its text.
A project uses it by setting `[project] format = 2` in `inka.toml`.
It is experimental, and inka says so on every load.
A project without the key is of format 1.
Its hashes, its approval records and the page `inka serve` sends are unchanged, byte for byte.
The switch to format 2 as the only format comes in a later release.

### Breaking changes

- `inka init` writes `[project] inka-version` with the version that made the project.
  A project that names a version is refused by any other version of inka, before anything is computed.
  The key is optional: remove it to let any version read the project.
- A command that writes to a project leaves an empty file, `.inka.lock`, in the project root and never removes it.
  Add `.inka.lock` to the project's `.gitignore`.
- `inka fmt` writes under that lock and through the same checks as a decision.
  It rewrites nothing when a file it read has changed since.
  It no longer replaces a file it has no permission to write.
- In `inka-core`, a front end reaches a review through `review::page` and `review::apply`.
  Reading and writing go through the `storage` module (`Storage`, `WorkingTree`, `InMemory`).
  `review::decide` and `review::check_store` take a storage or a reader.
  The request of a page (`DecisionRequest`) can carry `side`, and its `target` and `view_hash` can be `null`.

### The argument language

- `supporters:` is the name of the list that was `children:`.
  `children:` is still read, with a warning, and `inka fmt` rewrites it.
  The hashes are the same under either name.
- `defeaters:` lists the nodes that argue against a block, on a block of every mode.
  Every node an objective reaches is on the pro side or the con side, by the lists that reach it.
  A node that no objective reaches has no side.
  A node reachable on both sides is an error of `inka check`.
- The language server shows each block's side as an inlay hint, `(pro)` or `(con)`, in a project of format 2.
  It keeps the hints that a duplicated id or a reference to nothing leaves certain.
- The language server works on Windows.

### Format 2 (opt-in, experimental)

- The view hash of a node includes its direct defeaters.
  Records are written to `records/`, each with the local view it was made on under `records/views/`.
- A record is an `accept`, a `resolved`, a `hold`, an `abstain` or a `release`.
  An approval is matched by the kind and the text of a node, so renaming a node keeps its approvals.
- A hold stays in force until a release names it; an approval or an edit does not end it.
  A hold whose node is removed moves to the node that listed it.
  A hold that has lost its place fails the overall result until it is released or reattached.
- A defeater stops the node it argues against until it is defeated.
  It is defeated by an answer that is established, or, for a bind, by evidence that fails.
- Every defeater carries a hold from the moment it exists.
  A session of `inka review` or `inka serve --as` registers the defeaters of the source that have none.
  `inka check` fails on a defeater that is not registered.
- A bind without imported test evidence cannot be a counterclaim or be listed under `defeaters:`.
  `inka check` says to deliver the evidence or to write the block as a `fiat`.
- Approver names that differ only in the case of their letters are one approver.

### Review of format 2 on the command line

- `inka review <node>` takes `--accept`, `--resolved`, `--hold` and `--abstain`.
  `--abstain --on <hold>`, `--release <hold>` and `--reattach <hold> --to <node>` act on a hold.
  A hold is named by its identifier or by its first eight digits or more.
- The interactive review shows the side of each target and takes each hold on it in turn.
  It shows what changed since the version you approved, item by item.
  `--all` walks every target, those you have judged among them.
- Raise defeater and Answer defeater write a counterclaim into the source from within the review.
  Turn into defeater makes one from a hold.
- `inka review --list` lists every hold in force.
  `inka eval --json` gives each hold with the text it was placed on, or `null` when that text is not stored.
- `--tag <tag>` on `inka eval` and `inka review` narrows what is listed and walked.
  The overall result, and the exit code of `inka eval`, stay those of the whole argument.
- `docs/en/design/cli.md` describes the commands, the prompts and the output.

### Writing to a project

- One inka at a time writes to a project, and a write is refused when the project is no longer what was read.
- A write of several files that fails is put back.
  The error says `nothing was written` or names what could not be put back.
- A write that succeeded is durable: the files and their directories are synced.
- An interactive `inka review` reads the project again for every decision.
  A record made by someone else, or an edit, during a session affects the one decision it meets.
  It no longer ends the session, unless the project can no longer be read for review, as when an edit leaves it
  failing to check.
  A session over a project of format 2 also ends when an edit makes it one of format 1.
- `docs/en/design/spec.md`, Project layout, states what a write guarantees and where that stops.

### Fixes

- `inka serve` sends a Content-Security-Policy, and the Web UI never runs text that comes from the argument.
- The Web UI no longer opens a preview nobody is pointing at after a click on a node reference.
- `inka eval` and the review page are read whatever is wrong with `records/views`.
- The Rust tests run on Windows and macOS as well as Linux.

## v0.0.9

This release gives every reviewer a review queue of their own.
What one reviewer decides no longer takes a target away from the others.

### Breaking changes

- The queue of `inka review --as <approver>` and `inka serve --as <approver>` is the one of that approver.
  It is longer than before for a reviewer who shares a project with others.
- The page `inka serve` sends can carry the review state and queue group `approved_by_others`.
  A `declined` review state carries `undecided`.
- In `inka-core`, `review::derive_queue`, `wire::page` and `wire::snapshot` take the reviewer the queue is derived for.
  `QueueState`, `ReviewState` and `ReviewGroup` have a new variant, and their `Declined` variants a new field.

### Review (`inka review` and `inka serve`)

- A target that only other reviewers have approved stays in your queue, as approved by others.
  It leaves the queue when you approve its current content yourself.
  It used to disappear for everyone as soon as one reviewer approved it.
- `inka review --list` and the sidebar of the Web UI list these targets under `Approved by others`, with who approved.
- A target another reviewer declined takes your decision until you have recorded one on its current content.
  It used to be listed for information only.
- An approval still does not lift a veto: that takes an edit or a retraction.
- A read-only `inka serve` has no reviewer, and its queue is as before.
- What `inka eval` reports is unchanged.
- A target shows where each direct child stands.
  That is its status, each reason it is blamed, or how many blamed nodes lie below it.
  A parent can come up before the claims under it, and this says why.
- A declined child that is a structure says who declined it and not why.
  The comment is about the structure's own children, so it is read in the structure's own local view.

## v0.0.8

This release brings `inka review` to the browser and redraws the graph as cards.
`inka serve` now hosts a Web UI with two surfaces: one walks the review queue, the other explores the whole argument.

### Breaking changes

- `inka serve` no longer answers `GET /elements.json`; `inka export` is the way to get the cytoscape `elements` JSON.
- `inka serve` starts on a project that fails `inka check` and shows its findings in the page.
  It used to exit with an error.

### Web UI (`inka serve`)

- The review surface walks the queue `inka review --list` prints, one target at a time.
- Each target is shown as its local view: its description, evidence reference, direct children and deadline.
- Every comment is shown with what it is attached to.
- Descriptions are rendered as Markdown, and the source text the hash is computed from is one click away.
- `inka serve --as <approver>` records approve and decline from the browser, as the same record `inka review` writes.
- A recording server listens on a loopback address only and accepts a decision only from its own pages.
- A decision is recorded only if the target still has the content that was on screen.
- The graph shows every node as a card with its mode, id, status and description.
- The graph opens with the objectives and their direct children, and each card expands or collapses on its own.
- A collapsed card says how many nodes lie below it and how many of them are blamed.
- Clicking a card opens its local view beside the graph, and the panes can be resized by dragging.
- A sidebar on both surfaces lists the review queue and every node, and searches them by id and description.
- Hovering a reference to a node previews it.
- Every node shows the verdict `inka eval` gives it, and the count of established nodes is always in sight.
- Nodes that no objective reaches are drawn as roots of their own and marked as unreachable.
- The page reads the project again on every load, so an edit or a new approval shows without restarting the server.

### Command line (`inka`)

- `inka review` lists and walks its targets from the leaves up, so a subtree is finished before the claim it supports.

### Development

- The data the Web UI receives is defined in Rust (`inka_core::wire`), and its TypeScript types are generated from it.
- The Web UI is developed against a running `inka serve`; the Vite dev server no longer answers from fixtures.
- `scripts/release.py prepare` stops before the commit, so the release notes are written before the pull request opens.
- CodeRabbit reviews a pull request when it is opened, not on every push.

## v0.0.7

This release makes the output of `inka review` easier to read, with colour and a clearer layout.

### Command line (`inka`)

- `inka review --list` groups the queue under a heading per state, with the number of targets in each heading.
- The queue shows who approved or declined a target, or why it is blocked, in one aligned column.
- Each interactive target opens with a rule as wide as the terminal that carries the position, `mode:id` and the state.
- The description under judgement sits in a frame in the colour of its state and wraps to the terminal width.
- Children are drawn as a tree, each in a frame of its own with its id in the top edge.
- Unapproved is yellow, stale magenta, declined red, blocked dim, and a recorded approval green.
- The state is always written as text too, so nothing depends on colour alone.
- Colour follows standard output, so `inka review --list | less` carries no escape sequences without `--color always`.

### Development

- `scripts/release.py prepare` opens the pull request that prepares a release.

## v0.0.6

This release resolves dotted value paths into nested tables and adds completion to the language server.

### Values

- `{$instrument.diameter_cm}` resolves through nested tables in a values file.
- A values file grouped by area works as it stands, without a flattened copy.
- Collisions between values files are still checked at the top-level key only.
- A nested key outside the identifier grammar has no dotted path.

### Language server (`inka-lsp`)

- The language server answers `textDocument/completion`.
- Completion works from the text before the cursor, so it helps while the file does not parse.
- It offers mode keywords between blocks and the properties a block's mode still lacks.
- It offers block ids in a `children:` list, phases after `until:`, promote targets, and value keys after `{$`.
- A dotted value path counts as one word when value keys are completed.

### Documentation

- The documentation site, in English and Japanese, is published to GitHub Pages from `main`.
- The READMEs list every field `inka export` writes.
- The documentation site lists the Formatting, Test Evidence and Web UI pages.

## v0.0.5

This release changes nothing in inka itself and fixes how the release workflow publishes the crates.

### Distribution

- The crates are published to crates.io, which v0.0.4 failed to do, so `cargo install inka-cli` embeds the viewer.
- A dry run of the release workflow rehearses the crates.io publish with `cargo publish --dry-run`.

## v0.0.4

This release builds the graph viewer into `inka`, so `inka serve` works without downloading anything else.

### Command line (`inka`)

- `inka serve` serves the graph viewer compiled into the binary, so `--assets` is no longer needed.
- `--assets <DIR>` still serves a viewer bundle from disk, for working on the viewer itself.
- `cargo install inka-cli` embeds the viewer as well.

### Distribution

- The web viewer bundle `inka-web-<version>.tar.gz` is no longer attached to the GitHub Release.
- The npm package is staged on npm by the release workflow and made public when a maintainer approves it.
- The crates were not published to crates.io; v0.0.5 publishes them.

## v0.0.3

This release changes nothing in inka itself and fixes how the release workflow publishes the packages.

### Distribution

- The npm package `@inka-project/inka-evidence` is published to npm, which v0.0.2 failed to do.
- Publishing to Open VSX fails at once when the `OVSX_PAT` secret is missing, instead of waiting for a token.

## v0.0.2

This release adds `inka init` and is the first to publish the packages to their registries.

### Command line (`inka`)

- `inka init [PATH]` scaffolds a new project with `inka.toml`, an empty `values.toml`, and a starter argument.
- The new project passes `inka check` and `inka fmt --check` as it stands.
- The project name defaults to the directory's name, and `--name` overrides it.
- `--phases` sets `phases.order`, and its first entry becomes `phases.current` (`M0` by default).
- `inka init` only adds files and never overwrites an existing project.

### Distribution

- GitHub Releases now attach prebuilt binaries for Linux (musl) and macOS on x86_64 and aarch64, and Windows on x86_64.
- They also attach the VS Code extension per platform, the Python wheels and sdist, and the npm package.
- The web viewer bundle for `inka serve --assets` is attached as well.
- Every asset has a build provenance attestation and is listed in `SHA256SUMS`.
- The crates are published to crates.io, `inka-evidence` to PyPI, and `@inka-project/inka-evidence` to npm.
- The VS Code extension is published as `inka-project.inka-vscode` to the VS Code Marketplace and Open VSX.
- The VS Code extension bundles `inka-lsp`, and uses it before one on `PATH`.

### Breaking changes

- The npm package is renamed from `@ut-issl/inka-evidence` to `@inka-project/inka-evidence`.

## v0.0.1

The first release of inka, a text DSL for writing design arguments as structured, reviewable claims.
Every package in the repository is released together under this version.

### Command line (`inka`)

- `inka check` loads a project and reports every structural problem in its argument.
- `inka eval` evaluates the argument: whether it is currently valid, and if not, why not.
- `inka review` lists the approval targets, walks them interactively, or records a single decision.
- `inka fmt` rewrites every argument file in the canonical layout; `--check` only lists the files it would change.
- `inka export` writes the argument as cytoscape `elements` JSON, and `inka serve` serves the read-only graph viewer.

### Editor support

- `inka-lsp` provides diagnostics, hover, go to definition, find references, rename, and semantic tokens.
- It also provides inlay hints, approval code lenses, and document formatting.
- A VS Code extension in `editors/vscode` registers the language and starts the server.

### Test evidence

- Test evidence v1 is a JSON schema for the results of test runs that an argument can cite.
- `inka-evidence-rust` emits it from cargo-nextest runs.
- The `inka-evidence` Python package emits it, with a pytest plugin.
- The `@ut-issl/inka-evidence` npm package emits it, with a Vitest adapter.

The packages are not yet published to crates.io, PyPI, npm, or the VS Code Marketplace.
Build them from this repository.
