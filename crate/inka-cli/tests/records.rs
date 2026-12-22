//! Subprocess tests for the records of a project: what
//! `inka review` writes under `records/`, what `inka eval` reads back and
//! says about what it does not count, and what `inka check` says about the
//! store.
//!
//! The projects are written to a temporary directory: each test writes
//! records into its own.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use inka_core::identity::Provider;
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::record::v2::{Record, RecordFields};
use inka_core::record::v3::NodeFields;
use predicates::prelude::*;
use serde_json::Value;

mod common;
use common::{device, owner_only, valid_device};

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

/// A project without a policy: `root` rests on `leaf` and `twin`, which say the
/// same thing under the same tags and so have the same local view, and is
/// argued against by `doubt`, which is answered by `answer`.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"records\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root #mission {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        twin\n    defeaters: doubt\n}\n\n\
         fiat leaf #given #mass {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat twin #mass #given {\n    ```\n    taken as given\n    ```\n}\n\n\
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

/// Records the acceptance a node of the side of `id` takes: a resolved on
/// `doubt`, the node of the con side in these projects, an accept elsewhere.
fn accept(dir: &Path, approver: &str, id: &str) -> assert_cmd::assert::Assert {
    let flag = if id == "doubt" {
        "--resolved"
    } else {
        "--accept"
    };
    review(dir, approver).arg(id).arg(flag).assert()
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
fn an_acceptance_is_written_to_records_as_an_accept_or_a_resolved_by_the_side() {
    // Arrange
    let dir = project();

    // Act: one node of the pro side, one of the con side.
    accept(dir.path(), "alice", "leaf")
        .success()
        .stdout("recorded accept of fiat:leaf in records/alice.jsonl\n");
    accept(dir.path(), "alice", "doubt")
        .success()
        .stdout("recorded resolved of fiat:doubt in records/alice.jsonl\n");

    // Assert: records v3, unsigned, under `records/` and nowhere else.
    assert!(!dir.path().join("approvals").exists());
    let records = lines(dir.path(), "alice");
    assert_eq!(records.len(), 2);
    let leaf = &records[0];
    assert_eq!(leaf["v"], 3);
    assert_eq!(leaf["target"], "fiat:leaf");
    assert_eq!(leaf["side"], "pro");
    assert_eq!(leaf["label"], "accept");
    assert_eq!(leaf["comment"], Value::Null);
    assert_eq!(leaf["re"], Value::Null);
    assert_eq!(leaf["ancestors"], serde_json::json!([["root", "leaf"]]));
    assert_eq!(leaf["tags"], serde_json::json!(["given", "mass"]));
    assert_eq!(leaf["reviewer"], "alice");
    // The project has no policy, and so no phase.
    assert_eq!(leaf["phase"], Value::Null);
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
fn an_email_address_given_with_as_is_an_approver() {
    // Arrange
    let dir = project();
    let email = "shun.iwata+inka@example.com";

    // Act: the name names the file, as it is written.
    accept(dir.path(), email, "leaf").success().stdout(format!(
        "recorded accept of fiat:leaf in records/{email}.jsonl\n"
    ));

    // Assert: read back from that file, and counted.
    let records = lines(dir.path(), email);
    assert_eq!(records[0]["reviewer"], email);
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains("fiat:leaf").not());
    // A name a file cannot carry is refused, with the reason.
    accept(dir.path(), "../alice", "leaf")
        .failure()
        .stderr(predicate::str::contains(
            "reviewer `../alice` cannot name a record file: it contains `/`",
        ));
}

#[test]
fn a_name_entered_in_another_case_is_the_same_approver_with_one_file_and_both_spellings() {
    // Arrange: an argument of three nodes that say three things, and an
    // acceptance under one spelling of an address.
    let dir = project();
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        other\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat other {\n    ```\n    taken as given too\n    ```\n}\n",
    )
    .expect("the argument writes");
    accept(dir.path(), "alice@example.com", "leaf")
        .success()
        .stdout("recorded accept of fiat:leaf in records/alice@example.com.jsonl\n");

    // Act: another under a second spelling.
    accept(dir.path(), "Alice@Example.com", "other")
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
    assert_eq!(records[0]["reviewer"], "alice@example.com");
    assert_eq!(records[1]["reviewer"], "Alice@Example.com");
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
    // Arrange: `leaf` accepted and `other` declined under one spelling.
    let dir = project();
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        other\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat other {\n    ```\n    taken as given too\n    ```\n}\n",
    )
    .expect("the argument writes");
    accept(dir.path(), "alice@example.com", "leaf").success();
    review(dir.path(), "alice@example.com")
        .args(["other", "--hold", "--comment", "not given"])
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

    // Assert: the same, to the byte. The acceptance is the session's own and
    // is not offered back to it as another's; the name on the record is
    // shown as it was entered.
    assert_eq!(capital, small);
    assert!(!small.contains("Accepted by others"), "{small}");
    assert!(
        small.contains("fiat:other  by ? alice@example.com on the command line"),
        "{small}"
    );
    // A session of another name is offered the acceptance, as another's.
    let another = list("alice@example.org");
    assert!(
        another.contains("Accepted by others (1)\n  fiat:leaf"),
        "{another}"
    );
    assert!(
        another.contains("by ? alice@example.com on the command line"),
        "{another}"
    );
}

#[test]
fn a_hold_on_a_text_that_stands_under_two_parents_is_recorded_as_two_and_says_so() {
    // Arrange: `first` and `second` say the same thing, under two roots.
    let dir = project_with(
        "objective p {\n    ```\n    the first claim\n    ```\n    supporters: first\n}\n\n\
         objective q {\n    ```\n    the second claim\n    ```\n    supporters: second\n}\n\n\
         fiat first {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat second {\n    ```\n    taken as given\n    ```\n}\n",
    );

    // Act & Assert: a line for each record, and one that says why there
    // are two.
    review(dir.path(), "bob")
        .args(["first", "--hold", "--comment", "not given"])
        .assert()
        .success()
        .stdout(
            "recorded hold of fiat:first in records/bob.jsonl\n\
             recorded hold of fiat:second in records/bob.jsonl\n\
             recorded 2 holds, one for each place this text stands\n",
        );
    let records = lines(dir.path(), "bob");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["ancestors"], serde_json::json!([["p", "first"]]));
    assert_eq!(
        records[1]["ancestors"],
        serde_json::json!([["q", "second"]])
    );

    // Each is a hold of its own: releasing one leaves the other in force.
    let written = fs::read_to_string(dir.path().join("records/bob.jsonl")).expect("reads");
    let first = serde_json::from_str::<inka_core::record::v2::Record>(
        written.lines().next().expect("a line"),
    )
    .expect("a record")
    .id()
    .to_string();
    review(dir.path(), "bob")
        .args(["--release", &first, "--comment", "given after all"])
        .assert()
        .success();
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .stdout(predicate::str::contains("(in force on first, second)"))
        .stdout(predicate::str::contains("holds:\n").count(1));
}

#[test]
fn records_are_read_whatever_is_wrong_with_the_stored_views_and_not_written() {
    // Arrange: sound records, written with their views; then the views
    // are taken away.
    let dir = project();
    accept(dir.path(), "alice", "leaf").success();
    let views_dir = dir.path().join("records/views");
    fs::remove_dir_all(&views_dir).expect("the views are removed");
    let read = |arguments: &[&str]| {
        let output = inka()
            .args(arguments)
            .arg(dir.path())
            .output()
            .expect("inka runs");
        (
            output.status.code(),
            String::from_utf8(output.stdout).expect("UTF-8"),
        )
    };
    let listed = || {
        let output = review(dir.path(), "bob")
            .arg("--list")
            .output()
            .expect("inka runs");
        (
            output.status.code(),
            String::from_utf8(output.stdout).expect("UTF-8"),
        )
    };
    let evaluated = read(&["eval"]);
    let queue = listed();
    assert!(evaluated.1.starts_with("established "), "{}", evaluated.1);
    let before = fs::read_to_string(dir.path().join("records/alice.jsonl")).expect("reads");

    // Act: where the directory of the views was, there is a file, which
    // cannot be listed.
    fs::write(&views_dir, "not a directory\n").expect("the file writes");

    // Assert: the evaluation and the queue of the page read the records
    // as they do with no views at all.
    assert_eq!(read(&["eval"]), evaluated);
    assert_eq!(listed(), queue);

    // A record is not written to such a store: nothing is added.
    review(dir.path(), "bob")
        .args(["leaf", "--hold", "--comment", "not given"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("views"));
    assert!(!dir.path().join("records/bob.jsonl").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("records/alice.jsonl")).expect("reads"),
        before
    );

    // And the check says what is wrong with the store.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("views"));
}

#[test]
fn a_decline_is_written_as_a_hold_with_its_comment_and_the_edges_up_to_the_root() {
    // Arrange
    let dir = project();

    // Act: `answer` is listed by `doubt`, which `root` lists.
    review(dir.path(), "alice")
        .args(["answer", "--hold", "--comment", "it answers nothing"])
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
    accept(dir.path(), "alice", "leaf").success();
    // A second record of alice on the same kind and hash must say why.
    accept(dir.path(), "alice", "twin")
        .failure()
        .stderr(predicate::str::contains("a comment is required"));
    review(dir.path(), "alice")
        .args(["twin", "--accept", "--comment", "the same text as leaf"])
        .assert()
        .success();
    accept(dir.path(), "bob", "leaf").success();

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
    accept(dir.path(), "alice", "root").success();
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
    // The store checks clean: the check has nothing to say of a stored
    // view. It names the defeaters no session has registered yet, which
    // only an interactive session or a server does.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .stderr(predicate::str::contains("stored").not())
        .stderr(predicate::str::contains(
            "defeater `answer` is not registered: no hold names it; start `inka review` to \
             register it",
        ));
}

#[test]
fn accepting_everything_is_read_back_and_a_hold_stops_every_node_with_the_held_text() {
    // Arrange
    let dir = project();
    for id in ["root", "leaf", "doubt", "answer"] {
        accept(dir.path(), "alice", id).success();
    }

    // Act & Assert: every record counts as an acceptance of its node.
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
        .stdout("established 5/5\n");

    // A hold on `leaf` is in force on `twin` too, which has the same text,
    // and stops the root that rests on them. The report says where each
    // node's hold was placed, and lists the hold with where it is in force.
    review(dir.path(), "bob")
        .args(["leaf", "--hold", "--comment", "not given at all"])
        .assert()
        .success();
    let hold = serde_json::from_str::<inka_core::record::v2::Record>(
        &lines(dir.path(), "bob")[0].to_string(),
    )
    .expect("the hold reads")
    .id();
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(format!(
            "established 2/5\n\
             blame:\n  \
             fiat:leaf: on hold by ? bob on the command line, placed on fiat:leaf: not given at all\n  \
             fiat:twin: on hold by ? bob on the command line, placed on fiat:leaf: not given at all\n\
             holds:\n  \
             {hold} by ? bob on the command line on fiat:leaf: not given at all (in force on leaf, twin)\n"
        ));
}

#[test]
fn check_reports_an_edited_stored_view_naming_the_file_and_eval_does_not_read_it() {
    // Arrange: a recorded acceptance, then one word of the stored text edited
    // and a file that is not a view put beside it.
    let dir = project();
    for id in ["root", "leaf", "doubt", "answer"] {
        accept(dir.path(), "alice", id).success();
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
fn a_directory_of_format_1_records_is_not_read_and_not_mentioned() {
    // Arrange: the records a project of format 1 would have kept, which
    // inka does not look at.
    let dir = project();
    fs::create_dir(dir.path().join("approvals")).expect("the directory creates");
    fs::write(
        dir.path().join("approvals/alice.jsonl"),
        "{\"v\":1,\"target\":\"fiat:leaf\",\"view_hash\":\"sha256:59481b66866b8ca5f21be852caa2f692a757841d5f58221fa189b2e12a6b42a5\",\"label\":\"approve\",\"comment\":null,\"approver\":\"alice\",\"key_id\":\"alice\",\"timestamp\":\"2026-09-10T08:30:00Z\",\"phase\":\"M0\",\"until\":null,\"policy_hash\":null,\"sig\":\"\"}\n",
    )
    .expect("the record writes");

    // Act & Assert: nothing is said of it, and nothing in it counts.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .stderr(predicate::str::contains("approvals").not());
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 0/5"))
        .stderr(predicate::str::contains("approvals").not());
}

#[test]
fn a_record_v2_under_records_is_refused_and_told_how_to_move() {
    // Arrange: an accept as `inka review` writes it, and the same judgement
    // by bob as format 2 wrote it, in his file.
    let dir = project();
    accept(dir.path(), "alice", "leaf").success();
    let written = serde_json::from_str::<Record>(&lines(dir.path(), "alice")[0].to_string())
        .expect("the accept reads");
    let fields = fields_of(&written);
    let of_v2 = Record::new(RecordFields {
        target: fields.target,
        view_hash: fields.view_hash,
        side: fields.side,
        label: fields.label,
        comment: fields.comment,
        re: fields.re,
        ancestors: fields.ancestors,
        tags: fields.tags,
        approver: "bob".to_owned(),
        timestamp: fields.timestamp,
        phase: "M0".to_owned(),
        until: fields.until,
        policy_hash: fields.policy_hash,
        frontend: fields.frontend,
        signature: None,
    })
    .expect("a record v2");
    fs::write(
        dir.path().join("records/bob.jsonl"),
        format!("{}\n", serde_json::to_string(&of_v2).expect("JSON")),
    )
    .expect("the record writes");

    // Act & Assert: every command that reads the store names the line and
    // says how to move, and nothing more is recorded into it.
    let refused = || {
        predicate::str::contains("bob.jsonl:1:").and(predicate::str::contains(
            inka_core::manifest::RECORD_V2_MOVED,
        ))
    };
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(refused());
    review(dir.path(), "carol")
        .arg("--list")
        .assert()
        .failure()
        .stderr(refused());
    accept(dir.path(), "carol", "twin")
        .failure()
        .stderr(refused());
    assert!(!dir.path().join("records/carol.jsonl").exists());
}

#[test]
fn a_v1_record_under_records_is_rejected_naming_the_version() {
    // Arrange: the same line, moved to where the records are kept.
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
            "record version 1 is not read: this inka reads the record v3",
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
    accept(dir.path(), "bob", "leaf")
        .failure()
        .stderr(rejected());
    assert!(!dir.path().join("records/bob.jsonl").exists());
}

#[test]
fn a_hold_outlives_an_edit_and_a_removal_and_ends_with_a_release() {
    // Arrange: everything accepted, and `answer` held.
    let dir = project();
    for id in ["root", "leaf", "doubt", "answer"] {
        accept(dir.path(), "alice", id).success();
    }
    review(dir.path(), "bob")
        .args(["answer", "--hold", "--comment", "it answers nothing"])
        .assert()
        .success();
    let hold = lines(dir.path(), "bob").remove(0);
    let id = serde_json::from_str::<inka_core::record::v2::Record>(&hold.to_string())
        .expect("the hold reads")
        .id()
        .to_string();
    let path = dir.path().join("argument/arg.inka");
    let argument = fs::read_to_string(&path).expect("reads");

    // Act: reword the held node.
    fs::write(
        &path,
        argument.replace("as strong as the evidence", "well grounded"),
    )
    .expect("writes");

    // Assert: the hold is still on it.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "fiat:answer: on hold by ? bob on the command line, placed on fiat:answer: it answers nothing",
        ));

    // Act: remove the held node, and take it out of the list that named it.
    let removed = argument.replace("    defeaters: answer\n", "").replace(
        "fiat answer {\n    ```\n    the claim is as strong as the evidence\n    ```\n}\n",
        "",
    );
    assert!(!removed.contains("answer"));
    fs::write(&path, removed).expect("writes");

    // Assert: the node that listed it carries the hold, and an acceptance of
    // it as it reads now is refused, naming the hold and who placed it.
    accept(dir.path(), "alice", "doubt")
        .failure()
        .stderr(predicate::str::contains(
            "`doubt` is on hold, and a resolved is not recorded on it until every hold on it \
             is released: by ? bob on the command line on fiat:answer (it answers nothing)",
        ));
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::contains(
            "fiat:doubt: on hold by ? bob on the command line, placed on fiat:answer: it answers nothing",
        ))
        .stdout(predicate::str::contains(format!(
            "{id} by ? bob on the command line on fiat:answer: it answers nothing (hold without a target, in force on doubt)"
        )));

    // Act: a release, which `inka review` does not write yet, by hand.
    let mut release = hold.clone();
    release["label"] = "release".into();
    release["comment"] = "the answer was withdrawn".into();
    release["re"] = id.into();
    release["reviewer"] = "carol".into();
    release["timestamp"] = "2026-12-09T00:00:00Z".into();
    fs::write(
        dir.path().join("records/carol.jsonl"),
        format!("{release}\n"),
    )
    .expect("writes");

    // Assert: nothing is on hold any more, and the acceptance is taken. The
    // counterclaim now lists nothing, so it stands whatever is recorded on
    // it, and stops the root: removing an answer does not remove the doubt.
    accept(dir.path(), "alice", "doubt").success();
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(
            "established 2/4\n\
             blame:\n  \
             fiat:doubt: the counterclaim stands: it lists nothing that could defeat it, so it \
             stops the node it hangs from\n",
        );
}

#[test]
fn a_hold_in_force_on_no_node_fails_the_run_that_establishes_every_node() {
    // Arrange: the root held, then replaced by another root under another
    // name and with another text, which is accepted.
    let dir = project();
    review(dir.path(), "bob")
        .args(["root", "--hold", "--comment", "too strong"])
        .assert()
        .success();
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective other {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    )
    .expect("writes");
    accept(dir.path(), "alice", "other").success();
    accept(dir.path(), "alice", "leaf").success();

    // Act & Assert: every node is judged and established, the hold is named
    // with why it fails, and the run fails. The JSON report carries it too.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 2/2\nholds:\n"))
        .stdout(predicate::str::contains(
            "by ? bob on the command line on objective:root: too strong (hold without a target, in force on no node)",
        ))
        .stdout(predicate::str::contains(
            "holds that fail the overall result:\n",
        ))
        .stdout(predicate::str::contains(
            "on objective:root: no node is left for it to be in force on",
        ));
    let output = inka()
        .args(["eval", "--json"])
        .arg(dir.path())
        .output()
        .expect("the command runs");
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(report["established"], 2);
    assert_eq!(report["holds"][0]["target"], "objective:root");
    assert_eq!(report["holds"][0]["fails"], true);
    assert_eq!(report["holds"][0]["in_force_on"], serde_json::json!([]));

    // The review says so too. Alice has accepted every node, so no target
    // is hers to judge; the list does not say that nothing needs review,
    // and names the hold with its identifier and why it fails.
    let id = report["holds"][0]["id"].as_str().expect("an identifier");
    review(dir.path(), "alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(format!(
            "no target needs review, 1 hold fails the overall result\n\n\
             Holds that fail the overall result (1)\n  \
             {id} by ? bob on the command line on objective:root: too strong (hold without a target, in force on no node)\n    \
             no node is left for it to be in force on\n"
        ));
    // For a reviewer with targets left, the hold follows the sections.
    let listed = review(dir.path(), "carol")
        .arg("--list")
        .output()
        .expect("the command runs");
    let listed = String::from_utf8(listed.stdout).expect("the list is text");
    assert!(
        listed.starts_with(
            "2 targets need review, 1 hold fails the overall result\n\nAccepted by others (2)\n"
        ),
        "{listed}"
    );
    assert!(
        listed.ends_with(&format!(
            "\nHolds that fail the overall result (1)\n  \
             {id} by ? bob on the command line on objective:root: too strong (hold without a target, in force on no node)\n    \
             no node is left for it to be in force on\n"
        )),
        "{listed}"
    );
}

#[test]
fn eval_and_review_show_each_name_as_it_was_entered_and_count_the_two_as_one_approver() {
    // Arrange: everything accepted under one spelling of an address, and
    // `leaf` held under one spelling of another.
    let dir = project();
    for id in ["leaf", "answer", "doubt", "root"] {
        accept(dir.path(), "alice@example.com", id).success();
    }
    review(dir.path(), "Bob@Example.com")
        .args(["leaf", "--hold", "--comment", "not given"])
        .assert()
        .success()
        .stdout("recorded hold of fiat:leaf in records/Bob@Example.com.jsonl\n");

    // Assert: the hold is shown under the name on it.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "fiat:leaf: on hold by ? Bob@Example.com on the command line, placed on fiat:leaf: not given",
        ))
        .stdout(predicate::str::contains(
            "by ? Bob@Example.com on the command line on fiat:leaf: not given",
        ));

    // The session of the other spelling of the approver has nothing left to
    // accept; one of another name is shown the acceptances under the name
    // they were entered with.
    review(dir.path(), "Alice@Example.com")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains("Accepted by others").not())
        .stdout(predicate::str::contains(
            "by ? Bob@Example.com on the command line",
        ));
    review(dir.path(), "carol")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains("Accepted by others"))
        .stdout(predicate::str::contains(
            "by ? alice@example.com on the command line",
        ))
        .stdout(predicate::str::contains(
            "by ? Bob@Example.com on the command line",
        ));
}

/// A project of format 2 whose argument is `argument`.
fn project_with(argument: &str) -> tempfile::TempDir {
    let dir = project();
    fs::write(dir.path().join("argument/arg.inka"), argument).expect("writes");
    dir
}

#[test]
fn eval_says_where_the_climb_of_a_hold_ran_out_also_when_the_hold_is_in_force() {
    // Arrange: `held` is listed by two roots, and held.
    let dir = project_with(
        "objective first {\n    ```\n    the first claim\n    ```\n    supporters: held\n}\n\n\
         objective second {\n    ```\n    the second claim\n    ```\n    supporters: held\n}\n\n\
         fiat held {\n    ```\n    the held text\n    ```\n}\n",
    );
    review(dir.path(), "bob")
        .args(["held", "--hold", "--comment", "not shown"])
        .assert()
        .success();
    assert_eq!(
        lines(dir.path(), "bob")[0]["ancestors"],
        serde_json::json!([["first", "held"], ["second", "held"]])
    );

    // Act: both roots go. A new root lists the held text under a new name.
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
         fiat kept {\n    ```\n    the held text\n    ```\n}\n",
    )
    .expect("writes");

    // Assert: the hold is in force on the node with the held text, and
    // fails the overall result all the same, naming both places the climb
    // ran out.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::contains(
            "by ? bob on the command line on fiat:held: not shown (hold without a target, in force on kept)",
        ))
        .stdout(predicate::str::contains(
            "holds that fail the overall result:\n",
        ))
        .stdout(predicate::str::contains(
            "on fiat:held: what listed its node is gone, and the climb from it is lost at first, second\n",
        ))
        .stdout(predicate::str::contains("no node is left").not());
    // The review names the same hold, where it is in force, and where its
    // climb was lost.
    review(dir.path(), "carol")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "1 hold fails the overall result\n",
        ))
        .stdout(predicate::str::contains(
            "by ? bob on the command line on fiat:held: not shown (hold without a target, in force on kept)\n    \
             what listed its node is gone, and the climb from it is lost at first, second\n",
        ));
    let report: Value = serde_json::from_slice(
        &inka()
            .args(["eval", "--json"])
            .arg(dir.path())
            .output()
            .expect("the command runs")
            .stdout,
    )
    .expect("JSON");
    assert_eq!(
        report["holds"][0]["in_force_on"],
        serde_json::json!(["kept"])
    );
    assert_eq!(
        report["holds"][0]["lost_at"],
        serde_json::json!(["first", "second"])
    );
    assert_eq!(report["holds"][0]["fails"], true);

    // Act: the held text goes too, so the hold is in force on no node.
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
         fiat kept {\n    ```\n    something else\n    ```\n}\n",
    )
    .expect("writes");

    // Assert: said to be in force nowhere, and the reason given is still
    // where the climb ran out.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::contains(
            "by ? bob on the command line on fiat:held: not shown (hold without a target, in force on no node)",
        ))
        .stdout(predicate::str::contains(
            "on fiat:held: what listed its node is gone, and the climb from it is lost at first, second\n",
        ));
}

#[test]
fn review_lists_a_bind_past_its_until_without_evidence_with_both_reasons_one_to_a_line() {
    // Arrange: a bind toward M0, in M1, whose evidence is not imported.
    let test = "tests/margin.rs::holds";
    let dir = project_with(&format!(
        "objective root {{\n    ```\n    the root claim\n    ```\n    supporters: tested\n}}\n\n\
         bind tested {{\n    ```\n    the margin holds\n    ```\n    test: \"{test}\"\n    until: M0\n}}\n"
    ));
    let manifest = dir.path().join("inka.toml");
    let without_a_policy = fs::read_to_string(&manifest).expect("reads");
    fs::write(
        &manifest,
        format!("{without_a_policy}\n[policy]\nfile = \"project.inkapolicy\"\n"),
    )
    .expect("writes");
    fs::write(
        dir.path().join("project.inkapolicy"),
        "phases { M0, M1 }\n\ncurrent M1\n",
    )
    .expect("writes");
    common::found_policy(dir.path(), "founder");

    // Act / Assert: the deadline, then the evidence, as `inka eval` gives
    // them, each on a line of its own.
    review(dir.path(), "alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Blocked (1)\n  bind:tested  acceptances no longer count: the current phase is past \
             until:M0\n               the project imports no test evidence: nothing provides \
             `{test}`\n"
        )));
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "acceptances no longer count: the current phase is past until:M0",
        ))
        .stdout(predicate::str::contains(format!(
            "the project imports no test evidence: nothing provides `{test}`"
        )));
}

#[test]
fn review_lists_a_held_bind_without_its_evidence_as_on_hold_and_says_its_evidence_is_not_there() {
    // Arrange: a bind whose evidence is delivered, held by bob.
    let test = "tests/margin.rs::holds";
    let dir = project_with(&format!(
        "objective root {{\n    ```\n    the root claim\n    ```\n    supporters: tested\n}}\n\n\
         bind tested {{\n    ```\n    the margin holds\n    ```\n    test: \"{test}\"\n}}\n"
    ));
    let manifest = dir.path().join("inka.toml");
    let without_evidence = fs::read_to_string(&manifest).expect("reads");
    fs::write(
        &manifest,
        format!("{without_evidence}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
    )
    .expect("writes");
    fs::write(
        dir.path().join("evidence.json"),
        format!(
            r#"{{"v": 1, "tests": [{{"id": "{test}", "body": "fn holds() {{}}", "executions": [{{"case": "default", "outcome": "pass"}}]}}]}}"#
        ),
    )
    .expect("writes");
    review(dir.path(), "bob")
        .args(["tested", "--hold", "--comment", "the test checks nothing"])
        .assert()
        .success();
    review(dir.path(), "alice")
        .arg("--list")
        .assert()
        .success()
        // The list says of a hold what ends it, for a reviewer it is
        // offered to as well.
        .stdout(predicate::str::contains(
            "On hold (1)\n  bind:tested  by ? bob on the command line (until a release of the hold; neither an \
             acceptance nor an edit ends it)\n",
        ));

    // Act: the evidence is taken away, and with it the bind's hash.
    fs::write(&manifest, without_evidence).expect("writes");

    // Assert: still on hold, and said to be without its evidence: it is no
    // longer blocked, since it takes a hold and an abstain.
    review(dir.path(), "alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "On hold (1)\n  bind:tested  by ? bob on the command line (until a release of the hold; neither an \
             acceptance nor an edit ends it)\n               evidence not there: the project imports \
             no test evidence: nothing provides `{test}`\n"
        )))
        .stdout(predicate::str::contains("Blocked").not())
        .stdout(predicate::str::contains("Declined").not());
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "bind:tested: on hold by ? bob on the command line, placed on bind:tested: the test checks nothing",
        ));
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
    accept(dir.path(), "alice", "orphan")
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

/// The fields of `record`, to build another from.
fn fields_of(record: &Record) -> NodeFields {
    NodeFields {
        signature: None,
        ..record.v3_fields().expect("a record v3")
    }
}

/// The acceptance of `leaf` by `carol`, signed under a certificate of the
/// test issuer, which the binary of these tests trusts. Made from an
/// acceptance `inka review` wrote, whose file is then removed.
fn signed_accept(dir: &Path) -> Record {
    accept(dir, "zed", "leaf").success();
    let written = serde_json::from_str::<Record>(&lines(dir, "zed")[0].to_string())
        .expect("the accept reads");
    fs::remove_file(dir.join("records/zed.jsonl")).expect("the file is removed");
    test_issuer::signed(
        NodeFields {
            reviewer: "carol".to_owned(),
            ..fields_of(&written)
        },
        "1001",
        1,
    )
}

/// Writes `record` as the one line of its approver's file.
fn write_alone(dir: &Path, record: &Record) {
    fs::write(
        dir.join(format!("records/{}.jsonl", record.approver())),
        format!("{}\n", serde_json::to_string(record).expect("JSON")),
    )
    .expect("the record writes");
}

#[test]
fn a_signed_record_is_verified_on_load_and_counts() {
    // Arrange
    let dir = project();
    write_alone(dir.path(), &signed_accept(dir.path()));

    // Act & Assert: it is read, and counts as the acceptance of `leaf` and
    // of `twin`, which has the same text.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 2/5\n"));
}

#[test]
fn a_signed_record_whose_signature_does_not_verify_is_rejected_with_the_file_and_the_line() {
    // Arrange: the signed accept with a comment added after it was signed.
    let dir = project();
    let record = signed_accept(dir.path());
    let changed = Record::new_v3(NodeFields {
        comment: Some("added afterwards".to_owned()),
        signature: record.signature().cloned(),
        ..fields_of(&record)
    })
    .expect("a valid record");
    write_alone(dir.path(), &changed);

    // Act & Assert: loud, as a malformed line is; nothing is evaluated and
    // nothing more is recorded into a store that does not read.
    let rejected = || {
        predicate::str::contains(
            "carol.jsonl:1: the signature of the record does not verify: the signature does not \
             match the record",
        )
    };
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(rejected());
    accept(dir.path(), "bob", "leaf")
        .failure()
        .stderr(rejected());
    assert!(!dir.path().join("records/bob.jsonl").exists());
}

// --- Signed with the key on the device ---------------------------------------

/// `inka review` on `dir` with the configuration directory `config`, and
/// `--as` only when `given` names someone.
fn review_on(dir: &Path, config: &Path, given: Option<&str>) -> Command {
    let mut command = inka();
    command
        .env("INKA_CONFIG_DIR", config)
        .arg("review")
        .arg("--path")
        .arg(dir);
    if let Some(given) = given {
        command.arg("--as").arg(given);
    }
    command
}

/// The records of `approver`'s file, read and verified as `inka eval` reads
/// them.
fn read_back(dir: &Path, approver: &str) -> Vec<Record> {
    lines(dir, approver)
        .iter()
        .map(|line| {
            serde_json::from_str::<Record>(&line.to_string())
                .expect("the line reads")
                .verified(&test_issuer::issuers())
                .expect("the line verifies")
        })
        .collect()
}

#[test]
fn a_device_with_a_valid_certificate_signs_as_its_reviewer_without_as() {
    // Arrange
    let dir = project();
    let config = valid_device("iwata");

    // Act
    review_on(dir.path(), config.path(), None)
        .arg("leaf")
        .arg("--accept")
        .assert()
        .success()
        .stderr("");

    // Assert: the record is iwata's, carries the certificate without its
    // comment, and verifies offline; `inka eval` reads it and counts it.
    let read = read_back(dir.path(), "iwata");
    assert_eq!(read.len(), 1);
    let signer = read[0].signer().expect("the record is signed");
    assert_eq!(signer.reviewer(), "iwata");
    assert_eq!(signer.account(), "1001");
    let cert = &read[0].signature().expect("a signature").cert;
    assert!(!cert.contains("laptop"), "{cert}");
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .code(1)
        .stdout(predicate::str::starts_with("established 2/5\n"));
}

#[test]
fn as_may_repeat_the_name_of_the_certificate_and_names_no_one_else() {
    let dir = project();
    let config = valid_device("iwata");

    // The certificate's name, in any case, signs as the certificate has it.
    review_on(dir.path(), config.path(), Some("Iwata"))
        .arg("leaf")
        .arg("--accept")
        .assert()
        .success()
        .stderr("");
    let read = read_back(dir.path(), "iwata");
    assert_eq!(read[0].approver(), "iwata");
    assert!(read[0].signer().is_some());

    // Another name writes nothing.
    review_on(dir.path(), config.path(), Some("sato"))
        .arg("twin")
        .arg("--accept")
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(
            "error: the certificate on this device is for `iwata`; `--as sato` cannot record \
             under another name\n",
        );
    assert!(!dir.path().join("records/sato.jsonl").exists());
    assert_eq!(lines(dir.path(), "iwata").len(), 1);
}

#[test]
fn the_queue_of_another_name_than_the_certificate_is_listed() {
    let dir = project();
    let config = valid_device("iwata");
    let none = tempfile::tempdir().expect("a temp dir creates");
    review_on(dir.path(), config.path(), Some("Iwata"))
        .arg("leaf")
        .arg("--accept")
        .assert()
        .success();

    // `--list` records nothing, so the certificate does not refuse the name:
    // the queue is the one sato sees with no certificate on the device.
    let unsigned = review_on(dir.path(), none.path(), Some("sato"))
        .arg("--list")
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();
    review_on(dir.path(), config.path(), Some("sato"))
        .arg("--list")
        .assert()
        .success()
        .stderr("")
        .stdout(unsigned);
    assert!(!dir.path().join("records/sato.jsonl").exists());
    assert_eq!(lines(dir.path(), "iwata").len(), 1);
}

#[test]
fn with_no_certificate_as_writes_an_unsigned_record_and_says_nothing() {
    let dir = project();
    let config = tempfile::tempdir().expect("a temp dir creates");

    review_on(dir.path(), config.path(), Some("sato"))
        .arg("leaf")
        .arg("--accept")
        .assert()
        .success()
        .stderr("");

    let read = read_back(dir.path(), "sato");
    assert_eq!(read[0].approver(), "sato");
    assert!(read[0].signature().is_none());
}

/// Configuration directories each holding a certificate that cannot be
/// used, with the start of why: kept alive with the reason.
fn unusable_devices() -> (Vec<tempfile::TempDir>, Vec<(PathBuf, String)>) {
    // An expired certificate, one not valid yet, one of an issuer inka does
    // not trust, a key with a passphrase, a certificate for a name no record
    // can carry, a certificate and a key that do not read, and a key that is
    // not there beside its certificate.
    let expired = device("iwata", 0, 1);
    let early = device("iwata", u64::MAX - 1, u64::MAX);
    let untrusted = valid_device("iwata");
    let key = test_issuer::device_key(5);
    let foreign = Grant {
        reviewer: "iwata",
        provider: Provider::GitHub,
        account: "1001",
        display_name: "iwata",
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::device_key(9));
    fs::write(
        untrusted.path().join("device_ed25519-cert.pub"),
        foreign.to_openssh().expect("the certificate writes"),
    )
    .expect("the certificate file writes");
    let encrypted = valid_device("iwata");
    fs::write(
        encrypted.path().join("device_ed25519"),
        test_issuer::encrypted_device_key(5, "test passphrase")
            .to_openssh(ssh_key::LineEnding::LF)
            .expect("the key writes")
            .as_bytes(),
    )
    .expect("the key file writes");
    owner_only(&encrypted.path().join("device_ed25519"));
    let misnamed = valid_device("bad/name");
    let garbled_certificate = valid_device("iwata");
    let certificate = garbled_certificate.path().join("device_ed25519-cert.pub");
    fs::write(
        &certificate,
        "ssh-ed25519-cert-v01@openssh.com not-base64\n",
    )
    .expect("the certificate file writes");
    let garbled_key = valid_device("iwata");
    let key_file = garbled_key.path().join("device_ed25519");
    fs::write(&key_file, "not a key\n").expect("the key file writes");
    owner_only(&key_file);
    let keyless = valid_device("iwata");
    let missing_key = keyless.path().join("device_ed25519");
    fs::remove_file(&missing_key).expect("the key file is removed");
    let cases = vec![
        (
            expired.path().to_path_buf(),
            "the certificate expired at 1970-01-01T00:00:01Z".to_owned(),
        ),
        (
            early.path().to_path_buf(),
            "the certificate is not valid until".to_owned(),
        ),
        (
            untrusted.path().to_path_buf(),
            "the certificate does not verify under any of the issuer keys inka trusts".to_owned(),
        ),
        (
            encrypted.path().to_path_buf(),
            "the key is protected by a passphrase, which inka does not ask for".to_owned(),
        ),
        (
            misnamed.path().to_path_buf(),
            "the certificate's reviewer `bad/name` is not a reviewer name".to_owned(),
        ),
        (
            garbled_certificate.path().to_path_buf(),
            format!("{} is not an OpenSSH certificate", certificate.display()),
        ),
        (
            garbled_key.path().to_path_buf(),
            format!("{} is not an OpenSSH private key", key_file.display()),
        ),
        (
            keyless.path().to_path_buf(),
            format!("{} cannot be read", missing_key.display()),
        ),
    ];
    let dirs = vec![
        expired,
        early,
        untrusted,
        encrypted,
        misnamed,
        garbled_certificate,
        garbled_key,
        keyless,
    ];
    (dirs, cases)
}

#[test]
fn a_certificate_that_cannot_be_used_is_warned_of_and_as_writes_unsigned() {
    let (_dirs, cases) = unusable_devices();

    for (config, why) in cases {
        let config = config.as_path();
        let dir = project();

        // Act & Assert: unsigned, under --as, with a warning that says why
        // and what gets a new certificate.
        review_on(dir.path(), config, Some("sato"))
            .arg("leaf")
            .arg("--accept")
            .assert()
            .success()
            .stderr(predicate::str::starts_with(format!(
                "warning: the certificate on this device cannot sign: {why}"
            )))
            .stderr(predicate::str::ends_with(
                "; records are written unsigned, under --as; `inka auth` gets a new \
                 certificate\n",
            ));
        let read = read_back(dir.path(), "sato");
        assert!(read[0].signature().is_none(), "{why}");

        // Without --as there is no reviewer: the usage error, after the
        // warning.
        review_on(dir.path(), config, None)
            .arg("twin")
            .arg("--accept")
            .assert()
            .failure()
            .code(2)
            .stderr(predicate::str::contains(why.clone()))
            .stderr(predicate::str::contains(
                "the following required arguments were not provided",
            ))
            .stderr(predicate::str::contains("--as <REVIEWER>"));
        assert_eq!(lines(dir.path(), "sato").len(), 1);
    }
}

#[cfg(unix)]
#[test]
fn a_key_others_can_read_is_not_used_and_as_writes_unsigned() {
    use std::os::unix::fs::PermissionsExt;

    // Arrange: a valid certificate, but a key the group can read.
    let dir = project();
    let config = valid_device("iwata");
    let key = config.path().join("device_ed25519");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o640)).expect("the permissions change");

    // Act & Assert
    review_on(dir.path(), config.path(), Some("sato"))
        .arg("leaf")
        .arg("--accept")
        .assert()
        .success()
        .stderr(format!(
            "warning: the certificate on this device cannot sign: {} can be read or changed by \
             others than its owner; `chmod 600` it; records are written unsigned, under --as; \
             `inka auth` gets a new certificate\n",
            key.display()
        ));
    assert!(read_back(dir.path(), "sato")[0].signature().is_none());
}

#[test]
fn without_as_and_without_a_certificate_the_reviewer_is_missing() {
    let dir = project();
    let config = tempfile::tempdir().expect("a temp dir creates");
    review_on(dir.path(), config.path(), None)
        .arg("--list")
        .assert()
        .failure()
        .code(2)
        .stdout("")
        .stderr(predicate::str::starts_with(
            "error: the following required arguments were not provided:\n  --as <REVIEWER>\n",
        ));
}
