//! Subprocess tests for `inka eval`: exit status, the human summary, the
//! blame list, and the JSON report.
//!
//! Every project is evaluated outside the repository the tests run in, so
//! that no verdict depends on what the checkout has of its git history: a
//! fixture is copied to a temporary directory first. A fixture is run with
//! that copy as the working directory and `.` as the path argument, so any
//! path the command prints is relative and stable across machines. The
//! clean-project tests record their accepts through the binary against the
//! current view hashes, so no checked-in hash can drift out of date.

use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::{local_fixture, outside_the_repository, workspace_fixture};

/// What `inka eval` says of a project outside any git repository, which is
/// where every project here is evaluated: its records are not held against a
/// history. Nothing else is said of a project here.
const NO_REPOSITORY: &str = "warning: the records were not checked against the history: the \
                             project is not in a git repository\n";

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

#[test]
fn dogfood_project_establishes_its_first_real_bind() {
    // Arrange & Act & Assert: the dogfood project carries one accepted bind
    // backed by adapter-emitted, capsula-delivered evidence (#75); the rest
    // of the argument stays not accepted, so the verdict still blames and the
    // exit status stays non-zero.
    let project = outside_the_repository(&workspace_fixture("dogfood"));
    inka()
        .arg("eval")
        .arg(project.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 1/"))
        .stderr(NO_REPOSITORY);
}

#[test]
fn path_defaults_to_the_current_directory() {
    let project = outside_the_repository(&workspace_fixture("dogfood"));
    inka()
        .current_dir(project.path())
        .arg("eval")
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 1/"));
}

#[test]
fn each_failure_kind_is_blamed_on_the_failing_node_alone() {
    // Act: the fixture holds one node per failure kind — missing, stale,
    // on hold, expired, and binds with missing, failing and incomplete
    // evidence plus the veriq stub — under one not accepted objective.
    // The held leaf also has a current accept, which the hold outweighs.
    let project = outside_the_repository(&local_fixture("unestablished"));
    let assert = inka()
        .current_dir(project.path())
        .args(["eval", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(NO_REPOSITORY);

    // Assert: freeze the whole report so wording and ordering drift is caught.
    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("the report should be valid UTF-8");
    insta::assert_snapshot!(stdout);
}

#[test]
fn a_project_with_defeaters_evaluates_with_nothing_recorded_on_it() {
    // Act & Assert: the command answers for every block, the ones only a
    // `defeaters:` list names included. Nothing is accepted, so nothing is
    // in a good state.
    let project = outside_the_repository(&local_fixture("defeaters"));
    inka()
        .current_dir(project.path())
        .args(["eval", "."])
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 0/11\n"))
        .stderr(NO_REPOSITORY);
}

#[test]
fn a_fully_accepted_project_is_clean_and_exits_zero() {
    // Arrange
    let project = accepted_project();

    // Act & Assert
    inka()
        .arg("eval")
        .arg(project.path())
        .assert()
        .success()
        .stdout("established 2/2\n")
        .stderr(NO_REPOSITORY);
}

#[test]
fn the_json_report_matches_the_human_verdict() {
    // Arrange
    let project = accepted_project();

    // Act
    let assert = inka()
        .arg("eval")
        .arg("--json")
        .arg(project.path())
        .assert()
        .success()
        .stderr(NO_REPOSITORY);

    // Assert
    let json: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout)
        .expect("the report should be valid JSON");
    assert_eq!(json["established"], 2);
    assert_eq!(json["total"], 2);
    assert_eq!(json["nodes"].as_array().map(Vec::len), Some(2));
    assert_eq!(json["blame"].as_array().map(Vec::len), Some(0));
}

#[test]
fn a_project_that_imports_no_test_evidence_is_said_so_in_the_report() {
    // Act: the fixture names no evidence file; `unestablished` names one
    // that lacks a test, and keeps its words.
    let project = outside_the_repository(&local_fixture("no-evidence"));
    let assert = inka()
        .current_dir(project.path())
        .args(["eval", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(NO_REPOSITORY);

    // Assert
    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("the report should be valid UTF-8");
    insta::assert_snapshot!(stdout);
}

#[test]
fn the_json_report_names_a_project_that_imports_no_test_evidence_apart() {
    // Act
    let project = outside_the_repository(&local_fixture("no-evidence"));
    let assert = inka()
        .current_dir(project.path())
        .args(["eval", "--json", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(NO_REPOSITORY);

    // Assert: its own cause, not `missing_evidence`.
    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("the report should be valid UTF-8");
    insta::assert_snapshot!(stdout);
}

#[test]
fn the_json_report_spells_every_blame_cause() {
    // Act: the fixture exercises every blame cause the JSON contract has —
    // missing, stale, on hold, expired, missing/failed/incomplete evidence,
    // and the veriq stub.
    let project = outside_the_repository(&local_fixture("unestablished"));
    let assert = inka()
        .current_dir(project.path())
        .args(["eval", "--json", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(NO_REPOSITORY);

    // Assert: freeze the machine-readable shape so a field rename is caught.
    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("the report should be valid UTF-8");
    insta::assert_snapshot!(stdout);
}

#[test]
fn a_broken_argument_reports_diagnostics_and_no_verdict() {
    // Act & Assert: eval holds the same bar as check — an argument that does
    // not load has no verdict, only findings.
    let project = outside_the_repository(&local_fixture("undefined-reference"));
    inka()
        .current_dir(project.path())
        .args(["eval", "."])
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("undefined reference"));
}

#[test]
fn a_bind_established_through_loaded_evidence_evaluates_clean() {
    // Arrange: the manifest's [evidence] file carries a passing test, and the
    // bind acceptance is bound to the interface-bearing view hash.
    let project = evidence_project();

    // Act & Assert: the one new CLI behavior end to end — evidence loaded
    // from disk through the manifest establishes the bind.
    inka()
        .arg("eval")
        .arg(project.path())
        .assert()
        .success()
        .stdout("established 2/2\n")
        .stderr(NO_REPOSITORY);
}

#[test]
fn an_invalid_evidence_file_fails_before_any_verdict() {
    // Act & Assert: a configured evidence file with an unsupported version is
    // a CLI input error, not a verdict.
    let project = outside_the_repository(&local_fixture("broken-evidence"));
    inka()
        .current_dir(project.path())
        .args(["eval", "."])
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("test evidence"));
}

/// The contract fixtures of the evidence-established project.
const EVIDENCE_TEST_ID: &str = "tests/clean.rs::holds";
const EVIDENCE_BODY: &str = "#[test]\nfn holds() {}\n";

/// Builds a project whose bind is established through loaded test evidence:
/// a manifest with `[evidence]`, a passing evidence file, and accepts of
/// the current view hashes including the bind's interface hash. Like every
/// project here it is outside the repository (see [`outside_the_repository`]).
fn evidence_project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("argument")).expect("the fixture should be creatable");
    std::fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"evidence-clean\"\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n\
         [values]\nfiles = []\n\n[evidence]\nfiles = [\"evidence.json\"]\n",
    )
    .expect("the manifest should be writable");
    std::fs::write(
        dir.join("argument").join("main.inka"),
        format!(
            "objective root {{\n  ```\n  the mission succeeds\n  ```\n  supporters: tested\n}}\n\n\
             bind tested {{\n  ```\n  the hash survives a round trip\n  ```\n  test: \"{EVIDENCE_TEST_ID}\"\n}}\n"
        ),
    )
    .expect("the argument should be writable");
    let body_json = serde_json::to_string(EVIDENCE_BODY).expect("a JSON string");
    std::fs::write(
        dir.join("evidence.json"),
        format!(
            r#"{{"v": 1, "tests": [{{"id": "{EVIDENCE_TEST_ID}", "body": {body_json}, "executions": [{{"case": "default", "outcome": "pass"}}]}}]}}"#
        ),
    )
    .expect("the evidence should be writable");

    accept(dir, &["tested", "root"]);
    temp
}

/// Records iwata's accept of each of `ids`, through the binary, as one
/// decision given on the command line each.
fn accept(dir: &Path, ids: &[&str]) {
    for id in ids {
        inka()
            .args(["review", "--path"])
            .arg(dir)
            .args(["--as", "iwata", id, "--accept"])
            .assert()
            .success();
    }
}

/// Builds a two-node project in a temporary directory, outside the
/// repository (see [`outside_the_repository`]), and accepts every node, the
/// way a reviewer records it.
fn accepted_project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("argument")).expect("the fixture should be creatable");
    std::fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"clean\"\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n\
         [values]\nfiles = []\n",
    )
    .expect("the manifest should be writable");
    std::fs::write(
        dir.join("argument").join("main.inka"),
        "objective root {\n  ```\n  the mission succeeds\n  ```\n  supporters: leaf\n}\n\n\
         fiat leaf {\n  ```\n  taken as given\n  ```\n}\n",
    )
    .expect("the argument should be writable");

    accept(dir, &["leaf", "root"]);
    temp
}

#[test]
fn a_node_whose_acceptances_do_not_meet_a_rule_of_the_policy_is_blamed_for_the_rule() {
    // Arrange: a project of format 3 whose policy, formal as a first
    // version, asks for two reviewers of every fiat; iwata alone accepts
    // both nodes.
    let temp = tempfile::tempdir().expect("a temporary directory");
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("argument")).expect("the fixture should be creatable");
    std::fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"ruled\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest should be writable");
    std::fs::write(
        dir.join("project.inkapolicy"),
        "phases { design }\ncurrent design\n\naccept fiat * {\n    require: any(2)\n}\n",
    )
    .expect("the policy should be writable");
    std::fs::write(
        dir.join("argument").join("main.inka"),
        "objective root {\n  ```\n  the mission succeeds\n  ```\n  supporters: leaf\n}\n\n\
         fiat leaf {\n  ```\n  taken as given\n  ```\n}\n",
    )
    .expect("the argument should be writable");
    common::found_policy(dir, "founder");
    accept(dir, &["leaf", "root"]);

    // Act
    let human = inka().arg("eval").arg(dir).assert().failure().code(1);
    let json = inka()
        .args(["eval", "--json"])
        .arg(dir)
        .assert()
        .failure()
        .code(1);

    // Assert: the rule is named by its heading, in the words and in JSON.
    let human = String::from_utf8(human.get_output().stdout.clone()).expect("UTF-8");
    assert_eq!(
        human,
        "established 0/2\nblame:\n  fiat:leaf: the acceptances do not meet the rule `accept fiat *` \
         of the policy\n"
    );
    let report: serde_json::Value =
        serde_json::from_slice(&json.get_output().stdout).expect("a JSON report");
    let leaf = report["blame"]
        .as_array()
        .expect("a blame list")
        .iter()
        .find(|blame| blame["node"] == "leaf")
        .expect("leaf is blamed");
    assert_eq!(
        leaf["reasons"],
        serde_json::json!([{"cause": "rule_not_met", "rule": "accept fiat *"}])
    );
}

#[test]
fn a_policy_that_is_not_formal_is_reported_and_the_argument_is_not_established() {
    // Arrange: a project of format 3 whose every node is accepted, under a
    // policy that asks for nothing more and that no one has accepted.
    let temp = tempfile::tempdir().expect("a temporary directory");
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("argument")).expect("the fixture should be creatable");
    std::fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"ruled\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest should be writable");
    std::fs::write(dir.join("project.inkapolicy"), "role chief { carol }\n")
        .expect("the policy should be writable");
    std::fs::write(
        dir.join("argument").join("main.inka"),
        "objective root {\n  ```\n  the mission succeeds\n  ```\n  supporters: leaf\n}\n\n\
         fiat leaf {\n  ```\n  taken as given\n  ```\n}\n",
    )
    .expect("the argument should be writable");
    accept(dir, &["leaf", "root"]);
    let version = inka_core::argument::load_argument(dir)
        .expect("the project loads")
        .policy_canonical
        .expect("a policy")
        .version;

    // Act: before any part is accepted, with one accepted under no policy,
    // and with each.
    let (unnamed, unnamed_json, listed_unnamed) = not_accepted(dir);
    common::found_parts(dir, "erin", 1);
    let (human, report, listed) = not_accepted(dir);
    common::found_policy(dir, "founder");
    let accepted = inka().arg("eval").arg(dir).assert().success();
    let listed_once_accepted = review_list(dir);

    // Assert: every node is established, and the argument is not, for the
    // policy alone. Before any acceptance, no version is named as the one
    // replaced, and none is put forward.
    assert_eq!(
        unnamed,
        format!(
            "established 2/2\nthe policy is not accepted: its version {version} is not formal\n  \
             no acceptance of a part names a version to replace yet\n"
        )
    );
    assert_eq!(
        unnamed_json["policy_not_formal"],
        serde_json::json!({"version": version.to_string(), "replacing": [], "holds": []})
    );
    // With one part accepted under no policy, the parts that lack
    // acceptances are named. Once each is accepted, nothing is said of the
    // policy.
    assert_eq!(
        human,
        format!(
            "established 2/2\nthe policy is not accepted: its version {version} is not formal\n  \
             under no policy, acceptances are missing of:\n    list: no acceptance\n"
        )
    );
    assert_eq!(report["established"], 2);
    assert_eq!(
        report["policy_not_formal"],
        serde_json::json!({
            "version": version.to_string(),
            "replacing": [{
                "replaces": null,
                "formal": true,
                "kept_out_by": [],
                "kept_out_through": [],
                "missing": [{"part": "list", "rules": []}],
            }],
            "holds": [],
        })
    );
    let accepted = String::from_utf8(accepted.get_output().stdout.clone()).expect("UTF-8");
    assert_eq!(accepted, "established 2/2\n");
    // `inka review --list` says it in the same lines, after everything
    // else, and nothing once the policy is formal.
    for (human, listed) in [(&unnamed, &listed_unnamed), (&human, &listed)] {
        let report = human
            .strip_prefix("established 2/2\n")
            .expect("the report follows the count");
        assert!(listed.ends_with(&format!("\n\n{report}")), "{listed}");
    }
    assert!(
        !listed_once_accepted.contains("the policy is not accepted"),
        "{listed_once_accepted}"
    );
}

/// What `inka eval`, `inka eval --json` and `inka review --list` say of the
/// project at `dir`, whose policy is not accepted: eval fails for it.
fn not_accepted(dir: &std::path::Path) -> (String, serde_json::Value, String) {
    let human = inka().arg("eval").arg(dir).assert().failure().code(1);
    let json = inka()
        .args(["eval", "--json"])
        .arg(dir)
        .assert()
        .failure()
        .code(1);
    (
        String::from_utf8(human.get_output().stdout.clone()).expect("UTF-8"),
        serde_json::from_slice(&json.get_output().stdout).expect("a JSON report"),
        review_list(dir),
    )
}

/// What `inka review --list` says of the project at `dir` to `erin`.
fn review_list(dir: &std::path::Path) -> String {
    let listed = inka()
        .args(["review", "--list", "--as", "erin", "--path"])
        .arg(dir)
        .assert()
        .success();
    String::from_utf8(listed.get_output().stdout.clone()).expect("UTF-8")
}
