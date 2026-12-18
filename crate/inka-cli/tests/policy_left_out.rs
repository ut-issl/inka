//! Subprocess tests for the records the filters of a policy leave out, as
//! `inka eval` and `inka review --list` say them
//! (`docs/en/design/policy-language.md` → Filters): how many in one line,
//! and with `--verbose` each with the reason.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use serde_json::{Value, json};

mod common;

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

/// `root` rests on `leaf`, a `#power` node.
const ARGUMENT: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
     fiat leaf #power {\n    ```\n    the leaf is given\n    ```\n}\n";

/// A project of format 3 with `ARGUMENT` under a policy of `rules`, formal
/// as a first version, `leaf` accepted by `bob` on the command line.
fn project(rules: &str) -> tempfile::TempDir {
    let dir = under(ARGUMENT, rules);
    review(dir.path(), "bob")
        .args(["leaf", "--accept"])
        .assert()
        .success();
    dir
}

/// A project of format 3 with `argument` under a policy of `rules`, made
/// formal as a first version, with no record on a node yet.
fn under(argument: &str, rules: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"left-out\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        dir.path().join("project.inkapolicy"),
        format!("phases {{ M0 }}\ncurrent M0\n\n{rules}"),
    )
    .expect("the policy writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(dir.path().join("argument").join("arg.inka"), argument).expect("the argument writes");
    // Formal as a first version: until then eval reports the policy as not
    // accepted.
    common::found_policy(dir.path(), "founder");
    dir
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

/// What `inka eval` prints for `dir` with `args`.
fn eval(dir: &Path, args: &[&str]) -> String {
    let output = inka()
        .arg("eval")
        .arg(dir)
        .args(args)
        .output()
        .expect("inka eval runs");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// What `inka review --list` prints for `approver`, with `args`.
fn list(dir: &Path, approver: &str, args: &[&str]) -> String {
    let output = review(dir, approver)
        .arg("--list")
        .args(args)
        .output()
        .expect("inka review runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

const ACCEPTANCE: &str = "accept by ? bob on the command line on leaf: left out by the rule \
                          `accept fiat *` of the policy: not frontend(browser), signed";

const RULES: &str =
    "accept fiat * {\n    require: any(1)\n    only: frontend(browser), signed\n}\n";

#[test]
fn eval_says_how_many_records_are_left_out_and_lists_them_with_verbose() {
    // Arrange
    let dir = project(RULES);

    // Act
    let plain = eval(dir.path(), &[]);
    let verbose = eval(dir.path(), &["--verbose"]);

    // Assert: one line after the blame without `--verbose`; each record
    // below the count with it.
    assert!(
        plain.ends_with("records left out by the policy: 1 (--verbose lists them)\n"),
        "{plain}"
    );
    assert!(
        verbose.ends_with(&format!(
            "records left out by the policy: 1\n  {ACCEPTANCE}\n"
        )),
        "{verbose}"
    );
}

#[test]
fn eval_says_nothing_of_records_left_out_when_there_is_none() {
    // Arrange
    let dir = project("accept fiat * {\n    require: any(1)\n}\n");

    // Act
    let plain = eval(dir.path(), &["--verbose"]);

    // Assert
    assert!(!plain.contains("left out"), "{plain}");
}

#[test]
fn the_json_report_carries_every_record_left_out_with_verbose_or_without() {
    // Arrange
    let dir = project(RULES);

    // Act
    let report: Value =
        serde_json::from_str(&eval(dir.path(), &["--json"])).expect("the report is JSON");

    // Assert
    let left_out = &report["left_out"];
    assert_eq!(left_out.as_array().map(Vec::len), Some(1), "{report}");
    assert_eq!(left_out[0]["label"], "accept");
    assert_eq!(left_out[0]["target"], "fiat:leaf");
    assert_eq!(left_out[0]["node"], "leaf");
    assert_eq!(left_out[0]["by"]["reviewer"], "bob");
    assert_eq!(
        left_out[0]["rules"],
        json!([{"rule": "accept fiat *", "filters": ["frontend(browser)", "signed"]}])
    );
    assert_eq!(left_out[0].get("hold"), None);
}

#[test]
fn the_list_says_how_many_records_are_left_out_and_lists_them_in_a_section_with_verbose() {
    // Arrange
    let dir = project(RULES);

    // Act
    let plain = list(dir.path(), "erin", &[]);
    let verbose = list(dir.path(), "erin", &["--verbose"]);

    // Assert
    assert!(
        plain.ends_with("\nrecords left out by the policy: 1 (--verbose lists them)\n"),
        "{plain}"
    );
    assert!(
        verbose.ends_with(&format!(
            "\nRecords left out by the policy (1)\n  {ACCEPTANCE}\n"
        )),
        "{verbose}"
    );
}

#[test]
fn a_release_left_out_is_listed_with_the_hold_it_refers_to() {
    // Arrange: releases count when signed.
    let dir = project("release * {\n    require: any(1)\n    only: signed\n}\n");
    let path = dir.path();
    review(path, "sato")
        .args(["leaf", "--hold", "--comment", "not given"])
        .assert()
        .success();
    let report: Value = serde_json::from_str(&eval(path, &["--json"])).expect("JSON");
    let hold = report["holds"][0]["id"]
        .as_str()
        .expect("the hold is reported")
        .to_owned();

    // Act
    review(path, "dave")
        .args(["--release", &hold, "--comment", "no longer an objection"])
        .assert()
        .success();
    let verbose = eval(path, &["--verbose"]);

    // Assert
    assert!(
        verbose.ends_with(&format!(
            "records left out by the policy: 1\n  release by ? dave on the command line of hold \
             {hold}: left out by the rule `release *` of the policy: not signed\n"
        )),
        "{verbose}"
    );
}

/// `root` rests on three fiats: `leaf` and `kept` carry `#mass`, `other`
/// carries no tag.
const TAGGED: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf, other, kept\n}\n\n\
     fiat leaf #mass {\n    ```\n    the leaf is given\n    ```\n}\n\n\
     fiat other {\n    ```\n    the other is given\n    ```\n}\n\n\
     fiat kept #mass {\n    ```\n    what is kept is given\n    ```\n}\n";

/// Holds `target` as `sato` and releases the hold as `dave`; returns the
/// identifier of the hold.
fn held_and_released(dir: &Path, target: &str) -> String {
    let holds = |dir: &Path| -> Vec<String> {
        let report: Value = serde_json::from_str(&eval(dir, &["--json"])).expect("JSON");
        report["holds"]
            .as_array()
            .map(|holds| {
                holds
                    .iter()
                    .map(|hold| hold["id"].as_str().expect("an identifier").to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let before = holds(dir);
    review(dir, "sato")
        .args([target, "--hold", "--comment", "not given"])
        .assert()
        .success();
    let hold = holds(dir)
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the hold is reported");
    review(dir, "dave")
        .args(["--release", &hold, "--comment", "no longer an objection"])
        .assert()
        .success();
    hold
}

/// A project of [`TAGGED`] whose rules leave out what is not signed: an
/// acceptance of each fiat, and a release of a hold on `leaf` and of one on
/// `other`, the identifiers of which are returned in that order. `leaf` has
/// lost `#mass` in the source since. In format 3 the tags of a node are in
/// its hash, so the acceptance of `leaf` is of another content now: it no
/// longer counts, and is not a record the filters leave out.
fn tagged() -> (tempfile::TempDir, String, String) {
    let dir = under(
        TAGGED,
        "accept fiat * {\n    require: any(1)\n    only: signed\n}\n\n\
         release * {\n    require: any(1)\n    only: signed\n}\n",
    );
    let path = dir.path();
    for target in ["leaf", "other", "kept"] {
        review(path, "bob")
            .args([target, "--accept"])
            .assert()
            .success();
    }
    let on_leaf = held_and_released(path, "leaf");
    let on_other = held_and_released(path, "other");
    fs::write(
        path.join("argument").join("arg.inka"),
        TAGGED.replace("fiat leaf #mass {", "fiat leaf {"),
    )
    .expect("the argument writes");
    (dir, on_leaf, on_other)
}

/// The entry of bob's acceptance left out on `node`, as `--verbose` lists it.
fn acceptance_on(node: &str) -> String {
    format!(
        "  accept by ? bob on the command line on {node}: left out by the rule `accept fiat *` \
         of the policy: not signed\n"
    )
}

/// The entry of dave's release left out of `hold`, as `--verbose` lists it.
fn release_of(hold: &str) -> String {
    format!(
        "  release by ? dave on the command line of hold {hold}: left out by the rule \
         `release *` of the policy: not signed\n"
    )
}

/// What `inka eval` prints for `dir` with `args`, and its exit code.
fn evaluated(dir: &Path, args: &[&str]) -> (String, Option<i32>) {
    let output = inka()
        .arg("eval")
        .arg(dir)
        .args(args)
        .output()
        .expect("inka eval runs");
    (
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code(),
    )
}

#[test]
fn a_tag_narrows_the_records_eval_lists_and_neither_the_count_nor_the_exit_code() {
    // Arrange
    let (dir, on_leaf, on_other) = tagged();
    let path = dir.path();

    // Act
    let (whole, whole_code) = evaluated(path, &["--verbose"]);
    let (narrowed, narrowed_code) = evaluated(path, &["--verbose", "--tag", "mass"]);
    let (counted, _) = evaluated(path, &["--tag", "mass"]);

    // Assert: without a tag, every record.
    let every = [
        acceptance_on("kept"),
        acceptance_on("other"),
        release_of(&on_leaf),
        release_of(&on_other),
    ]
    .concat();
    assert!(
        whole.ends_with(&format!("records left out by the policy: 4\n{every}")),
        "{whole}"
    );
    // Under the tag: the acceptance on the node that carries it now, and
    // the release of the hold recorded on a node that carried it then.
    let carrying = [acceptance_on("kept"), release_of(&on_leaf)].concat();
    assert!(
        narrowed.ends_with(&format!("records left out by the policy: 2\n{carrying}")),
        "{narrowed}"
    );
    assert!(
        counted.ends_with("records left out by the policy: 2 (--verbose lists them)\n"),
        "{counted}"
    );
    // The count and the exit code are those of the whole argument.
    assert_eq!(narrowed.lines().next(), whole.lines().next());
    assert_eq!(whole_code, Some(1));
    assert_eq!(narrowed_code, Some(1));
}

#[test]
fn a_tag_narrows_the_records_of_the_json_report_and_not_its_counts() {
    // Arrange
    let (dir, on_leaf, on_other) = tagged();
    let path = dir.path();
    // Each record left out, as its label and the node or the hold it is of.
    let listed = |report: &Value| -> Vec<(String, String)> {
        report["left_out"]
            .as_array()
            .expect("the records left out")
            .iter()
            .map(|record| {
                let of = record.get("node").or_else(|| record.get("hold"));
                (
                    record["label"].as_str().expect("a label").to_owned(),
                    of.and_then(Value::as_str).expect("a place").to_owned(),
                )
            })
            .collect()
    };
    let pair = |label: &str, of: &str| (label.to_owned(), of.to_owned());

    // Act
    let whole: Value = serde_json::from_str(&eval(path, &["--json"])).expect("JSON");
    let narrowed: Value =
        serde_json::from_str(&eval(path, &["--json", "--tag", "mass"])).expect("JSON");

    // Assert
    assert_eq!(
        listed(&whole),
        [
            pair("accept", "kept"),
            pair("accept", "other"),
            pair("release", &on_leaf),
            pair("release", &on_other),
        ]
    );
    assert_eq!(
        listed(&narrowed),
        [pair("accept", "kept"), pair("release", &on_leaf)]
    );
    assert_eq!(narrowed["established"], whole["established"]);
    assert_eq!(narrowed["total"], whole["total"]);
}

#[test]
fn a_tag_narrows_the_records_the_list_says_and_not_its_summary() {
    // Arrange
    let (dir, on_leaf, on_other) = tagged();
    let path = dir.path();

    // Act
    let whole = list(path, "erin", &["--verbose"]);
    let narrowed = list(path, "erin", &["--verbose", "--tag", "#mass"]);

    // Assert: as `inka eval` narrows them, under the summary of the whole
    // queue.
    let every = [
        acceptance_on("kept"),
        acceptance_on("other"),
        release_of(&on_leaf),
        release_of(&on_other),
    ]
    .concat();
    assert!(
        whole.ends_with(&format!("\nRecords left out by the policy (4)\n{every}")),
        "{whole}"
    );
    let carrying = [acceptance_on("kept"), release_of(&on_leaf)].concat();
    assert!(
        narrowed.ends_with(&format!("\nRecords left out by the policy (2)\n{carrying}")),
        "{narrowed}"
    );
    assert_eq!(narrowed.lines().next(), whole.lines().next());
}

#[test]
fn verbose_goes_with_the_list_and_the_walk_and_not_with_a_decision() {
    // Arrange
    let dir = project(RULES);

    // Act
    let output = review(dir.path(), "erin")
        .args(["root", "--accept", "--verbose"])
        .output()
        .expect("inka review runs");

    // Assert
    assert!(!output.status.success(), "{output:?}");
}
