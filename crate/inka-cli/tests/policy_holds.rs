//! Subprocess tests for holds under the rules of a policy, as `inka eval`
//! and `inka review` say them (`docs/en/design/policy-language.md` →
//! Holds): a release that a `release` rule does not allow, and a hold a
//! `hold` rule leaves out.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use serde_json::{Value, json};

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

/// A project of format 3 with `ARGUMENT` under a policy of `rules`.
fn project(rules: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"holds\"\nformat = 3\n\n[values]\nfiles = []\n\n\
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

/// The report `inka eval --json` gives for `dir`.
fn report(dir: &Path) -> Value {
    serde_json::from_str(&eval(dir, &["--json"])).expect("the report is JSON")
}

/// What `inka review --list` prints for `approver`.
fn list(dir: &Path, approver: &str) -> String {
    let output = review(dir, approver)
        .arg("--list")
        .output()
        .expect("inka review runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// Places a hold as `approver` on `target` and returns its identifier.
fn hold(dir: &Path, approver: &str, target: &str, comment: &str) -> String {
    review(dir, approver)
        .args([target, "--hold", "--comment", comment])
        .assert()
        .success();
    report(dir)["holds"]
        .as_array()
        .and_then(|holds| holds.last())
        .and_then(|hold| hold["id"].as_str())
        .expect("the hold is reported")
        .to_owned()
}

/// Releases `hold` as `approver`, and what the command says.
fn release(dir: &Path, approver: &str, hold: &str) -> String {
    let output = review(dir, approver)
        .args(["--release", hold, "--comment", "no longer an objection"])
        .output()
        .expect("inka review runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

#[test]
fn a_release_the_rules_do_not_allow_leaves_the_hold_in_force_and_every_front_end_says_why() {
    // Arrange: only the holder releases.
    let dir = project("release * {\n    require: holder\n}\n");
    let path = dir.path();
    review(path, "bob")
        .args(["leaf", "--accept"])
        .assert()
        .success();
    let id = hold(path, "sato", "leaf", "not given");

    // Act
    let said = release(path, "dave", &id);

    // Assert: the release says the hold stays in force, and why.
    let why = "the releases do not meet the rule `release *` of the policy";
    assert!(
        said.contains(&format!("hold {id} stays in force: {why}\n")),
        "{said}"
    );
    // The blame of `inka eval`, in words and in JSON.
    let human = eval(path, &[]);
    assert!(
        human.contains(&format!(
            "  fiat:leaf: on hold by ? sato on the command line, placed on fiat:leaf: not given; \
             {why}\n"
        )),
        "{human}"
    );
    assert!(human.contains(&format!("    {why}\n")), "{human}");
    let json = report(path);
    let leaf = json["blame"]
        .as_array()
        .expect("a blame list")
        .iter()
        .find(|blame| blame["node"] == "leaf")
        .expect("leaf is blamed");
    assert_eq!(leaf["reasons"][0]["unmet"], json!(["release *"]));
    assert_eq!(json["holds"][0]["unmet"], json!(["release *"]));
    // The holds `inka review --list` lists.
    let listed = list(path, "erin");
    assert!(listed.contains(&format!("    {why}\n")), "{listed}");

    // Act: the holder releases it.
    let said = release(path, "sato", &id);

    // Assert
    assert!(!said.contains("stays in force"), "{said}");
    assert!(report(path).get("holds").is_none());
}

#[test]
fn a_hold_a_hold_rule_leaves_out_is_listed_with_the_mark_and_stops_nothing() {
    // Arrange: an unsigned hold does not stop a `#power` node.
    let dir = project("hold * #power {\n    only: signed\n}\n");
    let path = dir.path();
    review(path, "bob")
        .args(["leaf", "--accept"])
        .assert()
        .success();
    review(path, "bob")
        .args(["root", "--accept"])
        .assert()
        .success();

    // Act
    hold(path, "sato", "leaf", "not given");

    // Assert: the argument passes, and the hold is listed with the mark.
    let mark = "on leaf: left out by the rule `hold * #power` of the policy: it stops nothing here";
    let json = report(path);
    assert_eq!(json["established"], 2, "{json}");
    assert_eq!(
        json["holds"][0]["left_out_on"],
        json!([{"node": "leaf", "rules": ["hold * #power"]}])
    );
    let human = eval(path, &[]);
    assert!(human.contains(&format!("    {mark}\n")), "{human}");
    let listed = list(path, "erin");
    assert!(listed.contains(&format!("    {mark}\n")), "{listed}");
}

#[test]
fn a_hold_that_fails_the_overall_result_is_listed_with_the_mark_of_the_rule_that_leaves_it_out() {
    // Arrange: an unsigned hold does not stop a `#power` node. `leaf` is
    // held while `extra` lists it too, and `extra` is then taken out: the
    // climb from `leaf` is lost there, and the hold stays in force on
    // `leaf`, where the rule leaves it out.
    let dir = project("hold * #power {\n    only: signed\n}\n");
    let path = dir.path();
    let argument = path.join("argument").join("arg.inka");
    let extra =
        "\nobjective extra {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n";
    fs::write(&argument, format!("{ARGUMENT}{extra}")).expect("the argument writes");
    let id = hold(path, "sato", "leaf", "not given");
    fs::write(&argument, ARGUMENT).expect("the argument writes");

    // Act
    let human = eval(path, &[]);
    let listed = list(path, "erin");

    // Assert: `inka eval` and the list both say that the hold fails the
    // overall result and that the rule leaves it out on `leaf`.
    let mark = "    on leaf: left out by the rule `hold * #power` of the policy: it stops nothing \
                here\n";
    let lost = "what listed its node is gone, and the climb from it is lost at extra";
    assert!(
        human.contains(&format!("  {id} on fiat:leaf: {lost}\n")),
        "{human}"
    );
    assert!(human.contains(mark), "{human}");
    assert!(
        listed.contains("Holds that fail the overall result (1)\n"),
        "{listed}"
    );
    assert!(listed.contains(&format!("    {lost}\n{mark}")), "{listed}");
}
