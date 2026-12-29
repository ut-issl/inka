//! Subprocess tests for `inka export`: the JSON the fixtures produce, its
//! stability, and what happens when there is no argument to export.
//!
//! The snapshots freeze the wire format itself. `inka serve` and any external
//! consumer read exactly these bytes, so a change to them is a change to an
//! interface and should be reviewed as one.

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;

mod common;
use common::{local_fixture, workspace_fixture};

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

/// Exports a shared workspace fixture, asserting the run succeeded.
fn export(fixture: &str) -> String {
    let assert = inka()
        .arg("export")
        .arg(workspace_fixture(fixture))
        .assert()
        .success()
        .stderr("");
    String::from_utf8(assert.get_output().stdout.clone()).expect("the export should be UTF-8")
}

fn elements(fixture: &str) -> Vec<Value> {
    serde_json::from_str(&export(fixture)).expect("the export should be valid JSON")
}

#[test]
fn aocs_export_matches_its_snapshot() {
    insta::assert_snapshot!(export("aocs"));
}

#[test]
fn dogfood_export_matches_its_snapshot() {
    insta::assert_snapshot!(export("dogfood"));
}

#[test]
fn export_is_byte_for_byte_reproducible() {
    // Arrange & Act: two runs of the same project, in separate processes.
    let first = export("aocs");
    let second = export("aocs");

    // Assert
    assert_eq!(first, second);
}

#[test]
fn every_element_carries_a_data_object() {
    for fixture in ["aocs", "dogfood"] {
        for element in elements(fixture) {
            assert!(
                element.get("data").is_some_and(Value::is_object),
                "{fixture}: every cytoscape element wraps its data"
            );
        }
    }
}

#[test]
fn every_edge_names_two_exported_nodes() {
    for fixture in ["aocs", "dogfood"] {
        let elements = elements(fixture);
        let ids: Vec<&str> = elements
            .iter()
            .map(|element| element["data"]["id"].as_str().expect("ids are strings"))
            .collect();

        for element in &elements {
            let data = &element["data"];
            let (Some(source), Some(target)) = (data.get("source"), data.get("target")) else {
                continue;
            };
            assert!(
                ids.contains(&source.as_str().expect("source is a string")),
                "{fixture}: {source} should be an exported node"
            );
            assert!(
                ids.contains(&target.as_str().expect("target is a string")),
                "{fixture}: {target} should be an exported node"
            );
        }
    }
}

#[test]
fn every_node_is_exported_exactly_once() {
    // A node with several parents is shown through its edges, never duplicated.
    let elements = elements("aocs");
    let mut node_ids: Vec<&str> = elements
        .iter()
        .filter(|element| element["data"].get("source").is_none())
        .map(|element| element["data"]["id"].as_str().expect("ids are strings"))
        .collect();
    let total = node_ids.len();

    node_ids.sort_unstable();
    node_ids.dedup();

    assert_eq!(node_ids.len(), total);
    assert!(node_ids.contains(&"actuator_authority_ok"));
}

#[test]
fn descriptions_arrive_interpolated() {
    for fixture in ["aocs", "dogfood"] {
        for element in elements(fixture) {
            let Some(description) = element["data"].get("description") else {
                continue;
            };
            assert!(
                !description
                    .as_str()
                    .expect("descriptions are strings")
                    .contains("{$"),
                "{fixture}: no placeholder should reach a consumer"
            );
        }
    }
}

/// The edges of an export as `(source, target, kind)`, `kind` being `None`
/// where the element has no such field.
fn edges(elements: &[Value]) -> Vec<(&str, &str, Option<&str>)> {
    elements
        .iter()
        .map(|element| &element["data"])
        .filter_map(|data| {
            Some((
                data.get("source")?.as_str()?,
                data.get("target")?.as_str()?,
                data.get("kind").and_then(Value::as_str),
            ))
        })
        .collect()
}

#[test]
fn a_defeater_edge_is_exported_with_its_kind() {
    // Act: the fixture with `defeaters:` on every mode.
    let assert = inka()
        .current_dir(local_fixture("defeaters"))
        .args(["export", "."])
        .assert()
        .success();
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).expect("UTF-8");
    let elements: Vec<Value> = serde_json::from_str(&stdout).expect("valid JSON");

    // Assert: parent by parent in id order, supporters before defeaters. An
    // entry of `defeaters:` says so; an entry of `supporters:` is spelled as
    // it is for an argument that has no defeaters.
    assert_eq!(
        edges(&elements),
        [
            ("drag_underestimated", "solar_maximum_in_lifetime", None),
            ("drag_underestimated", "drag_model_valid", Some("defeater")),
            (
                "drag_underestimated",
                "margin_covers_solar_maximum",
                Some("defeater")
            ),
            ("orbit_kept", "thrust_sufficient", None),
            ("orbit_kept", "propellant_sufficient", None),
            ("orbit_kept", "drag_model_valid", None),
            ("orbit_kept", "drag_underestimated", Some("defeater")),
            (
                "propellant_sufficient",
                "leak_rate_unknown",
                Some("defeater")
            ),
            ("thrust_sufficient", "thruster_qualified", None),
            ("thrust_sufficient", "valve_sticks", Some("defeater")),
            (
                "thruster_qualified",
                "test_at_room_temperature",
                Some("defeater")
            ),
        ]
    );
    // Every block is exported, the ones only a `defeaters:` list names too.
    let nodes = elements.len() - edges(&elements).len();
    assert_eq!(nodes, 11);
}

#[test]
fn a_block_that_names_one_block_in_both_lists_exports_two_edges_with_two_ids() {
    // Arrange: written to a temporary directory. No objective reaches
    // `orphan`, so it is on neither side and the check passes with the
    // warning; a block an objective reaches is rejected before any export.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\n\n\
         [values]\nfiles = []\n",
    )
    .expect("write inka.toml");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(
        dir.path().join("argument/main.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: a\n}\n\n\
         fiat a {\n    ```\n    a supported leaf\n    ```\n}\n\n\
         structure orphan {\n    ```\n    listed by nothing\n    ```\n    supporters: x\n    \
         defeaters: x\n}\n\n\
         fiat x {\n    ```\n    named twice\n    ```\n}\n",
    )
    .expect("write the argument");

    // Act
    let assert = inka()
        .arg("export")
        .arg(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("unreachable"));
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).expect("UTF-8");
    let elements: Vec<Value> = serde_json::from_str(&stdout).expect("valid JSON");

    // Assert: every element has an id of its own, and a supporter edge is
    // spelled as it always was.
    let ids: Vec<&str> = elements
        .iter()
        .map(|element| element["data"]["id"].as_str().expect("ids are strings"))
        .collect();
    let mut distinct = ids.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}");
    assert!(ids.contains(&"orphan->x"), "{ids:?}");
    assert!(ids.contains(&"orphan~>x"), "{ids:?}");
    assert!(ids.contains(&"root->a"), "{ids:?}");
}

#[test]
fn an_argument_without_defeaters_exports_no_kind() {
    for fixture in ["aocs", "dogfood"] {
        let elements = elements(fixture);
        assert!(
            edges(&elements)
                .iter()
                .all(|(_, _, kind)| matches!(kind, None | Some("reference"))),
            "{fixture}: a supporter edge carries no `kind`, and no edge is to a defeater"
        );
    }
}

#[test]
fn an_argument_with_a_node_on_both_sides_exports_nothing() {
    inka()
        .current_dir(local_fixture("both-sides"))
        .args(["export", "."])
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("reachable on both sides"));
}

#[test]
fn path_defaults_to_the_current_directory() {
    inka()
        .current_dir(workspace_fixture("dogfood"))
        .arg("export")
        .assert()
        .success()
        .stderr("")
        .stdout(predicate::str::starts_with("[\n"));
}

#[test]
fn an_argument_that_fails_the_check_exports_nothing() {
    // Arrange & Act: the same fixture `inka check` rejects for a dangling
    // reference. An export of part of an argument would be indistinguishable
    // from a smaller argument, so nothing is written at all.
    inka()
        .current_dir(local_fixture("undefined-reference"))
        .args(["export", "."])
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("undefined reference"));
}

#[test]
fn a_project_without_an_objective_exports_nothing() {
    inka()
        .current_dir(local_fixture("no-objective"))
        .args(["export", "."])
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("no objective block found"));
}

#[test]
fn a_warning_does_not_stop_the_export() {
    // The unreachable-node fixture is well-formed but suspicious: it warns on
    // stderr and still exports, exactly as `inka check` still exits 0.
    inka()
        .current_dir(local_fixture("unreachable"))
        .args(["export", "."])
        .assert()
        .success()
        .stdout(predicate::str::starts_with("[\n"))
        .stderr(predicate::str::contains("unreachable"));
}

#[test]
fn missing_manifest_reports_a_structural_error() {
    inka()
        .arg("export")
        .arg(workspace_fixture("aocs").join("argument"))
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("inka.toml"));
}
