//! Subprocess tests for the records of a project of format 2: what
//! `inka review` writes under `records/`, what `inka eval` reads back and
//! says about what it does not count, and what `inka check` says about the
//! store.
//!
//! The projects are written to a temporary directory: each test writes
//! records into its own.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

/// A project of format 2: `root` rests on `leaf` and `twin`, which say the
/// same thing and so have the same local view, and is argued against by
/// `doubt`, which is answered by `answer`.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"records-v2\"\nformat = 2\n\n[phases]\norder = [\"M0\", \"M1\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root #mission {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        twin\n    defeaters: doubt\n}\n\n\
         fiat leaf #given #mass {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat twin {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat doubt {\n    ```\n    the claim is too strong\n    ```\n    defeaters: answer\n}\n\n\
         fiat answer {\n    ```\n    the claim is as strong as the evidence\n    ```\n}\n",
    )
    .expect("the argument writes");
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

fn approve(dir: &Path, approver: &str, id: &str) -> assert_cmd::assert::Assert {
    review(dir, approver).arg(id).arg("--approve").assert()
}

/// The lines of an approver's file, each parsed.
fn lines(dir: &Path, approver: &str) -> Vec<Value> {
    fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
        .expect("the approver's file is there")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a line is JSON"))
        .collect()
}

/// The files under `records/views`, sorted.
fn views(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir.join("records/views"))
        .map(|entries| {
            entries
                .map(|entry| entry.expect("an entry").path())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

#[test]
fn an_approval_is_written_to_records_as_an_accept_or_a_resolved_by_the_side() {
    // Arrange
    let dir = project();

    // Act: one node of the pro side, one of the con side.
    approve(dir.path(), "alice", "leaf")
        .success()
        .stdout("recorded accept of fiat:leaf in records/alice.jsonl\n");
    approve(dir.path(), "alice", "doubt")
        .success()
        .stdout("recorded resolved of fiat:doubt in records/alice.jsonl\n");

    // Assert: v2 records, unsigned, under `records/` and nowhere else.
    assert!(!dir.path().join("approvals").exists());
    let records = lines(dir.path(), "alice");
    assert_eq!(records.len(), 2);
    let leaf = &records[0];
    assert_eq!(leaf["v"], 2);
    assert_eq!(leaf["target"], "fiat:leaf");
    assert_eq!(leaf["side"], "pro");
    assert_eq!(leaf["label"], "accept");
    assert_eq!(leaf["comment"], Value::Null);
    assert_eq!(leaf["re"], Value::Null);
    assert_eq!(leaf["ancestors"], serde_json::json!([["root", "leaf"]]));
    assert_eq!(leaf["tags"], serde_json::json!(["given", "mass"]));
    assert_eq!(leaf["approver"], "alice");
    assert_eq!(leaf["phase"], "M0");
    assert_eq!(leaf["frontend"], "review-args");
    for field in ["key_id", "sig", "cert", "until", "policy_hash"] {
        assert_eq!(leaf[field], Value::Null, "{field}");
    }
    let doubt = &records[1];
    assert_eq!(doubt["side"], "con");
    assert_eq!(doubt["label"], "resolved");
    assert_eq!(doubt["ancestors"], serde_json::json!([["root", "doubt"]]));
    assert_eq!(doubt["tags"], serde_json::json!([]));
}

#[test]
fn an_email_address_given_with_as_is_an_approver_under_format_2_only() {
    // Arrange
    let dir = project();
    let email = "shun.iwata+inka@example.com";

    // Act: the name names the file, as it is written.
    approve(dir.path(), email, "leaf").success().stdout(format!(
        "recorded accept of fiat:leaf in records/{email}.jsonl\n"
    ));

    // Assert: read back from that file, and counted.
    let records = lines(dir.path(), email);
    assert_eq!(records[0]["approver"], email);
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("fiat:leaf").not());
    // A name a file cannot carry is refused, with the reason.
    approve(dir.path(), "../alice", "leaf")
        .failure()
        .stderr(predicate::str::contains(
            "approver `../alice` cannot name a record file: it contains `/`",
        ));

    // A project of format 1 keeps the rule it had: no `@` in a name.
    let manifest = dir.path().join("inka.toml");
    let text = fs::read_to_string(&manifest).expect("reads");
    fs::write(&manifest, text.replace("format = 2\n", "")).expect("writes");
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    )
    .expect("writes");
    approve(dir.path(), email, "leaf")
        .failure()
        .stderr(predicate::str::contains(
            "must be non-empty and usable as a file name",
        ));
    assert!(!dir.path().join("approvals").exists());
}

#[test]
fn a_name_entered_in_another_case_is_the_same_approver_with_one_file_and_both_spellings() {
    // Arrange: an argument of three nodes that say three things, and an
    // approval under one spelling of an address.
    let dir = project();
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        other\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat other {\n    ```\n    taken as given too\n    ```\n}\n",
    )
    .expect("the argument writes");
    approve(dir.path(), "alice@example.com", "leaf")
        .success()
        .stdout("recorded accept of fiat:leaf in records/alice@example.com.jsonl\n");

    // Act: another under a second spelling.
    approve(dir.path(), "Alice@Example.com", "other")
        .success()
        // Said to be where it is: in the file the approver already has.
        .stdout("recorded accept of fiat:other in records/alice@example.com.jsonl\n");

    // Assert: one file, each record with the name as it was entered.
    let files: Vec<String> = fs::read_dir(dir.path().join("records"))
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name != "views")
        .collect();
    assert_eq!(files, ["alice@example.com.jsonl"]);
    let records = lines(dir.path(), "alice@example.com");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["approver"], "alice@example.com");
    assert_eq!(records[1]["approver"], "Alice@Example.com");
    // And the store reads: a record under the other spelling sits in the
    // approver's file, and both are counted. The verdict is there, so a
    // store that could not be read does not pass for one that says nothing
    // of the two nodes.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 2/3\n"))
        .stdout(predicate::str::contains("fiat:leaf").not())
        .stdout(predicate::str::contains("fiat:other").not())
        .stdout(predicate::str::contains("objective:root"))
        .stderr(predicate::str::contains("names approver").not());
}

#[test]
fn the_list_of_a_session_does_not_change_with_the_case_its_name_is_given_in() {
    // Arrange: `leaf` approved and `other` declined under one spelling.
    let dir = project();
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        other\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat other {\n    ```\n    taken as given too\n    ```\n}\n",
    )
    .expect("the argument writes");
    approve(dir.path(), "alice@example.com", "leaf").success();
    review(dir.path(), "alice@example.com")
        .args(["other", "--decline", "--comment", "not given"])
        .assert()
        .success();
    let list = |approver: &str| {
        let output = review(dir.path(), approver)
            .arg("--list")
            .output()
            .expect("the command runs");
        assert!(output.status.success(), "{approver}");
        String::from_utf8(output.stdout).expect("the list is text")
    };

    // Act: the same list, with only the spelling of `--as` changed.
    let small = list("alice@example.com");
    let capital = list("Alice@Example.com");

    // Assert: the same, to the byte. The approval is the session's own and
    // is not offered back to it as another's; the name on the record is
    // shown as it was entered.
    assert_eq!(capital, small);
    assert!(!small.contains("Approved by others"), "{small}");
    assert!(
        small.contains("fiat:other  by alice@example.com"),
        "{small}"
    );
    // A session of another name is offered the approval, as another's.
    let another = list("alice@example.org");
    assert!(
        another.contains("Approved by others (1)\n  fiat:leaf"),
        "{another}"
    );
    assert!(another.contains("by alice@example.com"), "{another}");
}

#[test]
fn a_decline_is_written_as_a_hold_with_its_comment_and_the_edges_up_to_the_root() {
    // Arrange
    let dir = project();

    // Act: `answer` is listed by `doubt`, which `root` lists.
    review(dir.path(), "alice")
        .args(["answer", "--decline", "--comment", "it answers nothing"])
        .assert()
        .success()
        .stdout("recorded hold of fiat:answer in records/alice.jsonl\n");

    // Assert: a defeater of a defeater is on the pro side.
    let records = lines(dir.path(), "alice");
    let hold = &records[0];
    assert_eq!(hold["label"], "hold");
    assert_eq!(hold["side"], "pro");
    assert_eq!(hold["comment"], "it answers nothing");
    assert_eq!(
        hold["ancestors"],
        serde_json::json!([["doubt", "answer"], ["root", "doubt"]])
    );
}

#[test]
fn writing_a_record_stores_its_local_view_and_two_records_of_one_view_share_the_file() {
    // Arrange
    let dir = project();

    // Act: `leaf` and `twin` have the same local view; two approvers judge.
    approve(dir.path(), "alice", "leaf").success();
    approve(dir.path(), "alice", "twin").success();
    approve(dir.path(), "bob", "leaf").success();

    // Assert: three records, one stored view, named after the hash they
    // share.
    let alice = lines(dir.path(), "alice");
    let bob = lines(dir.path(), "bob");
    let hash = alice[0]["view_hash"].as_str().expect("a hash");
    assert_eq!(alice[1]["view_hash"], hash);
    assert_eq!(bob[0]["view_hash"], hash);
    let stored = views(dir.path());
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(
        stored[0].file_name().expect("a name").to_string_lossy(),
        format!("{}.json", hash.trim_start_matches("sha256:"))
    );
    let view: Value =
        serde_json::from_str(&fs::read_to_string(&stored[0]).expect("reads")).expect("JSON");
    assert_eq!(view["kind"], "fiat");
    assert_eq!(view["description"], "taken as given");

    // A view of another kind, with its lists: the objective's.
    approve(dir.path(), "alice", "root").success();
    assert_eq!(views(dir.path()).len(), 2);
    let root_hash = lines(dir.path(), "alice")[2]["view_hash"]
        .as_str()
        .expect("a hash")
        .trim_start_matches("sha256:")
        .to_owned();
    let root: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(format!("records/views/{root_hash}.json")))
            .expect("the objective's view is stored"),
    )
    .expect("JSON");
    assert_eq!(root["kind"], "objective");
    assert_eq!(root["supporters"].as_array().expect("a list").len(), 2);
    assert_eq!(
        root["defeaters"][0]["description"],
        "the claim is too strong"
    );
    // The store checks clean.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("stored").not());
}

#[test]
fn approving_everything_is_read_back_and_a_hold_on_the_current_text_vetoes() {
    // Arrange
    let dir = project();
    for id in ["root", "leaf", "twin", "doubt", "answer"] {
        approve(dir.path(), "alice", id).success();
    }

    // Act & Assert: every record counts as an approval of its node.
    review(dir.path(), "alice")
        .arg("--list")
        .assert()
        .success()
        .stdout("nothing needs review\n");
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::starts_with("established 5/5"));

    // A hold on the current text is read as a decline is: a veto on the
    // node, which takes what lists it as a supporter with it.
    review(dir.path(), "bob")
        .args(["leaf", "--decline", "--comment", "not given at all"])
        .assert()
        .success();
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 3/5"))
        .stdout(predicate::str::contains("not given at all"));
}

#[test]
fn check_reports_an_edited_stored_view_naming_the_file_and_eval_does_not_read_it() {
    // Arrange: a recorded approval, then one word of the stored text edited
    // and a file that is not a view put beside it.
    let dir = project();
    for id in ["root", "leaf", "twin", "doubt", "answer"] {
        approve(dir.path(), "alice", id).success();
    }
    let stored = views(dir.path());
    let edited = stored
        .iter()
        .find(|path| {
            fs::read_to_string(path)
                .expect("reads")
                .contains("taken as given")
        })
        .expect("the leaf's view is stored");
    let text = fs::read_to_string(edited).expect("reads");
    fs::write(edited, text.replace("taken as given", "taken as proven")).expect("the edit writes");
    fs::write(dir.path().join("records/views/junk.json"), "not json").expect("writes");

    // Act & Assert: the check names both files and fails.
    let name = edited
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(&name))
        .stderr(predicate::str::contains("does not match its name"))
        .stderr(predicate::str::contains("junk.json"));
    // Evaluation answers as before: it reads the records, not the views.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::starts_with("established 5/5"));
}

#[test]
fn a_project_with_an_approvals_directory_is_told_the_new_name_and_its_v1_records_do_not_count() {
    // Arrange: the records a project of format 1 would have kept.
    let dir = project();
    fs::create_dir(dir.path().join("approvals")).expect("the directory creates");
    fs::write(
        dir.path().join("approvals/alice.jsonl"),
        "{\"v\":1,\"target\":\"fiat:leaf\",\"view_hash\":\"sha256:59481b66866b8ca5f21be852caa2f692a757841d5f58221fa189b2e12a6b42a5\",\"label\":\"approve\",\"comment\":null,\"approver\":\"alice\",\"key_id\":\"alice\",\"timestamp\":\"2026-09-10T08:30:00Z\",\"phase\":\"M0\",\"until\":null,\"policy_hash\":null,\"sig\":\"\"}\n",
    )
    .expect("the record writes");

    // Act & Assert
    let told = || {
        predicate::str::contains("`approvals/` is not read in a project of format 2")
            .and(predicate::str::contains("`records/`"))
    };
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stderr(told());
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 0/5"))
        .stderr(told());
}

#[test]
fn a_v1_record_under_records_is_rejected_naming_the_version() {
    // Arrange: the same line, moved to where format 2 keeps its records.
    let dir = project();
    fs::create_dir(dir.path().join("records")).expect("the directory creates");
    fs::write(
        dir.path().join("records/alice.jsonl"),
        "{\"v\":1,\"target\":\"fiat:leaf\",\"view_hash\":\"sha256:59481b66866b8ca5f21be852caa2f692a757841d5f58221fa189b2e12a6b42a5\",\"label\":\"approve\",\"comment\":null,\"approver\":\"alice\",\"key_id\":\"alice\",\"timestamp\":\"2026-09-10T08:30:00Z\",\"phase\":\"M0\",\"until\":null,\"policy_hash\":null,\"sig\":\"\"}\n",
    )
    .expect("the record writes");

    // Act & Assert: loud, with the file and the line; nothing is evaluated
    // and nothing more is recorded into a store that does not read.
    let rejected = || {
        predicate::str::contains("alice.jsonl:1:").and(predicate::str::contains(
            "record version 1 is not supported",
        ))
    };
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(rejected());
    approve(dir.path(), "bob", "leaf")
        .failure()
        .stderr(rejected());
    assert!(!dir.path().join("records/bob.jsonl").exists());
}

#[test]
fn eval_names_the_abstains_and_releases_it_reads_and_does_not_count() {
    // Arrange: a hold, then by hand an abstain on the node and a release of
    // the hold — `inka review` writes neither yet.
    let dir = project();
    review(dir.path(), "alice")
        .args(["leaf", "--decline", "--comment", "not given at all"])
        .assert()
        .success();
    let hold = lines(dir.path(), "alice").remove(0);
    let with = |label: &str, comment: Value, re: Value, timestamp: &str| {
        let mut record = hold.clone();
        record["label"] = label.into();
        record["comment"] = comment;
        record["re"] = re;
        record["timestamp"] = timestamp.into();
        record.to_string()
    };
    // The identifier of the hold, which a release names it by.
    let id = inka_core::record::v2::Record::from_line(&hold.to_string())
        .expect("the hold reads")
        .id()
        .to_string();
    let extra = format!(
        "{}\n{}\n",
        with("abstain", Value::Null, Value::Null, "2026-12-08T00:00:00Z"),
        with(
            "release",
            "it was given after all".into(),
            id.into(),
            "2026-12-09T00:00:00Z"
        ),
    );
    let path = dir.path().join("records/alice.jsonl");
    let text = fs::read_to_string(&path).expect("reads");
    fs::write(&path, format!("{text}{extra}")).expect("the records write");

    // Act & Assert: both are read — a malformed one would stop the run — and
    // named as not counted; the hold they are about still vetoes.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::contains("not given at all"))
        .stderr(predicate::str::contains(
            "2 of the records are read and not counted",
        ))
        .stderr(predicate::str::contains("an abstain (1) or a release (1)"))
        // What is said of the hold is true whether or not the node still
        // reads as it did: a release ends none, and a hold on another text
        // stops nothing.
        .stderr(predicate::str::contains("A release ends no hold yet"))
        .stderr(predicate::str::contains("while the node reads as it did"))
        .stderr(predicate::str::contains("still in force").not());
}

#[test]
fn a_node_no_objective_reaches_takes_no_record() {
    // Arrange: a block nothing lists is on neither side.
    let dir = project();
    let path = dir.path().join("argument/arg.inka");
    let text = fs::read_to_string(&path).expect("reads");
    fs::write(
        &path,
        format!("{text}\nfiat orphan {{\n    ```\n    alone\n    ```\n}}\n"),
    )
    .expect("writes");

    // Act & Assert
    approve(dir.path(), "alice", "orphan")
        .failure()
        .stderr(predicate::str::contains("`orphan` is on neither side"));
    assert!(!dir.path().join("records").exists());
    // And the list does not offer it: it is among the blocked, with why.
    review(dir.path(), "alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains("blocked"))
        .stdout(predicate::str::contains(
            "no objective reaches it, so it is on neither side and takes no record",
        ));
}
