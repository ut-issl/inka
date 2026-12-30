//! Abstract syntax tree for the Inka DSL.
//!
//! Each discharge mode has its own block type, and [`Block`] provides the
//! common enum over them. This makes invalid combinations, such as a fiat with
//! supporters or a structure with a source, unrepresentable in the AST.
//!
//! The AST preserves the parsed source structure only. Operations such as
//! interpolation, hashing, and evidence matching are handled by later passes.
//! Source locations used for diagnostics are represented with [`Spanned`].
//!
//! Comments are part of the tree: each one sits on the element it is attached
//! to — a block, one of its properties, or one entry of a `supporters:` or
//! `defeaters:` list — as a [`Comment`].
//!
//! Beside the blocks stand the *items* — terms, figures and tables — which a
//! description refers to with `{@id}`. An [`Item`] is not a [`Block`]: it is
//! no node of the argument, so nothing that walks the blocks meets one.
//!
//! Block types are generic over their description type `D`, which encodes the
//! processing stage: [`Description`] (the default) holds the raw fence text
//! straight from the parser, and interpolation rebuilds the block around a
//! rendered description type that no longer carries the raw text. A pass that
//! must only see interpolated text takes the rendered form, so handing it
//! pre-interpolation text is a type error rather than a convention.

use crate::source::{Span, Spanned};

/// A block in one of the four discharge modes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block<D = Description> {
    Objective(ObjectiveBlock<D>),
    Structure(StructureBlock<D>),
    Bind(BindBlock<D>),
    Fiat(FiatBlock<D>),
}

impl<D> Block<D> {
    /// Returns the fields shared by all block types.
    #[must_use]
    pub fn common(&self) -> &BlockCommon<D> {
        match self {
            Block::Objective(b) => &b.common,
            Block::Structure(b) => &b.common,
            Block::Bind(b) => &b.common,
            Block::Fiat(b) => &b.common,
        }
    }

    /// Returns the entries of the block's `supporters:` list.
    ///
    /// Bind and fiat blocks take no supporters by construction, so they yield
    /// an empty slice rather than an `Option`.
    #[must_use]
    pub fn supporters(&self) -> &[ListEntry] {
        match self {
            Block::Objective(b) => &b.supporters,
            Block::Structure(b) => &b.supporters,
            Block::Bind(_) | Block::Fiat(_) => &[],
        }
    }

    /// Returns the entries of the block's `defeaters:` list, which a block of
    /// any mode may carry; empty when the block has none.
    #[must_use]
    pub fn defeaters(&self) -> &[ListEntry] {
        self.common()
            .defeaters
            .as_ref()
            .map_or(&[], |defeaters| &defeaters.entries)
    }

    /// Puts the block in `namespace` (`power::eps`, or empty at the root):
    /// its id becomes the full name, and so does every reference it lists.
    ///
    /// A reference without `::` names a block of the same namespace. One with
    /// `::` is already the full name from the root, and a leading `::` (`::x`)
    /// names a block at the root. Spans are left as they are, so a finding
    /// still points at the text as written.
    pub fn qualify(&mut self, namespace: &str) {
        let full = |name: &str| qualified(namespace, name);
        let (common, supporters): (&mut BlockCommon<D>, &mut [ListEntry]) = match self {
            Block::Objective(b) => (&mut b.common, &mut b.supporters),
            Block::Structure(b) => (&mut b.common, &mut b.supporters),
            Block::Bind(b) => (&mut b.common, &mut []),
            Block::Fiat(b) => (&mut b.common, &mut []),
        };
        if !namespace.is_empty() {
            common.id.value = format!("{namespace}::{}", common.id.value);
        }
        let defeaters = common
            .defeaters
            .as_mut()
            .map_or(&mut [][..], |defeaters| &mut defeaters.entries[..]);
        for entry in supporters.iter_mut().chain(defeaters.iter_mut()) {
            entry.id.value = full(&entry.id.value);
        }
    }

    /// Returns every entry the block lists: its supporters, then its
    /// defeaters. This is every place a block names another.
    pub fn references(&self) -> impl Iterator<Item = &ListEntry> {
        self.supporters().iter().chain(self.defeaters())
    }

    /// Returns the block's `until:` annotation, whichever mode carries it.
    ///
    /// Promotion targets differ by mode, so they stay on the mode-specific
    /// types; this is the part every mode shares.
    #[must_use]
    pub fn deadline(&self) -> Option<&Deadline> {
        match self {
            Block::Objective(b) => b.deadline.as_ref().map(|d| &d.deadline),
            Block::Structure(b) => b.deadline.as_ref(),
            Block::Bind(b) => b.deadline.as_ref(),
            Block::Fiat(b) => b.deadline.as_ref().map(|d| &d.deadline),
        }
    }

    /// Rebuilds the block around a new description, moving every other field.
    ///
    /// This is the only way a block changes description stage, so a stage
    /// transition always replaces the previous description instead of
    /// carrying both.
    #[must_use]
    pub fn with_description<D2>(self, description: D2) -> Block<D2> {
        match self {
            Block::Objective(b) => Block::Objective(ObjectiveBlock {
                common: b.common.with_description(description),
                deadline: b.deadline,
                supporters: b.supporters,
                supporters_comment: b.supporters_comment,
            }),
            Block::Structure(b) => Block::Structure(StructureBlock {
                common: b.common.with_description(description),
                deadline: b.deadline,
                supporters: b.supporters,
                supporters_comment: b.supporters_comment,
            }),
            Block::Bind(b) => Block::Bind(BindBlock {
                common: b.common.with_description(description),
                deadline: b.deadline,
                source: b.source,
                source_comment: b.source_comment,
            }),
            Block::Fiat(b) => Block::Fiat(FiatBlock {
                common: b.common.with_description(description),
                deadline: b.deadline,
            }),
        }
    }
}

/// The full name of `name`, a reference written in `namespace` (`power::eps`,
/// or empty at the root).
///
/// A reference without `::` names a block of the same namespace. One with
/// `::` is already the full name from the root, and a leading `::` (`::x`)
/// names a block at the root.
#[must_use]
pub fn qualified(namespace: &str, name: &str) -> String {
    if let Some(root) = name.strip_prefix("::") {
        root.to_owned()
    } else if name.contains("::") || namespace.is_empty() {
        name.to_owned()
    } else {
        format!("{namespace}::{name}")
    }
}

/// The namespace a full name lies in: what stands before its last `::`, or
/// empty for a name at the root.
#[must_use]
pub fn namespace_of(full_name: &str) -> &str {
    full_name
        .rsplit_once("::")
        .map_or("", |(namespace, _)| namespace)
}

/// Fields shared by every block, including its header, description, and span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCommon<D = Description> {
    pub id: Spanned<String>,
    /// Tags without the leading `#`.
    ///
    /// Tags use a free-form vocabulary and are excluded from hashing.
    pub tags: Vec<Spanned<String>>,
    pub description: D,
    /// The comment attached to the block itself.
    pub comment: Option<Comment>,
    /// The block's `defeaters:` property, when it has one.
    pub defeaters: Option<Defeaters>,
    /// Span covering the entire block, from the mode keyword through the
    /// closing brace.
    pub span: Span,
}

impl<D> BlockCommon<D> {
    /// Moves every field except the description, which is replaced.
    #[must_use]
    pub fn with_description<D2>(self, description: D2) -> BlockCommon<D2> {
        BlockCommon {
            id: self.id,
            tags: self.tags,
            description,
            comment: self.comment,
            defeaters: self.defeaters,
            span: self.span,
        }
    }
}

/// A fenced description containing the node's contract text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    /// Fence contents before interpolation or normalization.
    pub raw: String,
    /// Optional fence info string, such as `md` in a Markdown code fence.
    ///
    /// The value is preserved for future use but currently has no semantics.
    pub info: Option<String>,
    /// Number of backticks in the opening fence, which the formatter keeps.
    pub fence_length: usize,
    /// Span of the content inside the fence.
    ///
    /// Interpolation errors such as invalid `{$var}` references are located
    /// relative to the start of this span.
    pub span: Span,
}

/// A comment attached to one element of the argument.
///
/// It holds the comment's source lines in order, each with the `//`, one
/// following space, and trailing whitespace removed, and NFC-normalized.
/// Several comments on one element merge into one, line by line. Leading and
/// trailing empty lines are dropped, so a comment always has text: an element
/// whose comment lines are all empty carries no comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    lines: Vec<Spanned<String>>,
}

impl Comment {
    /// Builds a comment from its source lines, or `None` when every line is
    /// empty.
    #[must_use]
    pub fn from_lines(mut lines: Vec<Spanned<String>>) -> Option<Self> {
        let first = lines.iter().position(|line| !line.value.is_empty())?;
        let last = lines.iter().rposition(|line| !line.value.is_empty())?;
        lines.truncate(last + 1);
        lines.drain(..first);
        Some(Self { lines })
    }

    /// The comment's lines, in source order.
    #[must_use]
    pub fn lines(&self) -> &[Spanned<String>] {
        &self.lines
    }

    /// The comment's text: its lines joined with `\n`.
    #[must_use]
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|line| line.value.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// One entry of a `supporters:` or `defeaters:` list: the referenced block
/// and the comment attached to the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListEntry {
    /// The reference, namespace-qualified exactly as written.
    pub id: Spanned<String>,
    pub comment: Option<Comment>,
}

/// A `defeaters:` property: the nodes that argue against the block.
///
/// The entries are ordinary blocks. That they are defeaters here is decided
/// by this list naming them, not by anything on the blocks themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defeaters {
    /// Span of the property name, which is where a finding about the property
    /// as a whole points.
    pub keyword: Span,
    pub entries: Vec<ListEntry>,
    /// The comment attached to the `defeaters:` property.
    pub comment: Option<Comment>,
}

/// A deadline annotation introduced by `until:`.
///
/// Where supported, `promote:` is only valid when `until:` is present. The AST
/// types encode that constraint directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deadline {
    /// Phase after which acceptances for this node no longer count.
    pub until: Spanned<String>,
    /// The comment attached to `until:`, which is where a deadline's
    /// rationale is written.
    pub comment: Option<Comment>,
}

/// A `promote:` property: the announced target mode and its comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promotion<T> {
    pub target: Spanned<T>,
    pub comment: Option<Comment>,
}

/// Deadline annotation for a fiat block, optionally including a target mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiatDeadline {
    pub deadline: Deadline,
    pub promote: Option<Promotion<FiatPromoteTarget>>,
}

/// Deadline annotation for the objective block.
///
/// An objective may only announce promotion to a structure block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectiveDeadline {
    pub deadline: Deadline,
    pub promote: Option<Promotion<ObjectivePromoteTarget>>,
}

/// Modes to which a fiat block may be promoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiatPromoteTarget {
    Structure,
    Bind,
}

/// Modes to which the objective block may be promoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectivePromoteTarget {
    Structure,
}

/// A reference to machine-verifiable evidence used by a bind block.
///
/// The supported schemes are part of the language syntax, so they are modeled
/// as a closed enum. Provider-specific behavior belongs to evaluation rather
/// than to the AST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceRef {
    /// A `veriq: "<module>.<name>"` reference.
    ///
    /// The dotted Python name is preserved verbatim.
    Veriq(String),
    /// A `test: "<test-id>"` reference, such as `test: "tests/hash_props.rs::roundtrip"`.
    Test(String),
}

/// The root block of an argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectiveBlock<D = Description> {
    pub common: BlockCommon<D>,
    pub deadline: Option<ObjectiveDeadline>,
    /// The entries of `supporters:`.
    pub supporters: Vec<ListEntry>,
    /// The comment attached to the `supporters:` property.
    pub supporters_comment: Option<Comment>,
}

/// A proposition discharged by decomposition into its supporters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureBlock<D = Description> {
    pub common: BlockCommon<D>,
    pub deadline: Option<Deadline>,
    /// The entries of `supporters:`.
    pub supporters: Vec<ListEntry>,
    /// The comment attached to the `supporters:` property.
    pub supporters_comment: Option<Comment>,
}

/// A proposition discharged by reference to machine-verifiable evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindBlock<D = Description> {
    pub common: BlockCommon<D>,
    pub deadline: Option<Deadline>,
    pub source: Spanned<SourceRef>,
    /// The comment attached to the `test:` / `veriq:` property.
    pub source_comment: Option<Comment>,
}

/// A proposition accepted without further argument.
///
/// A fiat block takes no supporters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiatBlock<D = Description> {
    pub common: BlockCommon<D>,
    pub deadline: Option<FiatDeadline>,
}

/// What an item is: a term, a figure or a table.
///
/// A figure is the only kind with a file, so the file lives on the variant:
/// a term with a `file:` is not representable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Term,
    Figure(FigureFile),
    Table,
}

impl ItemKind {
    /// The word the item's block opens with.
    #[must_use]
    pub const fn keyword(&self) -> &'static str {
        match self {
            Self::Term => "term",
            Self::Figure(_) => "figure",
            Self::Table => "table",
        }
    }
}

/// The `file:` property of a figure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FigureFile {
    /// The path of the image, relative to the project root, as written. The
    /// span is that of the quoted string.
    pub path: Spanned<String>,
    /// The comment attached to the `file:` property.
    pub comment: Option<Comment>,
}

/// A term, a figure or a table: something descriptions refer to with
/// `{@id}`.
///
/// An item is not a node. It shares the id space, the namespaces, the tags
/// and the comments of the blocks, and nothing else: it has no supporters,
/// no defeaters and no deadline.
///
/// Like a block, it is generic over the stage of its fenced body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item<D = Description> {
    pub kind: ItemKind,
    pub id: Spanned<String>,
    /// Tags without the leading `#`. They enter no hash and select nothing.
    pub tags: Vec<Spanned<String>>,
    /// The fenced body: Markdown for a term and a table, the caption for a
    /// figure.
    pub body: D,
    /// The display name, which a `{@id}` expands to, exactly as written
    /// between the quotes. The span is that of the quoted string.
    pub name: Spanned<String>,
    /// The comment attached to the `name:` property.
    pub name_comment: Option<Comment>,
    /// The comment attached to the item itself.
    pub comment: Option<Comment>,
    /// Span covering the entire item, from its keyword through the closing
    /// brace.
    pub span: Span,
}

impl<D> Item<D> {
    /// Puts the item in `namespace`: its id becomes the full name. The
    /// references of its body are in its text, and are resolved against the
    /// namespace when the body is interpolated.
    pub fn qualify(&mut self, namespace: &str) {
        if !namespace.is_empty() {
            self.id.value = format!("{namespace}::{}", self.id.value);
        }
    }

    /// Rebuilds the item around a new body, moving every other field.
    #[must_use]
    pub fn with_body<D2>(self, body: D2) -> Item<D2> {
        Item {
            kind: self.kind,
            id: self.id,
            tags: self.tags,
            body,
            name: self.name,
            name_comment: self.name_comment,
            comment: self.comment,
            span: self.span,
        }
    }
}
