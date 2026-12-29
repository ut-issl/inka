# inka for VS Code

Minimal language support for `.inka` files: language registration, a
deliberately simple TextMate grammar, and a client for the `inka-lsp`
language server. The server provides:

- diagnostics that follow every edit, saved or not;
- hover, go to definition, find references, and rename (which touches no
  record and loses no acceptance: an acceptance counts for the content it was
  given on, whatever the block is called). A rename changes the last segment
  of an id, so a block in a namespace stays in it: `power::bus` renamed to
  `rail` is `power::rail`, and each reference keeps the form it was written
  in (`bus` becomes `rail`, `power::bus` becomes `power::rail`). A new name
  with `::`, or one another block of the namespace has, is refused. A rename
  edits the argument files only: an id written in the policy file is changed
  by hand;
- the same for the items — terms, figures and tables — and the references
  to them, `{@id}`, in a description or in the body of an item. Hover on a
  reference shows the kind, the display name and the body of the item, with
  its values and references expanded, and for a figure its file; on the id
  of the item's own block it also lists the nodes that use the item, by a
  reference of their own or through the bodies of the items they refer to.
  Go to definition jumps from a reference to the block, find references
  lists every `{@id}` that names the item, and rename changes the block and
  every reference by the rules above: `{@aocs::rw}` becomes `{@aocs::wheel}`,
  and a name a node or an item of the namespace has is refused. A `{@id}` in
  a comment, in a display name or in a value is literal text, and none of
  this applies to it;
- semantic tokens — ids read as type names (teal in the default dark theme),
  the id of a `{@id}` among them, and the CommonMark inside fenced
  descriptions and bodies is highlighted the way the current theme styles
  Markdown. `term`, `figure` and `table` are keywords where they open an
  item and plain ids anywhere else, which only the server can tell exactly;
- inlay hints showing, after each `supporters:` or `defeaters:` entry, the
  first contract line of the block it names, with the whole contract as a
  tooltip. VS Code caps the
  combined hint length per line and drops hints past the cap, so this
  extension sets `editor.inlayHints.maximumLength` to `0` (no cap) for inka
  files only — override it under `"[inka]"` in your settings if you prefer;
- an inlay hint before each block's keyword showing
  the side the block is on, `(pro)` or `(con)`, as in `(con) fiat <id> {`. A
  block reachable on both sides has no hint, and the `check` error on it says
  why;
- read-only code lenses with every block's state (established, or the reason
  it is not), refreshed when the records under `records/` change on disk.
  The extension watches files in the workspace folders only: open the
  project directory, the one holding `inka.toml`, and not `argument/` alone,
  or a change on disk to `records/`, `inka.toml`, the values or the
  evidence beside it refreshes neither the lenses nor the diagnostics;
- document formatting (Format Document) with exactly the output of
  `inka fmt`; a document that does not parse, or whose project's manifest or
  values cannot be loaded, is left as it is. Formatting on save is not turned
  on for you — enable `editor.formatOnSave` under `"[inka]"` if you want it;
- completion, accepted with Tab or Enter: the mode keywords and `term`,
  `figure` and `table` between blocks, the properties a block's mode still
  lacks (`name:` in an item, and `file:` in a figure), the ids of other
  blocks in a `supporters:` or `defeaters:` list, the phases after `until:`,
  the modes after `promote:`, and the value keys after `{$` in a description
  or in the body of an item. After `{@` there, it offers the items of the
  project, each as a reference from that file writes its id — `rw` in the
  namespace of the item, `aocs::rw` from elsewhere, `::rw` for an item at
  the root from inside a namespace — with its kind and display name, and its
  body as documentation. It works from the text around the cursor, so it
  keeps working while the file does not parse.

Policy files (`.inkapolicy`, see the
[policy language](https://github.com/ut-issl/inka/blob/main/docs/en/design/policy-language.md))
are a language of their own, `inka policy`, chosen by the extension alone. They get:

- a grammar of their own, which colors the declarations, the labels of rules,
  predicates and filters, roles, phases and tags;
- their syntax errors as diagnostics, at their positions, for each policy file
  in the root of a project;
- completion of the roles the file declares inside `role(` and after
  `accept policy role`, of its phases in order inside `fresh(`, after
  `when phase <op>` and after `current`, and of the tags of the argument and
  of the policy after `#`;
- document formatting with exactly the output of `inka fmt`.

The grammar stays flat on purpose — rich highlighting inside fenced
descriptions is the server's job via semantic tokens, which supersede these
scopes once the server provides them. Beyond keywords and ids it only colors
the phase after `until:` (as a function name: pale yellow in the default dark
theme), the mode after `promote:` (like the mode keyword opening a block),
and the id of a `{@id}` inside a fence (like every other id). It colors
`term`, `figure` and `table` as keywords where a header follows on the same
line — an id, any tags and `{` — and `name:` and `file:` like the other
properties.

## Install

Install `inka-project.inka-vscode` from the
[Marketplace](https://marketplace.visualstudio.com/items?itemName=inka-project.inka-vscode)
or [Open VSX](https://open-vsx.org/extension/inka-project/inka-vscode), or pick the
`inka-vscode-v<version>-<platform>.vsix` of a
[GitHub Release](https://github.com/ut-issl/inka/releases) and use
*Extensions: Install from VSIX…*. The extension is platform-specific because
it bundles `inka-lsp` under its own `server/` directory.

The server is found in this order: the `inka.serverPath` setting when it is
set; the bundled `server/inka-lsp`; and `inka-lsp` on `PATH`. So a release
needs no setup, and a development build of the server wins as soon as the
setting points at it. Running the extension from source (below) uses the
server of the checkout without any setting.

## How to run from source

1. `npm ci` in this directory.
2. Open **this directory** (not the repository root) as the folder in
   VS Code — e.g. `code editors/vscode` from a terminal.
3. Press `F5` (or Run → Start Debugging). The bundled launch configuration
   compiles the extension, runs `cargo build -p inka-lsp` at the repository
   root, and opens a second VS Code window titled
   **[Extension Development Host]** with the extension loaded. That window
   runs the server from this checkout's `target/debug/` — passed through the
   `INKA_LSP_DEV_SERVER` environment variable, which the extension reads
   only in an Extension Development Host — so nothing needs installing or
   configuring. Only that second window has inka support; the first one is
   just the debugger.
4. In the Extension Development Host window, File → Open Folder… and pick a
   folder containing an inka project (any ancestor works — the server finds
   the nearest `inka.toml` per file), then open a `.inka` file. Break a
   `supporters:` reference to see a diagnostic appear before saving.

To stop, close the Extension Development Host window or press the red stop
button in the first window.

To run a server you built outside the launch configuration instead of a
bundled one or the one on `PATH`, point the `inka.serverPath` setting at the
binary with an **absolute** path, for example
`/home/you/inka/target/debug/inka-lsp` — settings do not expand
`${workspaceFolder}`. The setting is machine-scoped, so a workspace cannot
quietly point it at a script of its own. The binary is churned by
`cargo build`, so consider adding `**/target/**` to `files.watcherExclude`
if your editor does not already exclude it.

## Packaging

`npm run package` (`vsce package`) builds a `.vsix` of the host platform's
layout from this directory; drop an `inka-lsp` binary into `server/` first to
bundle it, as the release workflow does for every platform (see
[RELEASING.md](../../RELEASING.md)).
