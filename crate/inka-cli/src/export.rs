//! The `inka export` command: the argument as cytoscape.js `elements` JSON.
//!
//! This is inka's machine interface to the argument graph. The built-in viewer
//! is one consumer of it, not a privileged one: anything that can read JSON can
//! read the structure, so the UI is never the only way to see an argument.
//!
//! The shape lives here rather than in the shared view, because it is one
//! command's serialization and not part of the model. What the view fixes —
//! which nodes exist, their text, and every ordering — this module only
//! transcribes, so the output is deterministic for the same reason the view is.
//!
//! ```json
//! [
//!   { "data": { "id": "detumble_ok", "mode": "structure", "namespace": "safety",
//!               "description": "…", "tags": [], "root": false,
//!               "comments": { "block": "…", "until": "…" } } },
//!   { "data": { "id": "detumble_ok->mtq_authority_ok",
//!               "source": "detumble_ok", "target": "mtq_authority_ok",
//!               "comment": "…" } },
//!   { "data": { "id": "detumble_ok~>wheels_saturate",
//!               "source": "detumble_ok", "target": "wheels_saturate",
//!               "kind": "defeater" } }
//! ]
//! ```
//!
//! An edge is one entry of a `supporters:` or `defeaters:` list, from the
//! block that carries the list to the block the entry names. Its `kind` says
//! which list: it is `"defeater"` on an entry of `defeaters:`, and omitted on
//! an entry of `supporters:`, so an argument without defeaters exports as it
//! always did. Its `id` says so too: `parent->child` for a supporter and
//! `parent~>child` for a defeater, so the two entries of a block that names
//! one block in both lists are two elements.
//!
//! Comments follow their anchors: a node carries the comments on its block
//! (`block`) and on its properties (keyed by property name), and a supporter
//! edge carries the comment on its entry. Both are omitted when there is
//! none; a defeater edge carries the comment on its entry the same way. The
//! comment on the `supporters:` property is keyed `supporters`.
//!
//! Two properties consumers rely on: node elements come in the view's sorted
//! block-ID order, and edge elements come parent by parent in each parent's
//! declaration order. There is no `label` field — a node's label is its id, so
//! a renderer reads `id` and the two cannot drift apart.
//!
//! The terms, figures and tables of the argument come after the nodes and
//! their edges, so an argument without items exports as it always did:
//!
//! ```json
//!   { "data": { "id": "rw", "item": "term", "name": "reaction wheel",
//!               "body": "…", "tags": ["aocs"], "comment": "…" } },
//!   { "data": { "id": "aocs::layout", "item": "figure", "name": "Figure 1",
//!               "body": "…", "tags": [],
//!               "figure": { "file": "figures/layout.svg",
//!                           "media_type": "image/svg+xml", "digest": "sha256:…" } } },
//!   { "data": { "id": "wheels@>rw", "source": "wheels", "target": "rw",
//!               "kind": "reference" } }
//! ```
//!
//! An item is an element with `item` — `term`, `figure` or `table` — where a
//! node has `mode`: it is no node of the argument, and a consumer that draws
//! the graph leaves out the elements with `item` and the edges of kind
//! `reference`. Its `comment` is omitted when there is none, and `figure` is
//! there on a figure only. A reference is an edge of kind `reference` from
//! the node or the item whose text holds `{@id}` to the item it names, with
//! the id `source@>target`: one for each pair, however often the text names
//! the item. The item elements come in id order; the reference edges follow
//! them, those of the nodes in node order and then those of the items in id
//! order, each source's in the order its text first names them.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

use inka_core::graph::EdgeKind;
use inka_core::view::{
    ArgumentView, Deadline, Evidence, EvidenceKind, ItemKind, Mode, ViewEdge, ViewItem, ViewNode,
};
use serde::Serialize;

use crate::check::Outcome;
use crate::load::load_view;

/// One cytoscape element: a node or an edge, each wrapped in `data`.
///
/// Untagged, because cytoscape tells the two apart by the presence of
/// `source`/`target` rather than by a discriminator field.
#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Element<'v> {
    Node { data: NodeData<'v> },
    Edge { data: EdgeData<'v> },
    Item { data: ItemData<'v> },
    Reference { data: ReferenceData<'v> },
}

/// A term, a figure or a table: no node of the argument, and told from one
/// by `item` in the place of `mode`.
#[derive(Debug, Serialize)]
struct ItemData<'v> {
    id: &'v str,
    /// `term`, `figure` or `table`.
    item: ItemKind,
    /// The display name a reference reads as.
    name: &'v str,
    body: &'v str,
    tags: &'v [String],
    /// The comment on the item itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<&'v str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    figure: Option<FigureData<'v>>,
}

/// The image of a figure: its file from the project root, its media type
/// and the SHA-256 of its bytes.
#[derive(Debug, Serialize)]
struct FigureData<'v> {
    file: &'v str,
    media_type: &'v str,
    digest: String,
}

/// A reference from a node or an item to the item its text names.
#[derive(Debug, Serialize)]
struct ReferenceData<'v> {
    /// `source@>target`: no id of a block contains `@` or `>`, so it is the
    /// id of no other element.
    id: String,
    source: &'v str,
    target: &'v str,
    /// Always `reference`.
    kind: &'static str,
}

#[derive(Debug, Serialize)]
struct NodeData<'v> {
    id: &'v str,
    mode: Mode,
    namespace: &'v str,
    file: &'v str,
    description: &'v str,
    tags: &'v [String],
    /// True on an objective the argument hangs from.
    root: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<EvidenceData<'v>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deadline: Option<DeadlineData<'v>>,
    /// The comments on the block and its properties, keyed by `block` or the
    /// property name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    comments: BTreeMap<&'static str, &'v str>,
}

#[derive(Debug, Serialize)]
struct EvidenceData<'v> {
    kind: &'static str,
    target: &'v str,
}

#[derive(Debug, Serialize)]
struct DeadlineData<'v> {
    until: &'v str,
    #[serde(skip_serializing_if = "Option::is_none")]
    promote: Option<Mode>,
}

#[derive(Debug, Serialize)]
struct EdgeData<'v> {
    /// `parent->child` for an entry of `supporters:` and `parent~>child` for
    /// one of `defeaters:`. A list names a block at most once, so an id is
    /// unique within its kind; and no block id contains `>` or `~`, so an id
    /// of one kind is never an id of the other. A block may name one block
    /// in both lists and still be exported: it is on both sides only when an
    /// objective reaches it.
    id: String,
    source: &'v str,
    target: &'v str,
    /// `defeater` on an entry of `defeaters:`; absent on a supporter.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<EdgeKind>,
    /// The comment on the parent's entry for this child, in the list the
    /// edge comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<&'v str>,
}

/// Serializes a view as cytoscape `elements` JSON, ending in a newline.
///
/// Pretty-printed on purpose: the output is read by people as often as by
/// programs, and it is checked into fixtures and snapshots where a line diff is
/// worth more than a few saved bytes.
///
/// # Errors
///
/// Propagates a serialization failure.
pub fn to_json(view: &ArgumentView) -> serde_json::Result<String> {
    let elements: Vec<Element<'_>> = view
        .nodes
        .iter()
        .map(|node| node_element(view, node))
        .chain(view.edges.iter().map(|edge| edge_element(view, edge)))
        .chain(view.items.iter().map(item_element))
        .chain((view.nodes.iter()).flat_map(|node| reference_elements(&node.id, &node.references)))
        .chain((view.items.iter()).flat_map(|item| reference_elements(&item.id, &item.references)))
        .collect();
    let mut json = serde_json::to_string_pretty(&elements)?;
    json.push('\n');
    Ok(json)
}

fn node_element<'v>(view: &'v ArgumentView, node: &'v ViewNode) -> Element<'v> {
    Element::Node {
        data: NodeData {
            id: &node.id,
            mode: node.mode,
            namespace: &node.namespace,
            file: &node.file,
            description: &node.description,
            tags: &node.tags,
            root: view.roots.iter().any(|root| root == &node.id),
            evidence: node.evidence.as_ref().map(evidence_data),
            deadline: node.deadline.as_ref().map(deadline_data),
            comments: comments_data(node),
        },
    }
}

fn item_element(item: &ViewItem) -> Element<'_> {
    Element::Item {
        data: ItemData {
            id: &item.id,
            item: item.kind,
            name: &item.name,
            body: &item.body,
            tags: &item.tags,
            comment: item.comment.as_deref(),
            figure: item.figure.as_ref().map(|figure| FigureData {
                file: &figure.path,
                media_type: &figure.media_type,
                digest: figure.digest.to_string(),
            }),
        },
    }
}

/// One reference edge for each item `references`, the ids the text of
/// `source` names, holds: each once, in the order it first stands.
fn reference_elements<'v>(
    source: &'v str,
    references: &'v [String],
) -> impl Iterator<Item = Element<'v>> {
    let mut seen = std::collections::BTreeSet::new();
    references
        .iter()
        .filter(move |target| seen.insert(target.as_str()))
        .map(move |target| Element::Reference {
            data: ReferenceData {
                id: format!("{source}@>{target}"),
                source,
                target,
                kind: "reference",
            },
        })
}

fn comments_data(node: &ViewNode) -> BTreeMap<&'static str, &str> {
    let comments = &node.comments;
    comments
        .block
        .as_deref()
        .map(|text| ("block", text))
        .into_iter()
        .chain(
            comments
                .properties
                .iter()
                .map(|(property, text)| (property.name(), text.as_str())),
        )
        .collect()
}

fn edge_element<'v>(view: &'v ArgumentView, edge: &'v ViewEdge) -> Element<'v> {
    // Each list keeps the comments of its own entries: a defeater edge must
    // not pick up the comment of a supporter entry for the same block.
    let parent = view.node(&edge.parent);
    let comment = match edge.kind {
        EdgeKind::Supporter => parent
            .and_then(|parent| parent.comments.children.get(&edge.child))
            .map(String::as_str),
        EdgeKind::Defeater => parent
            .and_then(|parent| parent.defeaters.iter().find(|entry| entry.id == edge.child))
            .and_then(|entry| entry.comment.as_deref()),
    };
    Element::Edge {
        data: EdgeData {
            id: match edge.kind {
                EdgeKind::Supporter => format!("{}->{}", edge.parent, edge.child),
                EdgeKind::Defeater => format!("{}~>{}", edge.parent, edge.child),
            },
            source: &edge.parent,
            target: &edge.child,
            kind: (edge.kind == EdgeKind::Defeater).then_some(edge.kind),
            comment,
        },
    }
}

fn evidence_data(evidence: &Evidence) -> EvidenceData<'_> {
    EvidenceData {
        // The scheme is spelled out here rather than serialized from the enum:
        // it is part of the wire contract, not of the model's spelling.
        kind: match evidence.kind {
            EvidenceKind::Veriq => "veriq",
            EvidenceKind::Test => "test",
        },
        target: &evidence.target,
    }
}

fn deadline_data(deadline: &Deadline) -> DeadlineData<'_> {
    DeadlineData {
        until: &deadline.until,
        promote: deadline.promote,
    }
}

/// Runs `inka export` against `project_dir`, writing JSON to `out` and any
/// findings to `err`.
///
/// Nothing is written to `out` unless the whole argument projected: a partial
/// export would be indistinguishable from a smaller argument.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`.
pub fn run(
    project_dir: &Path,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    let Some(view) = load_view(project_dir, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let json = to_json(&view).map_err(io::Error::other)?;
    out.write_all(json.as_bytes())?;
    Ok(Outcome::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    use inka_core::view::{ListedDefeater, NodeComments, Property};
    use serde_json::Value;

    /// A hand-built view: the export transcribes a projection, so the tests
    /// state the projection directly rather than parsing a project to reach it.
    fn view() -> ArgumentView {
        ArgumentView {
            nodes: vec![
                ViewNode {
                    id: "root".to_owned(),
                    mode: Mode::Objective,
                    namespace: "objective".to_owned(),
                    file: String::new(),
                    description: "the root claim".to_owned(),
                    tags: vec!["top".to_owned()],
                    evidence: None,
                    deadline: None,
                    children: vec!["verified".to_owned(), "assumed".to_owned()],
                    defeaters: Vec::new(),
                    side: None,
                    comments: NodeComments {
                        block: Some("the mission statement".to_owned()),
                        properties: BTreeMap::from([(
                            Property::Supporters,
                            "one per hazard".to_owned(),
                        )]),
                        children: BTreeMap::from([(
                            "assumed".to_owned(),
                            "pending the mass test".to_owned(),
                        )]),
                    },
                    references: Vec::new(),
                },
                ViewNode {
                    id: "verified".to_owned(),
                    mode: Mode::Bind,
                    namespace: "safety".to_owned(),
                    file: String::new(),
                    description: "checked by a solver".to_owned(),
                    tags: Vec::new(),
                    evidence: Some(Evidence {
                        kind: EvidenceKind::Veriq,
                        target: "aocs.verify_detumble".to_owned(),
                    }),
                    deadline: None,
                    children: Vec::new(),
                    defeaters: Vec::new(),
                    side: None,
                    comments: NodeComments::default(),
                    references: Vec::new(),
                },
                ViewNode {
                    id: "assumed".to_owned(),
                    mode: Mode::Fiat,
                    namespace: "safety".to_owned(),
                    file: String::new(),
                    description: "taken as given".to_owned(),
                    tags: Vec::new(),
                    evidence: None,
                    deadline: Some(Deadline {
                        until: "FM".to_owned(),
                        promote: Some(Mode::Bind),
                    }),
                    children: Vec::new(),
                    defeaters: Vec::new(),
                    side: None,
                    comments: NodeComments::default(),
                    references: Vec::new(),
                },
            ],
            edges: vec![
                ViewEdge {
                    parent: "root".to_owned(),
                    child: "verified".to_owned(),
                    kind: EdgeKind::Supporter,
                },
                ViewEdge {
                    parent: "root".to_owned(),
                    child: "assumed".to_owned(),
                    kind: EdgeKind::Supporter,
                },
            ],
            roots: vec!["root".to_owned()],
            declared_at: std::collections::BTreeMap::new(),
            items: Vec::new(),
        }
    }

    fn elements() -> Vec<Value> {
        let json = to_json(&view()).expect("the view should serialize");
        serde_json::from_str(&json).expect("the export should be valid JSON")
    }

    fn data_of(element: &Value) -> &Value {
        element.get("data").expect("every element wraps its data")
    }

    #[test]
    fn emits_one_element_per_node_and_per_edge() {
        // Arrange & Act
        let elements = elements();

        // Assert
        assert_eq!(elements.len(), 5);
        assert_eq!(
            elements
                .iter()
                .filter(|element| data_of(element).get("source").is_some())
                .count(),
            2
        );
    }

    #[test]
    fn keeps_the_views_order_so_the_output_is_deterministic() {
        let elements = elements();
        let ids: Vec<&str> = elements
            .iter()
            .map(|element| data_of(element)["id"].as_str().expect("ids are strings"))
            .collect();

        assert_eq!(
            ids,
            [
                "root",
                "verified",
                "assumed",
                "root->verified",
                "root->assumed"
            ]
        );
    }

    #[test]
    fn writes_the_same_bytes_for_the_same_view() {
        let first = to_json(&view()).expect("the view should serialize");
        let second = to_json(&view()).expect("the view should serialize");

        assert_eq!(first, second);
    }

    #[test]
    fn spells_each_discharge_mode_out() {
        let elements = elements();
        let modes: Vec<&str> = elements
            .iter()
            .filter_map(|element| data_of(element).get("mode"))
            .map(|mode| mode.as_str().expect("modes are strings"))
            .collect();

        assert_eq!(modes, ["objective", "bind", "fiat"]);
    }

    #[test]
    fn marks_the_objective_roots_and_nothing_else() {
        let elements = elements();
        let roots: Vec<&str> = elements
            .iter()
            .map(data_of)
            .filter(|data| data.get("root") == Some(&Value::Bool(true)))
            .map(|data| data["id"].as_str().expect("ids are strings"))
            .collect();

        assert_eq!(roots, ["root"]);
    }

    #[test]
    fn carries_the_evidence_target_of_a_bind() {
        let elements = elements();
        let bind = data_of(&elements[1]);

        assert_eq!(bind["evidence"]["kind"], "veriq");
        assert_eq!(bind["evidence"]["target"], "aocs.verify_detumble");
    }

    #[test]
    fn carries_a_deadline_with_its_promotion() {
        let elements = elements();
        let fiat = data_of(&elements[2]);

        assert_eq!(fiat["deadline"]["until"], "FM");
        assert_eq!(fiat["deadline"]["promote"], "bind");
    }

    #[test]
    fn carries_block_and_property_comments_on_the_node() {
        let elements = elements();
        let objective = data_of(&elements[0]);

        assert_eq!(objective["comments"]["block"], "the mission statement");
        assert_eq!(objective["comments"]["supporters"], "one per hazard");
    }

    #[test]
    fn writes_node_comments_block_first_then_properties_in_name_order() {
        let node = ViewNode {
            defeaters: Vec::new(),
            side: None,
            comments: NodeComments {
                block: Some("b".to_owned()),
                properties: BTreeMap::from([
                    (Property::Until, "u".to_owned()),
                    (Property::Supporters, "c".to_owned()),
                ]),
                children: BTreeMap::new(),
            },
            ..view().nodes[0].clone()
        };

        let json = serde_json::to_string(&comments_data(&node)).expect("serializes");

        assert_eq!(json, r#"{"block":"b","supporters":"c","until":"u"}"#);
    }

    #[test]
    fn carries_a_child_entry_comment_on_its_edge_only() {
        let elements = elements();

        // Edges follow the three nodes: root->verified, then root->assumed.
        assert!(data_of(&elements[3]).get("comment").is_none());
        assert_eq!(data_of(&elements[4])["comment"], "pending the mass test");
        assert!(data_of(&elements[0])["comments"].get("assumed").is_none());
    }

    #[test]
    fn omits_comments_rather_than_emitting_empty_objects() {
        let elements = elements();

        assert!(data_of(&elements[1]).get("comments").is_none());
        assert!(data_of(&elements[2]).get("comments").is_none());
    }

    #[test]
    fn omits_evidence_and_deadline_rather_than_emitting_nulls() {
        let elements = elements();
        let objective = data_of(&elements[0]);

        assert!(objective.get("evidence").is_none());
        assert!(objective.get("deadline").is_none());
        // A node that has neither still carries the fields every node has.
        assert_eq!(objective["tags"][0], "top");
        assert_eq!(objective["namespace"], "objective");
    }

    #[test]
    fn never_emits_a_label_because_the_label_is_the_id() {
        let elements = elements();

        assert!(
            elements
                .iter()
                .all(|element| data_of(element).get("label").is_none())
        );
    }

    #[test]
    fn names_an_edge_after_the_pair_it_connects() {
        let elements = elements();
        let edge = data_of(&elements[3]);

        assert_eq!(edge["id"], "root->verified");
        assert_eq!(edge["source"], "root");
        assert_eq!(edge["target"], "verified");
    }

    #[test]
    fn says_which_list_a_defeater_edge_comes_from_and_nothing_on_a_supporter() {
        // Arrange: the fiat argues against the bind.
        let mut view = view();
        view.edges.push(ViewEdge {
            parent: "verified".to_owned(),
            child: "assumed".to_owned(),
            kind: EdgeKind::Defeater,
        });

        // Act
        let json = to_json(&view).expect("the view should serialize");
        let elements: Vec<Value> = serde_json::from_str(&json).expect("valid JSON");

        // Assert: the supporter edges are spelled as they always were.
        assert!(data_of(&elements[3]).get("kind").is_none());
        assert!(data_of(&elements[4]).get("kind").is_none());
        let defeater = data_of(&elements[5]);
        assert_eq!(defeater["id"], "verified~>assumed");
        assert_eq!(defeater["source"], "verified");
        assert_eq!(defeater["target"], "assumed");
        assert_eq!(defeater["kind"], "defeater");
    }

    #[test]
    fn a_defeater_edge_does_not_take_the_comment_of_a_supporter_entry() {
        // Arrange: `root` comments its supporter entry for `assumed`; a
        // defeater edge between the same two blocks is another entry.
        let mut view = view();
        view.edges.push(ViewEdge {
            parent: "root".to_owned(),
            child: "assumed".to_owned(),
            kind: EdgeKind::Defeater,
        });

        // Act
        let json = to_json(&view).expect("the view should serialize");
        let elements: Vec<Value> = serde_json::from_str(&json).expect("valid JSON");

        // Assert
        assert!(data_of(&elements[5]).get("comment").is_none());
    }

    #[test]
    fn a_defeater_edge_carries_the_comment_on_its_own_entry() {
        // Arrange: `verified` lists `assumed` as a defeater, with a comment.
        let mut view = view();
        view.nodes[1].defeaters = vec![ListedDefeater {
            id: "assumed".to_owned(),
            comment: Some("raised at the review".to_owned()),
        }];
        view.edges.push(ViewEdge {
            parent: "verified".to_owned(),
            child: "assumed".to_owned(),
            kind: EdgeKind::Defeater,
        });

        // Act
        let json = to_json(&view).expect("the view should serialize");
        let elements: Vec<Value> = serde_json::from_str(&json).expect("valid JSON");

        // Assert
        assert_eq!(data_of(&elements[5])["comment"], "raised at the review");
    }

    #[test]
    fn the_list_comments_are_keyed_by_the_names_a_project_writes() {
        // Arrange: the comments on both list properties of the objective.
        let mut view = view();
        view.nodes[0]
            .comments
            .properties
            .insert(Property::Defeaters, "what argues against it".to_owned());

        // Act
        let json = to_json(&view).expect("the view should serialize");
        let elements: Vec<Value> = serde_json::from_str(&json).expect("valid JSON");

        // Assert: each comment under the name of its property.
        let comments = &data_of(&elements[0])["comments"];
        assert_eq!(comments["supporters"], "one per hazard");
        assert_eq!(comments["defeaters"], "what argues against it");
        assert!(comments.get("children").is_none());
    }

    #[test]
    fn ends_the_document_with_a_newline() {
        let json = to_json(&view()).expect("the view should serialize");

        assert!(json.ends_with("]\n"));
    }
}
