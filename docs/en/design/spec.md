# inka — Decided Specification

Test evidence uses `test:`. The [test evidence contracts](test-evidence.md) define the responsibility
boundary and the evidence JSON semantics.

Everything on this page is settled. Hash and record layouts become frozen the
moment their golden vectors land (append-only from then on; a change of a
layout is a major version of inka).
Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/spec/).

## DSL syntax

````text
// Comment on the block.
structure <id> #tag1 #tag2 {
    ```
    description (markdown allowed; {$var} interpolation; fence ``` or longer)
    ```
    supporters:
        <id>,
        // Comment on this supporter.
        <id>
    defeaters:
        // Comment on this defeater.
        <id>
}

bind <id> {
    ```...```
    test: "<test-id>"
    defeaters: <id>
}

fiat <id> {
    ```...```
    // Short rationale for the deadline.
    until: <phase>
    promote: bind
}
````

The examples use the layout the [formatter](formatting.md) produces; the parser
itself accepts any layout.

- Blocks: `objective` / `structure` / `bind` / `fiat` + id + optional tags +
  `{}`. Indentation is never structurally significant.
- Identifiers (block ids, references, phase names, tag names) match
  `[A-Za-z_][A-Za-z0-9_-]*`; namespace-qualified references join identifiers
  with `::`.
- Exactly one fenced description per block. Fence info strings are accepted and
  reserved. Inside fences: natural language only; outside: keywords only.
- Mode-required properties, enforced at parse time: `structure`/`objective` →
  `supporters:` required; `bind` → exactly one of `test:` / `veriq:` required;
  `fiat` → neither allowed.
- `defeaters:` is optional on a block of every mode. It lists the nodes that
  argue against the block; see [Sides](#sides).
- Annotations form a group anchored on `until:` — `promote:` may only appear
  together with `until:`. `until: <phase>` may appear on any block; `check`
  rejects an `until:` phase that the project's phases do not list — the
  `phases` of the policy, where a project without a policy has no phases
  and `check` rejects every `until:`. `promote:` names
  the successor mode and is optional (an `until:` without `promote:` is plain
  expiry): on fiat the target is `structure` or `bind`; on the objective it is
  `structure` only. structure and bind take no `promote:` — announcing a mode
  change there is not supported. The rationale for a deadline is written as a
  [comment](#comments) on `until:`. The `test:` and `veriq:` properties take a
  double-quoted, single-line string value with no escape sequences — the only
  quoted values in the language, beside `name:` and `file:` of the items
  (see [Terms, figures and tables](#terms-figures-and-tables)). A `test:` / `veriq:` value is the opaque
  evidence target, which `check` does not interpret. Descriptions never use
  quotes.
- `//` line comments are part of the syntax tree; see [Comments](#comments).
- No escape for `{$` — only the exact pattern `{$path}` is interpolation, where
  `path` is one or more identifiers joined by `.` (`{$mass}`,
  `{$instrument.diameter_cm}`); everything else is literal. The `.` is a path
  separator inside `{$...}` only and is unrelated to the `::` of namespaces.
- Property order is free; duplicate properties are an error.
- Tags are free vocabulary; `check` says nothing about their names (typo
  detection belongs to policy selectors: a selector naming a tag no node
  carries warns; see [Policy language](policy-language.md)). A tag
  written twice on one block is an error, at the second occurrence (see
  [Hashing](#hashing)).
- Namespaces: `::` separator, assigned by directory under `argument/`
  (`argument/power/x.inka` → `power::<id>`, `argument/power/eps/y.inka` →
  `power::eps::<id>`); root-level files are unnamespaced; the name of a
  directory under `argument/` must be an identifier; `::` cannot be written
  inside an ID. A directory or an argument file that is reached twice through
  links is refused, since a write through one would change the other. A
  reference without `::` names a block of its own namespace only; a reference
  with `::` is the full name from the root, and a block at
  the root is written `::x` from inside a namespace. A finding about a
  reference names it by its full name. Policy selectors use the same notation
  (`power::*`); `veriq:` references keep Python's dotted `module.function`
  names.
- `test:` / `veriq:` references get a format check only at `check` time;
  existence and pass/fail are eval's job.

## Comments

A comment is a note on the element it is attached to. Comments are part of the
syntax tree, are presented with their element at review, and — except file
comments — are contract content that enters the view hash. A comment is never
a syntax error: every `//` outside a fence attaches to exactly one place.

- **Anchors.** A comment attaches to a block, to one property of a block
  (`supporters`, `defeaters`, `test`, `veriq`, `until`, `promote`), to one
  entry of a `supporters:` or `defeaters:` list, or to the file. The
  description fence is not an anchor.
- **Text.** A comment runs from `//` to the end of the line. Its text drops the
  `//`, then one following space if present, then trailing whitespace, and is
  NFC-normalized. `//` inside a fence is description text, not a comment.
- **Attachment.** Rules apply in order:
  1. *File comment.* The run of comment lines at the very top of the file
     attaches to the file when a blank line follows it.
  2. *Trailing.* A comment that follows a token on the same line attaches to
     the innermost anchor that token belongs to: a block header or its `{` →
     the block; `supporters:` → the property; a list entry and its `,` → that
     entry; `until: M3` → the property.
  3. *Leading.* A comment on its own line attaches to the anchor that the
     next token after it begins, blank lines notwithstanding. When that token
     begins no anchor, a comment inside a property — between its name and the
     end of its value — attaches to the property.
  4. *Dangling.* A comment with no anchor to attach to under rules 2–3 — before
     a description fence, inside a block header, before a closing `}` —
     attaches to the enclosing block. At the top level it attaches to the next
     block, or to the file after the last block.
- **Merging.** Several comments on one anchor join into a single text, one
  source line per text line, in source order. Blank lines between them are not
  kept, and leading and trailing empty lines are dropped. An anchor whose
  comment lines are all empty carries no comment.
- **No interpolation.** `{$var}` inside a comment is literal text.
- **Presentation.** `inka review` and the exported view show each comment with
  its anchor. File comments are not shown: they belong to no node.

## Terms, figures and tables

An argument can define *items*: terms, figures and tables that
descriptions use again and again. An item is defined once, a description links
to it, and every front end can list the items and the nodes that use each one.
An item is not cited as part of the argument: no node depends on it, and
nothing is established by it.

````text
term rw #aocs {
    ```
    A reaction wheel: a flywheel whose speed is changed to exchange angular
    momentum with the body.
    ```
    name: "reaction wheel"
}

figure wheel_layout {
    ```
    The pyramid layout of the four wheels. See {@rw}.
    ```
    name: "Figure: wheel layout"
    file: "figures/wheel-layout.svg"
}

bind actuator_authority_ok {
    ```
    Each {@rw} in {@wheel_layout} carries a margin of at least {$wheel_momentum_margin}
    ```
    veriq: "aocs.verify_momentum_budget"
}
````

- Blocks: `term`, `figure` and `table`, with an id, optional tags and `{}`,
  in `*.inka` under `argument/`. Each carries one fenced body: Markdown for a
  term and a table, the caption for a figure. `name:` is required on all
  three: the display name, since an id is ASCII only and a term often is not.
  `file:` is required on a figure and allowed nowhere else: the path of an
  image file, relative to the project root. Both take a double-quoted,
  single-line string with no escape sequences, and neither is empty.
  `term`, `figure` and `table` are not reserved words: one opens an item only
  where a block begins, so a block, a namespace or a phase may be named by one.
- Items are not nodes. They are not in the graph, have no side and no status,
  and are not evaluated or reviewed as targets. Their ids share the id space of
  the nodes: namespaces, `::` resolution, comments and the formatter apply to
  them as to any block, and an id used by both a node and an item is the
  duplicate-id error.
- Reference. `{@id}` in a description or in the body of an item, where `id` is
  an id as a reference writes one, namespace-qualified or not. It expands to
  the display name of the item, and a front end renders it as a link to the
  item. Only the places that carry the notation are links: text is never
  matched against display names. `{@id}` in a comment is literal, as `{$var}`
  is. Inside the text of a Markdown link, a reference expands to the display
  name but is not a link of its own: the link written around it wins. The body of an item may use `{@id}` and `{$var}`.
- Tags on an item are for finding and listing it. They enter no hash and decide
  nothing, and a policy selector does not select items.
- An item is contract content of every node whose description refers to it,
  directly or through the bodies of other items (see
  [Hashing](#hashing)): changing its display name, its body, the comment on it
  or its image makes the acceptances of those nodes stale, as changing a value
  does. A review presents the items a target refers to together with the
  target, and `inka items` and the page of the items list every item with the
  nodes that refer to it.
- The body of an item is shown as a description is. The Web UI draws both as
  CommonMark and, of GitHub Flavored Markdown, the table syntax alone: a
  table written in the body of a `table`, or in any description, is drawn
  as a table with the alignment of its columns, and its source view shows
  the rows as written. No other extension is read: a bare URL is no link,
  and `~~text~~`, `- [ ]` and a footnote are text. `inka review` prints the
  lines as written.
- Images. A figure's file is PNG, JPEG, SVG or WebP, told by its extension and
  by its first bytes, which must agree, and at most 5 MiB. A front end shows it
  only as an image element, where the browser runs no script and loads nothing
  else. A terminal shows no image: `inka review` prints the path of the file,
  its type and the digest an acceptance binds to, and says that the image is
  to be looked at in the file.
- `check` reports, as errors: a `{@id}` that names no item, or names a node; a
  cycle of references between items; a figure whose file is missing, lies
  outside the project, is of another type or is larger than 5 MiB; an SVG that
  contains a `script` element, an `on*` attribute, a `foreignObject`, or a
  reference to anything outside the file. An item that nothing refers to is a
  warning.
  - The errors keep the project from loading, as an undefined `{$var}` does,
    so every command that loads the project reports them. `inka fmt` does
    not: it reads the syntax only, and neither resolves a reference nor reads
    the file of a figure. The warning is reported by `check` alone.
  - An SVG is read as XML. One that does not parse, is not UTF-8, has another
    root element than `svg`, or has a document type declaration is refused:
    a declaration can define entities and name a file outside.
  - Inside the file are a fragment of the document (`#id`) and a `data:` URL.
    Any other target is outside it, wherever it is written: an `href` or `src`
    attribute, a `url(...)` in an attribute or a `style` element, an
    `@import`, an `xml:base`, an `xml-stylesheet` instruction. A CSS escape
    (`\`) is refused with them, since it can spell a reference unseen.
- In an editor, the language server treats the id of an item as it treats
  the id of a node: it completes the id after `{@`, as a reference from that
  place writes it; on a reference it shows the kind, the display name and the
  body of the item, and jumps to its block; it lists every `{@id}` that names
  an item, and renames an item in its block and in every reference, each
  keeping the form it was written in. On the block of an item it also lists
  the nodes that use the item.

## Sides

- A defeater is an ordinary node: a structure, a bind or a fiat. Which way it
  points is decided by the list that names it, `supporters:` or `defeaters:`,
  not by the node.
- Every node belongs to one side. The side follows from the number of
  `defeaters:` edges on a path from a root to the node: an even number puts it
  on the *pro* side, an odd number on the *con* side. A supporter of a
  defeater is therefore on the con side, and a defeater of a defeater on
  the pro side.
- A node reachable on both sides is a `check` error: the same node cannot be on
  the pro side in one place and on the con side in another. A node may
  be a supporter in one list and a defeater in another as long as every path
  leaves it on the same side.
- A cycle over the `supporters:` and `defeaters:` edges taken together is a
  `check` error.
- How to write "and" and "or". The two lists have one reading on every node:
  the supporters are needed together, and any one defeater is enough against
  it (see [Evaluation semantics](#evaluation-semantics)). What the lists do
  not say directly is written with the same two lists:
  - Grounds either of which is enough against a claim: separate defeaters of
    the claim, not supporters of one defeater. Supporters of one defeater are
    grounds it needs together, so it falls when one of them falls.
  - Answers that only together answer a counterclaim: one structure hung from
    it as a defeater, with the answers as its supporters. Separate defeaters
    of a counterclaim are answers any one of which is enough.
  - Supporters any one of which would be enough for a claim: not written. See
    [core idea 5](concept.md#core-ideas).
  - A node shared by id must be on one side wherever it is listed: an answer
    can be shared with pro-side nodes anywhere in the tree, a ground of a
    counterclaim only with other counterclaims.
- The side is nowhere in the source, so the language server shows it: an inlay
  hint before each block's keyword reads `(pro)` or `(con)`, as in
  `(con) fiat <id> {`. A block whose side is not determined — it is
  reachable on both sides — gets no hint; the `check` error on it says why.
- A defeater in the source that is not *registered* is a `check` error (see
  [Recording](#recording)): a defeater lives in the source, where it can be
  removed without a trace, so each one is mirrored by a record. A hold record
  that counts (see [Identity](#identity)), released or not, is a hold *of* a
  defeater when it either is for its id (see
  [Evaluation semantics](#evaluation-semantics)) or holds a text whose kind
  and hash equal the defeater's. A defeater is registered when, for each node
  that lists it now, some hold of it records the edge from that node to a
  node the hold is for. A rename that
  leaves the text alone therefore keeps the registration, and a released hold
  stays released. A defeater whose id and text have both changed is a new
  defeater as far as the records can tell, and is registered again.
  - The hold must name each lister because a hold reaches what listed a
    removed node only through the ancestry it recorded. Two defeaters of the
    same kind and text under different nodes are therefore registered by a
    hold each, and each hold is in force on both of them while both exist:
    such a node shows two holds. When one of the two is taken away, its own
    hold lands on the node that listed it.
  - A defeater that a further node comes to list, and one whose lister is
    renamed, is listed by a node no hold names: it is registered again, with
    a further hold.
- A bind whose evidence is not imported — no imported test evidence provides
  its test, the project imports no test evidence at all, or its veriq evidence
  is not evaluated — is hashed with its
  reference in place of its interface (see [Hashing](#hashing)), so records
  can be made on it as on any other node. It takes a hold and an abstain, on
  either side, so it is registered as a defeater like any other from the
  moment a `defeaters:` list names it. It takes no `accept` and no
  `resolved`: until the evidence is there, there is nothing to agree to. On
  the con side it takes a `dismiss` (see [Records](#records)), which sets
  the counterclaim aside because its evidence cannot be gathered. Such a bind
  is no `check` error, on either side: eval says a pro-side one is not
  established, and a con-side one stands until it is dismissed or its
  evidence settles it.

## Project layout

- `inka.toml`: `[project] name`; `[policy] file`, the policy of the project
  (see [Policy language](policy-language.md)); `[values] files`; and the
  version of inka the project uses (see [Front ends](#front-ends)). Unknown
  keys are rejected.
- `[policy] file` names one file by its path from the project directory,
  outside `records/`. A project is not loaded, by `inka check` or by any
  other command, when the path is absolute, has a `..` component, is under
  `records/`, or names a directory: an error of `inka.toml` that names the
  path and says why. The check against the history reads the policy file of
  a commit as one file beside the records (see
  [Evaluation semantics](#evaluation-semantics)); a path is read from a
  commit with everything under it, and one file of it that the repository
  lacks fails the reading. `[values] files` and `[evidence] files` are not
  held so. A commit is asked for them by one check only, that of an
  acceptance held to `eval-clean`, which reports its step as not checked
  when one of them is not read from the commit (see
  [Evaluation semantics](#evaluation-semantics)).
- The phases are declared in the policy (`phases` and `current`), and a
  project without `[policy]` has none. A policy is not formal until its parts
  are accepted with `inka review --policy`, and the argument is not
  established while its policy is not formal. Advancing the phase is an edit
  of the policy, accepted like any part of it.
- `inka init` lays out a new project that `inka check` accepts as it stands:
  `inka.toml`, a values file and a starter argument. Without `--phases` the
  project has no policy and no phases, so every target needs one acceptance
  from anyone. With `--phases a,b,c` it also writes a policy file,
  `project.inkapolicy`, with `phases { a, b, c }` and `current a`, names it
  under `[policy]`, and says that the policy is to be accepted with
  `inka review --policy` before the argument can be established. `--phases`
  has no default.
- The argument is read by convention: every `*.inka` under `argument/`.
- Records live under `records/`: one `<name>.jsonl` per reviewer, the
  stored local views in `views/` (see [Records](#records)), and the
  stored versions of the policy in `policies/` (see
  [Records](#records)). The repository
  holds no table of keys: whose key a record was signed with is carried by the
  record itself (see [Identity](#identity)).
- A write to an existing project in a working tree takes an advisory lock of
  the operating system on `.inka.lock` in the project root. `inka init`, which
  creates a project, takes none. The first write
  creates the file, and it stays there: it is empty, holds no data, and inka
  never removes it. Deleting it while no inka is running is harmless. inka
  writes no ignore rule into a project, so a project that does not want git to
  show the file adds `.inka.lock` to its `.gitignore`. The one git rule inka
  writes is the `.gitattributes` `inka init` puts in a new project, with
  `records/*.jsonl -text`, `records/views/** -text` and
  `records/policies/** -text`: records, stored views and stored versions of
  the policy are compared with the git history byte for byte, so git must not
  convert their line endings on checkout. A `.gitattributes` that is there already is left as it
  is, and `inka init` says which lines to add. While a file is being
  written, a staging file named `.inka-….inka-tmp` may appear beside it; it is
  gone when the write ends. What a write guarantees is under
  [Writes to a working tree](#writes-to-a-working-tree).
- Values files are TOML maps; top-level keys match the identifier grammar, so
  every key is referenceable as `{$key}`. A string value is taken verbatim; any
  other TOML value — numbers, booleans, arrays, tables (e.g. a vector
  requirement) — is rendered with its TOML spelling. No recursive expansion
  (one pass); key collisions across files are an error; an undefined `{$var}`
  is an error, naming the full path.
- A dotted path resolves through nested tables: `{$instrument.diameter_cm}`
  looks up `instrument`, then `diameter_cm`. A path that lands on a table still
  expands as TOML notation. Nested keys outside the identifier grammar have no
  path (they remain visible in their table's notation), and arrays are not
  indexed. Collisions are checked at the top-level key only: one file owns a
  whole subtree. Paths are addressing, not computation, and interpolation runs
  before normalization, so the hash never sees a path.

### Writes to a working tree

What inka guarantees of a write to a project in a working tree, and where that
stops. This is the one place it is stated.

Guarantees:

- One inka at a time writes to a project. Every write takes the lock on
  `.inka.lock`; a writer that finds it held waits a few seconds, then gives up
  and writes nothing.
- A write is conditional on what was read. Under the lock, everything the
  operation read is read again, and nothing is written when any of it differs.
  That includes what the operation goes on reading after it has checked what it
  writes — the source and the values a new block's view is built from, a stored
  view it finds already there — and a file it read twice with different
  content, even one put back since: the view a record names is then always the
  view of what the write commits.
- Each file is replaced whole: it is written to a staging file beside it and
  renamed over it, so a reader sees the old content or the new and never a part
  of either.
- A replaced file keeps the mode of the file it replaces, and on Unix its group,
  so that whoever reads it through that group still can. When the group cannot
  be kept, nothing is replaced and the write fails, saying why.
- A file about to be replaced is held once more to what was read, just before
  it is replaced.
- A write of several files that fails is put back: the files replaced so far
  get their content back, last first, and one that did not exist is removed.
  What could not be put back is named, each file as one of three: left as this
  write made it, which was read and compared; changed by something else
  meanwhile and left as found; or unreadable, so that what it holds is not
  known.
- A destination is resolved once, when its file is about to be replaced: a
  symbolic link is written through, and what it leads to is named by its real
  path. The write reads, compares, replaces and puts back that destination and
  follows no link again. Two paths to one file are one destination. A record
  file that is a link in the working tree alone is read, written and compared
  with the history through the link; one that is committed as a link is not
  accepted (see [Evaluation semantics](#evaluation-semantics)).
- A write can name the directory a file must stay under, through no link.
  `inka serve` names the project's directory for every file a page has it
  write, and so does the conversion of the names in a policy to accounts for
  the policy file; the other writes name none. Under the lock, when such a file
  is about to be replaced, its path is held to that: it is the directory
  followed by names alone, none of them `.git`, and none of them — the file's
  own included — is a symbolic link. Each directory on the way, when it is
  resolved, is itself and no other directory, inside the project or outside
  it. No link is resolved for the file. This is looked at before the content of
  the file is compared, before a directory is made or a staging file created
  for it, and again as the last thing before the rename, and in the same way
  before the file is put back. A file that is not so is not written, and the
  write fails with nothing written.
- The directories a write created are removed when it is put back, while they
  are empty.
- A write that has answered that it succeeded is durable: the content of each
  file is synced before it is renamed into place, and each directory in which
  the write changed an entry is synced before the write answers. Nothing is
  promised of a write that has not answered yet. Windows offers no sync of a
  directory; there a rename is as durable as the file system's journal makes
  it.

Limits:

- A program that takes no lock — an editor, `git checkout` — can change a file
  between inka's last comparison of it and the rename that follows, when the
  file is replaced and when it is put back. That change is lost.
- Files a write only depends on — values files, other argument files, the
  listings of directories — are compared when the write starts, and not again.
- After an error that names files left behind, the project is read again
  before anything is written: what was read no longer matches the disk, and a
  write through the same reading is refused.
- A crash or a loss of power in the middle of a write, or of the putting back,
  can leave the write partly applied or partly put back. Which replacements
  survive is not promised: the directories are synced after the last
  replacement, so one that was already visible may be gone afterwards.
  Staging files may remain: they
  are named `.inka-<process>-<number>.inka-tmp`, readers ignore them, and they
  can be deleted while no inka is running.
- Two names for one file through a hard link are two destinations. Replacing
  one gives that name a file of its own and leaves the other name with the old
  content; a write of both replaces each, and they are two files from then
  on.
- A file that is put back is a new file with the old content and mode, and on
  Unix the old group. Its owner, extended attributes and times are not restored.
- A directory on the way to a file that is replaced by a link while a write
  runs leads the write elsewhere. For a file that must stay under a directory,
  two things are left of that, each between a look at its path and the step
  that follows it at once. The file that is replaced: a directory swapped after
  the last look takes the rename where the link leads, while a link put in the
  place of the file itself then is replaced by the file, and not followed. The
  staging file, which holds the new content: a directory swapped after the look
  before it is created has that content written where the link leads; the
  write is then refused before the rename, and the staging file is removed
  when its name still leads to it, and named as left behind when it does not.
  inka looks at a path by name and keeps no directory open: only operations
  relative to an open directory, following no link, would close the two.
- A link through a path that does not exist and has `..` in it may not be
  recognised as the same destination as another spelling of it.
- A file read under one path and written under another is not held to what was
  read.
- The lock is as good as the file system's: where advisory locks are not
  supported the write fails, and a network file system excludes only as far as
  it honours them. The lock is one project's: two project roots that reach the
  same file do not exclude each other.
- On Windows a file that another program holds open in a way that forbids
  replacing it is not replaced: the write fails with that file as it was.

## Hashing

Every project is hashed under one layout. It does not change within a major
version of inka: a hash that a record names keeps its meaning.

- Normalization of a rendered description, in order: NFC; CRLF/CR→LF; strip
  per-line trailing whitespace; drop leading/trailing blank lines; strip common
  space indent; join with `\n`. Idempotent. Internal newlines and spacing are
  contract content (near-verbatim; no markdown-AST normalization).
- References. A `{@id}` in a description, or in the body of an item, expands
  to the display name of the item before normalization, as `{$var}` does, so
  the hash never sees a reference. References are found in the text as
  written, and expanded in the same single pass as values: a `{@id}` inside
  the value of a `{$var}` is literal text, and so is a `{$var}` or a `{@id}`
  inside a display name.
- Annotation canonical form: `key:value` strings sorted by key
  (e.g. `["promote:bind", "until:M3"]`).
- Tag canonical form: the tag names without `#`, sorted bytewise, as a list.
  Rules of a policy select nodes by tag, so the tags of a node decide what it
  needs. Outside the hash, a tag could be removed while every acceptance stays.
  A policy reads the tags of a node as a set, so a tag written twice on one
  block is a `check` error, at the second occurrence, and the list never
  holds a name twice.
- Items. The items of a node are written as a table and the references as
  positions in it, so that which item stands at which place is part of the
  hash — two items with the same display name cannot be swapped unseen — and
  the size grows with the number of items and references, never with the
  number of paths through them.
  - The table holds each item the node reaches once: those its own
    description refers to and, transitively, those the bodies of these items
    refer to. They are numbered from 0, in the order a walk first meets them: the
    references of the description in order, each followed, depth first, by
    the references of the item's body, an item already met being passed over.
  - Each entry of the table has six fields: the kind (`term`, `figure` or
    `table`); the display name, NFC-normalized; the body, interpolated and
    normalized as a description is; the comment on the item, merged as a block
    comment is (empty when there is none); for a figure, the SHA-256 of the
    bytes of its file, raw 32 bytes, or an empty field for a term or a table;
    and the references of the body, as the list of the table positions they
    name, in their order, each a u64-LE.
  - The references of the node's own description are the list of the table
    positions they name, in their order.
  - `items` in the layout below is the table, written as a list of entries,
    followed by that list of positions. Ids and tags of items are not in it,
    so renaming an item changes no hash.
  - In bytes: the table is a u64-LE count of its entries and then the
    entries, each its first five fields followed by the list of the positions
    of its body; a list of positions carries its count, and each position is
    a field of its eight bytes. A node that refers to no item has the two
    counts 0, so its hash is what it was before items were read. The comments
    on `name:` and `file:` are not hashed. The vectors
    `tests/golden/hash/view/fiat-term.toml`, `structure-figure.toml`,
    `bind-table.toml`, `objective-item-through-item.toml`,
    `fiat-item-twice.toml`, `fiat-same-name-first.toml` and
    `fiat-same-name-swapped.toml` fix this form.
- Comment canonical form: one `anchor:text` string per anchor of the node that
  carries a comment, sorted bytewise, where the anchor is `block` or the
  property name (`supporters` / `defeaters` / `test` / `veriq` / `until` /
  `promote`) and the text is the merged comment text (e.g. `["block:shared with
  momentum_ok", "until:awaiting the mass-properties test"]`). Comments on list
  entries are not in this list; they travel with the entry.
- List entry: the listed node's normalized description followed by the comment
  on that entry (empty when there is none), each as a field. An entry of
  `supporters:` and an entry of `defeaters:` have the same form.
- Framing: every field is u64-LE length-prefixed; lists carry a u64-LE element
  count. Domain tags: `inka:objective:v3` / `inka:structure:v3` /
  `inka:fiat:v3` / `inka:bind:v3`, each a fixed string of the hash input,
  hashed byte for byte. A list of entries is sorted by description,
  then by comment, bytewise. The tags and the items come after the
  annotations:
  - objective = tag ‖ desc ‖ annotations ‖ tags ‖ items ‖ comments ‖ supporter
    entries ‖ defeater entries
  - structure = tag ‖ desc ‖ annotations ‖ tags ‖ items ‖ comments ‖ supporter
    entries ‖ defeater entries
  - fiat = tag ‖ desc ‖ annotations ‖ tags ‖ items ‖ comments ‖ defeater
    entries
  - bind = tag ‖ desc ‖ annotations ‖ tags ‖ items ‖ comments ‖ interface ‖
    assumption list (empty until assumption aggregation lands; the slot
    exists so filling it later is not a layout change) ‖ defeater entries

    The interface is the interface hash, its raw 32 bytes as a field, when the
    bind's evidence is imported. When it is not, the interface is an empty
    field followed by the kind of the reference (`test` or `veriq`) and the
    reference string, each as a field. An interface hash is never empty, so
    the two forms never give the same bytes, and the bind has another hash
    once its evidence is imported. The vectors
    `tests/golden/hash/view/bind-without-test-evidence.toml` and
    `bind-without-veriq-evidence.toml` fix this form, with the reference
    under `[evidence]` in place of `interface_hash`.
- Excluded from hashes: the IDs of nodes, the ids and tags of items, file
  comments, the `test:` / `veriq:` reference string of a bind whose evidence
  is imported, and the side of the node. Included: the tags of the node,
  deadline annotations and every other comment. Interpolation happens before
  normalization and hashing — hashes never see placeholders.
- Consequences of the layout: adding a defeater to a node changes that node's
  hash only; editing a defeater's description changes the defeater's hash and
  the hash of each node that lists it. In both cases the parents of the listing
  node keep their hashes.
- The tags enter the node's own hash only. A list entry is the listed node's
  description and the comment on the entry, so adding or removing a tag
  changes the hash of that node and of no other.
- Two nodes with the same text and different tags have different hashes, and
  do not share their acceptances.
- The items enter the hash of the node that refers to them, not the hash of
  the nodes that list it: a list entry carries the listed node's description,
  in which a reference is already its display name. Changing the body, the
  comment or the image of an item changes the hash of every node that refers
  to it, directly or transitively, and of no other. Changing its display name
  changes, besides, the description of every node whose own description refers
  to it, and so the hash of each node that lists such a node, as editing the
  description would.
- The vectors live in `tests/golden/hash/view/`.

## Records

A record is on a node or on a *part* of the policy.

The record has a version, which every record line carries in `v`. It is 3.
Whenever the record is changed, this version is incremented.

- Labels. Five state a judgement. `accept` and `resolved` agree to the shape
  of the argument in the local view — it fails to stand if one of its
  defeaters stands, and if one of its supporters is missing — and say nothing
  of the state of the nodes it lists: `accept`, on a pro-side node, that the
  claim follows from its supporters taken together; `resolved`, on a
  con-side node, that every ground listed is one the counterclaim cannot
  do without and every answer listed, once established, answers it. `hold`
  refuses that agreement, on either side, and `abstain` states no judgement.
  `dismiss`, on a con-side bind whose evidence is not imported, sets the
  counterclaim aside because its evidence cannot be gathered, and says why. A
  sixth, `release`, states no judgement: it ends the hold it refers to. An
  *acceptance* is an accept or a resolved; a dismiss counts as a resolved does
  (see [Evaluation semantics](#evaluation-semantics)).
- Fields: `v` (the version of the record, 3), `target` (`"<kind>:<id>"`, kind ∈ objective | structure |
  bind | fiat; where the record was addressed when it was written),
  `view_hash` (`"sha256:<hex>"`; on a node, the hash of its local view, see
  [Hashing](#hashing)), `side` (pro | con, as
  it was when the record was written), `label` (accept | resolved | hold |
  abstain | dismiss | release),
  `comment`, `re` (the identifier of the hold a release ends, or of the hold an
  abstain declines to judge; required on a release, otherwise `null` unless the
  abstain is on a hold), `ancestors` (the edges above the target when the
  record was written: a list of `[lister, listed]` id pairs, from the nodes
  that listed the target up to the roots; a hold that covers a place another
  hold does not reach records the edges above every node of its text, see
  [Recording](#recording)), `tags` (the tags
  the target carried then), `reviewer`, `timestamp` (RFC3339 UTC; eval reads
  it only to compare it with the validity of the record's certificate, never
  with a clock), `phase` (current phase at the time of the
  record), `until` (the reviewer's own reservation: the phase past which the
  record no longer counts, or `null`), `policy_hash`, `frontend`
  (the front end the record was made in; see [Identity](#identity)), `key_id` (the
  fingerprint of the signing key), `sig` (the signature) and `cert` (the
  certificate of the signing key). `key_id`, `sig` and `cert` are `null` on an
  unsigned record. A
  release and an abstain with `re` carry the `target`, `view_hash` and `side`
  of the hold they refer to.
- A record can target a *part* of the policy (see
  [Policy language](policy-language.md), Reviewing the policy): the target is
  `"policy:<part>"`, where the part is `role:<name>`, `phases`, `current`,
  `list`, or `rule:<heading>` with the heading in its canonical text, and the
  view hash is the hash of the part. A record on a part has `side`,
  `ancestors` and `tags` empty (`null`, `[]`, `[]`), and its labels are
  `accept`, `hold`, `abstain` and `release`. An accept, a hold and an abstain
  name the part, so the policy has exactly one part of that name when they
  are written: two rules under one heading, which `inka check` reports, have
  one name, and a record on it is refused. A release and an abstain of a
  hold name the hold by its record id, and are not.
- `phase`: the `current` of the policy when the record was written, and
  `null` when the project has no phases — it has no policy, or its policy
  declares no `phases`. A project without phases records like any other,
  with `phase` `null`.
- `until`: the reservation a reviewer puts on their own `accept`, `resolved`
  or `dismiss`: the name of a phase of the project, and `null` when the
  reviewer makes none, which is what every front end writes unless it is
  asked. Once the current phase is past the phase named, the record no longer
  counts (see [Evaluation semantics](#evaluation-semantics)). On a record of
  any other label, and on a record on a part of the policy, the front ends
  write `null`, and a value written there by hand is read by nothing. The
  field is part of the canonical bytes, so of the identifier and of what is
  signed, as every field but `sig` and `cert` is.
- `policy_hash`: on a record on a node, the hash of the version of the policy
  in the file when it was written. On a record on a part of the version in
  the file: while that version is not formal, the hash of the version that is
  being replaced; once it is formal, the hash of that version itself. Which
  version is being replaced is stated by whoever records, and found by
  nothing: a record is refused unless the version stated is formal (see
  [Policy language](policy-language.md), Reviewing the policy). A release or
  an abstain of a hold on a part names a version by the same rule, and does
  not copy the hash of the hold: while the version in the file when it is
  written is not formal, it names the formal version its writer states as
  replaced, and once the version in the file is formal, that version itself.
  Either may be the version the hold names or another one. It is `null` when
  there is no such version: in a project without a policy, and on the records
  written on the parts of a first version or a restart before it is formal.
  The roles of the record's reviewer are read from that version.
- Canonical bytes: sorted-key compact JSON of the record minus `sig` and
  `cert`; absent optional fields serialize as `null`. The identifier of a
  record is the SHA-256 of these bytes, signed or not, and the signature is
  over the same bytes. `re` names a hold by its identifier, so the identifier
  is fixed when the record is written: the certificate, which is renewed, is
  not part of it, and `key_id` ties the record to its certificate. Lines with
  the same identifier are one record: they count once, and a release that
  names the identifier ends that one hold.
  `frontend` and `reviewer` are among the signed bytes, so neither can be
  rewritten on a signed record.
- Signature: `sig` is an SSH signature (sshsig) over the canonical bytes, by
  the ed25519 key that `cert` certifies, under the namespace
  `record@inka-project.org`, so that a signature the same key made for another
  purpose (a git commit, say) is not the signature of a record. Each of the
  three fields is one line:
  - `sig` is the binary sshsig blob in base64, without line breaks: what
    `ssh-keygen -Y sign` writes between its armour lines, joined;
  - `cert` is the certificate as an OpenSSH public-key line without a comment
    (`ssh-ed25519-cert-v01@openssh.com AAAA…`);
  - `key_id` is the SHA-256 fingerprint of the certified key as OpenSSH
    writes it (`SHA256:…`).

  What the certificate holds, how a signature is verified, and what an
  unsigned record is worth, is in [Identity](#identity).
- jsonl, append-only, one file per reviewer (`records/<name>.jsonl`);
  a malformed line fails loudly with file and line; unknown fields are
  rejected.
- A line of another record version is not read. Its version is read before
  its fields, and the store that holds it is refused, with the file and the
  line, naming the version found and the version read: `record version 2 is
  not read: this inka reads record version 3`.
- A line, once written, is never changed or removed. Renaming a block changes
  the argument source only: no record line is rewritten and none is added.
- Stored local views. Writing a record on a node also writes the local view
  it refers to, to `records/views/<hash in hex>.json`. The file holds the
  components the hash is computed from — the kind, which selects the domain
  tag; the node's own description, deadline annotations and comments; the
  description and comment of each supporter and defeater entry; a bind's
  interface hash, or, for a bind whose evidence is not imported, the kind and
  the string of its reference under `evidence`; and the tags and the item
  table and positions of the node, for a figure the digest of its image, not
  the image — so the hash recomputed from a file equals its name. The tags
  are under the key `tags`, in their canonical form: the names without `#`,
  sorted bytewise. The key is there on every stored view, as `[]` when the node
  has no tags: a file without it is not a stored view, and `inka check`
  reports it by its file. The item table is under the key `items` and the
  positions the description refers to under `references`, a list of numbers.
  An entry of the table has the keys `kind` (`term`, `figure` or `table`),
  `name`, `body`, `comment` (`null` when there is none), `image_hash` (the
  digest of a figure's file as `"sha256:<hex>"`, `null` on a term or a table)
  and `references`, the positions its body refers to. The table is in the
  order of the walk and holds nothing the walk does not reach: a file whose
  table is otherwise is not a stored view. Both keys are there on every
  stored view, as `[]` when the node refers to no item, and a file without
  them is not a stored view either. A view stored by an inka that did not
  read items has neither key and is not read: the release that reads items
  breaks compatibility.
  The directory is add-only, and eval does not read it. The stored text
  contains values after interpolation; removing them from the argument does
  not remove them from the store.
- Stored versions. Writing a record on a part, whatever its label, also writes
  the canonical text of the version of the policy in the file to
  `records/policies/<hash in hex>.inkapolicy`, unless it is stored already, so
  the hash recomputed from a file equals its name. The directory is add-only.
  The record and the version are written in one conditional write. A write
  that fails and cannot be undone may still leave the record without the
  version: the same operation made again is refused as the record that is
  there already, and stores the version first when it is not stored. This
  repair is a known limit. It is made only while the operation made again
  is the same record, so while it would name the same version: once the
  version in the file is formal, the operation is another record, which
  stores the version as any record on a part does; once the file holds
  another text, the version is put back by hand. A recording `inka serve`
  and its page do not make the repair (see [Web UI](web-ui.md), The policy
  page). A general repair needs a record to name the version it was written
  under, which it does not. Until the version is stored, it is not read
  once the file holds another text, and so is not formal. The record is
  still read: an acceptance counts for every other version that has the
  part with that text and replaces the version the record names. The
  failed write names the files it left, and a pull request shows the
  record without a file under `records/policies/` for it.
  `inka check` recomputes the hash of each stored version and fails on one
  that is not its name. A version that is its name once its CRLF line endings
  are taken for LF was not edited — git's line-ending conversion wrote it so —
  and is reported as that, with what repairs it: `inka fmt`, and the line
  `records/policies/** -text` in `.gitattributes`. A version that HEAD itself
  holds with CRLF was committed so, and `inka fmt` leaves it as it is: the
  report says that, and does not name `inka fmt` as what repairs it.
- The vectors of record version 3 live in `tests/golden/record/version-3/`.

## Recording

What may be recorded is decided in one place, for the command line and the Web
UI alike.

- A signed record is written under the reviewer name of the certificate on
  the device. With no valid certificate, `inka review` and `inka serve` write
  an unsigned record under the name given with `--as` (see
  [Identity](#identity)).
- A comment is required on a hold, on a release, on a dismiss, and on any
  record whose target already has a record from the same reviewer. A first accept and a
  first abstain need none.
- Two records are from the *same reviewer* in one of two ways. Two signed
  records are, when the reviewer name, the provider and the account number in
  their certificates are all equal. Two unsigned records are, when their
  reviewer names are equal. A signed record and an unsigned one never are,
  whatever the names. A login name that was freed and taken by another person
  is therefore another reviewer, and so is a name that is merely given: neither
  can replace a judgement of the account that held the name. A person who
  changes their login name becomes a new reviewer as well; what they recorded
  before stands, and can no longer be replaced. Wherever these rules speak of
  an reviewer — the last judgement, the comment required on a second record,
  `holder`, the count of acceptances — this is what is compared. One record file
  can hold the records of more than one reviewer.
- Two records have the *same target* when they are from the same reviewer and
  their kind and view hash are equal. A judgement on the same node after its
  text has changed is not on the same target.
- A *judgement on a node* is an accept, a resolved, a hold, a dismiss, or an
  abstain without `re`. A release and an abstain with `re` are about a hold, not about
  the node: they neither replace the reviewer's judgement on the node nor count
  as one.
- While a node has a hold in force, an accept or a resolved on it is not
  recorded. A hold and an abstain can always be recorded.
- An accept, a resolved and a dismiss may carry `until`, when the reviewer
  asks for it: one of the phases the policy declares, the current one or a
  later one. It is refused in a project without phases, since there is
  nothing the phase could be compared with; for a phase the project does not
  list; and for a phase the project is already past, since the record would
  count for nothing. No other record takes one, and no record on a part of the
  policy does.
- A bind whose evidence is not imported takes no accept and no resolved: the
  refusal says why its evidence is not there. A dismiss is recorded on a
  con-side bind whose evidence is not imported and on no other node, by
  anyone, with a reason; like a hold, it is recorded whatever holds are in
  force, and it counts only once none is (see
  [Evaluation semantics](#evaluation-semantics)).
- An abstain replaces the reviewer's earlier accept, resolved or dismiss on
  the same target. An abstain with `re` says "I do not judge whether this hold should be
  released": the hold stays in force, and the review does not ask the same
  reviewer about that hold again until it is released, even when the text of
  its node changes.
- A hold is recorded for each place its text stands. When, at the moment a
  hold is placed on a node, other nodes of the same kind and view hash are
  listed by other nodes, a hold record is written for each of them in the same
  write: addressed to that node, with that node's own `ancestors`, and with
  the same reviewer, comment and timestamp. A hold reaches what listed a
  removed node only through the ancestry it recorded (see
  [Evaluation semantics](#evaluation-semantics)), so a single record would let
  such a twin be taken from its own parent with nothing landing there. Each
  record is a hold of its own: each is in force on every node of that text,
  and each ends by its own release. A node whose text stands nowhere else gets
  one record, and so does one whose twin is listed by the same node, which
  lists the text while either stays.
- A node that comes to share the text of a hold after the hold was placed —
  a twin written later under another node, the node listed somewhere new, or
  a hold recorded before the rule above on a node that had twins — is
  covered when a review session starts, in every front end. A *place* is a
  node of a side and a node that lists it. It is covered when an unreleased
  hold of the node's kind and view hash records the edge from that lister to
  a node the hold is for, as a registration is (see [Sides](#sides)), or the
  edge from that lister to the node itself when the node lists a node the
  hold is for: a twin listed by a node of its own text, which a climb from
  the twin passes through. A released hold covers nothing, since it lands
  nowhere. For each node with a
  place that is not covered, the session writes a hold addressed to that
  node, under the reviewer of the session, with the comment
  `covers <hold> on <kind>:<id>`. Its `ancestors` are the edges above every
  node of its kind and view hash, not that node's alone: the hold is *for*
  each of those nodes (see [Evaluation semantics](#evaluation-semantics)),
  so it reaches each of their listers at once, and a release of the hold it
  covers leaves no place for it to cover in turn. The comment names the
  earliest unreleased hold of the text, and each lister it did not reach,
  separated by commas. It is a hold of its own: a release of the hold it covers
  does not end it, and it ends by its own release. While it stands it is in
  force on every node of its text, as any hold is, and the review says so
  when the hold it covers is released. A place is not asked about while every
  unreleased hold of its text fails the overall result: such a hold is
  released, reattached or abstained on first. `check` fails on a place that
  is not covered.
- A hold also stands on a node by its id after the node's text has changed,
  and the node can then be moved under another lister that no record of the
  hold names. Such a place is found and covered in the same way, one text of
  the holds at a time. It is covered when an unreleased hold of that kind and
  view hash, for that node, records the edge from the lister to a node the
  hold is for — the node itself, or another node of that text: the climb
  from that node reaches the lister, and the hold is in force there as soon
  as the lister lists no node the hold stands on. A hold of another text,
  such as the node's text now, covers nothing for it.
  The hold that covers it is the session reviewer's, addressed to the node
  with the text of the holds it covers — their stored local view — and the
  ancestry of the node and of every node of that text. Its comment names the
  earliest of those holds, as above. When the stored view of that text is
  not in the store, nothing is written, and the place is still told of;
  `check`, the page and a read-only server say that no session can cover it,
  and that restoring that stored view or releasing the hold ends it. Each
  hold is judged on its own: one that fails the overall result is not asked
  about.
- A hold ends only by a release that refers to it. An accept, a resolved, an
  abstain or a new hold does not end a hold, even from the reviewer who placed
  it. Who may release is decided by the `release` rules of the policy (see
  [Policy language](policy-language.md), Holds); with no policy, anyone may.
- A hold that fails the overall result — it is in force on no node, or one of
  its branches was lost (see [Evaluation semantics](#evaluation-semantics)) —
  can be released, reattached, or abstained on; the review offers the three
  before anything else. *Reattaching* places a new hold on a chosen node, quoting the comment
  and the reviewer of the old hold, and releases the old hold with a comment
  naming the new one. It is a hold plus a release, not a record of its own
  kind. Where the `release` rules on the old hold ask for more than one
  reviewer, that release is one of those they need: the old hold stays in
  force beside the new one until the others are recorded, and the review says
  which rule is not met yet. The chosen node must be on the side of the old hold. The new hold
  belongs to the reviewer who reattached it, and because reattaching includes
  a release, only someone who may release the old hold can do it: a
  reattachment whose release a `release` rule on the old hold would never
  count — its filters leave the release out, or no predicate of its
  requirement counts the reviewer — is refused with the rule and why, and
  writes nothing (see [Policy language](policy-language.md), Holds, Who may
  reattach). Without a policy, and with no `release` rule on the hold,
  anyone may. A defeater written from a hold, which releases that hold in the
  same step, is not limited in this way: its release is recorded whoever
  writes it, and leaves the hold in force where the rules do not let it end
  it. Which node
  is chosen is the reattacher's call; the tool does not judge the choice.
- No operation makes a judgement not to have happened. A correction is a
  further record with a reason.
- Each defeater carries a hold from the moment it exists. A hold needs a view
  hash, which every node has: a bind whose evidence is not imported is hashed
  with its reference (see [Hashing](#hashing)). A defeater written
  through the review receives the reviewer's hold with the comment
  `raised in review`. A review session, in every front end, writes when it
  starts a hold on every defeater in the source that is not registered (see
  [Sides](#sides)), under the reviewer of the session, with the comment
  `registered from source`. On a branch whose author never started a review —
  an LLM, say — the defeaters are registered under whoever reviews first. A
  session does not write a registration hold that the `hold` rules of the
  defeater would leave out — an unsigned one where they keep only signed
  holds, say — since it would register nothing; it says so, with the rule, and
  the defeater is registered by a session whose hold the rules keep (see
  [Policy language](policy-language.md), Holds). A session whose device has
  only a certificate, the key that signs being kept outside the core as under
  a page (see [Front ends](#front-ends), One core), drafts its hold unsigned
  and has it signed afterwards. The rules are asked about that hold as the
  record the certified key will sign, so a filter `signed` keeps it, and such
  a session registers a defeater whose `hold` rules keep only signed holds.
  `inka review` prints a line for each defeater it does not register; under a
  page nothing is printed, and the defeater stays among those the page names
  as not registered.
- A node can be judged from its own local view while its supporters and
  defeaters are still unestablished.
- An accept of the part `current` of the policy is held to `eval-clean`
  (see [Policy language](policy-language.md), `eval-clean`). Where the
  version it names as replaced has a rule on `current` that asks
  `eval-clean`, the accept is recorded only while the evaluation passes
  under that version: the argument as it stands, read through the storage
  the record is written through, with the records of the store, evaluated
  with that version — its rules, its `current` phase, the roles the records
  give — in the place of the policy in the file. The text of that version
  is the policy in the file when the accept names that one, whether or not
  its copy is stored, so that a record left without its stored version
  ([Records](#records)) does not let an accept past the evaluation; any
  other version named is formal, and so stored. The evaluation passes when
  every node is in a good state, no hold fails the overall result, and that
  version is formal. Otherwise the accept is refused and nothing is
  written: the refusal names the version, says that its rule asks for a
  clean evaluation, and gives what is not established in the lines of
  `inka eval` — the count, the blame, the holds that fail the overall
  result — or the reason the argument does not load or evaluate. The write
  is conditional on the argument that was evaluated, as on the records. A
  hold, an abstain and a release on `current`, and a record on any other
  part, are not held to it; neither is an accept that names no version, or
  a version whose rules do not ask it. The evaluation of the argument does
  not make this evaluation again: an accept that is recorded counts as
  recorded.

## Identity

A signed record is the judgement of a person whose GitHub or Google account
was verified, and that can be checked from the record alone, offline. The steps
are the same for everyone: log in to the provider, receive a certificate for
the key on the device, sign records with that key.

- Reviewer names. The reviewer of a signed record is the login name for a
  person logged in with GitHub and the email address for one logged in with
  Google. A GitHub login cannot contain `@`, so the two never collide. One
  person recording under two accounts is two reviewers.
- inka does not decide who may be an reviewer. Anyone who logs in can record,
  wherever the repository lives; whether a record gets into the repository is
  decided by the permissions of the place that hosts it.
- The device key. When a device has no signing key, inka makes one there; an
  existing SSH key can be named instead. The private key never leaves the
  device. The key is the file `device_ed25519`, without a passphrase, and its
  certificate the file `device_ed25519-cert.pub`, both in inka's
  configuration directory: `~/.config/inka/` on Linux, or
  `$XDG_CONFIG_HOME/inka/` when `XDG_CONFIG_HOME` is set to an absolute path
  (a relative one is ignored), `~/Library/Application Support/inka/` on
  macOS, `%APPDATA%\inka\` on Windows, or the directory the environment
  variable `INKA_CONFIG_DIR` names.
- Recording with a certificate. With a valid certificate on the device, the
  reviewer is the certificate's: `--as` may only repeat its name, and another
  name is refused, except by `inka review --list`, which records nothing;
  `inka review` and `inka serve` started without `--as` record as the
  certificate's reviewer, so a server started so is not read-only. On Unix a
  key file that others than its owner can read or change is not used, as ssh
  does not use one. A certificate that cannot be used — expired, not yet
  valid, not verifying, not matching the key, a key others can reach, or
  unreadable — is warned of with the reason, and records are then written
  unsigned under `--as`, as on a device with no certificate; without `--as`,
  `inka serve` is then read-only.
- `inka auth` logs in to the provider — by a code shown in the terminal and
  entered on the provider's page, so that the binary carries no application
  secret — receives a certificate from the issuer, and stores it. From then on
  `inka review` and `inka serve` write signed records as that reviewer. The
  provider's token is used for that one request and kept nowhere. The issuer
  is compiled into inka. `inka auth --display-name` chooses the display name,
  which the device remembers in the file `display-name` beside the key
  (`cli.md`, Logging in). GitHub is the provider unless `--provider google`
  names Google. Google's device flow needs a client secret to finish, so it
  goes through the issuer, which holds the secret; inka still holds none
  (`issuer.md`, Login with Google).
- When renewal is tried. At the start of `inka review` and of a recording
  `inka serve`, once fewer than 7 days of the certificate are left, inka asks
  the issuer to renew it, with a timeout of a few seconds. Without a network it
  goes on with the certificate it has and says nothing, and warns once fewer
  than 2 days are left; when the login is 90 days old, it says to run
  `inka auth` again (`cli.md`, Renewal).
- The certificate. The issuer gives one to a device's public key only when it
  has confirmed with the provider that the user logged in. It holds the public
  key, a value that identifies the issuer's key, the provider, the account's
  unchanging number (a name can be changed, and a freed name taken by someone
  else), the reviewer name, a display name, and a period of validity, 30 days
  by default. A certificate whose reviewer name differs from the record's
  `reviewer` is not accepted. While the login lasts, inka renews the
  certificate before it expires without asking the user, and while a valid
  certificate is on the device, signing needs no network.
- Renewal. A certificate is renewed with the certificate and a signature by
  its key alone, so inka keeps no token of the provider. The issuer renews only
  a certificate it issued and logged, under its current key or a key a
  planned change of key replaced (never one an emergency replaced), that has not
  expired, of a key that has not been stopped, and only while fewer than 90
  days have passed since the UTC day of the login the certificate records.
  The new certificate states the same reviewer, account, display name and day
  of the login, with a new validity. After the 90 days, or once a certificate
  has expired, the user logs in again with `inka auth`.
- The form of a certificate. It is an OpenSSH user certificate of an ed25519
  key. Its principals are the reviewer name alone. Its key id is
  `<provider>:<account number>`: the provider is `github` or `google`, and the
  number is in decimal digits, as in `github:12345`. The extension
  `display-name@inka-project.org` holds the display name, and the extension
  `logged-in@inka-project.org` the UTC day the issuer confirmed the login with
  the provider, as an RFC 3339 `full-date` (`2026-12-13`), which a renewal
  carries over. Its own `valid after` and `valid before` are its validity, and
  its signature key is the issuer's key. It has no critical option: one that
  inka does not know, and it knows none, is refused. Other extensions,
  `logged-in@inka-project.org` among them, play no part in verification: a
  certificate verifies with or without them.
- The display name is a label: the profile name of the account by default, or
  one the user chooses, remembered on the device and not by the issuer. People
  are shown by display name with the reviewer name beside it. It identifies no
  one and plays no part in whether a record counts.
- Verification. A signature is verified when all of these hold: `sig` verifies
  over the record's canonical bytes, under the namespace of a record, with the
  key in `cert`; `key_id` is the fingerprint of that key; `cert` has the form
  above and verifies under an issuer key; its principal is the record's
  `reviewer`; and the record's `timestamp` lies within the certificate's
  validity, from `valid after` up to, but not including, `valid before`. inka
  ships the issuer's public keys, past ones included, and eval uses only those
  and the records in the repository: it reads no clock, and makes no request.
  A record whose signature does not verify fails loudly, like a malformed line,
  with the file, the line and the reason. Nothing asks the provider, so a
  record outlives the
  account: a deleted or renamed account leaves its records verifiable, and a
  name taken over later is told apart by the account number.
- Unsigned records. They are shown as not verified wherever a judgement is
  shown. With no policy, they count.
- Showing who made a judgement. Every front end shows a person with a
  symbol: one whose record is signed, and whose signature was verified, as
  `✓ <display name> <<reviewer>>`, as in `✓ Iwata Taro <iwata>`, and one
  whose record is not as `? <reviewer>`, as in `? sato`. A judgement is
  followed by the front end it was made in: `in the browser`,
  `in inka serve`, `in inka review`, or `on the command line`, as in
  `✓ Iwata Taro <iwata> in inka serve`. Two reviewers who share a display
  name are told apart by the reviewer name beside it. In JSON a judgement's
  author is `{"reviewer", "display_name", "frontend"}`: the record's
  `reviewer`, the display name of its verified certificate or `null`, and its
  `frontend`.
- Records that do not count. The rules of a policy can leave out unsigned
  records (`only: signed`) and records of chosen front ends
  (`only: frontend(...)`), per node and rule. A record a rule leaves out
  counts for nothing under that rule, whatever its label. A `hold` rule can
  leave out holds in the same way; a hold it leaves out stops nothing and
  registers no defeater. It is still listed with the holds in force, marked
  as left out on each node it is left out on. Without such a rule every hold counts, so a project
  that requires signatures and does not want a hold under a mere name to stop
  it writes a `hold` rule as well (see [Policy language](policy-language.md),
  Holds). An acceptance past its reviewer's own `until` is left out too,
  under every rule and without a policy as well (see
  [Evaluation semantics](#evaluation-semantics)). eval and the review show
  how many records were left out, and with `--verbose` list each with the
  reason; none is dropped silently.
- Signing again. `inka review --sign-holds` lets a person take over unsigned
  holds as signed ones. It offers each unsigned hold that its effective releases
  do not end, where a release is effective when it is signed and counts under
  the policy, and the effective releases end a hold when they meet every
  `release` rule on it (with none, when there is one). A hold that is released
  only in part stays in the offer. An unsigned release does not
  settle a hold here even where unsigned records count, since it may have been
  recorded freely; nor does a signed one that the policy leaves out or does not
  allow, since it ends nothing. Each hold is offered with the name it was
  recorded under, its comment, and the local
  view it was placed on. For each hold chosen it appends a signed hold with
  the same `target`, `view_hash`, `side`, `comment`, `ancestors` and `tags`,
  under the reviewer of the certificate; the original line is left as it is.
  The signer takes the hold on as their own judgement, because the name on an
  unsigned record cannot be verified. Acceptances, releases and abstains are
  not signed again: an acceptance is given afresh on the local view. A hold
  the same person has signed again already is not offered to them again.
- The front end of a record. A record names the front end it was made in (see
  [Front ends](#front-ends)), in its `frontend` field. There are four values:
  the Web UI opened directly in a browser, the Web UI served by `inka serve`,
  `inka review` in its interactive mode, and `inka review` in its
  non-interactive mode, run with command-line arguments. The non-interactive
  mode is the one in which a record can be made without a person looking at a
  page. Every judgement is shown with the front end it was made in. The value
  is written by the inka that wrote the record, so a program that controls the
  user's device can forge it; evidence that cannot be forged is left for later.
- The check before a shared branch. eval is offline and a timestamp is
  self-declared, so "now" is checked online, by `inka eval --since <commit>
  --online`, meant for the checks that guard a shared branch. For each signed
  record added since the commit, on a node or on a part of the policy, it confirms that the certificate is valid
  now, that it is in the issuer's public log, and that the key has not been
  stopped, and fails otherwise (`cli.md`, Checking added records online). A
  project that does not run it, and eval on its own, do not stop such
  records.
- Stopping a key. The owner of a lost or stolen device logs in to the
  provider, sees the keys certified for the account, and stops one, with
  `inka auth --stop` on any device. The issuer records the stop in its public
  log and certifies that key no more, and the check above then stops its
  records. A stop cannot be undone; a device whose key was stopped gets a new
  key from `inka auth`. Records that key signed before are not
  invalidated automatically: `inka eval --signed-by <fingerprint>` lists the
  records signed by a given key, with target, label, time and the commit that
  added each, and people decide (`cli.md`, Records signed by a key).
- The issuer is run by the inka project. If its key were broken, a certificate
  could be forged for anyone in every project, so: every certificate issued is
  logged in public by its hash, the fingerprint of the key and the date, with
  nothing that points at an account, which is what lets the check above reject
  a forged one; the issuer stores only that log and, per key fingerprint, the
  account number transformed with a secret of its own — no number, name,
  address, token or origin of a connection; and only the issuer's function can
  use the private key, changed only by those who can release inka, all with
  two-factor authentication. Its API, its log and its keys are in
  [issuer.md](issuer.md).

## Front ends

A front end is the part a reviewer operates. There are three: `inka review`,
a command-line program that runs in a terminal; `inka serve`, a Web UI served
by a server on the reviewer's machine; and the Web UI opened directly in a
browser, served by the inka project. They use the same core and accept the
same operations, in the same order, under the same rules. They differ in the
screen they show, in what they read and write, and in whether an unsigned
record can be written.

| Front end | Screen | Reads and writes | Signature |
| --- | --- | --- | --- |
| `inka review` | terminal | the working tree | signed with a certificate, unsigned without |
| `inka serve` | Web UI | the working tree | the same |
| the Web UI opened directly in a browser | Web UI | a branch on GitHub | always signed |

- One core. Hashes, review states, evaluation results, the order of the queue
  and what may be recorded are computed by the Rust core alone, built natively
  and as Wasm from the same source. For the same input the two return the same
  page and write the same record bytes but for the timestamp. The API the core
  exposes for a review is one pair of functions — one that generates the data
  of a page, one that applies an operation — and every screen reads and
  records by calling those two and nothing else.
  - The Wasm build is `crate/inka-core-wasm`. It is handed the project's
    files, by their paths relative to the project, and returns the page, or
    the answer to a decision with the files the decision created or changed;
    it reads and writes no file, runs no `git` and reads no clock. A record
    is written unsigned there: the key that signs it stays where it is kept.
    A key kept in a browser signs raw bytes only, so the Wasm build hands
    out what such a key signs for a record, or for the sshsig of a request
    to the issuer, and wraps the 64 bytes of signature it gets back into the
    signed record or the sshsig: what the browser's key makes is byte for
    byte what a key the core holds makes.
  - A device that holds a certificate alone, its key being kept outside the
    core, gets a draft from the core: the record with the `key_id` and the
    `cert` its signature will carry and `-` in place of the signature. The
    identifier of the draft is already that of the signed record. A record
    on a node and a record on a part of the policy are drafted alike. A
    draft does not verify, and a store with such a line does not load: the
    core hands the draft back to its caller, and it is not written to the
    project until the key has signed it where it is kept. Under
    `inka serve` the key on the device signs the draft of either kind, and
    a signed record on a part is written with the stored version of the
    policy in one write (`web-ui.md`, Foundation, The policy page). A key
    kept in a browser signs the draft of a record on a node and of no
    record on a part: the Web UI opened directly records nothing on a
    part. The command line holds no certificate alone: it signs with the
    key on the device, and where the key cannot be used it warns and
    records unsigned under `--as`, on a node and on a part alike
    (`cli.md`, Signing).
  - The two builds are compared on each change: the native build writes what
    it computes from the fixtures, the Wasm build is handed the same files
    and requests and must answer the same bytes, and the golden vectors of
    the hash, of the record and of the policy replay under it.
- The storage interface. The core reads and writes the project's files, and
  reads the git history, through a storage interface: a definition of those
  operations whose implementation can be replaced. There are two
  implementations, one that reads and writes the working tree and one that
  calls the GitHub API. The check of record lines against the history goes
  through the interface too: the interface gives what HEAD and each parent
  commit of HEAD hold under the directory of the records — and, for the
  versions of the policy, the manifest and the policy file it names — and the
  core compares. The working-tree implementation reads them by running `git` in
  the project directory: the history is that of the repository the project
  is in, whatever the directory of the records is in the working tree and
  whatever the environment points git at. It reads objects that are in the
  repository and fetches nothing. A page that reads a branch on GitHub hands
  the core what the tip and each of its parents hold under the directory of
  the records, and nothing else of those commits. Its check is of the
  records alone: it compares the record lines and the stored views. It
  does not check the versions of a policy, and says nothing of them; `inka eval` makes that check
  (`web-ui.md`, Opened directly in a browser).
- A write is conditional on what was read. The write operation of the storage
  interface takes, as an argument, the state the core computed from. The
  implementation checks that this state is unchanged and writes, atomically:
  no other write can come between the check and the write. If the state has
  changed, it writes nothing and returns an error. In the working-tree
  implementation the state is the list of the files in every directory the
  core read, together with the digest of the content of each file it read, so
  a file that was added or removed changes the state as an edit does; in the
  GitHub API implementation it is the commit at the tip of the branch. An
  implementation compares bytes and computes no hash of a view, so a judgement
  is never recorded on a view other than the one it was made on, and no second
  place computes what the core computes.
- Every operation of the review — those on a hold that fails the overall
  result, those in the order of one target, and those the words name (see the
  [Web UI](web-ui.md)) — is available in all three, as is the registration of
  defeaters when a session starts.
- Locally, `inka review` and `inka serve` write to the working tree at once;
  committing and pushing are left to the user. An `inka serve` that can sign
  binds to a loopback address only.
- The version. A project names the version of inka it uses as `[project] inka-version` in `inka.toml`, written
  as in `0.1.2`. The Web UI opened directly in a browser loads the core of that version; a local inka of
  another version computes nothing and fails, naming both versions. A project that names none is computed
  by whichever inka reads it. `inka init` writes the version of the inka that ran it.
- Characters no front end draws as written. A control character other than a tab or a line feed (U+0000 to
  U+0008, U+000B to U+001F, U+007F to U+009F) could act on the terminal that prints it, and a bidirectional
  embedding, override or isolate control (U+202A to U+202E, U+2066 to U+2069) shows text in an order other
  than the one that was hashed. No front end sends one to the screen, and none drops one either: the hashes
  keep these characters, so two texts that differ only in them need different acceptances and must read
  differently.
  - Each is drawn as a stand-in: its code point in uppercase hexadecimal, of four digits at least, as in
    `<U+202E>`, set apart from the text around it — in reverse video in a terminal, in an element with a
    colour and a frame of its own in the Web UI (`cli.md`, Foundation; `web-ui.md`, Contract text).
  - The characters are listed once, in the core (`crate/inka-core/src/stand_in.rs`). `inka review` splits a
    text with that list, and the list the Web UI splits with is generated from it
    (`web/src/generated/standIns.ts`); `cargo test -p inka-core` fails when the two differ.
  - `check` warns of each such character in an argument file, in the policy and in an imported evidence
    file. There is one warning for each line that carries any, at the first of them, and it names each with
    its column, counted in characters from 1: `` U+202E at column 12 on this line is not drawn as written:
    `inka review` and the Web UI show its code point instead ``, or, for several,
    `` 2 characters of this line are not drawn as written: U+202E at column 12, U+001B at column 21; … ``. A
    line with more than eight names the first eight and counts the rest. In an evidence file, which is JSON,
    the rule is about the characters inside its strings — a test id, a contract body, a case id — which are
    the text a front end shows; white space between its values is no such text and is not warned of. A
    character written as a `\u` escape, a surrogate pair included, is found as one written as itself, and
    the warning names the file and the line in words: `` … on line 2 of `evidence.json` … ``. The snippet of
    a finding prints the stand-in in place of the character.
  - A carriage return that ends a line is not warned of: in an argument file and in the policy every
    carriage return is a line break, which normalization turns into a line feed (Hashing), and in a contract
    body CRLF is normalized to a line feed before the interface hash is taken. Any other carriage return in
    a string of an evidence file is warned of, and drawn: a lone one in a contract body, and every one in a
    string outside a contract body — a test id or a case id — where nothing is normalized. A carriage return
    outside the strings, as in a file with CRLF line endings, is white space of the JSON.
  - The name of a file is text of the project as well: a warning names an evidence file with the stand-ins
    of its own such characters.
  - The warning changes nothing else: the project loads, every hash is what it was, and `eval` gives the
    verdict it gave.

## Evaluation semantics

- Only records that count are evaluated: a record the rules of the policy
  leave out (see [Identity](#identity)) is counted for nothing under those
  rules, whatever its label, and a hold a `hold` rule leaves out stops
  nothing.
- An acceptance counts for a node iff: its kind and view_hash equal the node's
  (the id in the record is not compared, so a rename loses nothing and two
  nodes with the same local view share their acceptances); its label fits the
  node's side (`accept` on the pro side, `resolved` or `dismiss` on the con
  side); it
  is its reviewer's last judgement on that target (see
  [Recording](#recording): a release or an abstain on a hold written later does
  not displace it); and the node's `until:` has not expired (compared via the
  declared phase order). **Expiry is hard**:
  once the current phase is past `until:`, no acceptance of that node counts —
  including acceptances granted after the deadline. An `until:` is a
  jointly-accepted hold placed toward the future; lifting it requires editing
  the annotation, which changes the contract and demands a fresh acceptance.
  An acceptance of a bind is of its interface as well: while the bind's evidence
  is not imported its view hash is that of its reference, which no accept or
  resolved is recorded on, so none counts for it; an acceptance counts again
  when evidence of the same interface is imported.
- A reviewer's own `until`. An accept, a resolved or a dismiss that carries
  `until` counts, as above, while the current phase is not past the phase it
  names, and no longer once it is: exactly as no acceptance counts for a node
  past the `until:` of the node, for this one record. Only phases are
  compared, by their position in the declared order; no time is.
  - The record stays its reviewer's last judgement on the target. An earlier
    acceptance of the same reviewer does not count in its place: stopping is
    what the reviewer asked for, and going on takes a new record, which, as a
    further record on the target, must say why. The acceptances of other
    reviewers are not touched.
  - The node is then judged on the acceptances that are left, by the rules
    that judge any node: the record left out adds no blame of its own. With
    none left the node is blamed as those rules blame it — as a node nobody
    has accepted, or, when an acceptance of an earlier text is recorded
    under its name, as one that changed since it was accepted — and the
    review offers it again, to its reviewer as to anyone.
  - A record whose `until` names a phase the `phases` of the policy does not
    list — after a phase was renamed or removed, or in a project that has no
    phases, where no front end writes one — cannot be shown to be within that
    phase, and is left out in the same way, as `fresh(p)` leaves out a
    record whose phase is not listed
    ([Policy language](policy-language.md), Filters). The evaluation goes on.
    This differs from the `until:` of a node, which `inka check` and the
    evaluation report as an error: a node can be edited, and a record cannot.
  - A record its own `until` leaves out is listed among the records left
    out, with the phase it names and the current phase, in a project with a
    policy and in one without; none is dropped silently.
  - On a hold, an abstain or a release, `until` says nothing: a hold that
    carries one stops its node as any hold does.
- A `dismiss` counts as a `resolved` does: it defeats the con-side bind it is
  on while no hold is in force on the bind, the registration hold included.
  It is of the text without the evidence: once the evidence is imported, the
  bind has another hash, the dismissal no longer counts, and the bind is
  resolved, or not, on what its evidence says. A hold placed on the bind while
  its evidence was not there stays in force, as every hold does, until it is
  released.
- A hold is in force from the record that places it until the counting
  releases that refer to it meet every `release` rule on the hold; with no
  `release` rule on it, any one counting release ends it. The acceptances a
  node needs play no part in this. The nodes it is in force on are the
  following, taken together:
  1. the *successors* of the held nodes: each held node that exists,
     whatever its text has become, and every node whose kind and hash equal
     the held text. A hold is *for* its held nodes: the node it was addressed
     to, and every node its `ancestors` name as listed and never as listing.
     A record names only the node it is addressed to in this way, since its
     ancestry is the edges above that node, except a hold that covers a place
     another hold does not reach (see [Recording](#recording)), whose
     ancestry is that of every node of its text;
  2. the nodes found by climbing the recorded `ancestors`, branch by branch.
     Starting at each held node, for each node that listed it when the hold
     was recorded: if that lister still exists and lists none of the
     successors, the hold is in force on the lister, and the branch ends; if
     the lister still exists and lists one, the branch ends with nothing
     added; if the lister is gone, the climb continues from it in the same
     way, with the listers recorded for it, a surviving one being taken as
     soon as it is reached.

  A hold fails the overall result in two cases: when rules 1 and 2 give no
  node at all, and when a branch of the climb is *lost* — it runs out of
  recorded listers at a node that is gone, without reaching a surviving node.
  eval still runs to the end and reports every node, but does not report the
  argument as established while such a hold is unreleased. This is not the
  stop a missing record line causes. A lost branch counts even when the hold
  is in force elsewhere: a renamed node whose text has also changed cannot be
  told from a removed one, so a root that was renamed, reworded and made to
  unlist the held node would otherwise walk free. A node that was only renamed
  keeps its hold by rule 1. Reattaching the hold (see
  [Recording](#recording)) records its place afresh and ends the failure.

  A hold therefore cannot be shaken off by unlisting, removing or renaming
  nodes: the hold moves onto each node that listed the held node and no longer
  does, and stays there until it is released, even when the held node lives on
  under another parent; when a lister is removed too, the nodes that listed
  that lister take its place; and when there is none to take its place, the
  overall result fails. Tags play no part in this; they exist to find holds.
- The good state. Every node is in a *good state* or not: for a pro-side
  node the good state is called *established*, for a con-side node
  *defeated*. One rule decides it for both sides:

  good state = the judgement on the node itself ∧ the condition on what it lists

  - The judgement on the node itself: a satisfied acceptance of its local view
    (`accept` on the pro side, `resolved` on the con side) and no hold
    in force on the node. The acceptance is satisfied when the acceptances that
    count meet every rule of the policy that applies to the node — with no
    policy, or no rule that applies, one acceptance from anyone.
    While the policy in the file is not formal, eval reports which of its parts
    lack acceptances, and does not report the argument as established (see
    [Policy language](policy-language.md)).
  - The condition on what it lists, supporters and defeaters alike: a
    pro-side node needs **every** node it lists to be in a good state (and);
    a con-side node needs **at least one** node it lists to be in a good
    state (or). The evidence of a bind counts as one more thing the bind
    lists, on the side of a supporter: a pro-side bind needs its evidence to
    match as well — every required execution passed — and for a con-side
    bind evidence that fails — a required execution reported a failure — is
    one of the things of which one is enough. Evidence that was skipped or
    cancelled, has no result, or is not imported neither matches nor fails:
    it establishes no pro-side bind and defeats no con-side one.

  A claim stands only when all that supports it stands and nothing against it
  does; a counterclaim falls as soon as one ground it rests on falls or one
  answer to it stands. What follows from the rule, without further rules:
  - A fiat that lists nothing is established by its acceptance alone: an and
    over nothing holds. Each root's wording is agreed inside inka like any
    other contract.
  - A defeater that lists nothing cannot be defeated, whatever is recorded on
    it: an or over nothing fails. So a defeater stops the node it hangs from
    from the moment it is written, with or without an acceptance of its own,
    until something is hung from it and that something is in a good state.
    A bind is the one exception to "lists nothing": its evidence is a ground
    it rests on, so a con-side bind whose evidence fails is defeated by a
    `resolved` alone. A con-side bind whose evidence is not imported is
    defeated by a `dismiss` alone, once no hold is in force on it (see
    [Sides](#sides)); until then, or once its evidence is imported, it is
    as any other bind. While it stands for want of its evidence, eval
    blames it for the evidence that is not there and for the holds on it,
    not for listing nothing: a dismissal, or the evidence, can defeat it.
  - One established answer defeats a counterclaim; so does one defeated
    ground, and so does the failing evidence of a counterclaim that is a
    bind. The other nodes it lists need not be in a good state.
  - A hold makes the judgement on its own node fail, and nothing else. Whether
    the node above is stopped follows from the rule: in an and position it
    is, in an or position it is not when another listed node is in a good
    state. A hold that stops nothing above it is still in force on its node,
    still listed, and still needs a release to end.
  - A node past its `until:` has no acceptance that counts, so it is not in a
    good state: an expired defeater can no longer be defeated and goes on
    blocking.
- A defeater removed from the source, taken out of a `defeaters:` list, or
  reworded leaves its holds in force by the rule for holds. Where they are in
  force follows from that rule: a defeater reworded under its id is still the
  node the holds are addressed to, so they stay on it; a defeater removed, or
  given a new id and a new text at once, leaves no node with its id, so each
  node it hung from carries them — unless that node still lists another
  successor, a node whose kind and hash equal the held text, in which case the
  holds are in force on that successor and the lister carries nothing; and a
  node that dropped it from its list carries
  them too, while they also stay on the defeater another node still lists. A
  node that carries them is not in a good state until they are released.
  Releasing every hold on a defeater is how removing it is allowed.
  Unlisting a held node can therefore stop a node that was not stopped while
  it listed it — a held answer beside an established one, say. That errs on
  the safe side, and the release that clears it says why the node was dropped.
- Adding a defeater to a node expires that node's own acceptances and no other
  record; every hold stays in force.
- An argument with nodes not accepted, holds in force and undefeated defeaters
  still evaluates. blame lists only nodes whose failure cause is their own
  (no acceptance / changed since accepted / on hold / defeater standing /
  expired / evidence mismatch), not nodes failing solely through the nodes
  they list. A hold whose addressed node is gone is listed with the node it is
  now in force on. One that fails the overall result is listed on its own until
  it is released or reattached, also after a reviewer has abstained on it.
- What eval reads: the working tree and the git history reachable from HEAD,
  and nothing else — no clock, no network. Signatures are verified with the
  issuer keys that ship with inka. A commit's ancestors are part of
  what the commit is, so the same working tree on the same commit evaluates
  identically.
- Record lines against the history: every record line present in a parent
  commit of HEAD must be present, in the same order, in HEAD and in the working
  tree. A missing line stops the evaluation, naming the file and the line;
  putting the line back where it was lets it run again. A line that is in no
  commit is not checked. When the parent commits cannot be read — outside a git
  repository, in a shallow clone — eval reports that the check was not made and
  goes on. In detail:
  - What is compared. Each parent commit of HEAD is compared with HEAD, and
    HEAD with the working tree: every parent of a merge, and HEAD alone for a
    commit without parents, so a repository with a single commit is checked
    too. A repository without commits has nothing to compare, and the check
    holds. The index is not looked at. What no commit holds is not checked: a
    line that is in no commit, a file git does not track.
  - Lines. The lines of a record file of the earlier of the two,
    `records/<reviewer>.jsonl`, must all be in the file of the later, in the
    same order. Lines added between them are allowed — two branches that
    appended to one file merge that way — so they need not be the beginning
    of the file. A line is compared as bytes, without the line feed that ends
    it and nothing else: a carriage return is part of the line. A record file
    that is gone, or has another name, has none of its lines.
  - Stored views. A file under `records/views/` that the earlier of the two
    holds must be there with the same bytes. One that is removed or changed
    stops the evaluation as a missing line does. The same holds
    for the stored versions of the policy under `records/policies/`, since
    the roles of a record are read from them, whatever the manifest of
    either commit says.
  - Versions of the policy. A commit is also held to the
    versions of the policy against its parents (see
    [Policy language](policy-language.md), Reviewing the policy): HEAD
    against its parents, and under `--since` every commit of the range. The
    working tree is not held to them: a line that is in no commit is not
    checked. A line is added by a commit when no parent of the commit has
    it, so a line a merge takes from one of its parents is checked in the
    step that wrote it. Eight things stop the evaluation: an added record on
    a node that names a version that has been replaced both in the commit
    and in the parent; an added record on a part of the policy that names a
    version that has been replaced in the parent; an added hold on a part
    of the policy that names no version, or one that is not formal, while
    a formal version has a part of that name; an added acceptance of the
    part `current` that names a version whose rule on `current` asks
    `eval-clean`, while the commit does not pass the evaluation under that
    version; a policy that is formal in
    the commit, where the parent has a formal version, and that is not
    formal in the parent and rests on no version that is, which is a
    restart; a policy that is formal in the commit and has been replaced in
    the parent, which is a version put back; a policy that is formal in the
    commit and is neither the version in force in the first parent of the
    commit nor based on it, which is a policy that does not continue from
    the one in force; and a commit without a
    policy, because it has no manifest or its manifest names none, where
    the parent has a policy and a formal version. A record is named by the path,
    the number of the line and the commit, a hold with its part as
    well, and an acceptance of `current` with what the evaluation of the
    commit says first; a restart, a version put back
    and a policy that does not continue by the policy file and the commit;
    and a removed policy by `inka.toml`
    and the commit. Each fails the step that makes it and no step after it.
    - What a commit gives. Two facts, read from its policy file, its stored
      versions and its records on parts, as the evaluation reads them from
      the working tree: which versions are formal in it, and which versions
      a version rests on — the version it replaced, the one that one
      replaced, and so on. Nothing compares versions by time, no commit says
      which version is the latest, and no rule here asks for one.
    - Replaced. A version has been replaced in a commit when a formal
      version of that commit, other than itself, rests on it. The version in
      the file of the commit, when it is formal there, has not: a version
      that was put back is the policy of the commits after the one that put
      it back. The version a record names is compared as the digest it is:
      the case its hex digits are written in changes nothing. A record that
      names no version is held to none, and a commit without a parent is
      held to itself alone.
    - In force. The version in force in a commit is the version in its
      policy file, when that version is formal there. The policy of a
      commit, once it is formal, must be the version in force in the first
      parent of the commit, or be based on it: rest on it, as the
      acceptances the commit itself holds say. A change of the policy is
      therefore accepted under the version in force, in records that name
      it as the version replaced, and a formal version that replaced
      another version, as the one of another branch did, is not put in its
      place. The first parent is read from the structure of the commits,
      and no time is compared. A proposed policy, which is not formal yet,
      is held to nothing, and the step that makes it formal is held to this
      rule. Where the policy in the file of the first parent is not formal,
      or the first parent has no policy file, the first parent does not say
      by itself which formal version the proposal was made on: its formal
      versions that have not been replaced count as in force, and the
      policy must be one of them or be based on one. A first parent that
      has no formal version, or no policy, says nothing; one that is not
      read has the step reported as not checked, and no other parent is
      read in its place. A step that is a restart, or that puts a version
      back, is reported as that alone.
    - After a restart. In a commit whose policy in the file is formal, a
      version that is formal by its acceptances counts as replaced when it
      has nothing in common with the one in the file — neither rests on the
      other, and they rest on no same version: it was formal before the
      restart. No file, lock or field of a record marks a restart.
    - Holds. Which versions are formal is read with the holds in force
      counted, in the commit and in its parents alike. A restart that a hold
      on a part keeps from being formal is not made by the step that
      completes its acceptances: it is made by the step in which the policy
      becomes formal, the one that releases the hold, and fails that step
      and no other. Which version rests on which is read without the holds:
      a hold does not undo what a version replaced.
    - A hold a commit adds. It fails when it names no version, or one that
      is not formal in the commit, while a version that is formal in the
      commit or in a parent of it has a part of that name. Whether the
      version it names is formal is read without the holds, as the
      evaluation reads what a hold lets stay; which versions have the part
      is read with the holds counted, on both sides of the step, since the
      hold itself keeps the versions that have the part with that hash from
      being formal in the commit. Such a hold lets no version stay formal,
      and, but for a restart, is written by hand: where a formal version
      has the part, the recording names the version being replaced, or the
      version in the file once that one is formal. A hold that names a
      formal version
      passes; so does one on a part no formal version has, as while a first
      version is founded or on a new part; and a release or an abstain of a
      hold is no hold. A hold placed while a restart is reviewed names no
      version, on parts the formal versions have, and fails as well. A hold
      that a parent has already is not looked at again, also when the
      commit has its line once more: the same record written again is no
      hold the commit adds.
    - An acceptance of `current` a commit adds. It fails when it names a
      version, stored in the commit, whose rule on the part `current` asks
      `eval-clean`, and the commit does not pass the evaluation under that
      version (see [Policy language](policy-language.md), `eval-clean`).
      The evaluation of the argument counts such an acceptance as it is
      recorded, so the step that adds one is where it is verified. What is
      evaluated is the commit that adds the line: its argument under
      `argument/`, the values and evidence files its manifest names, its
      records and its stored versions, with the version the acceptance
      names — its rules, its `current` phase — in the place of the policy
      file of the commit. Nothing of the working tree and nothing of a
      parent is evaluated. The commit passes as the recording has it: every
      node in a good state, no hold failing the overall result, and the
      version named formal in the commit. The records of the commit are all
      read, the acceptance itself and those written after it among them, so
      a record that names the proposed version holds the roles of that
      version once the commit makes it formal; the recording evaluated
      without them. An acceptance that names no version, a version the
      commit does not store or that does not read as a policy, or a version
      whose rules do not ask `eval-clean` is not evaluated. The version in
      the policy file of the commit is read from that file, whether the
      commit stores a copy of it or not. Neither is an acceptance a parent
      has already, by the identity of the record: written again on a line
      of its own it is the same record, and a record an earlier commit
      added is trusted as every earlier commit is, since the step that
      added it is where it was checked. The commit is evaluated by the inka
      that runs: the `inka-version` its manifest names is not held against
      it, here as in the rest of the check. A failure is reported with the
      count of the nodes that are established, with how many holds fail the
      overall result and that the version is not formal when either is so,
      or with the reason the evaluation could not run.
    - A merge. A line a merge adds fails when the version it names has been
      replaced in the merge and in any one parent, or, on a part, in any one
      parent. The first parent alone says which version is in force: the
      policy of a merge is the policy of the branch the merge is made on,
      or is based on it, whatever the policy of the branch that is merged.
      So `inka eval --since <base>` on the merge result of a pull request
      fails when the pull request puts another policy in the place of the
      one of the base branch without an acceptance under that one. The
      policy of a merge must have been replaced in no parent, and it is a
      restart only when it is formal in, and rests on a formal version of,
      none of the parents that have a formal version. A merge without a
      policy fails when any one parent has a policy and a formal version.
    - Not claimed. A step is held to its parents and to nothing earlier, and
      no earlier step is checked again. A record that names a version that
      has not been replaced passes, whichever version it is: a formal
      version beside the one in the file, or a hash the commit does not
      know. Where the first parent of a step has a proposed policy in its
      file and several formal versions that have not been replaced, as
      after a merge of two branches that each replaced the same version,
      the step that makes the proposal formal passes when it is based on
      any one of them: which of them was in force is not read from that
      commit. In a commit whose policy in the file is not formal, the
      versions a restart left behind are not known: a record that names one
      is not failed. And the version that policy replaced has not been
      replaced while a hold keeps the policy from being formal: a record on
      a node that names it passes. A hold that does so by naming no formal
      version fails the step that adds it (A hold a commit adds, above),
      and one that is in the history already is not failed again. These,
      and a record on a part left without its stored version
      ([Records](#records)), are the known limits of the check (see
      [Policy language](policy-language.md), Known limits).
    - What is read of a commit. For each state of a step — the commit, and
      each parent of it — the check either has everything it reads of that
      state, or the step is reported as not checked. It never takes "the
      policy could not be read" for "there is no policy", and the working
      tree is never read in the place of a commit. A state *names no
      policy* when what the commit holds says so, whole: the step is then
      checked, and taking the policy away fails as above. A state is *not
      read* when the commit holds something the check reads and cannot.
      What is read, in this order:
      - The manifest, `inka.toml`. A state that does not hold it holds no
        project, and names no policy. It is not read when the state holds
        a symbolic link, a submodule or a directory there, or a file that
        is not UTF-8. A submodule is an entry of a commit that names a
        commit of another repository: nothing of it is read, and it is not
        taken for a manifest that is not there.
        A directory is one whatever the state holds below it, files,
        symbolic links or submodules.
        It is not read either when its text does not read as a manifest
        (see [Project layout](#project-layout)): it is not TOML, or it
        has a table or a key a manifest does not have, or lacks one it must
        have. Whether such a state has a policy is not known. The
        `inka-version` a manifest names is not held against the inka that
        runs: a commit is read by the inka that runs, whichever version
        wrote it.
      - The policy file the manifest names. A manifest
        without `[policy]` names no policy; the stored versions and the
        records of the state are still read. The path is taken from the
        project directory, as the evaluation takes it; a `..` in it steps
        back over the name before it, so `sub/../project.inkapolicy` is
        `project.inkapolicy`. The policy is not read when the path leaves
        the project directory or names the directory itself; when a `..`
        steps back over a name the state holds as a symbolic link, since
        the evaluation follows the link first and reads another file; when
        a `..` steps back over a name the state holds as a file, since
        the evaluation cannot step through a file and opens nothing; when
        a `..` steps back over a name that is a submodule of the state or
        lies inside one, since nothing of a submodule is read and what is
        at the name is not known; and
        when the state holds no file at the path: nothing, a directory, or
        a symbolic link. A project is not loaded with a path that is
        absolute, has a `..`, is under `records/` or names a directory
        ([Project layout](#project-layout)), so a commit that passed
        `inka check` names one file beside the records. A commit that names
        such a path all the same, made by an earlier inka or past the
        check, is read as it is written, as above.
      - The policy file itself. It is not read when it is not UTF-8, does
        not parse, or declares phases that do not read: the evaluation
        loads no such file. Whatever else `inka check` reports of a policy
        does not keep it from being read.
      - The stored versions under `records/policies/` and the record
        files. The stored versions are not read when one of them is not
        UTF-8 or does not hash to its name. The record lines are not read
        when a line of a record file is no record; when a record on a part
        is in a file that is not named after its reviewer, the case of
        either set aside, as the evaluation of a checkout holds it; when a
        record on a part does not verify, every copy of it verified, since
        the id of a record does not cover its signature; or when the state
        holds a symbolic link or a submodule where a record file, a stored
        version or one of their directories goes. What the state holds
        under `records/views/` is not among these: a symbolic link or a
        submodule there keeps no version from being read, and a symbolic
        link there is reported by the comparison of the stored views. A record on a part that is there twice
        and verifies both times counts once. A stored version that hashes
        to its name and does not parse is passed over, as the evaluation
        passes over it.
      - For a commit that adds an acceptance held to `eval-clean`, and for
        no other state: the directory `argument/` and the values and
        evidence files the manifest of the commit names, in a reading of
        that commit alone, named by its full id. They are not read when
        that reading fails, as for a file that is not in the repository;
        when the manifest names one of the files by a path that is absolute
        or has a `..`, which no commit is asked for; when the commit holds
        a symbolic link or a submodule where one of them goes; or when what
        the commit holds does not load as a project — an evidence file the
        commit does not hold, an argument that does not parse or does not
        form a graph. The
        acceptance is then reported as not checked, with its line and the
        reason, and nothing else of the step depends on it.

      A step with a state that is not read is reported once for each thing
      that is not read, with the commit: the manifest or the policy file
      with `inka.toml`, the record lines with `records/`, the stored
      versions with `records/policies/`; and an acceptance that was not
      held to `eval-clean` with its record file and its line. When it is the commit of the
      step, nothing else is said of its versions. When it is a parent, the
      step is still held to the parents that are read, as far as they
      establish something by themselves (A parent that is not read,
      below). `inka eval` reports
      it as a warning and the evaluation goes on, of HEAD as of a parent,
      and of the record lines as of the stored versions. The evaluation
      that follows reads the working tree, and is not relied on to say what does not read in a commit;
      where it reads the same line, it names it again as an error of its
      own. Under `--since` it is an error.

      A parent that is not read. The step is held to what the parents that
      are read establish by themselves, and to nothing a parent that is
      not read could rule out. Each thing a step can break rests on some
      of its parents, and is reported only when every parent it rests on
      is read. Otherwise the line that says the step was not checked is
      all that is said of it:
      - One parent: a record on a node or on a part that names a version
        that has been replaced in a parent, a version put back, and a
        policy taken away. Each says that some parent has something. The
        parent that has it is read, and it is reported whatever the other
        parents are. A hold that names no formal version is of this kind:
        the commit, or a parent that is read, has a formal version with the
        part. So is an acceptance of `current` that does not pass the
        evaluation, which the commit establishes by itself.
      - The first parent: a policy that does not continue from the one in
        force. It is reported when the first parent is read.
      - Every parent: a restart, which says that no parent has a formal
        version the policy is or rests on. It is reported only when every
        parent is read, since a parent that is not read may have one.
        Such a step is still reported as one that does not continue, when
        its first parent is read and says so.

      That a commit adds a line says that no parent has it, of every
      parent too, by the bytes of its file. A parent that holds a symbolic
      link or a submodule at the record file, or at a directory above it,
      may have any line: no line of that file is then taken as added.

      The history is read in separate readings. The first is of what is
      under `records/` and of nothing else, and the record lines and the
      stored views are compared on it before anything more is asked of the
      history. Which paths are compared is told from the paths alone, so
      nothing the check of the versions reads, and no failure to read it,
      changes that comparison. The manifests are read next, and then the
      policy files they name, each in a reading of its own. When one of
      these fails — an object it asks for is not in the repository — the
      versions of the policy are reported as not checked, once, with
      `inka.toml` and the reason, as a warning. The stored versions under
      `records/policies/` are not compared then either, since whether a
      commit keeps any is what its manifest says. The record lines and the
      stored views are reported as they are when every reading is made. A
      history that moves between the readings is not checked at all (Not
      made, below). Under `--since` the manifests of the range are read,
      and then its files in one reading; a reading that fails is an error,
      and nothing is reported as a check. One thing
      is not told from a commit. A `..` that steps back over a name the
      commit does not hold is taken as one over a directory, which a
      commit holds only by what is below it: the evaluation of a checkout
      may fail to open the file, and reads no other. So that a link or a
      file at a name a `..` steps over
      is seen, that name is asked of the history with the policy file:
      everything under it is read, and a commit that changes something
      there is a commit of the range that is read.
  - What is reported. Everything that is missing, in the order of the files
    and of the lines: the path, the number of the line in the file of the
    commit that has it, and that commit — HEAD for what is missing from the
    working tree, the short id of a parent commit for what is missing from
    HEAD, with whether the working tree lacks it too. The text of a line is
    never printed. A line that a commit removed is missing from HEAD until a
    commit has it again.
  - Line endings. A file of the working tree that has CRLF line endings
    where HEAD has LF does not hold what HEAD has, and stops the evaluation;
    the bytes are compared, and no carriage return is dropped. Such a file is
    what git's line-ending conversion writes, and every line of it differs,
    so it is reported once: when what HEAD has is all there once each CRLF of
    the working tree is taken for LF, the file is named with its line
    endings. A line that is missing even then is listed as a line, and so is
    a line that ends with a carriage return no line feed follows. What is
    said with it is only what is safe whatever git is set to. When the line
    endings are all that is reported: that nothing is missing, that
    `inka fmt` of the project gives the files their LF line endings again,
    and the attribute lines that keep git from converting them again:
    `records/*.jsonl -text`, `records/views/** -text` and
    `records/policies/** -text`.
    When something else is missing too: that it is put back before anything
    is staged, and no command. No command that stages, commits or deletes is
    given. The `.gitattributes` of a new project keeps git from converting
    these files.
  - Bringing LF back. `inka fmt` of a project takes away
    each carriage return that a line feed immediately follows in the record
    files, the stored views and the stored versions of the
    policy under `records/policies/`, and changes nothing else of them: the file has the
    lines HEAD has again, and those added after them. It writes as every
    other write to the working tree does, under the lock and only if nothing
    it read has changed, and rewrites files git does not track or ignores
    like the others. It runs git only to read HEAD, and stages and commits
    nothing. A file that HEAD itself holds with a carriage return before a
    line feed is left as it is: CRLF is what was committed, and the working
    tree is held to it. When the history cannot be read, every file is given
    LF line endings. This is not a change to a record line, which stays as
    it was committed.
  - Files that are no files. What the working tree has at the path of a
    record file or of a stored view and is no regular file — a pipe, a
    device — is not opened, and counts as gone.
  - Symbolic links. A commit that holds a symbolic link where the check
    looks — at a record file, at a stored view, at `records/` or at
    `records/views/`, at a stored version of
    the policy or at `records/policies/` — holds where the link leads and
    not the records, so
    there is nothing to compare. It stops the evaluation, naming the path
    and the commit: the file itself is to be committed. A link that is in
    the working tree alone is compared by what it leads to.
  - Not made. The check is not made, in either part, outside a git
    repository, when the commit at HEAD or a parent of it cannot be read,
    and when `git` cannot be run. A shallow clone that holds the parents of
    HEAD is checked like any other. A HEAD that names a commit that cannot
    be read is not a repository without commits. When what they hold
    under `records/` is read and their manifests, or the policy files the
    manifests name, cannot be read afterwards, the check is made but for
    the versions of the policy (What is read of a commit, above). A
    history that moves
    while it is read — HEAD names another commit at one reading of the
    check than at another — is not checked either, and eval says so: the
    readings are not put together, and the check is not tried again. Which
    commit a reading names is told by the full id of the commit. A short
    id that is longer at one reading than at another, as when
    `core.abbrev` is changed between the two, is of the same commit, and
    the history has not moved.
- The check in eval covers one step, from the parents of HEAD to HEAD and the
  working tree. A line removed in an earlier commit is not seen by it.
  `inka eval --since <commit>` makes the same check for every commit from the
  given one to HEAD, and a shared branch is protected by running it in CI over
  the commits of every pull request: each step onto the branch is then checked
  once, when it is made. In detail:
  - The range. Every commit after the given one up to HEAD is compared with
    its parents, every parent of a merge; the given commit itself is not
    checked. It must be an ancestor of HEAD. Only the commits that change
    something under `records/` are read, since no other can have removed
    anything — and the commits that change `inka.toml` or the
    policy file it names, so that a restart of the policy is checked at the
    step that makes it; but every commit of the range must have its parents
    in the
    repository, since one that is not there may have. A range without a
    commit, the given commit being HEAD, has no step to check: nothing of
    HEAD is read for it, so a clone that ends at HEAD passes it, and the
    ordinary check that follows reports the parent it cannot read.
  - What is reported. Every commit of the range that lacks what a parent of
    it holds, oldest first, with what is missing as the check of one step
    names it, and every commit that holds a symbolic link where the check
    looks. The evaluation stops there. When the range is clean, the
    ordinary evaluation follows, with its own check of HEAD and the working
    tree.
  - Not made. Under `--since` a range that cannot be read is an error, not a
    warning, since a check asked for and not made would pass unseen in CI: a
    commit that is not in the repository, one that is no ancestor of HEAD, a
    shallow clone that lacks a commit of the range or a parent of one, no
    repository, no `git`; and a history that moves while the range is
    read, so that the range has other ends, or HEAD names another commit
    than its end, at one reading than at another, each commit told by its
    full id as above. A step whose versions of
    the policy are not checked, since a commit or a parent of it is not
    read (What is read of a commit, above), is an error in the same way.
  - What it does not see. The check compares the commits that are there. A
    branch rewritten by a rebase or a force push no longer has the commits
    that were there before, and nothing is compared with them: keeping a
    shared branch from being rewritten is left to the branch protection of
    the hosting service.
- A shared record is a line in a commit on a shared branch. Its finality rests
  on git and on the branch protection of the hosting service.

## Test evidence provider

The [test evidence contracts](test-evidence.md) define the responsibility boundary: the source
repository executes tests and emits evidence JSON, capsula stores and delivers it, and inka evaluates
the evidence JSON at a configured path offline. Worktree file matching and mandatory environment
hashes are not adopted. The evidence JSON carries the reviewable contract body and the corresponding
execution results, and follows `schemas/test-evidence-v1.schema.json`.

## Repository conventions

- Comments in code, fixtures, and config are English. Docs are English-canonical
  (`docs/en/`) with a Japanese translation alongside (`docs/ja/`). Fixture contracts and values are
  English.
- Documents describe the current design only — no history, no "formerly X".
- Golden-vector directories are append-only, guarded in CI.
