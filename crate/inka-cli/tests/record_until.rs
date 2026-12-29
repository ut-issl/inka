//! Subprocess tests for the reviewer's own `until` (#35): `inka review
//! <node> --accept --until <phase>` records it, a record past it no longer
//! counts, and `inka eval` and `inka review --list` say it among the records
//! left out (`docs/en/design/cli.md` → Records left out by the policy).

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;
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

/// `root` rests on `leaf` and is argued against by `doubt`, which lists an
/// answer.
const ARGUMENT: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
     fiat leaf {\n    ```\n    the leaf is given\n    ```\n}\n\n\
     fiat doubt {\n    ```\n    too wide\n    ```\n    defeaters: answer\n}\n\n\
     fiat answer {\n    ```\n    as wide as the evidence\n    ```\n}\n";

const MANIFEST: &str = "[project]\nname = \"until\"\n\n[values]\nfiles = []\n";

fn policy(current: &str) -> String {
    format!("phases {{ M0, M1 }}\ncurrent {current}\n")
}

/// A project with `ARGUMENT` and no policy, so no phases.
fn without_a_policy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(dir.path().join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    dir
}

/// A project with `ARGUMENT` under a policy that declares the phases `M0`
/// and `M1` and nothing else, formal as a first version, in `M0`.
fn project() -> tempfile::TempDir {
    let dir = without_a_policy();
    fs::write(
        dir.path().join("inka.toml"),
        format!("{MANIFEST}\n[policy]\nfile = \"project.inkapolicy\"\n"),
    )
    .expect("the manifest writes");
    fs::write(dir.path().join("project.inkapolicy"), policy("M0")).expect("the policy writes");
    common::found_policy(dir.path(), "founder");
    dir
}

/// Moves the project at `dir` to the phase `M1`: the policy says so, and
/// `founder` accepts the part that changed, to replace the version that was
/// in the file.
fn move_to_m1(dir: &Path) {
    let before = inka_core::argument::load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
        .policy_canonical
        .expect("the project has a policy")
        .version;
    fs::write(dir.join("project.inkapolicy"), policy("M1")).expect("the policy writes");
    common::accept_parts(
        dir,
        "founder",
        &["current"],
        1,
        inka_core::recording::Replaced::Version(before),
    );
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

/// The records of `approver`, in the order written.
fn records_of(dir: &Path, approver: &str) -> Vec<Value> {
    fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
        .map(|text| {
            text.lines()
                .map(|line| serde_json::from_str(line).expect("a record is JSON"))
                .collect()
        })
        .unwrap_or_default()
}

/// What is said of bob's accept of `leaf` once the project is past `M0`.
const PAST: &str = "accept by ? bob on the command line on leaf: left out by its own until:M0: \
                    the current phase `M1` is past it";

#[test]
fn an_accept_recorded_with_until_carries_the_phase_and_says_so() {
    // Arrange
    let dir = project();

    // Act
    let output = review(dir.path(), "bob")
        .args(["leaf", "--accept", "--until", "M1"])
        .output()
        .expect("inka review runs");

    // Assert: the line that confirms the record names the phase, and the
    // record carries it in the field it always had.
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "recorded accept of fiat:leaf until M1 in records/bob.jsonl\n"
    );
    let records = records_of(dir.path(), "bob");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["v"], 3);
    assert_eq!(records[0]["label"], "accept");
    assert_eq!(records[0]["phase"], "M0");
    assert_eq!(records[0]["until"], "M1");
}

#[test]
fn a_resolved_recorded_with_until_carries_the_phase() {
    // Arrange: a counterclaim that lists an answer, which takes a resolved.
    let dir = project();
    let path = dir.path();

    // Act
    let output = review(path, "bob")
        .args(["doubt", "--resolved", "--until", "M0"])
        .output()
        .expect("inka review runs");

    // Assert
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "recorded resolved of fiat:doubt until M0 in records/bob.jsonl\n"
    );
    assert_eq!(records_of(path, "bob")[0]["until"], "M0");
}

#[test]
fn eval_no_longer_counts_an_accept_past_its_own_until_and_lists_it_as_left_out() {
    // Arrange: bob accepts `leaf` until M0; carol accepts it with no `until`
    // on a copy of the project, to compare with.
    let dir = project();
    let path = dir.path();
    review(path, "bob")
        .args(["leaf", "--accept", "--until", "M0"])
        .assert()
        .success();
    let in_m0 = eval(path, &["--verbose"]);
    assert!(!in_m0.contains("fiat:leaf"), "{in_m0}");
    assert!(!in_m0.contains("left out"), "{in_m0}");

    // Act: the project moves to M1.
    move_to_m1(path);
    let plain = eval(path, &[]);
    let verbose = eval(path, &["--verbose"]);
    let report: Value = serde_json::from_str(&eval(path, &["--json"])).expect("JSON");

    // Assert: the leaf is blamed for want of an acceptance, and the record
    // is counted in the one line, and listed with `--verbose`.
    assert!(
        plain.contains("  fiat:leaf: no acceptance covers the current content\n"),
        "{plain}"
    );
    assert!(
        plain.ends_with("records left out by the policy: 1 (--verbose lists them)\n"),
        "{plain}"
    );
    assert!(
        verbose.ends_with(&format!("records left out by the policy: 1\n  {PAST}\n")),
        "{verbose}"
    );
    let left_out = &report["left_out"];
    assert_eq!(left_out.as_array().map(Vec::len), Some(1), "{report}");
    assert_eq!(left_out[0]["label"], "accept");
    assert_eq!(left_out[0]["target"], "fiat:leaf");
    assert_eq!(left_out[0]["node"], "leaf");
    assert_eq!(left_out[0]["by"]["reviewer"], "bob");
    assert_eq!(left_out[0]["rules"], json!([]));
    assert_eq!(
        left_out[0]["until"],
        json!({"phase": "M0", "current": "M1", "listed": true})
    );
}

#[test]
fn the_list_says_a_record_past_its_own_until_and_offers_its_node_again() {
    // Arrange
    let dir = project();
    let path = dir.path();
    review(path, "bob")
        .args(["leaf", "--accept", "--until", "M0"])
        .assert()
        .success();
    move_to_m1(path);

    // Act
    let output = review(path, "bob")
        .args(["--list", "--verbose"])
        .output()
        .expect("inka review runs");
    let listed = String::from_utf8(output.stdout).expect("UTF-8");

    // Assert
    assert!(output.status.success(), "{listed}");
    assert!(
        listed.ends_with(&format!("\nRecords left out by the policy (1)\n  {PAST}\n")),
        "{listed}"
    );
    assert!(listed.contains("fiat:leaf"), "{listed}");

    // Act & Assert: a further accept, which must say why, counts again.
    review(path, "bob")
        .args(["leaf", "--accept", "--comment", "still given in M1"])
        .assert()
        .success();
    let after = eval(path, &["--verbose"]);
    assert!(!after.contains("fiat:leaf"), "{after}");
    assert!(!after.contains("left out"), "{after}");
}

#[test]
fn until_is_refused_in_a_project_without_phases_and_the_error_says_why() {
    // Arrange
    let dir = without_a_policy();

    // Act & Assert
    review(dir.path(), "bob")
        .args(["leaf", "--accept", "--until", "M0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`until: M0` names a phase, and the project has none: the phases are declared by \
             `phases` and `current` in the policy",
        ));
    assert_eq!(records_of(dir.path(), "bob"), [] as [Value; 0]);
}

#[test]
fn until_is_refused_for_a_phase_the_project_does_not_list_and_for_one_it_is_past() {
    // Arrange
    let dir = project();
    let path = dir.path();

    // Act & Assert: a phase the policy does not list.
    review(path, "bob")
        .args(["leaf", "--accept", "--until", "M9"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "unknown phase `M9` in `until`; the `phases` of the policy lists `M0`, `M1`",
        ));

    // Act & Assert: a phase the project is past.
    move_to_m1(path);
    review(path, "bob")
        .args(["leaf", "--accept", "--until", "M0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "the current phase `M1` is past `until: M0`: the record would count for nothing",
        ));
    assert_eq!(records_of(path, "bob"), [] as [Value; 0]);
}

#[test]
fn until_with_a_flag_it_says_nothing_for_is_a_usage_error() {
    let dir = project();
    let hold = format!("sha256:{}", "0".repeat(64));
    let refused: [&[&str]; 9] = [
        // Without the flag of a decision, and with no target.
        &["--until", "M0"],
        &["leaf", "--until", "M0"],
        // With a decision that agrees to nothing.
        &["leaf", "--hold", "--comment", "why", "--until", "M0"],
        &["leaf", "--abstain", "--until", "M0"],
        &["--abstain", "--on", &hold, "--until", "M0"],
        &["--release", &hold, "--comment", "why", "--until", "M0"],
        &["--reattach", &hold, "--to", "leaf", "--until", "M0"],
        // With the forms that record nothing.
        &["--list", "--until", "M0"],
        // On a part of the policy: the reservation is of a record on a node.
        &["--policy", "current", "--accept", "--until", "M0"],
    ];
    for args in refused {
        review(dir.path(), "bob")
            .args(args)
            .assert()
            .code(2)
            .stderr(predicate::str::contains("--until"));
    }
    assert_eq!(records_of(dir.path(), "bob"), [] as [Value; 0]);
}
