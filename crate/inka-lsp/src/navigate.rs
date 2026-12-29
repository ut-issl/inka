//! Resolving the identifier under a cursor: definition, references, hover
//! text, and rename validation.
//!
//! Everything here walks the loaded blocks and items directly — at project
//! scale a linear scan per request is well inside the full-recomputation
//! budget, and it keeps this module free of any index that could go stale.
//!
//! An id is that of a node or of an item (a term, a figure or a table): the
//! two share one id space, so a name is looked up among both ([`defined`]).
//! A node is named in a `supporters:` or `defeaters:` list, an item by a
//! `{@id}` in a description or in the body of an item. The loaded text has
//! every `{@id}` expanded, so the places they stand at are read again from
//! the source of each fence ([`item_references`]), by the reader
//! interpolation itself uses.

use std::fmt::Write as _;

use inka_core::ast::{
    Block, Deadline, FiatPromoteTarget, Item, ItemKind, ObjectivePromoteTarget, SourceRef,
    namespace_of, qualified,
};
use inka_core::interpolate::{self, RenderedDescription};
use inka_core::items::Items;
use inka_core::normalize;
use inka_core::project::Project;
use inka_core::source::{FileId, Span, Spanned};

/// What an offset in a file points at.
#[derive(Debug, Clone)]
pub enum Symbol<'p> {
    /// The id in a block header.
    Definition(&'p Block<RenderedDescription>),
    /// One name in a `supporters:` or `defeaters:` list.
    Reference(&'p Spanned<String>),
    /// The id in the header of an item.
    Item(&'p Item<RenderedDescription>),
    /// The id of a `{@id}` in a description or in the body of an item.
    ItemReference(ItemReference),
}

/// The id of one `{@id}`: the full id it names, read in the namespace of the
/// block or item whose text it stands in, and the span of the id as written,
/// between `{@` and `}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemReference {
    pub id: String,
    pub span: Span,
}

impl Symbol<'_> {
    /// The full id the identifier names.
    pub fn name(&self) -> &str {
        match self {
            Symbol::Definition(block) => &block.common().id.value,
            Symbol::Reference(reference) => &reference.value,
            Symbol::Item(item) => &item.id.value,
            Symbol::ItemReference(reference) => &reference.id,
        }
    }

    /// The identifier's own span.
    pub fn span(&self) -> Span {
        match self {
            Symbol::Definition(block) => block.common().id.span,
            Symbol::Reference(reference) => reference.span,
            Symbol::Item(item) => item.id.span,
            Symbol::ItemReference(reference) => reference.span,
        }
    }

    /// The span of the part a rename changes: the last segment of the name
    /// as written. A definition is written as that segment alone; of a
    /// reference written `power::bus` or `::shared` it is what follows the
    /// last `::`.
    pub fn rename_span(&self) -> Span {
        last_segment_span(self.span(), self.name())
    }
}

/// The last segment of an id: the name a block has in its own namespace
/// (`bus` of `power::eps::bus`), which is the whole id at the root.
pub fn last_segment(id: &str) -> &str {
    id.rsplit_once("::").map_or(id, |(_, last)| last)
}

/// The id of the block named `name` in the namespace of `id`.
fn sibling(id: &str, name: &str) -> String {
    match id.rsplit_once("::") {
        Some((namespace, _)) => format!("{namespace}::{name}"),
        None => name.to_owned(),
    }
}

/// The end of `span` that holds the last segment of `id`. The span is that
/// of the id as written, qualified or not, and either way it ends with the
/// last segment.
fn last_segment_span(span: Span, id: &str) -> Span {
    Span {
        start: span.end - last_segment(id).len(),
        ..span
    }
}

/// The identifier at `offset` in `file`, if any.
///
/// The end position is inclusive, so a cursor sitting right after the last
/// character still hits the identifier — which is where an editor leaves the
/// cursor after a double-click.
pub fn symbol_at(project: &Project, file: FileId, offset: usize) -> Option<Symbol<'_>> {
    for block in &project.blocks {
        if covers(block.common().id.span, file, offset) {
            return Some(Symbol::Definition(block));
        }
        for reference in block.references().map(|entry| &entry.id) {
            if covers(reference.span, file, offset) {
                return Some(Symbol::Reference(reference));
            }
        }
    }
    if let Some(item) = project
        .items
        .iter()
        .find(|item| covers(item.id.span, file, offset))
    {
        return Some(Symbol::Item(item));
    }
    item_references(project)
        .into_iter()
        .find(|reference| covers(reference.span, file, offset))
        .map(Symbol::ItemReference)
}

/// Every `{@id}` of the project, in the descriptions of its blocks and in
/// the bodies of its items.
///
/// Read from the source of each fence: a `{@id}` in a comment, in a display
/// name or in the value of a `{$var}` is literal text and is not among them.
pub fn item_references(project: &Project) -> Vec<ItemReference> {
    let descriptions = project.blocks.iter().map(|block| {
        let common = block.common();
        (common.id.value.as_str(), common.description.span())
    });
    let bodies = project
        .items
        .iter()
        .map(|item| (item.id.value.as_str(), item.body.span()));
    let mut found = Vec::new();
    for (owner, fence) in descriptions.chain(bodies) {
        let Some(raw) = project
            .source_map
            .file(fence.file_id)
            .and_then(|source| source.text.get(fence.start..fence.end))
        else {
            continue;
        };
        let namespace = namespace_of(owner);
        found.extend(
            interpolate::item_references(raw)
                .into_iter()
                .map(|(range, written)| ItemReference {
                    id: qualified(namespace, written),
                    span: Span {
                        file_id: fence.file_id,
                        start: fence.start + range.start,
                        end: fence.start + range.end,
                    },
                }),
        );
    }
    found
}

fn covers(span: Span, file: FileId, offset: usize) -> bool {
    span.file_id == file && offset >= span.start && offset <= span.end
}

/// Every block defining `name`. More than one means the project is broken
/// (`inka check` reports the duplicate), but navigation still runs on broken
/// projects, so callers see the ambiguity instead of a silent first pick.
pub fn definitions<'p>(project: &'p Project, name: &str) -> Vec<&'p Block<RenderedDescription>> {
    project
        .blocks
        .iter()
        .filter(|block| block.common().id.value == name)
        .collect()
}

/// What defines an id: a node of the argument, or an item.
#[derive(Debug, Clone, Copy)]
pub enum Defined<'p> {
    Node(&'p Block<RenderedDescription>),
    Item(&'p Item<RenderedDescription>),
}

impl<'p> Defined<'p> {
    /// The id in the header of the block or of the item.
    pub fn id(&self) -> &'p Spanned<String> {
        match self {
            Defined::Node(block) => &block.common().id,
            Defined::Item(item) => &item.id,
        }
    }
}

/// Everything defining `name`, the nodes and then the items. A project that
/// loads has no id an item shares, so more than one is two nodes of one id.
pub fn defined<'p>(project: &'p Project, name: &str) -> Vec<Defined<'p>> {
    definitions(project, name)
        .into_iter()
        .map(Defined::Node)
        .chain(
            project
                .items
                .iter()
                .filter(|item| item.id.value == name)
                .map(Defined::Item),
        )
        .collect()
}

/// The spans of every place naming `name`, across all files: each
/// `supporters:` or `defeaters:` entry, and the id of each `{@id}`.
pub fn references(project: &Project, name: &str) -> Vec<Span> {
    project
        .blocks
        .iter()
        .flat_map(Block::references)
        .filter(|entry| entry.id.value == name)
        .map(|entry| entry.id.span)
        .chain(
            item_references(project)
                .into_iter()
                .filter(|reference| reference.id == name)
                .map(|reference| reference.span),
        )
        .collect()
}

/// The DSL keyword of a block's mode, as written in source and in acceptance
/// record targets.
pub fn mode_keyword(block: &Block<RenderedDescription>) -> &'static str {
    match block {
        Block::Objective(_) => "objective",
        Block::Structure(_) => "structure",
        Block::Bind(_) => "bind",
        Block::Fiat(_) => "fiat",
    }
}

/// Markdown hover text for one block: mode and id as the header, the
/// contract text exactly as hashing sees it, and the annotations that are
/// part of the contract (deadline, promotion, evidence reference). Taking
/// the block — not a name — keeps hover exact when a duplicated id makes
/// name lookup ambiguous.
pub fn hover(block: &Block<RenderedDescription>) -> String {
    let common = block.common();
    let mut text = format!(
        "**{}** `{}`\n\n{}",
        mode_keyword(block),
        common.id.value,
        normalize::description(common.description.rendered()),
    );

    let mut annotations: Vec<String> = Vec::new();
    if let Some(deadline) = deadline_of(block) {
        annotations.push(format!("until: {}", deadline.until.value));
    }
    if let Some(promote) = promote_of(block) {
        annotations.push(format!("promote: {promote}"));
    }
    if let Block::Bind(bind) = block {
        annotations.push(match &bind.source.value {
            SourceRef::Test(id) => format!("test: \"{id}\""),
            SourceRef::Veriq(target) => format!("veriq: \"{target}\""),
        });
    }

    if !annotations.is_empty() {
        text.push_str("\n\n---\n");
        for annotation in annotations {
            write!(text, "\n{annotation}  ").expect("writing to a String");
        }
    }
    text
}

/// Markdown hover text for one item: its kind, id and display name as the
/// header, the body as it reads after interpolation, and for a figure its
/// file. With `users`, as on the id of the item's own block, also the nodes
/// that use it.
///
/// A node uses an item when its description reaches it: by a `{@id}` of its
/// own, or through the bodies of the items it refers to — the nodes whose
/// contract the item is part of.
pub fn item_hover(project: &Project, item: &Item<RenderedDescription>, users: bool) -> String {
    let mut text = format!(
        "**{}** `{}` — {}\n\n{}",
        item.kind.keyword(),
        item.id.value,
        item.name.value,
        normalize::description(item.body.rendered()),
    );

    let mut annotations: Vec<String> = Vec::new();
    if let ItemKind::Figure(file) = &item.kind {
        annotations.push(format!("file: \"{}\"", file.path.value));
    }
    if users {
        let items = Items::new(&project.items);
        let nodes: Vec<String> = project
            .blocks
            .iter()
            .filter(|block| {
                items
                    .reached(&block.common().description)
                    .iter()
                    .any(|reached| reached.id.value == item.id.value)
            })
            .map(|block| format!("`{}`", block.common().id.value))
            .collect();
        annotations.push(match nodes.len() {
            0 => "used by no node".to_owned(),
            1 => format!("used by 1 node: {}", nodes[0]),
            count => format!("used by {count} nodes: {}", nodes.join(", ")),
        });
    }

    if !annotations.is_empty() {
        text.push_str("\n\n---\n");
        for annotation in annotations {
            write!(text, "\n{annotation}  ").expect("writing to a String");
        }
    }
    text
}

fn deadline_of(block: &Block<RenderedDescription>) -> Option<&Deadline> {
    match block {
        Block::Objective(objective) => objective.deadline.as_ref().map(|d| &d.deadline),
        Block::Structure(structure) => structure.deadline.as_ref(),
        Block::Bind(bind) => bind.deadline.as_ref(),
        Block::Fiat(fiat) => fiat.deadline.as_ref().map(|d| &d.deadline),
    }
}

fn promote_of(block: &Block<RenderedDescription>) -> Option<&'static str> {
    match block {
        Block::Objective(objective) => objective
            .deadline
            .as_ref()
            .and_then(|d| d.promote.as_ref())
            .map(|promote| match promote.target.value {
                ObjectivePromoteTarget::Structure => "structure",
            }),
        Block::Fiat(fiat) => {
            fiat.deadline
                .as_ref()
                .and_then(|d| d.promote.as_ref())
                .map(|promote| match promote.target.value {
                    FiatPromoteTarget::Structure => "structure",
                    FiatPromoteTarget::Bind => "bind",
                })
        }
        Block::Structure(_) | Block::Bind(_) => None,
    }
}

/// Checks that the block or item `old`, named by its full id, can take
/// `new` as the last segment of its id in this project. A rename keeps it in
/// its namespace: `power::bus` renamed to `rail` is `power::rail`.
///
/// No reference that resolves changes what it names: a reference is one full
/// id, with no search through enclosing namespaces, so the only id whose
/// meaning changes is the new one, and that is free once no block and no
/// item has it.
///
/// # Errors
///
/// Returns the user-facing reason the rename cannot proceed: `old` has no
/// definition (a dangling reference is fixed by editing it, not renaming) or
/// more than one, `new` is not a single valid identifier, or another block
/// or item of the namespace already has the name.
pub fn validate_rename(project: &Project, old: &str, new: &str) -> Result<(), String> {
    match defined(project, old).len() {
        0 => {
            return Err(format!(
                "`{old}` has no definition; fix the reference instead of renaming"
            ));
        }
        1 => {}
        // With two definitions the references are ambiguous, so any edit
        // would move acceptances and references between two different nodes.
        _ => {
            return Err(format!(
                "`{old}` is defined more than once; fix the duplicate (`inka check`) before renaming"
            ));
        }
    }
    if new.contains("::") {
        return Err(format!(
            "`{new}` names a namespace; a rename changes the last segment of an id (`{}`) and does not move a block between namespaces",
            last_segment(old)
        ));
    }
    if !is_valid_id(new) {
        return Err(format!(
            "`{new}` is not a valid id: ids match [A-Za-z_][A-Za-z0-9_-]*"
        ));
    }
    let renamed = sibling(old, new);
    if renamed != old && !defined(project, &renamed).is_empty() {
        return Err(format!("`{renamed}` is already defined"));
    }
    Ok(())
}

/// Whether `name` is a block id the lexer would read back as one token.
///
/// This mirrors the lexer's identifier rules (`is_ident_start` /
/// `is_ident_continue`) plus the keyword exclusion; the record-side validator
/// in `inka-core` is looser (it admits `::` for namespaced targets), so it
/// cannot be reused for a definition id.
fn is_valid_id(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        && !matches!(name, "objective" | "structure" | "bind" | "fiat")
}

/// Every span a rename of the block or item `old`, named by its full id,
/// must rewrite in the argument files: the definition id and all references,
/// in no particular order. Each is replaced by the new last segment.
pub fn rename_spans(project: &Project, old: &str) -> Vec<Span> {
    // A reference is rewritten in its last segment only, so what is written
    // before it stays as written: nothing for a reference from the block's
    // own namespace, `power::` for one by the full name, and `::` for one to
    // a block at the root from inside a namespace. A `{@id}` is written as
    // a list entry is, and is rewritten the same way.
    let mut spans: Vec<Span> = references(project, old)
        .into_iter()
        .map(|span| last_segment_span(span, old))
        .collect();
    if let Some(definition) = defined(project, old).first() {
        spans.push(last_segment_span(definition.id().span, old));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use inka_core::project::load_project;

    const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n";

    fn scenario() -> (tempfile::TempDir, Project) {
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
        std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
        std::fs::write(
            temp.path().join("argument/a.inka"),
            "objective root {\n  ```\n  the goal\n  ```\n  supporters: leaf, helper\n}\n",
        )
        .expect("a.inka");
        std::fs::write(
            temp.path().join("argument/b.inka"),
            concat!(
                "fiat leaf {\n  ```\n  accepted as is\n  ```\n  until: P1\n",
                "  promote: bind\n}\n\n",
                "structure helper {\n  ```\n  helps\n  ```\n  supporters: leaf\n}\n",
            ),
        )
        .expect("b.inka");
        let project = load_project(temp.path())
            .result
            .expect("scenario project loads");
        (temp, project)
    }

    /// The first block defining `name`.
    fn definition<'p>(project: &'p Project, name: &str) -> Option<&'p Block<RenderedDescription>> {
        definitions(project, name).into_iter().next()
    }

    fn file_of(project: &Project, name: &str) -> FileId {
        project
            .source_map
            .files()
            .find(|(_, file)| file.path.ends_with(name))
            .map(|(id, _)| id)
            .expect("file is loaded")
    }

    #[test]
    fn symbol_at_finds_definitions_and_references_and_nothing_in_prose() {
        // Arrange
        let (_temp, project) = scenario();
        let a = file_of(&project, "a.inka");
        let root_offset = "objective ".len() + 1;

        // Act & Assert: inside the header id.
        let definition = symbol_at(&project, a, root_offset).expect("a symbol");
        assert!(matches!(definition, Symbol::Definition(_)));
        assert_eq!(definition.name(), "root");

        // Inside a supporters entry.
        let leaf_offset = "objective root {\n  ```\n  the goal\n  ```\n  supporters: ".len();
        let reference = symbol_at(&project, a, leaf_offset).expect("a symbol");
        assert!(matches!(reference, Symbol::Reference(_)));
        assert_eq!(reference.name(), "leaf");

        // Offset 0 is the `objective` keyword: no identifier.
        assert!(symbol_at(&project, a, 0).is_none());
    }

    #[test]
    fn references_span_files_and_definition_resolves_by_name() {
        // Arrange
        let (_temp, project) = scenario();

        // Act
        let leaf_references = references(&project, "leaf");
        let defined = definition(&project, "leaf").expect("leaf is defined");

        // Assert: referenced from a.inka (root) and b.inka (helper).
        assert_eq!(leaf_references.len(), 2);
        let files: std::collections::HashSet<_> =
            leaf_references.iter().map(|span| span.file_id).collect();
        assert_eq!(files.len(), 2, "references come from two files");
        assert_eq!(mode_keyword(defined), "fiat");
    }

    #[test]
    fn an_entry_of_defeaters_is_a_reference_like_an_entry_of_supporters() {
        // Arrange: the scenario, with `leaf` also
        // listed as a defeater of a counterclaim.
        let (temp, _) = scenario();
        std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
        let doubt = "fiat doubt {\n  ```\n  no\n  ```\n  defeaters: leaf\n}\n";
        std::fs::write(temp.path().join("argument/c.inka"), doubt).expect("c.inka");
        let project = load_project(temp.path()).result.expect("the project loads");
        let c = file_of(&project, "c.inka");

        // Act
        let offset = "fiat doubt {\n  ```\n  no\n  ```\n  defeaters: ".len() + 1;
        let symbol = symbol_at(&project, c, offset).expect("a symbol");
        let leaf_references = references(&project, "leaf");

        // Assert: the entry resolves, and it is among what a rename rewrites.
        assert!(matches!(symbol, Symbol::Reference(_)));
        assert_eq!(symbol.name(), "leaf");
        assert_eq!(leaf_references.len(), 3);
        assert!(leaf_references.iter().any(|span| span.file_id == c));
        assert_eq!(rename_spans(&project, "leaf").len(), 4);
    }

    #[test]
    fn hover_carries_the_contract_and_its_annotations() {
        // Arrange
        let (_temp, project) = scenario();

        // Act
        let text = hover(definition(&project, "leaf").expect("leaf is defined"));

        // Assert
        assert!(text.starts_with("**fiat** `leaf`"), "got: {text}");
        assert!(text.contains("accepted as is"));
        assert!(text.contains("until: P1"));
        assert!(text.contains("promote: bind"));
    }

    #[test]
    fn rename_validation_guards_identity_grammar_and_collisions() {
        // Arrange
        let (_temp, project) = scenario();

        // Act & Assert
        assert!(validate_rename(&project, "leaf", "sheet").is_ok());
        assert!(validate_rename(&project, "leaf", "leaf").is_ok());
        assert!(
            validate_rename(&project, "leaf", "root")
                .expect_err("collision")
                .contains("already defined")
        );
        assert!(
            validate_rename(&project, "leaf", "1bad")
                .expect_err("bad start")
                .contains("not a valid id")
        );
        assert!(
            validate_rename(&project, "leaf", "fiat")
                .expect_err("keyword")
                .contains("not a valid id")
        );
        assert!(
            validate_rename(&project, "ghost", "sheet")
                .expect_err("dangling")
                .contains("no definition")
        );
        assert!(
            validate_rename(&project, "ns::leaf", "sheet")
                .expect_err("dangling in a namespace")
                .contains("no definition")
        );
        assert!(
            validate_rename(&project, "leaf", "ns::leaf")
                .expect_err("another namespace")
                .contains("does not move a block between namespaces")
        );
    }

    #[test]
    fn a_duplicated_id_blocks_rename_and_lists_both_definitions() {
        // Arrange: `leaf` defined twice — a broken project that still loads.
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
        std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
        std::fs::write(
            temp.path().join("argument/a.inka"),
            "fiat leaf {\n  ```\n  first\n  ```\n}\n",
        )
        .expect("a.inka");
        std::fs::write(
            temp.path().join("argument/b.inka"),
            "fiat leaf {\n  ```\n  second\n  ```\n}\n",
        )
        .expect("b.inka");
        let project = load_project(temp.path())
            .result
            .expect("duplicates still load");

        // Act & Assert
        assert_eq!(definitions(&project, "leaf").len(), 2);
        assert!(
            validate_rename(&project, "leaf", "sheet")
                .expect_err("ambiguous")
                .contains("defined more than once")
        );
    }

    #[test]
    fn rename_spans_cover_the_definition_and_every_reference() {
        // Arrange
        let (_temp, project) = scenario();

        // Act
        let spans = rename_spans(&project, "leaf");

        // Assert: two references plus the definition.
        assert_eq!(spans.len(), 3);
    }

    #[test]
    fn a_rename_keeps_the_prefix_a_reference_is_written_with() {
        // Arrange: a root block named from a namespace as `::shared`.
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(temp.path().join("argument/power")).expect("argument dir");
        std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
        std::fs::write(
            temp.path().join("argument/a.inka"),
            "objective root {\n  ```\n  goal\n  ```\n  supporters: power::bus\n}\n\nfiat shared {\n  ```\n  s\n  ```\n}\n",
        )
        .expect("a.inka");
        let bus = "structure bus {\n  ```\n  bus\n  ```\n  supporters: ::shared\n}\n";
        std::fs::write(temp.path().join("argument/power/bus.inka"), bus).expect("bus.inka");
        let project = load_project(temp.path()).result.expect("the project loads");

        // Act
        let spans = rename_spans(&project, "shared");

        // Assert: the reference's edit covers `shared` and not `::`.
        let at = bus.find("::shared").expect("written") + 2;
        let edited: Vec<(usize, usize)> = spans
            .iter()
            .filter(|span| span.end - span.start == "shared".len())
            .map(|span| (span.start, span.end))
            .collect();
        assert!(edited.contains(&(at, at + "shared".len())), "{edited:?}");
    }
}
