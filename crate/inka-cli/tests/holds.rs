//! Subprocess tests for the holds in force as `inka eval` and `inka review
//! --list` list them: a hold whose node is gone, a hold that fails the
//! overall result, the holds found by tag, and the form a program reads.
//!
//! The projects are written to a temporary directory: each test writes
//! records into its own.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    // No key of the person running the tests signs what they record.
    command.env(
        "INKA_CONFIG_DIR",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
    );
    command
}

/// `root` rests on `branch`, which rests on `leaf` and `twin`; `other` is a
/// claim of its own.
const ARGUMENT: &str = "objective root #mission {\n    ```\n    the root claim\n    ```\n    supporters: branch\n}\n\n\
     structure branch #mass {\n    ```\n    the branch claim\n    ```\n    supporters:\n        leaf,\n        twin\n}\n\n\
     fiat leaf #given #mass {\n    ```\n    the leaf is given\n    ```\n}\n\n\
     fiat twin #given {\n    ```\n    the twin is given\n    ```\n}\n\n\
     objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
     fiat kept {\n    ```\n    something else\n    ```\n}\n";

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"holds\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    write_argument(dir.path(), ARGUMENT);
    dir
}

fn write_argument(dir: &Path, argument: &str) {
    fs::write(dir.join("argument").join("arg.inka"), argument).expect("the argument writes");
}

fn review(dir: &Path, approver: &str) -> Command {
    let mut command = inka();
    command
        .arg("review")
        .arg("--path")
        .arg(dir)
        .arg("--as")
        .arg(approver);
    command
}

/// What `inka eval` prints for `dir` with `args`, and its exit code.
fn eval(dir: &Path, args: &[&str]) -> (String, i32) {
    let output = inka()
        .arg("eval")
        .arg(dir)
        .args(args)
        .output()
        .expect("inka eval runs");
    (
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code().expect("an exit code"),
    )
}

/// The report `inka eval --json` gives for `dir` with `args`.
fn report(dir: &Path, args: &[&str]) -> Value {
    let mut all = vec!["--json"];
    all.extend(args);
    serde_json::from_str(&eval(dir, &all).0).expect("the report is JSON")
}

/// What `inka review --list` prints for `approver` with `args`.
fn list(dir: &Path, approver: &str, args: &[&str]) -> String {
    let output = review(dir, approver)
        .arg("--list")
        .args(args)
        .output()
        .expect("inka review runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// Places a hold as `approver` on `target` and returns its identifier.
fn hold(dir: &Path, approver: &str, target: &str, comment: &str) -> String {
    let before = ids(dir);
    review(dir, approver)
        .args([target, "--hold", "--comment", comment])
        .assert()
        .success();
    ids(dir)
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the hold is reported")
}

/// The identifiers of the holds `inka eval --json` reports.
fn ids(dir: &Path) -> Vec<String> {
    report(dir, &[])["holds"]
        .as_array()
        .map(|holds| {
            holds
                .iter()
                .map(|hold| hold["id"].as_str().expect("an identifier").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_hold_whose_node_is_removed_is_listed_with_the_node_it_moved_to() {
    // Arrange: bob holds the leaf, which is then taken out of the branch.
    let dir = project();
    let path = dir.path();
    let id = hold(path, "bob", "leaf", "not given at all");
    let line = |place: &str| {
        format!("  {id} by ? bob on the command line on fiat:leaf: not given at all ({place})\n")
    };
    assert!(eval(path, &[]).0.contains(&line("in force on leaf")));
    assert!(
        list(path, "alice", &[])
            .contains(&format!("Holds in force (1)\n{}", line("in force on leaf")))
    );

    // Act
    write_argument(
        path,
        &ARGUMENT
            .replace("        leaf,\n        twin\n", "        twin\n")
            .replace(
                "fiat leaf #given #mass {\n    ```\n    the leaf is given\n    ```\n}\n\n",
                "",
            ),
    );

    // Assert: both name it a hold without a target, with the node it is in
    // force on now.
    let moved = line("hold without a target, in force on branch");
    let (evaluated, code) = eval(path, &[]);
    assert!(evaluated.contains(&moved), "{evaluated}");
    assert_eq!(code, 1);
    assert!(
        !evaluated.contains("holds that fail the overall result"),
        "{evaluated}"
    );
    let listed = list(path, "alice", &[]);
    assert!(
        listed.contains(&format!("Holds in force (1)\n{moved}")),
        "{listed}"
    );
    assert!(
        listed.contains("On hold (1)\n  structure:branch"),
        "{listed}"
    );
}

#[test]
fn a_hold_that_fails_the_overall_result_is_listed_until_it_is_released_or_reattached() {
    // Arrange: bob holds `kept`, which is then taken out with what listed
    // it: the hold is in force on no node.
    let gone = ARGUMENT
        .split("objective other")
        .next()
        .expect("the first part")
        .to_owned();
    let failing = |dir: &Path| {
        let id = hold(dir, "bob", "kept", "not shown");
        write_argument(dir, &gone);
        id
    };
    let dir = project();
    let path = dir.path();
    let id = failing(path);
    let in_eval = format!(
        "holds that fail the overall result:\n  {id} on fiat:kept: what listed its node is gone"
    );
    let in_list = format!(
        "Holds that fail the overall result (1)\n  {id} by ? bob on the command line on fiat:kept: not shown (hold \
         without a target, in force on no node)\n"
    );

    // Assert: listed by both, on its own, and not among the holds in force
    // on a node.
    let listed = list(path, "carol", &[]);
    assert!(eval(path, &[]).0.contains(&in_eval));
    assert!(listed.contains(&in_list), "{listed}");
    assert!(
        listed.contains("1 hold fails the overall result"),
        "{listed}"
    );
    assert!(!listed.contains("Holds in force"), "{listed}");

    // Act & Assert: also after the reviewer abstains on it.
    review(path, "carol")
        .args(["--abstain", "--on", &id])
        .assert()
        .success();
    assert!(eval(path, &[]).0.contains(&in_eval));
    assert!(list(path, "carol", &[]).contains(&in_list));

    // No longer once it is released.
    review(path, "carol")
        .args(["--release", &id, "--comment", "shown elsewhere"])
        .assert()
        .success();
    assert!(!eval(path, &[]).0.contains("holds"));
    assert!(!list(path, "carol", &[]).contains("fail"));

    // Nor once it is reattached: the new hold is in force on a node.
    let dir = project();
    let path = dir.path();
    let id = failing(path);
    review(path, "carol")
        .args(["--reattach", &id, "--to", "twin"])
        .assert()
        .success();
    let (evaluated, _) = eval(path, &[]);
    assert!(!evaluated.contains(&id), "{evaluated}");
    assert!(
        !evaluated.contains("fail the overall result"),
        "{evaluated}"
    );
    let listed = list(path, "carol", &[]);
    assert!(!listed.contains(&id), "{listed}");
    assert!(listed.contains("Holds in force (1)\n"), "{listed}");
    assert!(
        listed.contains("by ? carol on the command line on fiat:twin"),
        "{listed}"
    );
}

#[test]
fn a_tag_lists_exactly_the_holds_recorded_on_nodes_that_carried_it() {
    // Arrange: a hold on a node of each set of tags; then the leaf loses
    // its tags in the source.
    let dir = project();
    let path = dir.path();
    let on_leaf = hold(path, "bob", "leaf", "on the leaf");
    let on_twin = hold(path, "bob", "twin", "on the twin");
    let on_kept = hold(path, "bob", "kept", "on what is kept");
    write_argument(
        path,
        &ARGUMENT.replace("fiat leaf #given #mass {", "fiat leaf {"),
    );
    let held = |args: &[&str]| -> Vec<String> {
        report(path, args)["holds"]
            .as_array()
            .map(|holds| {
                holds
                    .iter()
                    .map(|hold| hold["id"].as_str().expect("an identifier").to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };

    // Assert: by the tags the node carried when the hold was recorded, a
    // tag typed with or without its `#`, several needed together.
    assert_eq!(
        held(&[]),
        [on_leaf.clone(), on_twin.clone(), on_kept.clone()]
    );
    assert_eq!(
        held(&["--tag", "given"]),
        [on_leaf.clone(), on_twin.clone()]
    );
    assert_eq!(held(&["--tag", "#mass"]), std::slice::from_ref(&on_leaf));
    assert_eq!(
        held(&["--tag", "given", "--tag", "mass"]),
        std::slice::from_ref(&on_leaf)
    );
    assert_eq!(held(&["--tag", "mission"]), Vec::<String>::new());

    // The count and the exit code are those of the whole argument, and the
    // report says so; the nodes listed are those that carry the tag now.
    let (whole, code) = eval(path, &[]);
    let (narrowed, narrowed_code) = eval(path, &["--tag", "given"]);
    assert_eq!(code, 1);
    assert_eq!(narrowed_code, 1);
    assert_eq!(narrowed.lines().next(), whole.lines().next());
    assert_eq!(
        narrowed.lines().nth(1),
        Some(
            "showing only what carries #given: 1 of 6 nodes and 2 of 3 holds are listed; the \
             count above and the exit code are of the whole argument"
        )
    );
    assert!(
        narrowed.contains("  fiat:twin: on hold by ? bob on the command line"),
        "{narrowed}"
    );
    assert!(!narrowed.contains("  fiat:kept:"), "{narrowed}");
    assert!(!narrowed.contains("  fiat:leaf:"), "{narrowed}");
    assert!(narrowed.contains(&on_leaf), "{narrowed}");
    assert!(!narrowed.contains(&on_kept), "{narrowed}");
    let json = report(path, &["--tag", "given"]);
    assert_eq!(json["filter"], serde_json::json!({"tags": ["given"]}));
    assert_eq!(json["total"], 6);
    assert_eq!(json["nodes"].as_array().map(Vec::len), Some(1));
    assert_eq!(report(path, &[])["filter"], Value::Null);

    // The list of a review is narrowed the same way, under the summary of
    // the whole queue.
    let whole = list(path, "alice", &[]);
    let narrowed = list(path, "alice", &["--tag", "given"]);
    assert_eq!(narrowed.lines().next(), whole.lines().next());
    assert_eq!(
        narrowed.lines().nth(1),
        Some(
            "showing only what carries #given: 1 of 6 targets and 2 of 3 holds are listed; the \
             line above is of the whole argument"
        )
    );
    assert!(narrowed.contains("fiat:twin"), "{narrowed}");
    assert!(!narrowed.contains("fiat:kept"), "{narrowed}");
    assert!(!narrowed.contains("objective:root"), "{narrowed}");
    assert!(narrowed.contains("Holds in force (2)\n"), "{narrowed}");
    assert!(narrowed.contains(&on_twin), "{narrowed}");
    assert!(!narrowed.contains(&on_kept), "{narrowed}");
    assert!(whole.contains("Holds in force (3)\n"), "{whole}");

    // A tag goes with the list and the walk, not with one decision.
    review(path, "alice")
        .args(["leaf", "--abstain", "--tag", "given"])
        .assert()
        .code(2);
}

#[test]
fn the_holds_in_force_are_printed_for_a_program_one_entry_for_each() {
    // Arrange: two holds; one is released, and the node of the other is
    // reworded and then removed.
    let dir = project();
    let path = dir.path();
    let kept = hold(path, "bob", "leaf", "not given\nat all");
    let released = hold(path, "carol", "twin", "nor this");
    review(path, "dave")
        .args(["--release", &released, "--comment", "it is given"])
        .assert()
        .success();
    write_argument(
        path,
        &ARGUMENT.replace("the leaf is given", "the leaf is given, more or less"),
    );

    // Assert: one entry, with the node it is in force on, who placed it,
    // the comment, and the text as it was when the hold was placed.
    let holds = report(path, &[])["holds"].clone();
    let entries = holds.as_array().expect("a list");
    assert_eq!(entries.len(), 1, "{holds}");
    let entry = &entries[0];
    assert_eq!(entry["id"], kept.as_str());
    assert_eq!(entry["in_force_on"], serde_json::json!(["leaf"]));
    assert_eq!(entry["by"]["reviewer"], "bob");
    assert_eq!(entry["comment"], "not given\nat all");
    assert_eq!(entry["target"], "fiat:leaf");
    assert_eq!(entry["tags"], serde_json::json!(["given", "mass"]));
    assert_eq!(entry["without_target"], false);
    assert_eq!(entry["fails"], false);
    assert_eq!(entry["text"]["kind"], "fiat");
    assert_eq!(entry["text"]["description"], "the leaf is given");
    assert_eq!(
        entry["view_hash"]
            .as_str()
            .map(|hash| hash.starts_with("sha256:")),
        Some(true)
    );

    // Act: the node is removed. The entry names the node the hold is in
    // force on now.
    write_argument(
        path,
        &ARGUMENT
            .replace("        leaf,\n        twin\n", "        twin\n")
            .replace(
                "fiat leaf #given #mass {\n    ```\n    the leaf is given\n    ```\n}\n\n",
                "",
            ),
    );
    let entry = report(path, &[])["holds"][0].clone();
    assert_eq!(entry["in_force_on"], serde_json::json!(["branch"]));
    assert_eq!(entry["without_target"], true);
    assert_eq!(entry["text"]["description"], "the leaf is given");

    // A view that is not in the store is `null`, and the hold is still
    // printed.
    let hex = entry["view_hash"]
        .as_str()
        .and_then(|hash| hash.strip_prefix("sha256:"))
        .expect("a hash")
        .to_owned();
    fs::remove_file(
        path.join("records")
            .join("views")
            .join(format!("{hex}.json")),
    )
    .expect("the view is removed");
    let entry = report(path, &[])["holds"][0].clone();
    assert_eq!(entry["id"], kept.as_str());
    assert_eq!(entry["text"], Value::Null);

    // The human report keeps its lines.
    assert!(
        eval(path, &[])
            .0
            .contains("(hold without a target, in force on branch)")
    );
    inka()
        .arg("eval")
        .arg(path)
        .arg("--tag")
        .arg("")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--tag"));
}
