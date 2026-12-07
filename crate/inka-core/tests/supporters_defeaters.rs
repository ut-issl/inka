//! `supporters:` and `defeaters:` end to end, from a project directory.
//!
//! The unit tests beside the parser, the formatter and the graph fix each
//! piece. These fix what a project sees: `children:` still means
//! `supporters:` and costs no approval, `defeaters:` is there under format 2
//! only, and the edges of both lists reach the view.

use std::fs;
use std::path::Path;

use inka_core::argument::{RejectionCause, load_argument};
use inka_core::graph::{self, EdgeKind, Graph, Side};
use inka_core::hash::{InterfaceHash, LocalView};
use inka_core::project::{LoadError, Project, load_project};
use inka_core::view::ArgumentView;

/// Stands in for a real evidence provider.
const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; 32]);

/// A manifest of the given format; `None` leaves the key out, which is
/// format 1.
fn manifest(format: Option<u8>) -> String {
    let format = format.map_or_else(String::new, |format| format!("format = {format}\n"));
    format!(
        "[project]\nname = \"t\"\n{format}\n[phases]\norder = [\"M1\", \"M2\"]\ncurrent = \"M1\"\n\n\
         [values]\nfiles = []\n"
    )
}

fn project(format: Option<u8>, argument: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(dir.path().join("inka.toml"), manifest(format)).expect("the manifest is written");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
    fs::write(dir.path().join("argument/a.inka"), argument).expect("the argument is written");
    dir
}

fn loaded(dir: &Path) -> Project {
    load_project(dir)
        .result
        .unwrap_or_else(|error| panic!("the project should load: {error}"))
}

/// Every node's id and view hash, in the view's order.
fn hashes(dir: &Path) -> Vec<(String, String)> {
    let project = loaded(dir);
    let graph = Graph::build(&project.blocks).expect("the graph builds");
    let view = ArgumentView::build(&graph, &project.source_map);
    view.nodes
        .iter()
        .map(|node| {
            let hash = LocalView::of_node(&view, node, Some(INTERFACE))
                .expect("a local view")
                .view_hash()
                .to_string();
            (node.id.clone(), hash)
        })
        .collect()
}

/// An argument that puts everything the hash reads around its lists: a
/// comment on the property, comments on entries, a deadline, a bind.
const WITH_SUPPORTERS: &str = "\
// The mission.
objective root {
    ```
    the satellite survives
    ```
    // one per hazard
    supporters:
        // the power budget
        power,
        thermal
    until: M2
    promote: structure
}

structure power {
    ```
    power holds
    ```
    supporters: checked
}

bind checked {
    ```
    checked in CI
    ```
    test: \"tests/x.rs::y\"
}

fiat thermal {
    ```
    taken as given
    ```
}
";

#[test]
fn supporters_and_children_give_the_same_hash_under_format_1() {
    // Arrange: the same argument under the two names of the list.
    let with_children = WITH_SUPPORTERS.replace("supporters:", "children:");
    assert_ne!(with_children, WITH_SUPPORTERS);
    let new = project(None, WITH_SUPPORTERS);
    let old = project(None, &with_children);

    // Act
    let new_hashes = hashes(new.path());
    let old_hashes = hashes(old.path());

    // Assert: every node, so an approval of either spelling counts for both.
    assert_eq!(new_hashes.len(), 4);
    assert_eq!(new_hashes, old_hashes);
}

#[test]
fn children_is_warned_about_by_check_and_by_nothing_else() {
    // Arrange
    let with_children = WITH_SUPPORTERS.replace("supporters:", "children:");
    let dir = project(None, &with_children);

    // Act
    let outcome = load_project(dir.path());
    let project = outcome.result.expect("the project loads");
    let findings = graph::check(&project);
    let argument = load_argument(dir.path()).expect("the argument is presentable");

    // Assert: one warning per list, naming the new property, at the keyword.
    // It is `check`'s to report: the load and the argument every command
    // presents carry no warning.
    assert_eq!(outcome.warnings, []);
    assert_eq!(argument.warnings, []);
    assert!(!findings.has_errors(), "{findings:?}");
    assert_eq!(findings.warnings.len(), 2, "{:?}", findings.warnings);
    for warning in &findings.warnings {
        assert!(
            warning.message.contains("`supporters:`"),
            "{}",
            warning.message
        );
        let span = warning.span.expect("anchored");
        assert_eq!(&with_children[span.start..span.end], "children");
    }
}

#[test]
fn supporters_checks_clean() {
    // Arrange
    let dir = project(None, WITH_SUPPORTERS);

    // Act
    let outcome = load_project(dir.path());
    let findings = graph::check(&outcome.result.expect("the project loads"));

    // Assert
    assert_eq!(outcome.warnings, []);
    assert!(findings.is_empty(), "{findings:?}");
}

/// A counterclaim on a block of every mode, and an answer to one of them.
const WITH_DEFEATERS: &str = "\
objective root {
    ```
    the satellite survives
    ```
    supporters: power, checked
    defeaters: debris
}

structure power {
    ```
    power holds
    ```
    supporters: thermal
    defeaters: eclipse
}

bind checked {
    ```
    checked in CI
    ```
    test: \"tests/x.rs::y\"
    defeaters: flaky
}

fiat thermal {
    ```
    taken as given
    ```
    defeaters: eclipse
}

fiat debris {
    ```
    a debris strike ends the mission
    ```
    defeaters: shielded
}

fiat shielded {
    ```
    the shield stops what the orbit holds
    ```
}

fiat eclipse {
    ```
    the eclipse is longer than the battery lasts
    ```
}

fiat flaky {
    ```
    the test passes by chance
    ```
}
";

#[test]
fn defeaters_on_every_mode_check_clean_under_format_2() {
    // Arrange
    let dir = project(Some(2), WITH_DEFEATERS);

    // Act
    let project = loaded(dir.path());
    let findings = graph::check(&project);

    // Assert
    assert!(findings.is_empty(), "{findings:?}");
    let graph = Graph::build(&project.blocks).expect("the graph builds");
    let sides: Vec<(&str, Option<Side>)> = graph
        .nodes()
        .map(|node| (graph.id(node), graph.side(node)))
        .collect();
    assert_eq!(
        sides,
        [
            ("checked", Some(Side::Claim)),
            ("debris", Some(Side::Defeater)),
            ("eclipse", Some(Side::Defeater)),
            ("flaky", Some(Side::Defeater)),
            ("power", Some(Side::Claim)),
            ("root", Some(Side::Claim)),
            ("shielded", Some(Side::Claim)),
            ("thermal", Some(Side::Claim)),
        ]
    );
}

#[test]
fn defeaters_under_format_1_is_an_error_at_each_keyword() {
    // Arrange: the same argument, in a project that names no format and in
    // one that names format 1.
    for format in [None, Some(1)] {
        let dir = project(format, WITH_DEFEATERS);

        // Act
        let error = load_project(dir.path())
            .result
            .expect_err("format 1 has no defeaters");

        // Assert: one error for each of the five lists.
        let LoadError::Invalid { errors, .. } = error else {
            panic!("expected source errors, got {error}");
        };
        assert_eq!(errors.len(), 5, "{errors:?}");
        for error in &errors {
            assert!(error.message.contains("format 2"), "{}", error.message);
            let span = error.span.expect("anchored");
            assert_eq!(&WITH_DEFEATERS[span.start..span.end], "defeaters");
        }
    }
}

#[test]
fn an_unknown_defeater_is_rejected_the_way_an_unknown_supporter_is() {
    // Arrange
    let argument = |list: &str| {
        format!(
            "objective root {{\n    ```\n    the claim\n    ```\n    supporters: leaf\n}}\n\n\
             fiat leaf {{\n    ```\n    given\n    ```\n}}\n\n\
             structure other {{\n    ```\n    other\n    ```\n    supporters: leaf\n    \
             {list}: ghost\n}}\n"
        )
    };
    // A second `supporters:` would be a duplicate, so the supporter case
    // replaces the list instead.
    let as_supporter =
        argument("defeaters").replace("supporters: leaf\n    defeaters", "supporters");
    let supporter = project(Some(2), &as_supporter);
    let defeater = project(Some(2), &argument("defeaters"));

    // Act
    let supporter = load_argument(supporter.path()).expect_err("the reference dangles");
    let defeater = load_argument(defeater.path()).expect_err("the reference dangles");

    // Assert: the same stage, the same message.
    assert!(matches!(supporter.cause, RejectionCause::Graph));
    assert!(matches!(defeater.cause, RejectionCause::Graph));
    let message =
        |rejected: &inka_core::argument::Rejected| rejected.diagnostics.errors[0].message.clone();
    assert_eq!(message(&supporter), "undefined reference `ghost`");
    assert_eq!(message(&defeater), message(&supporter));
}

#[test]
fn a_node_on_both_sides_is_rejected_for_its_shape() {
    // Arrange: `shared` supports the root and argues against `leaf`.
    let dir = project(
        Some(2),
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf, shared\n}\n\n\
         fiat leaf {\n    ```\n    given\n    ```\n    defeaters: shared\n}\n\n\
         fiat shared {\n    ```\n    shared\n    ```\n}\n",
    );

    // Act
    let rejected = load_argument(dir.path()).expect_err("`shared` is on both sides");

    // Assert: nothing downstream is handed an argument without sides.
    assert!(matches!(rejected.cause, RejectionCause::Shape));
    assert!(
        rejected.diagnostics.errors[0]
            .message
            .starts_with("`shared` is reachable on both sides"),
        "{:?}",
        rejected.diagnostics.errors
    );
}

#[test]
fn the_view_carries_the_edges_of_both_lists_with_their_kind() {
    // Arrange
    let dir = project(Some(2), WITH_DEFEATERS);

    // Act
    let argument = load_argument(dir.path()).expect("the argument is presentable");
    let view = &argument.view;

    // Assert: a parent's supporters, then its defeaters, parent by parent.
    let edges: Vec<(&str, &str, EdgeKind)> = view
        .edges
        .iter()
        .map(|edge| (edge.parent.as_str(), edge.child.as_str(), edge.kind))
        .collect();
    assert_eq!(
        edges,
        [
            ("checked", "flaky", EdgeKind::Defeater),
            ("debris", "shielded", EdgeKind::Defeater),
            ("power", "thermal", EdgeKind::Supporter),
            ("power", "eclipse", EdgeKind::Defeater),
            ("root", "power", EdgeKind::Supporter),
            ("root", "checked", EdgeKind::Supporter),
            ("root", "debris", EdgeKind::Defeater),
            ("thermal", "eclipse", EdgeKind::Defeater),
        ]
    );
    // What evaluation and the local view read is the supporters alone.
    let root = view.node("root").expect("root is projected");
    assert_eq!(root.children, ["power", "checked"]);
    assert_eq!(view.roots, ["root"]);
}
