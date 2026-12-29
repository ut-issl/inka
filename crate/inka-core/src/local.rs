//! What a reviewer is shown of one node: the content of its local view, in
//! the order it is presented.
//!
//! An acceptance binds to a node's local view — its own description, its
//! deadline annotations, the comments attached to it and to its list
//! entries, and the descriptions of its direct supporters and of its direct
//! defeaters; nothing deeper.
//! [`LocalView`](crate::hash::LocalView) is that content arranged for
//! hashing. [`LocalContent`] is the same content arranged for reading, plus
//! what a reader needs that the hash takes in another form or leaves out on
//! purpose: the ids, the evidence reference and, for a test whose evidence is
//! imported, the contract body the interface hash is taken of. The items the
//! node reaches are here as the hash numbers them, each with its id and, for
//! a figure, where its image is.
//!
//! Every surface that shows a target — `inka review` in a terminal, the Web
//! UI — renders this one structure, so they cannot disagree about what a
//! target shows or in what order: the comment on the block, the description,
//! the evidence reference with the contract body, the supporters, the defeaters, the deadline, each
//! property under the comment attached to it.

use serde::Serialize;

use crate::evidence::EvidenceSet;
use crate::view::{ArgumentView, EvidenceKind, ItemKind, Mode, Property, ViewNode};

/// One node's local view, as content to present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct LocalContent {
    pub id: String,
    pub mode: Mode,
    /// The comment on the block itself.
    pub comment: Option<String>,
    /// The description the decision judges.
    pub description: String,
    /// Present on bind nodes: the evidence the claim is bound to.
    pub evidence: Option<EvidenceContent>,
    /// Present when the node has children.
    pub children: Option<ChildrenContent>,
    /// Present when the node lists defeaters: the `defeaters:` property, in
    /// the form of `children`.
    pub defeaters: Option<ChildrenContent>,
    pub deadline: Option<DeadlineContent>,
    /// The table of the items the node reaches — those its description
    /// refers to and, through their bodies, every item further on — each
    /// once, in the order the view hash numbers them. Empty when the
    /// description refers to no item.
    pub items: Vec<ItemContent>,
    /// The positions in `items` the description refers to, one for each
    /// reference in the order they are written.
    pub references: Vec<u32>,
}

/// One term, figure or table a node reaches, as its local view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ItemContent {
    /// The id of the item, which a front end links to. The view hash does
    /// not cover it.
    pub id: String,
    pub kind: ItemKind,
    /// The display name: what a reference to the item reads as.
    pub name: String,
    /// The body, with its values and references already replaced.
    pub body: String,
    /// The comment on the item itself.
    pub comment: Option<String>,
    /// Present on a figure: its image.
    pub figure: Option<FigureContent>,
    /// The positions in the table the body refers to, one for each
    /// reference in the order they are written.
    pub references: Vec<u32>,
}

/// The image of a figure, as a local view names it: a front end fetches the
/// file by the path and shows it only while its bytes have the digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FigureContent {
    /// The path of the file from the project root, written with `/`.
    pub path: String,
    /// The media type of the image, such as `image/svg+xml`.
    pub media_type: String,
    /// The SHA-256 of the bytes of the file, as `sha256:<hex>`: what the
    /// view hash holds of the image.
    pub digest: String,
}

/// A bind's evidence reference with the comment on its property, and the
/// contract body of the test it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct EvidenceContent {
    pub kind: EvidenceKind,
    /// The opaque evidence target, verbatim.
    pub target: String,
    pub comment: Option<String>,
    /// The contract body of the test, exactly as the imported evidence
    /// delivers it: an acceptance of the bind binds to it through the
    /// interface hash, so a reviewer reads it in full. `None` when the
    /// evidence is not there — the test is not imported, or the reference
    /// is on veriq — and the bind is then without its evidence.
    pub body: Option<String>,
}

/// A list property — `supporters:` or `defeaters:` — as its comment, then each node it lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ChildrenContent {
    pub comment: Option<String>,
    /// The direct children, in the order the block declares them.
    pub entries: Vec<ChildContent>,
}

/// One listed node as the local view of the node that lists it shows it: the
/// comment on the entry and the listed node's description, nothing below.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ChildContent {
    pub id: String,
    /// The comment on the parent's entry for this child.
    pub comment: Option<String>,
    /// The child's description; `None` when the view does not define the
    /// child, which a checked project never produces.
    pub description: Option<String>,
}

/// The deadline annotations, each with the comment on its property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct DeadlineContent {
    pub until: String,
    pub until_comment: Option<String>,
    pub promote: Option<PromoteContent>,
}

/// A `promote:` annotation with the comment on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PromoteContent {
    pub mode: Mode,
    pub comment: Option<String>,
}

impl EvidenceContent {
    /// The property the reference is written under.
    #[must_use]
    pub const fn property(&self) -> Property {
        match self.kind {
            EvidenceKind::Test => Property::Test,
            EvidenceKind::Veriq => Property::Veriq,
        }
    }
}

impl LocalContent {
    /// The local view of `node`, read from `view`, with the contract body of
    /// a test bind read from `evidence`.
    #[must_use]
    pub fn of(view: &ArgumentView, evidence: &EvidenceSet, node: &ViewNode) -> Self {
        let comments = &node.comments;
        let on = |property: Property| comments.properties.get(&property).cloned();

        let evidence = node.evidence.as_ref().map(|reference| {
            let body = match reference.kind {
                EvidenceKind::Test => evidence
                    .get(&reference.target)
                    .map(|test| test.body.clone()),
                EvidenceKind::Veriq => None,
            };
            let mut content = EvidenceContent {
                kind: reference.kind,
                target: reference.target.clone(),
                comment: None,
                body,
            };
            content.comment = on(content.property());
            content
        });
        let children = (!node.children.is_empty()).then(|| ChildrenContent {
            comment: on(Property::Supporters),
            entries: node
                .children
                .iter()
                .map(|child| ChildContent {
                    id: child.clone(),
                    comment: comments.children.get(child).cloned(),
                    description: view.node(child).map(|node| node.description.clone()),
                })
                .collect(),
        });
        let defeaters = (!node.defeaters.is_empty()).then(|| ChildrenContent {
            comment: on(Property::Defeaters),
            entries: node
                .defeaters
                .iter()
                .map(|entry| ChildContent {
                    id: entry.id.clone(),
                    comment: entry.comment.clone(),
                    description: view.node(&entry.id).map(|node| node.description.clone()),
                })
                .collect(),
        });
        let deadline = node.deadline.as_ref().map(|deadline| DeadlineContent {
            until: deadline.until.clone(),
            until_comment: on(Property::Until),
            promote: deadline.promote.map(|mode| PromoteContent {
                mode,
                comment: on(Property::Promote),
            }),
        });

        let reached = view.reached(&node.references);
        let positions = |references: &[String]| -> Vec<u32> {
            references
                .iter()
                .filter_map(|id| reached.iter().position(|item| item.id == *id))
                .filter_map(|position| u32::try_from(position).ok())
                .collect()
        };
        let items = reached
            .iter()
            .map(|item| ItemContent {
                id: item.id.clone(),
                kind: item.kind,
                name: item.name.clone(),
                body: item.body.clone(),
                comment: item.comment.clone(),
                figure: item.figure.as_ref().map(|figure| FigureContent {
                    path: figure.path.clone(),
                    media_type: figure.media_type.clone(),
                    digest: figure.digest.to_string(),
                }),
                references: positions(&item.references),
            })
            .collect();

        Self {
            id: node.id.clone(),
            mode: node.mode,
            comment: comments.block.clone(),
            description: node.description.clone(),
            evidence,
            children,
            defeaters,
            deadline,
            items,
            references: positions(&node.references),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;

    use crate::graph::EdgeKind;
    use crate::view::{Deadline, Evidence, ListedDefeater, NodeComments, ViewEdge};

    fn node(id: &str, mode: Mode, children: &[&str]) -> ViewNode {
        ViewNode {
            id: id.to_owned(),
            mode,
            namespace: "test".to_owned(),
            file: String::new(),
            description: format!("{id} holds"),
            tags: Vec::new(),
            evidence: None,
            deadline: None,
            children: children.iter().map(|&child| child.to_owned()).collect(),
            defeaters: Vec::new(),
            side: None,
            comments: NodeComments::default(),
            references: Vec::new(),
        }
    }

    fn view(nodes: Vec<ViewNode>) -> ArgumentView {
        let edges = nodes
            .iter()
            .flat_map(|parent| {
                parent.children.iter().map(|child| ViewEdge {
                    parent: parent.id.clone(),
                    child: child.clone(),
                    kind: EdgeKind::Supporter,
                })
            })
            .collect();
        ArgumentView {
            nodes,
            edges,
            roots: Vec::new(),
            declared_at: std::collections::BTreeMap::new(),
            items: Vec::new(),
        }
    }

    #[test]
    fn a_structure_shows_its_children_in_declaration_order_with_their_entry_comments() {
        // Arrange
        let mut parent = node("parent", Mode::Structure, &["zeta", "alpha"]);
        parent.comments = NodeComments {
            block: Some("on the block".to_owned()),
            properties: BTreeMap::from([(Property::Supporters, "on the list".to_owned())]),
            children: BTreeMap::from([("alpha".to_owned(), "on the entry".to_owned())]),
        };
        let view = view(vec![
            node("alpha", Mode::Fiat, &[]),
            parent,
            node("zeta", Mode::Structure, &["deep"]),
            node("deep", Mode::Fiat, &[]),
        ]);

        // Act
        let content = LocalContent::of(
            &view,
            &EvidenceSet::default(),
            view.node("parent").expect("the parent"),
        );

        // Assert
        assert_eq!(content.comment.as_deref(), Some("on the block"));
        assert_eq!(content.description, "parent holds");
        let children = content.children.expect("a structure has children");
        assert_eq!(children.comment.as_deref(), Some("on the list"));
        assert_eq!(
            children.entries,
            [
                ChildContent {
                    id: "zeta".to_owned(),
                    comment: None,
                    description: Some("zeta holds".to_owned()),
                },
                ChildContent {
                    id: "alpha".to_owned(),
                    comment: Some("on the entry".to_owned()),
                    description: Some("alpha holds".to_owned()),
                },
            ]
        );
    }

    #[test]
    fn a_leaf_has_no_children_section() {
        // Arrange
        let view = view(vec![node("leaf", Mode::Fiat, &[])]);

        // Act
        let content = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);

        // Assert
        assert_eq!(content.children, None);
        assert_eq!(content.evidence, None);
        assert_eq!(content.deadline, None);
    }

    #[test]
    fn a_bind_shows_its_reference_under_the_comment_on_its_own_property() {
        // Arrange
        let mut bind = node("bound", Mode::Bind, &[]);
        bind.evidence = Some(Evidence {
            kind: EvidenceKind::Veriq,
            target: "aocs.verify".to_owned(),
        });
        bind.comments.properties = BTreeMap::from([
            (Property::Veriq, "why this evidence".to_owned()),
            (Property::Test, "not this one".to_owned()),
        ]);
        let view = view(vec![bind]);

        // Act
        let content = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);

        // Assert
        assert_eq!(
            content.evidence,
            Some(EvidenceContent {
                kind: EvidenceKind::Veriq,
                target: "aocs.verify".to_owned(),
                comment: Some("why this evidence".to_owned()),
                body: None,
            })
        );
    }

    /// The evidence of a project that imports one file holding `tests`, each
    /// a test-id and its contract body.
    fn imported(tests: &[(&str, &str)]) -> EvidenceSet {
        let tests: Vec<serde_json::Value> = tests
            .iter()
            .map(|(id, body)| {
                serde_json::json!({
                    "id": id,
                    "body": body,
                    "executions": [{"case": "default", "outcome": "pass"}],
                })
            })
            .collect();
        let files = crate::storage::InMemory::new();
        files.put(
            "evidence.json",
            serde_json::json!({"v": 1, "tests": tests}).to_string(),
        );
        crate::evidence::load_files(
            std::path::Path::new(""),
            &[std::path::PathBuf::from("evidence.json")],
            &files,
        )
        .expect("the evidence loads")
    }

    fn test_bind(target: &str) -> ViewNode {
        let mut bind = node("bound", Mode::Bind, &[]);
        bind.evidence = Some(Evidence {
            kind: EvidenceKind::Test,
            target: target.to_owned(),
        });
        bind
    }

    #[test]
    fn a_test_bind_carries_the_contract_body_its_evidence_delivers_verbatim() {
        // Arrange: a body with the indentation and blank line of source.
        let body = "#[test]\nfn holds() {\n\n    assert!(true);\r\n}";
        let evidence = imported(&[("t::holds", body), ("t::other", "fn other() {}")]);
        let view = view(vec![test_bind("t::holds")]);

        // Act
        let content = LocalContent::of(&view, &evidence, &view.nodes[0]);

        // Assert: exactly as delivered, line endings included.
        let shown = content.evidence.expect("a bind has evidence");
        assert_eq!(shown.body.as_deref(), Some(body));
    }

    #[test]
    fn a_test_bind_whose_test_is_not_imported_has_no_body() {
        // Arrange
        let view = view(vec![test_bind("t::absent")]);

        // Act: evidence that lacks the test, and evidence never set up.
        let lacking = LocalContent::of(
            &view,
            &imported(&[("t::other", "fn other() {}")]),
            &view.nodes[0],
        );
        let unset = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);

        // Assert
        for content in [lacking, unset] {
            let shown = content.evidence.expect("the reference is still shown");
            assert_eq!(shown.target, "t::absent");
            assert_eq!(shown.body, None);
        }
    }

    #[test]
    fn a_veriq_bind_has_no_body_even_when_a_test_shares_its_target() {
        // Arrange
        let mut bind = node("bound", Mode::Bind, &[]);
        bind.evidence = Some(Evidence {
            kind: EvidenceKind::Veriq,
            target: "t::holds".to_owned(),
        });
        let view = view(vec![bind]);

        // Act
        let content = LocalContent::of(
            &view,
            &imported(&[("t::holds", "fn holds() {}")]),
            &view.nodes[0],
        );

        // Assert
        assert_eq!(content.evidence.expect("a reference").body, None);
    }

    #[test]
    fn a_deadline_carries_the_comment_on_each_annotation() {
        // Arrange
        let mut fiat = node("debt", Mode::Fiat, &[]);
        fiat.deadline = Some(Deadline {
            until: "M3".to_owned(),
            promote: Some(Mode::Bind),
        });
        fiat.comments.properties = BTreeMap::from([
            (Property::Until, "awaiting the test".to_owned()),
            (Property::Promote, "to the scenario test".to_owned()),
        ]);
        let view = view(vec![fiat]);

        // Act
        let content = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);

        // Assert
        assert_eq!(
            content.deadline,
            Some(DeadlineContent {
                until: "M3".to_owned(),
                until_comment: Some("awaiting the test".to_owned()),
                promote: Some(PromoteContent {
                    mode: Mode::Bind,
                    comment: Some("to the scenario test".to_owned()),
                }),
            })
        );
    }

    #[test]
    fn a_child_the_view_does_not_define_has_no_description() {
        // Arrange
        let view = view(vec![node("parent", Mode::Structure, &["absent"])]);

        // Act
        let content = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);

        // Assert
        let children = content.children.expect("the entry is still listed");
        assert_eq!(children.entries[0].description, None);
    }

    #[test]
    fn a_node_shows_its_defeaters_with_their_entry_comments_beside_its_children() {
        // Arrange: a bind, which has no children, with two counterclaims.
        let mut bind = node("checked", Mode::Bind, &[]);
        bind.defeaters = vec![
            ListedDefeater {
                id: "flaky".to_owned(),
                comment: Some("raised at the review".to_owned()),
            },
            ListedDefeater {
                id: "narrow".to_owned(),
                comment: None,
            },
        ];
        bind.comments.properties =
            BTreeMap::from([(Property::Defeaters, "what argues against it".to_owned())]);
        let view = view(vec![
            bind,
            node("flaky", Mode::Fiat, &[]),
            node("narrow", Mode::Fiat, &[]),
        ]);

        // Act
        let content = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);

        // Assert: declaration order, each with its description.
        assert_eq!(content.children, None);
        let defeaters = content.defeaters.expect("the bind lists defeaters");
        assert_eq!(defeaters.comment.as_deref(), Some("what argues against it"));
        let entries: Vec<(&str, Option<&str>, Option<&str>)> = defeaters
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.id.as_str(),
                    entry.comment.as_deref(),
                    entry.description.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("flaky", Some("raised at the review"), Some("flaky holds")),
                ("narrow", None, Some("narrow holds")),
            ]
        );
    }

    #[test]
    fn a_node_without_defeaters_serializes_the_field_as_null() {
        // Arrange
        let view = view(vec![node("leaf", Mode::Fiat, &[])]);

        // Act
        let content = LocalContent::of(&view, &EvidenceSet::default(), &view.nodes[0]);
        let json = serde_json::to_value(&content).expect("serializes");

        // Assert: the key is there, and `null`, as for `children`.
        assert_eq!(content.defeaters, None);
        assert_eq!(
            json.get("defeaters"),
            Some(&serde_json::Value::Null),
            "{json}"
        );
        assert_eq!(
            json.get("children"),
            Some(&serde_json::Value::Null),
            "{json}"
        );
    }
}
