//! Protocol-level tests for hover, goto definition, references, and rename —
//! including the demo the full-plan names: renaming a block id invalidates
//! nothing, because ids are filing, not contract.

use std::path::{Path, PathBuf};

use lsp_types::request::{GotoDefinition, HoverRequest, PrepareRenameRequest, References, Rename};
use lsp_types::{
    GotoDefinitionResponse, Hover, HoverContents, Location, Position, PrepareRenameResponse, Range,
    TextEdit, Uri, WorkspaceEdit,
};

use inka_core::hash::LocalView;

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
fn rename_rewrites_sources_and_no_record_and_loses_no_acceptance() {
    // Arrange: every node accepted the way the served page records it.
    let (temp, a, b) = two_file_project();
    let argument = inka_core::argument::load_argument(temp.path()).expect("the project loads");
    for node in &argument.view.nodes {
        let hash = LocalView::of_node(&argument.view, node, None)
            .expect("nodes here carry no evidence")
            .view_hash();
        let response = inka_core::wire::decide(
            temp.path(),
            "alice",
            inka_core::wire::DecisionRequest {
                target: Some(node.id.clone()),
                view_hash: Some(hash.to_string()),
                side: node.side,
                decision: inka_core::wire::DecisionData::Accept { comment: None },
            },
            "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
            inka_core::identity::Issuers::shipped(),
            None,
        );
        assert!(
            matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
            "{}",
            node.id
        );
    }
    let established = || {
        let inka_core::wire::Page::Argument(snapshot) =
            inka_core::wire::page(temp.path(), None, inka_core::identity::Issuers::shipped())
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
    // ...not a byte of a record changed...
    assert_eq!(
        std::fs::read(&records).expect("the records"),
        records_before
    );
    // ...and the acceptance addressed to `leaf` counts for `sheet`: it is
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
        inka_core::wire::DecisionRequest {
            target: Some(id.to_owned()),
            view_hash: Some(hash.to_string()),
            side: node.side,
            decision,
        },
        "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
        inka_core::identity::Issuers::shipped(),
        None,
    );
    assert!(
        matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
        "{id}"
    );
}

fn accept(root: &Path, approver: &str, id: &str) {
    let decision = inka_core::wire::DecisionData::Accept { comment: None };
    decide(root, approver, id, decision);
}

fn hold(root: &Path, approver: &str, id: &str) {
    let decision = inka_core::wire::DecisionData::Hold {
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
    let records = inka_core::records::load(
        &inka_core::records::store_dir(root, format),
        format,
        inka_core::identity::Issuers::shipped(),
    )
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
    inka_core::eval::evaluate(
        &argument.view,
        &argument.manifest.phases,
        argument.policy.as_ref(),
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
                Some((by.reviewer.clone(), target.clone()))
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
fn after_a_rename_no_file_under_records_differs_and_the_acceptances_still_count() {
    // Arrange: every node accepted, by two approvers, with the views stored.
    let (temp, file) = chain_project();
    for approver in ["alice", "bob"] {
        for id in ["leaf", "mid", "root"] {
            accept(temp.path(), approver, id);
        }
    }
    assert_eq!(established_ids(temp.path()), ["leaf", "mid", "root"]);
    // Any one acceptance establishes a node, so each approver is looked at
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
    // ...and the acceptances addressed to `leaf` count for `sheet`, as those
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
    // Arrange: every node accepted, and a hold on `leaf`.
    let (temp, file) = chain_project();
    for id in ["leaf", "mid", "root"] {
        accept(temp.path(), "alice", id);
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
    // Arrange: every node accepted, and a hold on `leaf`.
    let (temp, file) = chain_project();
    for id in ["leaf", "mid", "root"] {
        accept(temp.path(), "alice", id);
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

/// The files of [`namespaced_project`], by their path under `argument/`.
///
/// Three blocks have `bus` as the last segment of their id: `bus` at the
/// root, `power::bus`, and nothing else names either by accident — `::bus`
/// from inside a namespace is the one at the root.
const NAMESPACED: &[(&str, &str)] = &[
    (
        "a.inka",
        concat!(
            "objective root {\n  ```\n  ok\n  ```\n",
            "  supporters: power::bus, power::user, power::eps::cell, thermal::heater, bus\n}\n\n",
            "fiat bus {\n  ```\n  the bus at the root\n  ```\n}\n",
        ),
    ),
    (
        "power/bus.inka",
        concat!(
            "structure bus {\n  ```\n  the power bus\n  ```\n  supporters: load\n}\n\n",
            "fiat load {\n  ```\n  the load\n  ```\n}\n",
        ),
    ),
    (
        "power/user.inka",
        "structure user {\n  ```\n  uses the bus\n  ```\n  supporters: bus\n}\n",
    ),
    (
        "power/eps/cell.inka",
        concat!(
            "structure cell {\n  ```\n  a cell\n  ```\n  supporters: pack, power::bus\n}\n\n",
            "fiat pack {\n  ```\n  the pack\n  ```\n}\n",
        ),
    ),
    (
        "thermal/heater.inka",
        "structure heater {\n  ```\n  heats\n  ```\n  supporters: power::bus, ::bus\n}\n",
    ),
];

/// A project with blocks at the root, in `power`, in `power::eps` and in
/// `thermal`, where `power::bus` is named in every form a reference takes.
fn namespaced_project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
    for (name, text) in NAMESPACED {
        let path = temp.path().join("argument").join(name);
        std::fs::create_dir_all(path.parent().expect("a file under argument/")).expect("its dir");
        std::fs::write(path, text).expect("an argument file");
    }
    inka_core::project::load_project(temp.path())
        .result
        .expect("the project loads");
    temp
}

fn namespaced_text(file: &str) -> &'static str {
    NAMESPACED
        .iter()
        .find(|(name, _)| *name == file)
        .map(|(_, text)| *text)
        .expect("a file of the namespaced project")
}

fn position_at(text: &str, offset: usize) -> Position {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let column = offset - before.rfind('\n').map_or(0, |newline| newline + 1);
    Position::new(
        u32::try_from(line).expect("a short file"),
        u32::try_from(column).expect("a short line"),
    )
}

/// The range of the last `segment.len()` bytes of the one place `written`
/// stands in `file` of the namespaced project: `("…: power::bus", "bus")` is
/// the `bus` of that reference, without its `power::`.
fn segment(file: &str, written: &str, segment: &str) -> Range {
    let text = namespaced_text(file);
    assert_eq!(text.matches(written).count(), 1, "`{written}` in {file}");
    assert!(written.ends_with(segment));
    let end = text.find(written).expect("written once") + written.len();
    Range::new(
        position_at(text, end - segment.len()),
        position_at(text, end),
    )
}

/// One edit per entry: the file under `argument/`, the range, the new text.
type Edits = Vec<(String, Range, String)>;

/// The edits of a rename, sorted by file and place.
fn edits_of(edit: &WorkspaceEdit) -> Edits {
    // See `apply` for the lint.
    #[allow(clippy::mutable_key_type)]
    let changes = edit.changes.as_ref().expect("edits use the changes form");
    let mut edits: Edits = Vec::new();
    for (uri, file_edits) in changes {
        let path = path_of(uri);
        let under: Vec<String> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let argument = under
            .iter()
            .rposition(|part| part == "argument")
            .expect("an argument file");
        let name = under[argument + 1..].join("/");
        for file_edit in file_edits {
            edits.push((name.clone(), file_edit.range, file_edit.new_text.clone()));
        }
    }
    edits.sort_by_key(|(name, range, _)| (name.clone(), range.start.line, range.start.character));
    edits
}

fn expected(mut edits: Vec<(&str, Range)>, new: &str) -> Edits {
    edits.sort_by_key(|(name, range)| (*name, range.start.line, range.start.character));
    edits
        .into_iter()
        .map(|(name, range)| (name.to_owned(), range, new.to_owned()))
        .collect()
}

/// Asks for a rename with the cursor one character into `range` of `file`.
fn request_rename(
    client: &Client,
    id: i32,
    root: &Path,
    file: &str,
    range: Range,
    new: &str,
) -> lsp_server::Response {
    let uri = uri_of(&root.join("argument").join(file));
    client.request::<Rename>(
        id,
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": range.start.line, "character": range.start.character + 1 },
            "newName": new,
        }),
    );
    client.receive_response(id)
}

fn renamed(response: lsp_server::Response) -> Edits {
    let edit: WorkspaceEdit =
        serde_json::from_value(response.response_result.expect("the rename succeeds"))
            .expect("a workspace edit");
    edits_of(&edit)
}

fn refusal(response: lsp_server::Response) -> String {
    response
        .response_result
        .expect_err("the rename is refused")
        .message
}

/// Every place `power::bus` is written in the namespaced project, as the
/// range of its last segment: the definition, the reference from its own
/// namespace, and the references by the full name from the root, from a
/// namespace under its own and from another namespace.
fn power_bus_segments() -> Vec<(&'static str, Range)> {
    vec![
        (
            "power/bus.inka",
            segment("power/bus.inka", "structure bus", "bus"),
        ),
        (
            "power/user.inka",
            segment("power/user.inka", "supporters: bus", "bus"),
        ),
        ("a.inka", segment("a.inka", "supporters: power::bus", "bus")),
        (
            "power/eps/cell.inka",
            segment("power/eps/cell.inka", "pack, power::bus", "bus"),
        ),
        (
            "thermal/heater.inka",
            segment("thermal/heater.inka", "supporters: power::bus", "bus"),
        ),
    ]
}

#[test]
fn renaming_a_namespaced_block_at_its_definition_rewrites_each_reference_as_written() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let definition = segment("power/bus.inka", "structure bus", "bus");

    // Act
    let response = request_rename(
        &client,
        2,
        temp.path(),
        "power/bus.inka",
        definition,
        "rail",
    );
    let edit: WorkspaceEdit =
        serde_json::from_value(response.response_result.expect("the rename succeeds"))
            .expect("a workspace edit");

    // Assert: the last segment is replaced at the definition and at every
    // reference, and nowhere else — `bus` at the root and `::bus` are another
    // block's.
    assert_eq!(edits_of(&edit), expected(power_bus_segments(), "rail"));

    // Applied, each reference keeps the form it was written in.
    apply(&edit);
    let read = |file: &str| {
        std::fs::read_to_string(temp.path().join("argument").join(file)).expect("an argument file")
    };
    assert!(read("power/bus.inka").starts_with("structure rail {"));
    assert!(read("power/user.inka").contains("supporters: rail\n"));
    assert!(read("a.inka").contains(
        "supporters: power::rail, power::user, power::eps::cell, thermal::heater, bus\n"
    ));
    assert!(read("a.inka").contains("fiat bus {"));
    assert!(read("power/eps/cell.inka").contains("supporters: pack, power::rail\n"));
    assert!(read("thermal/heater.inka").contains("supporters: power::rail, ::bus\n"));

    // And every reference still names a block: the project has `power::rail`
    // with its four references, and no `power::bus`.
    let project = inka_core::project::load_project(temp.path())
        .result
        .expect("the renamed project loads");
    let ids: Vec<&str> = project
        .blocks
        .iter()
        .map(|block| block.common().id.value.as_str())
        .collect();
    assert!(
        ids.contains(&"power::rail") && ids.contains(&"bus"),
        "{ids:?}"
    );
    assert!(!ids.contains(&"power::bus"), "{ids:?}");
    for block in &project.blocks {
        for entry in block.references() {
            assert!(ids.contains(&entry.id.value.as_str()), "{}", entry.id.value);
        }
    }

    client.shutdown();
}

#[test]
fn renaming_a_namespaced_block_from_any_form_of_reference_makes_the_same_edits() {
    // Arrange: the cursor on each place the block is written, and on the
    // qualifier of a reference by the full name as well.
    let temp = namespaced_project();
    let client = Client::start();
    let mut cursors = power_bus_segments();
    cursors.push(("a.inka", segment("a.inka", "supporters: power", "power")));

    for (id, (file, range)) in (2..).zip(cursors) {
        // Act
        let edits = renamed(request_rename(
            &client,
            id,
            temp.path(),
            file,
            range,
            "rail",
        ));

        // Assert
        assert_eq!(edits, expected(power_bus_segments(), "rail"), "from {file}");
    }

    client.shutdown();
}

#[test]
fn prepare_rename_offers_the_last_segment_of_a_qualified_reference() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let mut cursors = power_bus_segments();
    cursors.push((
        "thermal/heater.inka",
        segment("thermal/heater.inka", ", ::bus", "bus"),
    ));

    for (id, (file, range)) in (2..).zip(cursors) {
        // Act: the cursor inside the last segment.
        let uri = uri_of(&temp.path().join("argument").join(file));
        client.request::<PrepareRenameRequest>(
            id,
            position_params(&uri, range.start.line, range.start.character + 1),
        );
        let prepared: PrepareRenameResponse =
            serde_json::from_value(result_of(&client, id)).expect("a range comes back");

        // Assert: the range holds the last segment and no qualifier.
        let PrepareRenameResponse::Range(offered) = prepared else {
            panic!("expected a plain range");
        };
        assert_eq!(offered, range, "in {file}");
    }

    // The cursor on the qualifier offers the last segment too.
    let uri = uri_of(&temp.path().join("argument/a.inka"));
    let qualifier = segment("a.inka", "supporters: power", "power");
    client.request::<PrepareRenameRequest>(
        20,
        position_params(&uri, qualifier.start.line, qualifier.start.character + 1),
    );
    let prepared: PrepareRenameResponse =
        serde_json::from_value(result_of(&client, 20)).expect("a range comes back");
    let PrepareRenameResponse::Range(offered) = prepared else {
        panic!("expected a plain range");
    };
    assert_eq!(offered, segment("a.inka", "supporters: power::bus", "bus"));

    client.shutdown();
}

#[test]
fn renaming_a_block_of_a_nested_namespace_rewrites_its_references() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let cell = vec![
        (
            "power/eps/cell.inka",
            segment("power/eps/cell.inka", "structure cell", "cell"),
        ),
        ("a.inka", segment("a.inka", "power::eps::cell", "cell")),
    ];
    let pack = vec![
        (
            "power/eps/cell.inka",
            segment("power/eps/cell.inka", "fiat pack", "pack"),
        ),
        (
            "power/eps/cell.inka",
            segment("power/eps/cell.inka", "supporters: pack", "pack"),
        ),
    ];

    // Act: `power::eps::cell` from its definition and from the reference by
    // its full name, `power::eps::pack` from the unqualified reference.
    let from_definition = renamed(request_rename(
        &client,
        2,
        temp.path(),
        cell[0].0,
        cell[0].1,
        "c1",
    ));
    let from_reference = renamed(request_rename(
        &client,
        3,
        temp.path(),
        cell[1].0,
        cell[1].1,
        "c1",
    ));
    let unqualified = renamed(request_rename(
        &client,
        4,
        temp.path(),
        pack[1].0,
        pack[1].1,
        "p1",
    ));

    // Assert
    assert_eq!(from_definition, expected(cell.clone(), "c1"));
    assert_eq!(from_reference, expected(cell, "c1"));
    assert_eq!(unqualified, expected(pack, "p1"));

    client.shutdown();
}

#[test]
fn renaming_onto_another_block_of_the_same_namespace_is_refused() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let definition = segment("power/bus.inka", "structure bus", "bus");
    let reference = segment("thermal/heater.inka", "supporters: power::bus", "bus");

    // Act: onto `power::load`, from the definition and from a reference.
    let at_definition = refusal(request_rename(
        &client,
        2,
        temp.path(),
        "power/bus.inka",
        definition,
        "load",
    ));
    let at_reference = refusal(request_rename(
        &client,
        3,
        temp.path(),
        "thermal/heater.inka",
        reference,
        "load",
    ));
    // A name taken in another namespace only is free in this one: `root` at
    // the root, `cell` in `power::eps`, `heater` in `thermal`.
    let free: Vec<Edits> = (4..)
        .zip(["root", "cell", "heater"])
        .map(|(id, new)| {
            renamed(request_rename(
                &client,
                id,
                temp.path(),
                "power/bus.inka",
                definition,
                new,
            ))
        })
        .collect();

    // Assert
    assert_eq!(at_definition, "`power::load` is already defined");
    assert_eq!(at_reference, "`power::load` is already defined");
    for (edits, new) in free.iter().zip(["root", "cell", "heater"]) {
        assert_eq!(edits, &expected(power_bus_segments(), new));
    }

    client.shutdown();
}

#[test]
fn renaming_a_namespaced_block_to_the_name_it_has_changes_nothing() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let definition = segment("power/bus.inka", "structure bus", "bus");
    let reference = segment("thermal/heater.inka", "supporters: power::bus", "bus");

    // Act: the last segment it has already, from the definition and from a
    // qualified reference.
    let at_definition =
        request_rename(&client, 2, temp.path(), "power/bus.inka", definition, "bus");
    let at_reference = request_rename(
        &client,
        3,
        temp.path(),
        "thermal/heater.inka",
        reference,
        "bus",
    );

    // Assert: a success with no edit, and no refusal.
    for response in [at_definition, at_reference] {
        let result = response.response_result.expect("the rename is not refused");
        assert_eq!(result, serde_json::Value::Null);
    }
}

#[test]
fn a_new_name_with_a_namespace_is_refused() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let namespaced = segment("power/bus.inka", "structure bus", "bus");
    let at_root = segment("a.inka", "fiat bus", "bus");

    // Act: into another namespace, the full name in its own namespace, and
    // a block at the root into a namespace.
    let moved = refusal(request_rename(
        &client,
        2,
        temp.path(),
        "power/bus.inka",
        namespaced,
        "thermal::bus",
    ));
    let full = refusal(request_rename(
        &client,
        3,
        temp.path(),
        "power/bus.inka",
        namespaced,
        "power::rail",
    ));
    let from_root = refusal(request_rename(
        &client,
        4,
        temp.path(),
        "a.inka",
        at_root,
        "power::rail",
    ));

    // Assert
    assert_eq!(
        moved,
        "`thermal::bus` names a namespace; a rename changes the last segment of an id (`bus`) and does not move a block between namespaces"
    );
    assert!(
        full.contains("does not move a block between namespaces"),
        "{full}"
    );
    assert!(
        from_root.contains("does not move a block between namespaces"),
        "{from_root}"
    );

    client.shutdown();
}

#[test]
fn renaming_a_block_at_the_root_leaves_its_namesake_in_a_namespace_alone() {
    // Arrange
    let temp = namespaced_project();
    let client = Client::start();
    let root_bus = vec![
        ("a.inka", segment("a.inka", "fiat bus", "bus")),
        ("a.inka", segment("a.inka", "thermal::heater, bus", "bus")),
        (
            "thermal/heater.inka",
            segment("thermal/heater.inka", ", ::bus", "bus"),
        ),
    ];

    // Act: from the definition and from `::bus` inside a namespace; and onto
    // `load`, which only `power` has.
    let from_definition = renamed(request_rename(
        &client,
        2,
        temp.path(),
        "a.inka",
        root_bus[0].1,
        "main",
    ));
    let from_prefixed = renamed(request_rename(
        &client,
        3,
        temp.path(),
        "thermal/heater.inka",
        root_bus[2].1,
        "main",
    ));
    let onto_load = renamed(request_rename(
        &client,
        4,
        temp.path(),
        "a.inka",
        root_bus[0].1,
        "load",
    ));
    let onto_root = refusal(request_rename(
        &client,
        5,
        temp.path(),
        "a.inka",
        root_bus[0].1,
        "root",
    ));

    // Assert: `power::bus` and its references are untouched, and the `::`
    // written before a reference stays.
    assert_eq!(from_definition, expected(root_bus.clone(), "main"));
    assert_eq!(from_prefixed, expected(root_bus.clone(), "main"));
    assert_eq!(onto_load, expected(root_bus, "load"));
    assert_eq!(onto_root, "`root` is already defined");

    client.shutdown();
}
