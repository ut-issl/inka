//! Subprocess tests for holds under the rules of a policy, as `inka eval`
//! and `inka review` say them (`docs/en/design/policy-language.md` →
//! Holds): a release that a `release` rule does not allow, and a hold a
//! `hold` rule leaves out.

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

/// A project with `ARGUMENT` under a policy of `rules`, formal
/// as a first version.
fn project(rules: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"holds\"\n\n[values]\nfiles = []\n\n\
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

/// Holds the part `part` of the policy of the project at `dir` as
/// `reviewer`, as the front ends will record it, and returns the
/// identifier of the hold.
fn hold_part(dir: &Path, reviewer: &str, part: &str, comment: &str) -> String {
    use inka_core::recording::{PartOperation, Replaced, apply_on_part};

    let argument = inka_core::argument::load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
    let store = inka_core::records::store_dir(dir);
    let storage = inka_core::storage::WorkingTree::new(dir);
    let reviewer = inka_core::review::Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: reviewer,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: inka_core::record::node::Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let operation = PartOperation::Hold {
        part: part.to_owned(),
        comment: Some(comment.to_owned()),
    };
    let timestamp = "2026-12-02T00:00:00Z".parse().expect("a valid timestamp");
    apply_on_part(&reviewer, operation, Replaced::None, timestamp)
        .expect("the hold on the part is recorded")
        .id()
        .to_string()
}

#[test]
fn a_hold_on_a_part_of_a_formal_policy_is_said_in_words_and_in_json_and_fails_nothing() {
    // Arrange: every node is accepted under a formal policy; then dave
    // holds one of its parts, which leaves that version formal.
    let dir = project("role lead for #power { alice }\n");
    let path = dir.path();
    for node in ["root", "leaf"] {
        review(path, "bob")
            .args([node, "--accept"])
            .assert()
            .success();
    }
    let id = hold_part(path, "dave", "role:lead", "who chose alice?");
    let lines = "the policy stays formal, with parts on hold:\n  \
                 role:lead: on hold by ? dave in inka review: who chose alice?\n";
    let reported = json!([{
        "id": id,
        "part": "role:lead",
        "by": { "reviewer": "dave", "display_name": null, "frontend": "review" },
        "comment": "who chose alice?",
    }]);

    // Act & Assert: the evaluation succeeds, and says the hold.
    let human = inka().arg("eval").arg(path).assert().success();
    let human = String::from_utf8(human.get_output().stdout.clone()).expect("UTF-8");
    assert!(human.contains(lines), "{human}");
    assert!(!human.contains("the policy is not accepted"), "{human}");
    let in_json = inka()
        .arg("eval")
        .arg(path)
        .arg("--json")
        .assert()
        .success();
    let in_json: Value =
        serde_json::from_slice(&in_json.get_output().stdout).expect("the report is JSON");
    assert_eq!(in_json["policy_holds"], reported);
    assert_eq!(in_json.get("policy_not_formal"), None);
    assert_eq!(in_json.get("holds"), None, "no hold on a node");

    // A filter by a tag narrows the nodes listed, to none for a tag no
    // node carries, and hides nothing that is said of the policy.
    for tag in ["power", "nowhere"] {
        let filtered = inka()
            .arg("eval")
            .arg(path)
            .args(["--tag", tag])
            .assert()
            .success();
        let filtered = String::from_utf8(filtered.get_output().stdout.clone()).expect("UTF-8");
        assert!(filtered.contains(lines), "{tag}: {filtered}");
        let filtered = eval(path, &["--json", "--tag", tag]);
        let filtered: Value = serde_json::from_str(&filtered).expect("the report is JSON");
        assert_eq!(filtered["filter"]["tags"], json!([tag]));
        assert_eq!(filtered["policy_holds"], reported, "{tag}");
    }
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

/// `other` rests on `pack`: neither `root` nor `leaf` is there, so a hold
/// placed on `leaf` is in force on no node.
const REPLACED: &str = "objective other {\n    ```\n    another claim\n    ```\n    supporters: pack\n}\n\n\
     fiat pack {\n    ```\n    the pack is given\n    ```\n}\n";

/// A project under `rules` with sato's hold on `leaf`, which is then gone
/// with what listed it: the hold fails the overall result. Returns its
/// identifier.
fn with_a_failing_hold(rules: &str) -> (tempfile::TempDir, String) {
    let dir = project(rules);
    let id = hold(dir.path(), "sato", "leaf", "not given");
    fs::write(dir.path().join("argument").join("arg.inka"), REPLACED).expect("the argument writes");
    (dir, id)
}

/// Every file under `dir`, with what it holds.
fn files_under(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).expect("the directory lists") {
            let path = entry.expect("an entry reads").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let read = fs::read(&path).expect("the file reads");
                files.insert(path, read);
            }
        }
    }
    files
}

/// What a refused reattachment of `id` by dave says of the rule
/// `release *`, which lets only the holder release.
fn refusal_of(id: &str) -> String {
    format!(
        "the hold {id} is not reattached by `dave`: reattaching releases it, and the rule \
         `release *` (no predicate of `holder` counts this reviewer) of the policy would never \
         count that release, whoever else releases the hold"
    )
}

#[test]
fn a_reattachment_by_someone_the_release_rules_do_not_allow_is_refused_and_writes_nothing() {
    // Arrange: only the holder releases.
    let (dir, id) = with_a_failing_hold("release * {\n    require: holder\n}\n");
    let path = dir.path();
    let before = files_under(path);

    // Act: dave reattaches it.
    let output = review(path, "dave")
        .args(["--reattach", &id, "--to", "pack"])
        .output()
        .expect("inka review runs");

    // Assert: the command fails, names the rule and says why, and writes no
    // hold, no release and no view.
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{said}");
    assert!(said.contains(&refusal_of(&id)), "{said}");
    assert!(!said.contains("recorded"), "{said}");
    assert_eq!(files_under(path), before, "{said}");

    // Act: sato, who placed it, reattaches it.
    let by_the_holder = review(path, "sato")
        .args(["--reattach", &id, "--to", "pack"])
        .output()
        .expect("inka review runs");

    // Assert: the new hold and the release are recorded, and the old hold
    // is ended.
    let said = String::from_utf8_lossy(&by_the_holder.stdout).into_owned();
    assert!(by_the_holder.status.success(), "{by_the_holder:?}");
    assert!(said.contains("recorded hold of fiat:pack"), "{said}");
    assert!(
        said.contains(&format!("recorded release of {id}")),
        "{said}"
    );
    let holds = report(path)["holds"].clone();
    assert_eq!(holds.as_array().map(Vec::len), Some(1), "{holds}");
    assert_ne!(holds[0]["id"], json!(id));
}

#[test]
fn a_reattachment_by_one_of_the_two_reviewers_a_release_rule_asks_for_is_recorded() {
    // Arrange: two reviewers release a hold.
    let (dir, id) = with_a_failing_hold("release * {\n    require: any(2)\n}\n");
    let path = dir.path();

    // Act: dave reattaches it.
    let output = review(path, "dave")
        .args(["--reattach", &id, "--to", "pack"])
        .output()
        .expect("inka review runs");

    // Assert: both records are written, and the old hold stays in force
    // beside the new one until the other release is recorded.
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(said.contains("recorded hold of fiat:pack"), "{said}");
    assert!(
        said.contains(&format!("recorded release of {id}")),
        "{said}"
    );
    let holds = report(path)["holds"].clone();
    assert_eq!(holds.as_array().map(Vec::len), Some(2), "{holds}");
    release(path, "bob", &id);
    let holds = report(path)["holds"].clone();
    assert_eq!(holds.as_array().map(Vec::len), Some(1), "{holds}");
    assert_ne!(holds[0]["id"], json!(id));
}

#[test]
fn an_unsigned_reattachment_is_refused_where_the_release_rule_counts_signed_releases() {
    // Arrange: releases count when signed, and no device signs here.
    let (dir, id) = with_a_failing_hold("release * {\n    require: any(1)\n    only: signed\n}\n");
    let path = dir.path();
    let before = files_under(path);

    // Act
    let output = review(path, "dave")
        .args(["--reattach", &id, "--to", "pack"])
        .output()
        .expect("inka review runs");

    // Assert: the rule is named with the filter the release would not pass.
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        said.contains("the rule `release *` (only: signed leaves the release out) of the policy"),
        "{said}"
    );
    assert_eq!(files_under(path), before);
}
