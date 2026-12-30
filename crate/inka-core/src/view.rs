//! The read-only projection every output renders.
//!
//! `inka export`, the Markdown report, and the server all describe the same
//! argument, so none of them reads the [`Graph`] or the AST directly: they
//! read one [`ArgumentView`] built here, and each command is then a thin
//! formatter over it. Two outputs disagreeing about a node's text or its
//! position becomes impossible rather than merely unlikely.
//!
//! The view is a projection, not a second model. It carries no judgement, no
//! acceptance or evaluation state, and no command-specific ordering: those
//! belong to the passes and formatters on either side of it.
//!
//! Ordering is fixed here so no consumer has to re-derive it. Nodes follow the
//! graph's sorted block-ID order, each node's children follow the order its
//! block declares, and edges are enumerated parent by parent in node order,
//! a parent's supporters before its defeaters.
//! The same project therefore always projects to the same view, whatever the
//! file layout.
//!
//! Descriptions are post-interpolation by construction: the view is built from
//! [`RenderedDescription`] blocks, so no `{$var}` can reach a consumer. They
//! also arrive in the canonical form [`normalize::description`] defines, once,
//! rather than each formatter dedenting for itself — and that is the same form
//! hashing reads, so what a reviewer sees is what their acceptance is bound to.
//! Comments travel the same way: every comment attached to a block, a
//! property, or a list entry is on the node, as the text hashing reads.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ast::{
    Block, Comment, Deadline as AstDeadline, FiatPromoteTarget, Item, ItemKind as AstItemKind,
    ObjectivePromoteTarget, SourceRef,
};
use crate::graph::{EdgeKind, Graph, NodeId, Side};
use crate::hash::ImageHash;
use crate::interpolate::RenderedDescription;
use crate::normalize;
use crate::project::Project;
use crate::source::SourceMap;

/// The four ways a proposition is discharged.
///
/// Doubles as the promotion target of a deadline: `promote:` names the mode a
/// node is to become, and the modes it may name are a subset of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Objective,
    Structure,
    Bind,
    Fiat,
}

impl Mode {
    /// The mode's one spelling everywhere it is written down: the DSL
    /// keyword, the `<kind>` of a record target, and the JSON serialization.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Mode::Objective => "objective",
            Mode::Structure => "structure",
            Mode::Bind => "bind",
            Mode::Fiat => "fiat",
        }
    }
}

/// What an item is: a term, a figure or a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Term,
    Figure,
    Table,
}

impl ItemKind {
    /// The kind's one spelling: the word its block opens with, the field of
    /// the view hash, and the JSON serialization.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ItemKind::Term => "term",
            ItemKind::Figure => "figure",
            ItemKind::Table => "table",
        }
    }
}

/// The scheme of a bind block's evidence reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum EvidenceKind {
    Veriq,
    Test,
}

impl EvidenceKind {
    /// The property the reference is written with, without its colon.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            EvidenceKind::Veriq => "veriq",
            EvidenceKind::Test => "test",
        }
    }
}

/// A bind block's machine-verifiable evidence target.
///
/// The target is carried verbatim and stays opaque: matching a reference to an
/// actual result is evaluation's job, not the view's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub kind: EvidenceKind,
    pub target: String,
}

/// An `until:` annotation with its optional promotion target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct Deadline {
    /// Phase after which acceptances for this node no longer count.
    pub until: String,
    /// Mode the node announces it will be promoted to.
    pub promote: Option<Mode>,
}

/// A block property a comment can be attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Property {
    Supporters,
    Defeaters,
    Test,
    Veriq,
    Until,
    Promote,
}

impl Property {
    /// Every property, in the order the type declares them.
    pub const ALL: [Property; 6] = [
        Property::Supporters,
        Property::Defeaters,
        Property::Test,
        Property::Veriq,
        Property::Until,
        Property::Promote,
    ];

    /// The property's name as the DSL spells it, without its colon, which is
    /// also the anchor name the hash reads.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Property::Supporters => "supporters",
            Property::Defeaters => "defeaters",
            Property::Test => "test",
            Property::Veriq => "veriq",
            Property::Until => "until",
            Property::Promote => "promote",
        }
    }
}

/// Every comment attached to one node, by anchor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NodeComments {
    /// The comment on the block itself.
    pub block: Option<String>,
    /// Comments on the block's properties.
    pub properties: BTreeMap<Property, String>,
    /// Comments on the block's child entries, keyed by child id.
    pub children: BTreeMap<String, String>,
}

/// One block, projected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewNode {
    pub id: String,
    pub mode: Mode,
    /// The namespace the node belongs to: the directories of its argument
    /// file under `argument/`, joined by `::` (`power::eps`), or empty for a
    /// node at the root. The id is already qualified with it.
    pub namespace: String,
    /// The argument file the block was parsed from, relative to `argument/`
    /// and written with `/` (`power/eps/wheels.inka`).
    pub file: String,
    /// Contract text with every `{$var}` already replaced.
    pub description: String,
    /// Tags without their leading `#`, in declaration order.
    pub tags: Vec<String>,
    /// Present on bind blocks only, which are the blocks that carry evidence.
    pub evidence: Option<Evidence>,
    pub deadline: Option<Deadline>,
    /// The block's supporters, in the order it declares them.
    pub children: Vec<String>,
    /// The block's defeaters, in the order it declares them.
    pub defeaters: Vec<ListedDefeater>,
    /// The side the block is on, as [`Graph::side`] answers it: `None` when
    /// no objective reaches the block. A checked argument has no block on
    /// both sides.
    pub side: Option<Side>,
    pub comments: NodeComments,
    /// The full id of the item each `{@id}` of the description names, one
    /// for each reference in the order they are written: an item referred
    /// to twice is here twice.
    pub references: Vec<String>,
}

/// One term, figure or table, projected. It is no node: it is in
/// [`ArgumentView::items`], and a node reaches it through
/// [`ViewNode::references`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewItem {
    pub id: String,
    pub kind: ItemKind,
    /// The display name, NFC-normalized: what a `{@id}` expands to.
    pub name: String,
    /// The body with every `{$var}` and `{@id}` already replaced, in the
    /// canonical form of a description.
    pub body: String,
    /// The comment on the item itself.
    pub comment: Option<String>,
    /// Tags without their leading `#`, in declaration order. They enter no
    /// hash.
    pub tags: Vec<String>,
    /// Present on a figure: its image.
    pub figure: Option<ViewFigure>,
    /// The full id of the item each `{@id}` of the body names, in the order
    /// they are written.
    pub references: Vec<String>,
}

/// The image of a figure: where it is, what it is, and its digest. The
/// bytes are not here: a front end reads the file by its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewFigure {
    /// The path of the file from the project root, with `/` and without `.`
    /// or `..`.
    pub path: String,
    /// The media type the image is served under, such as `image/png`.
    pub media_type: String,
    /// The SHA-256 of the bytes of the file, which the view hash of a node
    /// that reaches the figure holds.
    pub digest: ImageHash,
}

/// One entry of a block's `defeaters:` list: the block it names and the
/// comment on the entry.
///
/// The comment is here rather than in [`NodeComments`], which holds the
/// comments of the supporter entries keyed by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListedDefeater {
    pub id: String,
    pub comment: Option<String>,
}

/// An edge from a block to one it lists, named by block id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewEdge {
    pub parent: String,
    pub child: String,
    /// The list of `parent` that names `child`: `supporters:` or
    /// `defeaters:`.
    pub kind: EdgeKind,
}

/// One argument, as every output sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArgumentView {
    /// Every node, in sorted block-ID order.
    pub nodes: Vec<ViewNode>,
    /// Every edge, enumerated parent by parent in node order and, within a
    /// parent, its supporters and then its defeaters, each in the order the
    /// block declares them.
    ///
    /// A node's `children` are its supporters only and its `defeaters` the
    /// other list; the edges are the two together.
    pub edges: Vec<ViewEdge>,
    /// The objectives the argument hangs from: objective blocks nothing
    /// references, in sorted block-ID order.
    ///
    /// An objective some other block names is not a root — it is a node inside
    /// a larger argument — so this is the set a reader starts from.
    pub roots: Vec<String>,
    /// Where each block starts in its argument file, by id: the order the
    /// file declares its blocks in, which the review queue can be listed by
    /// (`queue::QueueOrder::ByFile`). No other output depends on it, and it
    /// is not part of the serialized view.
    #[serde(skip_serializing)]
    pub declared_at: BTreeMap<String, usize>,
    /// Every term, figure and table, in sorted id order. Empty for a view
    /// projected from a graph alone ([`ArgumentView::build`]).
    pub items: Vec<ViewItem>,
}

impl ArgumentView {
    /// Projects the graph of a loaded project.
    #[must_use]
    pub fn of_project(project: &Project, graph: &Graph<'_>) -> Self {
        let mut items: Vec<ViewItem> = project
            .items
            .iter()
            .map(|item| project_item(project, item))
            .collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));
        Self {
            items,
            ..Self::build(graph, &project.source_map)
        }
    }

    /// Projects a built graph.
    ///
    /// `source_map` resolves each block's file, which is where a node's
    /// namespace comes from until namespace resolution lands.
    #[must_use]
    pub fn build(graph: &Graph<'_>, source_map: &SourceMap) -> Self {
        let nodes: Vec<ViewNode> = graph
            .nodes()
            .map(|node| project_node(graph, source_map, node))
            .collect();

        let edges = graph
            .nodes()
            .flat_map(|node| {
                graph.edges(node).into_iter().map(move |edge| ViewEdge {
                    parent: graph.id(node).to_owned(),
                    child: graph.id(edge.target).to_owned(),
                    kind: edge.kind,
                })
            })
            .collect();

        let roots = graph
            .objectives()
            .into_iter()
            .filter(|&objective| graph.parents(objective).is_empty())
            .map(|objective| graph.id(objective).to_owned())
            .collect();

        let declared_at = graph
            .nodes()
            .map(|node| {
                let common = graph.block(node).common();
                (common.id.value.clone(), common.span.start)
            })
            .collect();

        Self {
            nodes,
            edges,
            roots,
            declared_at,
            items: Vec::new(),
        }
    }

    /// The item with this id, or `None` when the argument has no such item.
    #[must_use]
    pub fn item(&self, id: &str) -> Option<&ViewItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Every item a text with these `references` reaches, once each, in the
    /// order of the walk that numbers them ([`crate::items::walk`]): the
    /// position of an item in the answer is its number in the table the
    /// view hash writes. `references` are those of a node
    /// ([`ViewNode::references`]) or of an item ([`ViewItem::references`]).
    #[must_use]
    pub fn reached<'a>(&'a self, references: &'a [String]) -> Vec<&'a ViewItem> {
        if references.is_empty() {
            return Vec::new();
        }
        // The items by id, made once for the walk: it asks for an item at
        // every reference it follows. The first item of an id is the one
        // [`ArgumentView::item`] answers.
        let by_id: std::collections::HashMap<&str, &ViewItem> = (self.items.iter().rev())
            .map(|item| (item.id.as_str(), item))
            .collect();
        crate::items::walk(references, |id| {
            by_id
                .get(id)
                .map(|item| (*item, item.references.as_slice()))
        })
    }

    /// The node with this id, or `None` when the argument has no such block.
    #[must_use]
    pub fn node(&self, id: &str) -> Option<&ViewNode> {
        self.nodes.iter().find(|node| node.id == id)
    }
}

fn project_node(graph: &Graph<'_>, source_map: &SourceMap, node: NodeId) -> ViewNode {
    let block = graph.block(node);
    let common = block.common();
    ViewNode {
        id: common.id.value.clone(),
        mode: mode_of(block),
        namespace: namespace_of(&common.id.value),
        file: file_of(source_map, block, &common.id.value),
        description: normalize::description(common.description.rendered()),
        tags: common.tags.iter().map(|tag| tag.value.clone()).collect(),
        evidence: evidence_of(block),
        deadline: deadline_of(block),
        children: block
            .supporters()
            .iter()
            .map(|child| child.id.value.clone())
            .collect(),
        defeaters: block
            .defeaters()
            .iter()
            .map(|entry| ListedDefeater {
                id: entry.id.value.clone(),
                comment: entry.comment.as_ref().map(Comment::text),
            })
            .collect(),
        side: graph.side(node),
        comments: comments_of(block),
        references: common.description.references().to_vec(),
    }
}

fn project_item(project: &Project, item: &Item<RenderedDescription>) -> ViewItem {
    use unicode_normalization::UnicodeNormalization as _;
    let (kind, figure) = match &item.kind {
        AstItemKind::Term => (ItemKind::Term, None),
        AstItemKind::Table => (ItemKind::Table, None),
        AstItemKind::Figure(file) => (
            ItemKind::Figure,
            // A loaded project has the image of every figure.
            project.images.get(&item.id.value).map(|image| ViewFigure {
                path: crate::items::project_path(&file.path.value),
                media_type: image.kind.media_type().to_owned(),
                digest: ImageHash::from_bytes(image.digest()),
            }),
        ),
    };
    ViewItem {
        id: item.id.value.clone(),
        kind,
        name: item.name.value.nfc().collect(),
        body: normalize::description(item.body.rendered()),
        comment: item.comment.as_ref().map(Comment::text),
        tags: item.tags.iter().map(|tag| tag.value.clone()).collect(),
        figure,
        references: item.body.references().to_vec(),
    }
}

/// Collects the text of every comment attached to the block, by anchor.
fn comments_of(block: &Block<RenderedDescription>) -> NodeComments {
    let mut properties = BTreeMap::new();
    let mut put = |property, comment: Option<&Comment>| {
        if let Some(comment) = comment {
            properties.insert(property, comment.text());
        }
    };
    if let Some(deadline) = block.deadline() {
        put(Property::Until, deadline.comment.as_ref());
    }
    if let Some(defeaters) = &block.common().defeaters {
        put(Property::Defeaters, defeaters.comment.as_ref());
    }
    match block {
        Block::Objective(objective) => {
            put(Property::Supporters, objective.supporters_comment.as_ref());
            let promote = objective.deadline.as_ref().and_then(|d| d.promote.as_ref());
            put(Property::Promote, promote.and_then(|p| p.comment.as_ref()));
        }
        Block::Structure(structure) => {
            put(Property::Supporters, structure.supporters_comment.as_ref());
        }
        Block::Bind(bind) => {
            let property = match bind.source.value {
                SourceRef::Test(_) => Property::Test,
                SourceRef::Veriq(_) => Property::Veriq,
            };
            put(property, bind.source_comment.as_ref());
        }
        Block::Fiat(fiat) => {
            let promote = fiat.deadline.as_ref().and_then(|d| d.promote.as_ref());
            put(Property::Promote, promote.and_then(|p| p.comment.as_ref()));
        }
    }
    NodeComments {
        block: block.common().comment.as_ref().map(Comment::text),
        properties,
        children: block
            .supporters()
            .iter()
            .filter_map(|child| {
                let comment = child.comment.as_ref()?;
                Some((child.id.value.clone(), comment.text()))
            })
            .collect(),
    }
}

fn mode_of(block: &Block<RenderedDescription>) -> Mode {
    match block {
        Block::Objective(_) => Mode::Objective,
        Block::Structure(_) => Mode::Structure,
        Block::Bind(_) => Mode::Bind,
        Block::Fiat(_) => Mode::Fiat,
    }
}

/// The namespace of a node: the part of its qualified id before the last
/// `::`, or empty at the root.
fn namespace_of(id: &str) -> String {
    id.rsplit_once("::")
        .map_or_else(String::new, |(namespace, _)| namespace.to_owned())
}

/// The argument file of a block, relative to `argument/`: the file name
/// under the directories its namespace names. Lossy conversions keep an odd
/// path (not valid UTF-8) from costing the whole projection.
fn file_of(source_map: &SourceMap, block: &Block<RenderedDescription>, id: &str) -> String {
    let depth = id.matches("::").count();
    let Some(file) = source_map.file(block.common().span.file_id) else {
        return String::new();
    };
    let components: Vec<String> = file
        .path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    components[components.len().saturating_sub(depth + 1)..].join("/")
}

fn evidence_of(block: &Block<RenderedDescription>) -> Option<Evidence> {
    let Block::Bind(bind) = block else {
        return None;
    };
    Some(match &bind.source.value {
        SourceRef::Veriq(target) => Evidence {
            kind: EvidenceKind::Veriq,
            target: target.clone(),
        },
        SourceRef::Test(target) => Evidence {
            kind: EvidenceKind::Test,
            target: target.clone(),
        },
    })
}

/// Flattens the per-mode deadline types into the one shape a consumer reads.
///
/// The AST keeps them apart so an illegal promotion target cannot be built; by
/// this point the parser has already enforced that, and what a renderer needs
/// is the phase and the announced mode. Their comments travel separately, in
/// [`NodeComments`].
fn deadline_of(block: &Block<RenderedDescription>) -> Option<Deadline> {
    match block {
        Block::Objective(objective) => objective.deadline.as_ref().map(|annotation| {
            deadline(
                &annotation.deadline,
                annotation
                    .promote
                    .as_ref()
                    .map(|promote| match promote.target.value {
                        ObjectivePromoteTarget::Structure => Mode::Structure,
                    }),
            )
        }),
        Block::Structure(structure) => structure
            .deadline
            .as_ref()
            .map(|annotation| deadline(annotation, None)),
        Block::Bind(bind) => bind
            .deadline
            .as_ref()
            .map(|annotation| deadline(annotation, None)),
        Block::Fiat(fiat) => fiat.deadline.as_ref().map(|annotation| {
            deadline(
                &annotation.deadline,
                annotation
                    .promote
                    .as_ref()
                    .map(|promote| match promote.target.value {
                        FiatPromoteTarget::Structure => Mode::Structure,
                        FiatPromoteTarget::Bind => Mode::Bind,
                    }),
            )
        }),
    }
}

fn deadline(annotation: &AstDeadline, promote: Option<Mode>) -> Deadline {
    Deadline {
        until: annotation.until.value.clone(),
        promote,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

    use crate::interpolate::interpolate;
    use crate::lexer::Lexer;
    use crate::parser::parse;

    /// Projects one synthetic argument file, running the same pipeline the
    /// project loader does. `values` resolves any `{$var}` in it.
    fn view_of(file: &str, source: &str, values: &HashMap<String, String>) -> ArgumentView {
        let mut source_map = SourceMap::new();
        let file_id = source_map.add_file(file.into(), source.to_owned());
        let tokens = Lexer::new(file_id, source)
            .lex()
            .expect("test source should lex");
        let parsed = parse(file_id, &tokens);
        assert!(
            parsed.errors.is_empty(),
            "test source should parse cleanly: {:?}",
            parsed.errors
        );
        let blocks: Vec<Block<RenderedDescription>> = parsed
            .blocks
            .into_iter()
            .map(|block| {
                let rendered = interpolate(&block.common().description, values)
                    .expect("test source should interpolate");
                block.with_description(rendered)
            })
            .collect();
        let graph = Graph::build(&blocks).expect("test source should build a graph");
        ArgumentView::build(&graph, &source_map)
    }

    fn view(source: &str) -> ArgumentView {
        view_of("safety.inka", source, &HashMap::new())
    }

    const TREE: &str = "\
objective z_root #top #reviewed {
  ```
  the root claim
  ```
  supporters: b_branch, a_leaf
}
structure b_branch {
  ```
  a branch
  ```
  supporters: a_leaf
}
fiat a_leaf {
  ```
  taken as given
  ```
  // measured once the vehicle exists
  until: FM
  promote: bind
}
";

    #[test]
    fn projects_nodes_in_sorted_block_id_order() {
        // Arrange & Act: declaration order differs from sorted order.
        let view = view(TREE);

        // Assert
        let ids: Vec<&str> = view.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["a_leaf", "b_branch", "z_root"]);
    }

    #[test]
    fn enumerates_edges_parent_by_parent_in_declaration_order() {
        let view = view(TREE);

        let edges: Vec<(&str, &str)> = view
            .edges
            .iter()
            .map(|edge| (edge.parent.as_str(), edge.child.as_str()))
            .collect();
        assert_eq!(
            edges,
            [
                ("b_branch", "a_leaf"),
                // z_root declares b_branch before a_leaf, and keeps that order.
                ("z_root", "b_branch"),
                ("z_root", "a_leaf"),
            ]
        );
    }

    #[test]
    fn projects_each_block_once_however_many_parents_it_has() {
        // Arrange & Act: a_leaf is a child of both z_root and b_branch.
        let view = view(TREE);

        // Assert
        assert_eq!(
            view.nodes.iter().filter(|node| node.id == "a_leaf").count(),
            1
        );
        assert_eq!(view.nodes.len(), 3);
    }

    #[test]
    fn carries_the_mode_of_every_block() {
        let view = view(TREE);

        assert_eq!(
            view.node("z_root").map(|node| node.mode),
            Some(Mode::Objective)
        );
        assert_eq!(
            view.node("b_branch").map(|node| node.mode),
            Some(Mode::Structure)
        );
        assert_eq!(view.node("a_leaf").map(|node| node.mode), Some(Mode::Fiat));
    }

    #[test]
    fn a_node_at_the_root_has_no_namespace_and_names_its_file() {
        let view = view_of("argument/pointing.inka", TREE, &HashMap::new());

        assert!(view.nodes.iter().all(|node| node.namespace.is_empty()));
        assert!(view.nodes.iter().all(|node| node.file == "pointing.inka"));
    }

    #[test]
    fn a_namespaced_node_names_its_namespace_and_its_file_under_argument() {
        // Arrange: the loader qualifies ids with their namespace.
        let mut source_map = SourceMap::new();
        let source = "fiat leaf {\n```\nleaf\n```\n}\n";
        let file_id = source_map.add_file(
            "project/argument/power/eps/wheels.inka".into(),
            source.to_owned(),
        );
        let tokens = Lexer::new(file_id, source).lex().expect("the source lexes");
        let blocks: Vec<Block<RenderedDescription>> = parse(file_id, &tokens)
            .blocks
            .into_iter()
            .map(|mut block| {
                block.qualify("power::eps");
                let rendered = interpolate(&block.common().description, &HashMap::new())
                    .expect("the source interpolates");
                block.with_description(rendered)
            })
            .collect();
        let graph = Graph::build(&blocks).expect("the graph builds");

        // Act
        let view = ArgumentView::build(&graph, &source_map);

        // Assert
        let node = view
            .node("power::eps::leaf")
            .expect("the node is qualified");
        assert_eq!(node.namespace, "power::eps");
        assert_eq!(node.file, "power/eps/wheels.inka");
    }

    #[test]
    fn carries_tags_without_their_leading_hash() {
        let view = view(TREE);

        assert_eq!(
            view.node("z_root").map(|node| node.tags.as_slice()),
            Some(["top".to_owned(), "reviewed".to_owned()].as_slice())
        );
        assert!(view.node("a_leaf").is_some_and(|node| node.tags.is_empty()));
    }

    #[test]
    fn projects_descriptions_after_interpolation() {
        // Arrange
        let values = HashMap::from([("limit".to_owned(), "2 orbits".to_owned())]);
        let source = "\
objective root {
  ```
  detumbling completes within {$limit}
  ```
  supporters: leaf
}
fiat leaf {
  ```
  taken as given
  ```
}
";

        // Act
        let view = view_of("objective.inka", source, &values);

        // Assert: no `{$var}` reaches a consumer.
        assert_eq!(
            view.node("root").map(|node| node.description.as_str()),
            Some("detumbling completes within 2 orbits")
        );
    }

    #[test]
    fn carries_the_evidence_target_of_a_bind_verbatim() {
        let view = view(
            "\
objective root {
  ```
  the claim
  ```
  supporters: verified, asserted
}
bind verified {
  ```
  checked by a solver
  ```
  veriq: \"aocs.verify_detumble\"
}
fiat asserted {
  ```
  taken as given
  ```
}
",
        );

        assert_eq!(
            view.node("verified").and_then(|node| node.evidence.clone()),
            Some(Evidence {
                kind: EvidenceKind::Veriq,
                target: "aocs.verify_detumble".to_owned(),
            })
        );
        // Only a bind block discharges against evidence.
        assert_eq!(
            view.node("asserted").and_then(|node| node.evidence.clone()),
            None
        );
    }

    #[test]
    fn distinguishes_the_two_evidence_schemes() {
        let view = view(
            "\
objective root {
  ```
  the claim
  ```
  supporters: tested
}
bind tested {
  ```
  checked in CI
  ```
  test: \"tests/hash_props.rs\"
}
",
        );

        assert_eq!(
            view.node("tested").and_then(|node| node.evidence.clone()),
            Some(Evidence {
                kind: EvidenceKind::Test,
                target: "tests/hash_props.rs".to_owned(),
            })
        );
    }

    #[test]
    fn flattens_a_deadline_into_phase_and_promotion() {
        let view = view(TREE);

        assert_eq!(
            view.node("a_leaf").and_then(|node| node.deadline.clone()),
            Some(Deadline {
                until: "FM".to_owned(),
                promote: Some(Mode::Bind),
            })
        );
        assert_eq!(
            view.node("z_root").and_then(|node| node.deadline.clone()),
            None
        );
    }

    #[test]
    fn carries_every_attached_comment_by_anchor() {
        let view = view(
            "\
// on the root
objective root {
  ```
  the root claim
  ```
  supporters:
    // why a
    a,
    b
  // provisional wording
  until: M3
  // once the branches settle
  promote: structure
}
bind a {
  ```
  checked in CI
  ```
  veriq: \"m.f\" // the shipped check
}
fiat b {
  ```
  taken as given
  ```
}
",
        );

        let root = view.node("root").expect("root is projected");
        assert_eq!(root.comments.block.as_deref(), Some("on the root"));
        assert_eq!(
            root.comments.properties,
            BTreeMap::from([
                (Property::Until, "provisional wording".to_owned()),
                (Property::Promote, "once the branches settle".to_owned()),
            ])
        );
        assert_eq!(
            root.comments.children,
            BTreeMap::from([("a".to_owned(), "why a".to_owned())])
        );
        let bind = view.node("a").expect("a is projected");
        assert_eq!(
            bind.comments.properties,
            BTreeMap::from([(Property::Veriq, "the shipped check".to_owned())])
        );
        assert_eq!(
            view.node("b").map(|node| &node.comments),
            Some(&NodeComments::default())
        );
    }

    #[test]
    fn reads_an_objectives_only_promotion_target() {
        let view = view(
            "\
objective root {
  ```
  provisional wording
  ```
  until: M3
  promote: structure
  supporters: leaf
}
fiat leaf {
  ```
  taken as given
  ```
}
",
        );

        assert_eq!(
            view.node("root").and_then(|node| node.deadline.clone()),
            Some(Deadline {
                until: "M3".to_owned(),
                promote: Some(Mode::Structure),
            })
        );
    }

    #[test]
    fn names_only_the_objectives_nothing_references_as_roots() {
        // Arrange & Act: `sub` is an objective, but the root objective claims it.
        let view = view(
            "\
objective root {
  ```
  the root claim
  ```
  supporters: sub
}
objective sub {
  ```
  a claim inside the argument
  ```
  supporters: leaf
}
fiat leaf {
  ```
  taken as given
  ```
}
",
        );

        // Assert
        assert_eq!(view.roots, ["root"]);
    }

    #[test]
    fn strips_the_fence_indent_so_a_multi_line_contract_reads_as_written() {
        // Arrange: a description indented inside its block, with a list whose
        // relative indent is contract content.
        let source = "\
objective root {
  ```
  In safe mode the satellite holds:

  - the sun angle within 30 deg
    - measured from the array normal
  ```
  supporters: leaf
}
fiat leaf {
  ```
  taken as given
  ```
}
";

        // Act
        let view = view_of("safety.inka", source, &HashMap::new());

        // Assert: the common indent is gone, the relative one is kept.
        assert_eq!(
            view.node("root").map(|node| node.description.as_str()),
            Some(
                "In safe mode the satellite holds:\n\n- the sun angle within 30 deg\n  - measured from the array normal"
            )
        );
    }

    #[test]
    fn has_no_node_for_an_id_the_argument_does_not_define() {
        assert!(view(TREE).node("absent").is_none());
    }
}
