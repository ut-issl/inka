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
    fs::write(dir.path().join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    common::found_policy(dir.path(), "founder");
    review(dir.path(), "bob")
        .args(["leaf", "--accept"])
        .assert()
        .success();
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
