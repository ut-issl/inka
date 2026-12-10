//! Protocol-level tests for hover, goto definition, references, and rename —
//! including the demo the full-plan names: renaming a block id invalidates
//! nothing, because ids are filing, not contract.

use std::path::{Path, PathBuf};

use lsp_types::request::{GotoDefinition, HoverRequest, PrepareRenameRequest, References, Rename};
use lsp_types::{
    GotoDefinitionResponse, Hover, HoverContents, Location, Position, PrepareRenameResponse, Range,
    TextEdit, Uri, WorkspaceEdit,
};

use inka_core::approvals::{self, APPROVALS_DIR};
use inka_core::eval::evaluate;
use inka_core::graph::Graph;
use inka_core::hash::LocalView;
use inka_core::project::load_project;
use inka_core::record::{Record, RecordFields, Target};
use inka_core::storage::WorkingTree;
use inka_core::view::ArgumentView;

mod common;
use common::{Client, MANIFEST, path_of, uri_of};

const ROOT_FILE: &str = "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n";
const LEAF_FILE: &str = "fiat leaf {\n  ```\n  accepted\n  ```\n}\n";

/// A two-file project: `root` in a.inka referencing `leaf` defined in b.inka.
fn two_file_project() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
    let a = temp.path().join("argument/a.inka");
    let b = temp.path().join("argument/b.inka");
    std::fs::write(&a, ROOT_FILE).expect("a.inka");
    std::fs::write(&b, LEAF_FILE).expect("b.inka");
    (temp, a, b)
}

fn position_params(uri: &Uri, line: u32, character: u32) -> serde_json::Value {
    serde_json::json!({
        "textDocument": { "uri": uri },
        "position": { "line": line, "character": character },
    })
}

fn result_of(client: &Client, id: i32) -> serde_json::Value {
    client
        .receive_response(id)
        .response_result
        .expect("the request succeeds")
}

#[test]
fn hover_on_a_reference_shows_the_referenced_contract() {
    // Arrange
    let (_temp, a, _b) = two_file_project();
    let uri = uri_of(&a);
    let client = Client::start();

    // Act: hover inside `leaf` on the supporters line.
    client.request::<HoverRequest>(2, position_params(&uri, 4, 15));
    let hover: Hover = serde_json::from_value(result_of(&client, 2)).expect("a hover comes back");

    // Assert
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("expected markup hover contents");
    };
    assert!(markup.value.contains("**fiat** `leaf`"), "{}", markup.value);
    assert!(markup.value.contains("accepted"), "{}", markup.value);

    client.shutdown();
}

#[test]
fn goto_definition_jumps_from_a_reference_into_the_defining_file() {
    // Arrange
    let (_temp, a, b) = two_file_project();
    let client = Client::start();

    // Act
    client.request::<GotoDefinition>(2, position_params(&uri_of(&a), 4, 15));
    let response: GotoDefinitionResponse =
        serde_json::from_value(result_of(&client, 2)).expect("a definition comes back");

    // Assert: the id token of `fiat leaf {` in b.inka.
    let GotoDefinitionResponse::Scalar(location) = response else {
        panic!("expected one definition location");
    };
    assert_eq!(location.uri, uri_of(&b));
    assert_eq!(
        location.range,
        Range::new(Position::new(0, 5), Position::new(0, 9))
    );

    client.shutdown();
}

#[test]
fn references_list_every_site_and_the_declaration_on_request() {
    // Arrange
    let (_temp, a, b) = two_file_project();
    let client = Client::start();

    // Act: references from the definition, declaration included.
    client.request::<References>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&b) },
            "position": { "line": 0, "character": 6 },
            "context": { "includeDeclaration": true },
        }),
    );
    let locations: Vec<Location> =
        serde_json::from_value(result_of(&client, 2)).expect("locations come back");

    // Assert: the supporters entry in a.inka and the declaration in b.inka.
    assert_eq!(locations.len(), 2);
    assert!(locations.iter().any(|location| location.uri == uri_of(&a)
        && location.range == Range::new(Position::new(4, 14), Position::new(4, 18))));
    assert!(locations.iter().any(|location| location.uri == uri_of(&b)
        && location.range == Range::new(Position::new(0, 5), Position::new(0, 9))));

    client.shutdown();
}

#[test]
fn prepare_rename_offers_the_identifier_and_refuses_prose() {
    // Arrange
    let (_temp, _a, b) = two_file_project();
    let uri = uri_of(&b);
    let client = Client::start();

    // Act & Assert: on the id, the range comes back.
    client.request::<PrepareRenameRequest>(2, position_params(&uri, 0, 6));
    let prepared: PrepareRenameResponse =
        serde_json::from_value(result_of(&client, 2)).expect("a range comes back");
    let PrepareRenameResponse::Range(range) = prepared else {
        panic!("expected a plain range");
    };
    assert_eq!(range, Range::new(Position::new(0, 5), Position::new(0, 9)));

    // On the `fiat` keyword, there is nothing to rename.
    client.request::<PrepareRenameRequest>(3, position_params(&uri, 0, 1));
    assert_eq!(result_of(&client, 3), serde_json::Value::Null);

    client.shutdown();
}

#[test]
fn rename_to_an_existing_id_is_refused_with_the_reason() {
    // Arrange
    let (_temp, _a, b) = two_file_project();
    let client = Client::start();

    // Act
    client.request::<Rename>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&b) },
            "position": { "line": 0, "character": 6 },
            "newName": "root",
        }),
    );
    let error = client
        .receive_response(2)
        .response_result
        .expect_err("the collision is refused");

    // Assert
    assert!(
        error.message.contains("already defined"),
        "{}",
        error.message
    );

    client.shutdown();
}

#[test]
fn rename_rewrites_sources_and_approvals_and_invalidates_nothing() {
    // Arrange: an argument fully approved by two approvers — the established
    // count is the thing the rename must not move.
    let (temp, a, b) = two_file_project();
    approve_all(temp.path(), "alice");
    approve_all(temp.path(), "bob");
    assert_eq!(established(temp.path()), 2, "both nodes start established");
    let client = Client::start();

    // Act: rename `leaf` to `sheet` from a *reference* site.
    client.request::<Rename>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&a) },
            "position": { "line": 4, "character": 15 },
            "newName": "sheet",
        }),
    );
    let edit: WorkspaceEdit =
        serde_json::from_value(result_of(&client, 2)).expect("a workspace edit comes back");
    client.shutdown();
    apply(&edit);

    // Assert: the definition, the reference, and both approvers' records all
    // moved to the new name...
    assert!(
        std::fs::read_to_string(&b)
            .expect("b.inka")
            .starts_with("fiat sheet {")
    );
    assert!(
        std::fs::read_to_string(&a)
            .expect("a.inka")
            .contains("supporters: sheet")
    );
    for approver in ["alice", "bob"] {
        let records =
            std::fs::read_to_string(temp.path().join(format!("approvals/{approver}.jsonl")))
                .expect("approvals");
        assert!(records.contains("\"target\":\"fiat:sheet\""), "{records}");
        assert!(!records.contains("leaf"), "{records}");
    }

    // ...and nothing needed re-approval: ids are filing, not contract.
    assert_eq!(
        established(temp.path()),
        2,
        "the rename invalidated nothing"
    );
}

#[test]
fn in_a_project_of_format_2_rename_rewrites_sources_and_no_record_and_loses_no_approval() {
    // Arrange: v1 records left under `approvals/` from before the project
    // moved to format 2, which name `leaf` and are read by nothing...
    let (temp, a, b) = two_file_project();
    approve_all(temp.path(), "carol");
    let leftover = temp.path().join("approvals/carol.jsonl");
    let leftover_before = std::fs::read(&leftover).expect("the leftover records");
    assert!(String::from_utf8_lossy(&leftover_before).contains("\"target\":\"fiat:leaf\""));
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    // ...and every node approved the way the served page records it.
    let argument = inka_core::argument::load_argument(temp.path()).expect("the project loads");
    for node in &argument.view.nodes {
        let hash = LocalView::of_node(&argument.view, node, None)
            .expect("nodes here carry no evidence")
            .view_hash();
        let response = inka_core::wire::decide(
            temp.path(),
            "alice",
            None,
            inka_core::wire::DecisionRequest {
                target: Some(node.id.clone()),
                view_hash: Some(hash.to_string()),
                side: node.side,
                decision: inka_core::wire::DecisionData::Approve { comment: None },
            },
            "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
        );
        assert!(
            matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
            "{}",
            node.id
        );
    }
    let established = || {
        let inka_core::wire::Page::Argument(snapshot) = inka_core::wire::page(temp.path(), None)
        else {
            panic!("the project presents");
        };
        snapshot.established
    };
    assert_eq!(established(), 2, "both nodes start established");
    let records = temp.path().join("records/alice.jsonl");
    let records_before = std::fs::read(&records).expect("the records");
    assert!(String::from_utf8_lossy(&records_before).contains("\"target\":\"fiat:leaf\""));
    let client = Client::start();

    // Act: rename `leaf` to `sheet` from a reference site.
    client.request::<Rename>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&a) },
            "position": { "line": 4, "character": 15 },
            "newName": "sheet",
        }),
    );
    let edit: WorkspaceEdit =
        serde_json::from_value(result_of(&client, 2)).expect("a workspace edit comes back");
    client.shutdown();

    // Assert: the edit is of the two sources and nothing else...
    #[allow(clippy::mutable_key_type)]
    let changes = edit.changes.as_ref().expect("edits use the changes form");
    let mut edited: Vec<&str> = changes.keys().map(|uri| uri.as_str()).collect();
    edited.sort_unstable();
    assert_eq!(edited, [uri_of(&a).as_str(), uri_of(&b).as_str()]);
    apply(&edit);
    assert!(
        std::fs::read_to_string(&b)
            .expect("b.inka")
            .starts_with("fiat sheet {")
    );
    assert!(
        std::fs::read_to_string(&a)
            .expect("a.inka")
            .contains("supporters: sheet")
    );
    // ...not a byte of a record changed, of this format or of the other...
    assert_eq!(
        std::fs::read(&records).expect("the records"),
        records_before
    );
    assert_eq!(
        std::fs::read(&leftover).expect("the leftover records"),
        leftover_before
    );
    // ...and the approval addressed to `leaf` counts for `sheet`: it is
    // matched by what it was made on.
    assert_eq!(established(), 2, "the rename invalidated nothing");
}

#[test]
fn a_duplicated_id_refuses_rename_and_lists_every_definition() {
    // Arrange: `leaf` defined in b.inka and again in c.inka — broken, but it
    // still loads and navigation still answers.
    let (_temp, a, b) = two_file_project();
    let c = b.with_file_name("c.inka");
    std::fs::write(&c, "fiat leaf {\n  ```\n  twin\n  ```\n}\n").expect("c.inka");
    let client = Client::start();

    // Act & Assert: goto definition from the reference lists both twins.
    client.request::<GotoDefinition>(2, position_params(&uri_of(&a), 4, 15));
    let response: GotoDefinitionResponse =
        serde_json::from_value(result_of(&client, 2)).expect("definitions come back");
    let GotoDefinitionResponse::Array(locations) = response else {
        panic!("expected every definition, got {response:?}");
    };
    assert_eq!(locations.len(), 2);

    // Rename is refused: any edit would mix the two nodes' references.
    client.request::<Rename>(
        3,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&b) },
            "position": { "line": 0, "character": 6 },
            "newName": "sheet",
        }),
    );
    let error = client
        .receive_response(3)
        .response_result
        .expect_err("ambiguous rename is refused");
    assert!(
        error.message.contains("defined more than once"),
        "{}",
        error.message
    );

    client.shutdown();
}

/// Approves every node as `approver`, with hashes computed the way eval
/// computes them.
fn approve_all(root: &Path, approver: &str) {
    let project = load_project(root).result.expect("project loads");
    let graph = Graph::build(&project.blocks).expect("graph builds");
    let view = ArgumentView::build(&graph, &project.source_map);
    for node in &view.nodes {
        let hash = LocalView::of_node(&view, node, None)
            .expect("nodes here carry no evidence")
            .view_hash();
        let fields = RecordFields {
            target: Target::new(node.mode, &node.id).expect("valid target"),
            view_hash: hash,
            approver: approver.to_owned(),
            key_id: approver.to_owned(),
            timestamp: "2026-11-02T00:00:00Z".parse().expect("valid timestamp"),
            phase: "P0".to_owned(),
            until: None,
            policy_hash: None,
        };
        let record = Record::approve(fields, None).expect("valid record");
        approvals::append(&WorkingTree::new(root), &root.join(APPROVALS_DIR), &record)
            .expect("record appends");
    }
}

/// The established count of the project on disk, straight through core eval.
fn established(root: &Path) -> usize {
    let project = load_project(root).result.expect("project loads");
    let graph = Graph::build(&project.blocks).expect("graph builds");
    let view = ArgumentView::build(&graph, &project.source_map);
    let records = approvals::load_dir(&root.join(APPROVALS_DIR)).expect("records load");
    evaluate(&view, &project.manifest.phases, &records, &project.evidence)
        .expect("eval runs")
        .established_count()
}

/// Applies a workspace edit to the files on disk, the way an editor would.
/// Test content is ASCII, so UTF-16 columns equal byte columns.
fn apply(edit: &WorkspaceEdit) {
    // `Uri` hashes by its string; the interior mutability clippy sees is a
    // parse cache inside fluent-uri, and `WorkspaceEdit` fixes this key type.
    #[allow(clippy::mutable_key_type)]
    let changes = edit.changes.as_ref().expect("edits use the changes form");
    for (uri, edits) in changes {
        let path = path_of(uri);
        let mut text = std::fs::read_to_string(&path).expect("edited file exists");
        let mut ordered: Vec<&TextEdit> = edits.iter().collect();
        ordered.sort_by_key(|edit| (edit.range.start.line, edit.range.start.character));
        for edit in ordered.into_iter().rev() {
            let start = byte_offset(&text, edit.range.start);
            let end = byte_offset(&text, edit.range.end);
            text.replace_range(start..end, &edit.new_text);
        }
        std::fs::write(path, text).expect("edited file writes back");
    }
}

fn byte_offset(text: &str, position: Position) -> usize {
    let line_start = text
        .split_inclusive('\n')
        .take(position.line as usize)
        .map(str::len)
        .sum::<usize>();
    line_start + position.character as usize
}

/// `root` rests on `mid`, which rests on `leaf`: a hold on `leaf` has two
/// nodes above it, of which `mid` is the nearest.
const CHAIN: &str = concat!(
    "objective root {\n  ```\n  ok\n  ```\n  supporters: mid\n}\n\n",
    "structure mid {\n  ```\n  by parts\n  ```\n  supporters: leaf\n}\n\n",
    "fiat leaf {\n  ```\n  accepted\n  ```\n}\n",
);

/// The line of `fiat leaf {` in [`CHAIN`].
const LEAF_LINE: u32 = 14;

/// A project of format 2 with [`CHAIN`] in one file.
fn chain_project() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let file = temp.path().join("argument/a.inka");
    std::fs::write(&file, CHAIN).expect("a.inka");
    (temp, file)
}

/// Records `decision` of `approver` on the node `id`, as the served page
/// does: on the local view the node has now.
fn decide(root: &Path, approver: &str, id: &str, decision: inka_core::wire::DecisionData) {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    let node = argument
        .view
        .nodes
        .iter()
        .find(|node| node.id == id)
        .expect("the node is there");
    let hash = LocalView::of_node(&argument.view, node, None)
        .expect("nodes here carry no evidence")
        .view_hash();
    let response = inka_core::wire::decide(
        root,
        approver,
        None,
        inka_core::wire::DecisionRequest {
            target: Some(id.to_owned()),
            view_hash: Some(hash.to_string()),
            side: node.side,
            decision,
        },
        "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
    );
    assert!(
        matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
        "{id}"
    );
}

fn approve(root: &Path, approver: &str, id: &str) {
    let decision = inka_core::wire::DecisionData::Approve { comment: None };
    decide(root, approver, id, decision);
}

fn hold(root: &Path, approver: &str, id: &str) {
    let decision = inka_core::wire::DecisionData::Decline {
        comment: "not as it stands".to_owned(),
    };
    decide(root, approver, id, decision);
}

/// The evaluation of the project of format 2 on disk, straight through the
/// core.
fn evaluation(root: &Path) -> inka_core::eval::Evaluation {
    evaluation_of(root, None)
}

/// As [`evaluation`], on the records of `approver` alone when one is named:
/// what that approver's records establish without anyone else's.
fn evaluation_of(root: &Path, approver: Option<&str>) -> inka_core::eval::Evaluation {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    let format = argument.view.format;
    let records = inka_core::records::load(&inka_core::records::store_dir(root, format), format)
        .expect("the records load");
    let records = match (records, approver) {
        (inka_core::records::Records::V2(records), Some(approver)) => {
            let own: Vec<_> = records
                .into_iter()
                .filter(|record| record.approver() == approver)
                .collect();
            assert!(!own.is_empty(), "{approver} has records");
            inka_core::records::Records::V2(own)
        }
        (records, _) => records,
    };
    inka_core::eval::evaluate_records(
        &argument.view,
        &argument.manifest.phases,
        &records,
        &argument.evidence,
    )
    .expect("eval runs")
}

/// The ids of the established nodes, sorted.
fn established_ids(root: &Path) -> Vec<String> {
    established_ids_by(root, None)
}

/// The ids of the nodes the records of `approver` alone establish, sorted;
/// those of every approver when none is named.
fn established_ids_by(root: &Path, approver: Option<&str>) -> Vec<String> {
    let mut ids: Vec<String> = evaluation_of(root, approver)
        .nodes
        .into_iter()
        .filter(|node| node.established)
        .map(|node| node.id)
        .collect();
    ids.sort();
    ids
}

/// The holds the blame of the node `id` names, each as who placed it and
/// what it was addressed to; none when the node is not blamed for a hold.
fn holds_blamed_on(evaluation: &inka_core::eval::Evaluation, id: &str) -> Vec<(String, String)> {
    evaluation
        .blame
        .iter()
        .filter(|blame| blame.node == id)
        .flat_map(|blame| &blame.reasons)
        .filter_map(|reason| match reason {
            inka_core::eval::BlameReason::OnHold { by, target, .. } => {
                Some((by.clone(), target.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Every file under `records/`, by its path from there, with its bytes.
fn records_tree(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, top: &Path, files: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, top, files);
            } else {
                let below = path.strip_prefix(top).expect("under the top").to_owned();
                files.insert(below, std::fs::read(&path).expect("the file reads"));
            }
        }
    }
    let top = root.join("records");
    let mut files = std::collections::BTreeMap::new();
    walk(&top, &top, &mut files);
    files
}

/// Renames `leaf` in [`CHAIN`] to `new` through the language server, from
/// its definition, and applies the edit as an editor would.
fn rename_leaf(file: &Path, new: &str) {
    let client = Client::start();
    client.request::<Rename>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(file) },
            "position": { "line": LEAF_LINE, "character": 6 },
            "newName": new,
        }),
    );
    let edit: WorkspaceEdit =
        serde_json::from_value(result_of(&client, 2)).expect("a workspace edit comes back");
    client.shutdown();
    apply(&edit);
    let text = std::fs::read_to_string(file).expect("a.inka");
    assert!(text.contains(&format!("fiat {new} {{")), "{text}");
    assert!(text.contains(&format!("supporters: {new}\n")), "{text}");
    assert!(!text.contains("leaf"), "{text}");
}

#[test]
fn after_a_rename_no_file_under_records_differs_and_the_approvals_still_count() {
    // Arrange: every node approved, by two approvers, with the views stored.
    let (temp, file) = chain_project();
    for approver in ["alice", "bob"] {
        for id in ["leaf", "mid", "root"] {
            approve(temp.path(), approver, id);
        }
    }
    assert_eq!(established_ids(temp.path()), ["leaf", "mid", "root"]);
    // Any one approval establishes a node, so each approver is looked at
    // alone: the records of either establish every node.
    for approver in ["alice", "bob"] {
        assert_eq!(
            established_ids_by(temp.path(), Some(approver)),
            ["leaf", "mid", "root"],
            "{approver}"
        );
    }
    let before = records_tree(temp.path());
    assert!(
        before.len() > 2,
        "records and stored views: {:?}",
        before.keys()
    );

    // Act
    rename_leaf(&file, "sheet");

    // Assert: no file under `records/` is changed, added or removed...
    assert_eq!(records_tree(temp.path()), before);
    // ...and the approvals addressed to `leaf` count for `sheet`, as those
    // of the node that lists it count still.
    assert_eq!(established_ids(temp.path()), ["mid", "root", "sheet"]);
    // Those of each approver, not of one of the two: alone, the records of
    // either still establish every node.
    for approver in ["alice", "bob"] {
        assert_eq!(
            established_ids_by(temp.path(), Some(approver)),
            ["mid", "root", "sheet"],
            "{approver}"
        );
    }
}

#[test]
fn after_a_rename_that_leaves_the_text_alone_the_holds_still_block() {
    // Arrange: every node approved, and a hold on `leaf`.
    let (temp, file) = chain_project();
    for id in ["leaf", "mid", "root"] {
        approve(temp.path(), "alice", id);
    }
    assert_eq!(established_ids(temp.path()), ["leaf", "mid", "root"]);
    hold(temp.path(), "bob", "leaf");
    let held = evaluation(temp.path());
    assert_eq!(held.holds.len(), 1);
    assert_eq!(held.holds[0].in_force_on, ["leaf"]);
    assert_eq!(established_ids(temp.path()), [] as [&str; 0]);
    let before = records_tree(temp.path());

    // Act
    rename_leaf(&file, "sheet");

    // Assert: the records are as they were...
    assert_eq!(records_tree(temp.path()), before);
    // ...and the hold, which is addressed to `leaf`, is in force on `sheet`
    // and stops what it stopped.
    let after = evaluation(temp.path());
    assert_eq!(after.holds.len(), 1);
    assert_eq!(after.holds[0].id, held.holds[0].id);
    assert_eq!(after.holds[0].target, "fiat:leaf");
    assert_eq!(after.holds[0].in_force_on, ["sheet"]);
    assert!(!after.holds[0].fails);
    assert_eq!(established_ids(temp.path()), [] as [&str; 0]);
    // It is the hold that stops the renamed node: its blame names it.
    let on_hold = [("bob".to_owned(), "fiat:leaf".to_owned())];
    assert_eq!(holds_blamed_on(&held, "leaf"), on_hold);
    assert_eq!(holds_blamed_on(&after, "sheet"), on_hold);
}

#[test]
fn a_hold_on_a_node_whose_text_and_id_both_changed_moves_to_its_nearest_recorded_ancestor() {
    // Arrange: every node approved, and a hold on `leaf`.
    let (temp, file) = chain_project();
    for id in ["leaf", "mid", "root"] {
        approve(temp.path(), "alice", id);
    }
    hold(temp.path(), "bob", "leaf");
    let held = evaluation(temp.path());
    assert_eq!(held.holds[0].in_force_on, ["leaf"]);
    let before = records_tree(temp.path());

    // Act: the node is renamed, and its text is changed as well, so nothing
    // tells it from a new node.
    rename_leaf(&file, "sheet");
    let text = std::fs::read_to_string(&file).expect("a.inka");
    assert_eq!(text.matches("  accepted\n").count(), 1);
    std::fs::write(&file, text.replace("  accepted\n", "  accepted in part\n")).expect("a.inka");

    // Assert: the records are as they were...
    assert_eq!(records_tree(temp.path()), before);
    // ...and the hold is in force on the node that listed `leaf` when it
    // was placed, the nearest above it, and not on the one above that.
    let after = evaluation(temp.path());
    assert_eq!(after.holds.len(), 1);
    assert_eq!(after.holds[0].id, held.holds[0].id);
    assert_eq!(after.holds[0].in_force_on, ["mid"]);
    assert_eq!(after.holds[0].lost_at, [] as [&str; 0]);
    assert!(!after.holds[0].fails);
    let established = established_ids(temp.path());
    assert!(!established.iter().any(|id| id == "mid"), "{established:?}");
    // `mid` would not be established without the hold either, since what it
    // rests on has changed. That the hold is on it is in its blame, which
    // names the hold; the new node and the node above have none.
    assert_eq!(
        holds_blamed_on(&after, "mid"),
        [("bob".to_owned(), "fiat:leaf".to_owned())]
    );
    assert_eq!(holds_blamed_on(&after, "sheet"), []);
    assert_eq!(holds_blamed_on(&after, "root"), []);
}
