# inka — Formatting

The canonical layout of `.inka` files, produced by `inka fmt` and by the
language server's formatting request. The [specification](spec.md) defines what
a file means; this page defines only how it is laid out. Japanese version:
[日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/formatting/).

## Example

````text
// File comment.

// Comment on the block.
structure pointing_ok #mission #aocs {
    ```
    In steady-state observation mode, the pointing control error is at most {$pointing_accuracy}
    ```
    // Comment on the supporters property.
    supporters:
        // Comment on this supporter.
        attitude_knowledge_ok,
        control_law_ok,
        mass_properties_valid
    defeaters:
        // Comment on this defeater.
        wheel_jitter_exceeds_budget
}

fiat mass_properties_valid {
    ```
    The mass properties used by the control design match the flight model
    ```
    // Awaiting the mass-properties test.
    until: M3
    promote: bind
}

structure single {
    ```
    ...
    ```
    supporters: only_supporter
}

bind control_law_ok {
    ```
    ...
    ```
    test: "tests/control.rs::pointing_error"
    defeaters: gyro_bias_drifts
}
````

## Guarantees

- **Meaning is preserved.** Formatting never changes any view hash, and the
  formatted file parses to the same syntax tree apart from source positions and
  the indentation of fence content.
- **Idempotent.** Formatting a formatted file changes nothing.
- **Errors are not formatted.** A file with a parse error is left untouched and
  reported. Comments never cause one.

## Layout

- **File.** UTF-8, LF line endings, no trailing whitespace, exactly one final
  newline. The file comment comes first, followed by one blank line. Blocks
  keep their source order and are separated by exactly one blank line.
- **Indentation.** Four spaces per level; never tabs. Block headers and their
  comments sit at level 0, everything inside a block at level 1, and the
  entries of a multi-line `supporters:` or `defeaters:` list at level 2.
- **Block header.** `<mode> <id> #tag ... {` with single spaces; tags keep their
  source order.
- **Block body.** The description, then `supporters:` / `test:` / `veriq:`,
  then `defeaters:`, then `until:`, then `promote:`. One property per line,
  written `key: value`. No blank lines inside a block.
- **The earlier name.** `children:`, the earlier name of `supporters:`, is a
  parse error, so a file that has it is not formatted; it is written
  `supporters:` by hand.
- **Description.** The fences sit at level 1. The opening fence keeps its
  length and info string, and the closing fence takes the opening fence's
  length. The content loses its common leading-space indent and every
  non-blank line is re-indented to level 1; blank lines are empty. When this
  would change the view hash — a multi-line value interpolated into the fence
  can make it do so — or the content names an undefined value, so the view
  hash cannot be computed, the content is left byte-for-byte as written.
- **Lists.** `supporters:` and `defeaters:` are laid out the same way. A single
  entry without a comment stays on the property line:
  `supporters: only_supporter`. Otherwise the property name stands alone and
  each entry follows on its own line at level 2, separated by a `,` at the end
  of the line, with no comma after the last entry. Entries keep their source
  order.
- **Comments.** Every comment is written on its own lines directly above its
  anchor, at the anchor's level: block comments above the block header, property
  comments above the property, list-entry comments above the entry, and the
  file comment at the top of the file. Each text line becomes `// <line>`, or
  `//` when the line is empty. Trailing and dangling comments therefore move
  above their anchor; their text and attachment do not change.
- **Line width.** Lines are never wrapped.

## Commands

- `inka fmt [PATH]` rewrites every `*.inka` file of the project at `PATH`
  (default: the current directory) in place.
- `inka fmt --check [PATH]` writes nothing; it lists every file that would
  change and exits non-zero if there is one.
- Both read the project's manifest and values, which decide whether a fence
  may be re-indented; when they cannot be loaded, nothing is formatted. A file
  with a parse error is reported as `inka check` reports it and left
  untouched, the other files are still formatted or listed, and the command
  exits non-zero.
- In a project of format 2 both cover the line endings of the record files
  too: the files the check against the git history compares byte for byte,
  `records/*.jsonl` and every file under `records/views/`. `inka fmt` takes
  away each carriage return that a line feed immediately follows, and changes
  nothing else; a carriage return that no line feed follows stays. It gives
  back the LF that HEAD has where git's line-ending conversion wrote CRLF on
  checkout (`spec.md`, Evaluation semantics). `inka fmt --check` lists each
  file with such a carriage return, after the argument files. A file that is
  rewritten is not printed, as an argument file is not.
  - The record files are written in the one write of the argument files:
    under the project's lock, and only if nothing that was read has changed.
    A record file appended to after it was read is not overwritten.
  - A file that HEAD itself holds with a carriage return before a line feed
    is left as it is, and not listed: CRLF is what was committed, and the
    check against the history holds the working tree to it. Only such files
    are kept back. When the history cannot be read — outside a git
    repository, without `git`, with a HEAD that cannot be read — every file
    is given LF line endings.
  - Git is run only to read HEAD, and nothing is staged or committed. A file
    git does not track or ignores, and one with lines not committed yet, is
    rewritten in place like the others.
  - Symbolic links are followed. A file that several paths lead to is read
    and listed once, by the first of them in sorted order, and a directory
    under `records/views/` is listed once however many links lead to it.
    When two of the files to rewrite are one file — a stored view that is a
    link to an argument file — and would get different content, both are
    named and nothing is written.
  - An entry under `records/` whose kind cannot be found out — in a
    directory that can be listed and not searched — fails the run, with
    `--check` too: it is not passed over.
  - The `approvals/` of a project of format 1 is not compared with the
    history, and is not touched.
- The language server answers `textDocument/formatting` with the same output
  for the open document.
