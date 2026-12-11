//! Subprocess tests for the form of `inka review` that records one decision
//! given on the command line, in a project of format 2: the five labels, the
//! holds they name, what the rules refuse, and the flags of each format.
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
    Command::cargo_bin("inka").expect("the inka binary should build")
}

const ROOT: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n";
const LEAF: &str = "fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n";
const DOUBT: &str = "fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n\n";

/// A project of `format` with `argument` as its one file.
fn project_of(format: u8, argument: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let format = if format == 2 { "format = 2\n" } else { "" };
    fs::write(
        dir.path().join("inka.toml"),
        format!(
            "[project]\nname = \"labels\"\n{format}\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n"
        ),
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    write_argument(dir.path(), argument);
    dir
}

fn write_argument(dir: &Path, argument: &str) {
    fs::write(dir.join("argument").join("arg.inka"), argument).expect("the argument writes");
}

/// A project of format 2: `root` rests on `leaf` and is argued against by
/// `doubt`, which lists nothing.
fn project() -> tempfile::TempDir {
    project_of(2, &format!("{ROOT}{LEAF}{DOUBT}"))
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

/// The lines of an approver's file, each parsed; none when there is no file.
fn lines(dir: &Path, approver: &str) -> Vec<Value> {
    fs::read_to_string(dir.join("records").join(format!("{approver}.jsonl")))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a line is JSON"))
        .collect()
}

/// Every file under the project, with its content, sorted by path: what a
/// refused decision must leave as it was. The lock file a write leaves in
/// the root is not part of the project.
fn everything(dir: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, root: &Path, files: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, root, files);
            } else if path.file_name().is_some_and(|name| name != ".inka.lock") {
                let relative = path.strip_prefix(root).expect("under the root");
                files.push((
                    relative.to_string_lossy().into_owned(),
                    fs::read_to_string(&path).expect("the file reads"),
                ));
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    files.sort();
    files
}

/// The identifiers of the holds `inka eval` reports, in its order.
fn holds(dir: &Path) -> Vec<String> {
    let output = inka()
        .arg("eval")
        .arg(dir)
        .arg("--json")
        .output()
        .expect("inka eval runs");
    let report: Value = serde_json::from_slice(&output.stdout).expect("the report is JSON");
    // The report has no list when there is no hold.
    report["holds"]
        .as_array()
        .map(|holds| {
            holds
                .iter()
                .map(|hold| hold["id"].as_str().expect("an identifier").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Places a hold as `approver` on `target` and returns its identifier.
fn hold(dir: &Path, approver: &str, target: &str, comment: &str) -> String {
    let before = holds(dir);
    review(dir, approver)
        .args([target, "--hold", "--comment", comment])
        .assert()
        .success();
    holds(dir)
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the hold is reported")
}

/// Runs a decision that must be refused: exit code 1, `message` on standard
/// error, nothing on standard output and nothing written.
fn refused(dir: &Path, approver: &str, args: &[&str], message: &str) {
    let before = everything(dir);
    review(dir, approver)
        .args(args)
        .assert()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains(format!("error: {message}")));
    assert_eq!(everything(dir), before, "{args:?} wrote something");
}

#[test]
fn each_of_the_five_labels_is_recorded_from_the_command_line() {
    // Arrange
    let dir = project();
    let path = dir.path();

    // Act & Assert: an accept on the pro side, a resolved on the con side.
    review(path, "alice")
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stdout("recorded accept of fiat:leaf in records/alice.jsonl\n");
    review(path, "alice")
        .args(["doubt", "--resolved", "--comment", "answered in the text"])
        .assert()
        .success()
        .stdout("recorded resolved of fiat:doubt in records/alice.jsonl\n");
    // A hold, and an abstain on a node.
    review(path, "bob")
        .args(["leaf", "--hold", "--comment", "not given at all"])
        .assert()
        .success()
        .stdout("recorded hold of fiat:leaf in records/bob.jsonl\n");
    review(path, "carol")
        .args(["root", "--abstain"])
        .assert()
        .success()
        .stdout("recorded abstain of objective:root in records/carol.jsonl\n");
    // An abstain on the hold, and its release: each names the hold.
    let id = holds(path).remove(0);
    review(path, "carol")
        .args(["--abstain", "--on", &id])
        .assert()
        .success()
        .stdout(format!(
            "recorded abstain of {id} (on fiat:leaf) in records/carol.jsonl\n"
        ));
    review(path, "dave")
        .args(["--release", &id, "--comment", "it is given"])
        .assert()
        .success()
        .stdout(format!(
            "recorded release of {id} (on fiat:leaf) in records/dave.jsonl\n"
        ));

    // Assert: the records, each made by the front end that shows no page.
    let label = |approver: &str| -> Vec<String> {
        lines(path, approver)
            .iter()
            .map(|record| record["label"].as_str().expect("a label").to_owned())
            .collect()
    };
    assert_eq!(label("alice"), ["accept", "resolved"]);
    assert_eq!(label("bob"), ["hold"]);
    assert_eq!(label("carol"), ["abstain", "abstain"]);
    assert_eq!(label("dave"), ["release"]);
    let alice = lines(path, "alice");
    assert_eq!(alice[0]["target"], "fiat:leaf");
    assert_eq!(alice[0]["side"], "pro");
    assert_eq!(alice[1]["target"], "fiat:doubt");
    assert_eq!(alice[1]["side"], "con");
    assert_eq!(alice[1]["comment"], "answered in the text");
    assert_eq!(lines(path, "bob")[0]["comment"], "not given at all");
    let carol = lines(path, "carol");
    assert_eq!(carol[0]["re"], Value::Null);
    assert_eq!(carol[1]["re"], id.as_str());
    let dave = &lines(path, "dave")[0];
    assert_eq!(dave["re"], id.as_str());
    assert_eq!(dave["comment"], "it is given");
    for approver in ["alice", "bob", "carol", "dave"] {
        for record in lines(path, approver) {
            assert_eq!(record["v"], 2, "{record}");
            assert_eq!(record["frontend"], "review-args", "{record}");
            // Signing is not built yet: a record is written unsigned.
            assert_eq!(record["sig"], Value::Null, "{record}");
        }
    }
    assert_eq!(holds(path), Vec::<String>::new());
}

#[test]
fn a_hold_is_named_in_full_or_by_the_first_digits_of_its_identifier() {
    // Arrange
    let dir = project();
    let path = dir.path();
    let id = hold(path, "bob", "leaf", "not given at all");
    let digits = id.strip_prefix("sha256:").expect("an identifier");

    // Act & Assert: eight digits name it, with or without the prefix of the
    // identifier.
    review(path, "carol")
        .args(["--abstain", "--on", &digits[..8]])
        .assert()
        .success()
        .stdout(format!(
            "recorded abstain of {id} (on fiat:leaf) in records/carol.jsonl\n"
        ));
    review(path, "dave")
        .args(["--abstain", "--on", &format!("sha256:{}", &digits[..12])])
        .assert()
        .success();
    assert_eq!(lines(path, "dave")[0]["re"], id.as_str());
    // All 64 digits without the prefix are the identifier as well.
    assert_eq!(digits.len(), 64);
    review(path, "frank")
        .args(["--abstain", "--on", digits])
        .assert()
        .success()
        .stdout(format!(
            "recorded abstain of {id} (on fiat:leaf) in records/frank.jsonl\n"
        ));
    // And 64 digits that are those of no record are answered by the rules.
    let none = "0".repeat(64);
    refused(
        path,
        "frank",
        &["--release", &none, "--comment", "why"],
        &format!("no hold has the identifier sha256:{none}"),
    );

    // Fewer than eight digits, what is no digit, and the start of no hold's
    // identifier are refused.
    let shape = "does not name a hold: a hold is named by the identifier of its record, `sha256:` \
                 and 64 hex digits, or by the first 8 or more of the digits";
    refused(
        path,
        "erin",
        &["--release", &digits[..7], "--comment", "why"],
        &format!("`{}` {shape}", &digits[..7]),
    );
    refused(
        path,
        "erin",
        &["--release", "the-hold-on-leaf", "--comment", "why"],
        &format!("`the-hold-on-leaf` {shape}"),
    );
    let other = if digits.starts_with("00000000") {
        "11111111"
    } else {
        "00000000"
    };
    refused(
        path,
        "erin",
        &["--release", other, "--comment", "why"],
        &format!("no hold has an identifier that starts with {other}"),
    );

    // A prefix names a released hold too, and the rules say that it is.
    review(path, "erin")
        .args(["--release", &digits[..8], "--comment", "it is given"])
        .assert()
        .success();
    refused(
        path,
        "erin",
        &["--release", &digits[..8], "--comment", "again"],
        &format!("the hold {id} is already released"),
    );
}

#[test]
fn what_the_rules_refuse_exits_with_1_says_what_is_missing_and_writes_nothing() {
    // Arrange: alice has accepted the leaf; bob holds the root.
    let dir = project_of(
        2,
        &format!(
            "{ROOT}{LEAF}{DOUBT}fiat orphan {{\n    ```\n    reached by nothing\n    ```\n}}\n"
        ),
    );
    let path = dir.path();
    review(path, "alice")
        .args(["leaf", "--accept"])
        .assert()
        .success();
    let id = hold(path, "bob", "root", "too strong");

    // Act & Assert: a hold and a release must say why.
    refused(
        path,
        "carol",
        &["leaf", "--hold"],
        "a hold must say why: a comment is required",
    );
    refused(
        path,
        "carol",
        &["--release", &id],
        "a release must say why: a comment is required",
    );
    // A further record on a target the approver has judged must say why.
    refused(
        path,
        "alice",
        &["leaf", "--abstain"],
        "`alice` already has a record on `leaf` as it reads now: a further record must say why, \
         a comment is required",
    );
    // An accept on a node on hold.
    refused(
        path,
        "carol",
        &["root", "--accept"],
        "`root` is on hold, and an accept is not recorded on it until every hold on it is \
         released",
    );
    // A label that is not the one the side of the node takes.
    refused(
        path,
        "carol",
        &["doubt", "--accept"],
        "`doubt` is on the con side, and an accept is not recorded there: a node of that side \
         takes a resolved, with `--resolved`",
    );
    refused(
        path,
        "carol",
        &["leaf", "--resolved"],
        "`leaf` is on the pro side, and a resolved is not recorded there: a node of that side \
         takes an accept, with `--accept`",
    );
    // A node on neither side, and what is no node.
    refused(
        path,
        "carol",
        &["orphan", "--accept"],
        "`orphan` is on neither side",
    );
    refused(
        path,
        "carol",
        &["nowhere", "--hold", "--comment", "why"],
        "",
    );
    // A hold that is not there, and one that is not failing.
    let nothing = format!("sha256:{}", "0".repeat(64));
    refused(
        path,
        "carol",
        &["--release", &nothing, "--comment", "why"],
        &format!("no hold has the identifier {nothing}"),
    );
    refused(
        path,
        "carol",
        &["--abstain", "--on", &nothing],
        &format!("no hold has the identifier {nothing}"),
    );
    refused(
        path,
        "carol",
        &["--reattach", &id, "--to", "leaf"],
        &format!(
            "the hold {id} is in force on root: only a hold that fails the overall result is \
             reattached; release it to end it"
        ),
    );
}

#[test]
fn reattaching_writes_a_hold_on_the_destination_and_a_release_of_the_old_hold() {
    // Arrange: bob holds `leaf`, which is then taken out of the argument
    // with everything that listed it: the hold is in force on no node.
    let dir = project();
    let path = dir.path();
    let id = hold(path, "bob", "leaf", "not given at all");
    write_argument(
        path,
        "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n    defeaters: doubt\n}\n\n\
         fiat kept {\n    ```\n    something else\n    ```\n}\n\n\
         fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n",
    );
    inka()
        .arg("eval")
        .arg(path)
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "holds that fail the overall result",
        ));

    // Act & Assert: a destination on the other side is refused, and
    // nothing is written.
    refused(
        path,
        "carol",
        &["--reattach", &id, "--to", "doubt"],
        "`doubt` is on the con side and the hold was placed on the pro side: a hold is \
         reattached to a node of its own side",
    );
    refused(path, "carol", &["--reattach", &id, "--to", "nowhere"], "");

    // Act: it is reattached to a node of its side, named by a prefix.
    let digits = &id["sha256:".len()..][..10];
    let output = review(path, "carol")
        .args(["--reattach", digits, "--to", "kept"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    // Assert: two records in one write, and a line for each: the new hold
    // on the destination, then the release of the old one.
    let written = lines(path, "carol");
    assert_eq!(written.len(), 2);
    assert_eq!(written[0]["label"], "hold");
    assert_eq!(written[0]["target"], "fiat:kept");
    // The new hold says where it came from, in the words the core gives it.
    assert_eq!(
        written[0]["comment"],
        "reattached from the hold of bob on fiat:leaf: not given at all"
    );
    assert_eq!(written[1]["label"], "release");
    assert_eq!(written[1]["re"], id.as_str());
    assert_eq!(written[0]["frontend"], "review-args");
    assert_eq!(written[1]["frontend"], "review-args");
    assert_eq!(
        String::from_utf8(output).expect("UTF-8"),
        format!(
            "recorded hold of fiat:kept in records/carol.jsonl\n\
             recorded release of {id} (on fiat:leaf) in records/carol.jsonl\n"
        )
    );
    // The old hold is gone and the new one is in force on the destination.
    let now = holds(path);
    assert_eq!(now.len(), 1);
    assert_ne!(now[0], id);
}

#[test]
fn releasing_a_hold_on_a_node_of_the_con_side_that_stands_says_what_holds_remain_on_it() {
    // Arrange: three holds on `doubt`, which lists nothing and so stands;
    // carol has two of them.
    let dir = project();
    let path = dir.path();
    let first = hold(path, "bob", "doubt", "not argued");
    let second = hold(path, "carol", "doubt", "nor to me");
    let third = hold(path, "dave", "doubt", "nor to me either");

    // Act & Assert: each release says how many holds remain and whose.
    review(path, "erin")
        .args(["--release", &first, "--comment", "it is argued"])
        .assert()
        .success()
        .stdout(format!(
            "recorded release of {first} (on fiat:doubt) in records/erin.jsonl\n\
             2 holds remain on fiat:doubt: by carol, dave\n"
        ));
    review(path, "erin")
        .args(["--release", &second, "--comment", "it is argued"])
        .assert()
        .success()
        .stdout(format!(
            "recorded release of {second} (on fiat:doubt) in records/erin.jsonl\n\
             1 hold remains on fiat:doubt: by dave\n"
        ));
    // With none left, it can be removed.
    review(path, "erin")
        .args(["--release", &third, "--comment", "it is argued"])
        .assert()
        .success()
        .stdout(format!(
            "recorded release of {third} (on fiat:doubt) in records/erin.jsonl\n\
             no hold remains on fiat:doubt: it can be removed\n"
        ));

    // A release of a hold on a node of the pro side says nothing more.
    let on_leaf = hold(path, "bob", "leaf", "not given at all");
    review(path, "erin")
        .args(["--release", &on_leaf, "--comment", "it is given"])
        .assert()
        .success()
        .stdout(format!(
            "recorded release of {on_leaf} (on fiat:leaf) in records/erin.jsonl\n"
        ));
}

#[test]
fn a_flag_of_the_other_format_is_refused_in_one_sentence_and_writes_nothing() {
    // Arrange
    let second = project();
    let first = project_of(
        1,
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    let id = format!("sha256:{}", "0".repeat(64));

    // Act & Assert: the flags of format 1 in a project of format 2.
    for args in [
        vec!["leaf", "--approve"],
        vec!["leaf", "--decline", "--comment", "why"],
    ] {
        refused(
            second.path(),
            "alice",
            &args,
            &format!(
                "`{}` is a flag of format 1; this project is of format 2\n",
                args[1]
            ),
        );
    }
    assert!(!second.path().join("records").exists());
    assert!(!second.path().join("approvals").exists());

    // The flags of format 2 in a project of format 1.
    for (flag, args) in [
        ("--accept", vec!["leaf", "--accept"]),
        ("--resolved", vec!["leaf", "--resolved"]),
        ("--hold", vec!["leaf", "--hold", "--comment", "why"]),
        ("--abstain", vec!["leaf", "--abstain"]),
        ("--abstain", vec!["--abstain", "--on", &id]),
        ("--release", vec!["--release", &id, "--comment", "why"]),
        ("--reattach", vec!["--reattach", &id, "--to", "leaf"]),
    ] {
        refused(
            first.path(),
            "alice",
            &args,
            &format!("`{flag}` is a flag of format 2; this project is of format 1\n"),
        );
    }
    assert!(!first.path().join("records").exists());
    assert!(!first.path().join("approvals").exists());

    // A project of format 1 records with its own flags as it always has.
    review(first.path(), "alice")
        .args(["leaf", "--approve"])
        .assert()
        .success()
        .stdout("recorded approve of fiat:leaf in approvals/alice.jsonl\n");
    review(first.path(), "bob")
        .args(["leaf", "--decline", "--comment", "not given"])
        .assert()
        .success()
        .stdout("recorded decline of fiat:leaf in approvals/bob.jsonl\n");
}

#[test]
fn the_flags_of_a_decision_are_told_apart_before_a_project_is_read() {
    // Arrange: no project at all.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let id = format!("sha256:{}", "0".repeat(64));

    // Act & Assert: what the flags themselves rule out is a usage error.
    for args in [
        vec!["leaf"],
        vec!["leaf", "--accept", "--hold"],
        vec!["--accept"],
        vec!["--abstain"],
        vec!["leaf", "--abstain", "--on", &id],
        vec!["leaf", "--release", &id],
        vec!["--reattach", &id],
        vec!["--to", "leaf"],
        vec!["--on", &id],
        vec!["--comment", "why"],
        vec!["--list", "--release", &id],
    ] {
        review(dir.path(), "alice")
            .args(&args)
            .assert()
            .code(2)
            .stdout("");
    }
}
