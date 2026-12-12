//! Subprocess tests for `inka review`: queue listing, the non-interactive
//! single-target form, argument-parsing guarantees, and the non-TTY refusal.
//!
//! The scenario tests drive a small three-node project in a temporary
//! directory through the binary alone — approve everything, watch the queue
//! empty, edit a description, watch exactly the target and its direct parent
//! come back — so the queue, the records and `inka eval` are exercised as one
//! workflow, the way a reviewer uses them.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::{local_fixture, workspace_fixture};

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

/// Writes the three-node scenario project: objective root → structure branch
/// → fiat leaf.
fn scenario_project(dir: &Path) {
    fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"review-scenario\"\n\n[phases]\norder = [\"M0\", \"M1\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.join("argument")).expect("the argument directory creates");
    write_argument(dir, "taken as given");
}

/// (Re)writes the argument file with `leaf_description` as the leaf contract.
fn write_argument(dir: &Path, leaf_description: &str) {
    let text = format!(
        "objective root {{\n  ```\n  the root claim\n  ```\n  supporters: branch\n}}\n\n\
         structure branch {{\n  ```\n  the branch claim\n  ```\n  supporters: leaf\n}}\n\n\
         fiat leaf {{\n  ```\n  {leaf_description}\n  ```\n}}\n"
    );
    fs::write(dir.join("argument/arg.inka"), text).expect("the argument writes");
}

#[test]
fn the_dogfood_queue_matches_its_snapshot() {
    // Arrange & Act: the dogfood's one bind is approved and backed by
    // delivered evidence, so it stays out; everything else is missing.
    let output = inka()
        .arg("review")
        .arg("--path")
        .arg(workspace_fixture("dogfood"))
        .arg("--as")
        .arg("shimomura")
        .arg("--list")
        .output()
        .expect("the command runs");

    // Assert
    assert!(output.status.success());
    insta::assert_snapshot!(String::from_utf8(output.stdout).expect("the queue is UTF-8"));
}

#[test]
fn approving_every_target_empties_the_queue_and_eval_is_clean() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());

    // Act: approve all three targets through the non-interactive form.
    for id in ["root", "branch", "leaf"] {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg("alice")
            .arg(id)
            .arg("--approve")
            .assert()
            .success()
            .stdout(predicate::str::contains("recorded approve of"))
            .stdout(predicate::str::contains("approvals/alice.jsonl"));
    }

    // Assert: the queue is empty and eval agrees the argument is established.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("--list")
        .assert()
        .success()
        .stdout("nothing needs review\n");
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::starts_with("established 3/3"));
}

#[test]
fn editing_a_description_returns_the_target_and_its_direct_parent_as_stale() {
    // Arrange: a fully approved project, then the leaf's contract changes.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    for id in ["root", "branch", "leaf"] {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg("alice")
            .arg(id)
            .arg("--approve")
            .assert()
            .success();
    }
    write_argument(dir.path(), "taken as given, but edited");

    // Act & Assert: exactly the leaf and its direct parent come back, stale
    // and leaf first; the root's local view is untouched, so it stays out.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::starts_with("2 targets need review\n"))
        .stdout(predicate::str::contains(
            "Stale (2)\n  \
             fiat:leaf         alice approved an earlier version\n  \
             structure:branch  alice approved an earlier version\n",
        ))
        .stdout(predicate::str::contains("root").not());
}

#[test]
fn a_target_another_reviewer_approved_is_still_queued_for_the_next_one() {
    // Arrange: alice approves everything, bob only the leaf.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    let approve = |approver: &str, id: &str| {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg(approver)
            .arg(id)
            .arg("--approve")
            .assert()
            .success();
    };
    for id in ["root", "branch", "leaf"] {
        approve("alice", id);
    }
    approve("bob", "leaf");
    let list = |approver: &str| {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg(approver)
            .arg("--list")
            .assert()
            .success()
    };

    // Act & Assert: bob is offered what only alice approved, leaves first,
    // and not the leaf he approved himself; alice has nothing left.
    list("bob").stdout(
        "2 targets need review\n\n\
         Approved by others (2)\n  \
         structure:branch  by alice\n  \
         objective:root    by alice\n",
    );
    list("alice").stdout("nothing needs review\n");

    // And once bob has approved them too, his queue is empty as well.
    approve("bob", "branch");
    approve("bob", "root");
    list("bob").stdout("nothing needs review\n");
}

#[test]
fn a_target_another_reviewer_declined_still_takes_an_approval() {
    // Arrange: alice vetoes the leaf.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("leaf")
        .arg("--decline")
        .arg("--comment")
        .arg("not yet")
        .assert()
        .success();

    // Act: bob approves it all the same.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("bob")
        .arg("leaf")
        .arg("--approve")
        .assert()
        .success()
        .stdout(predicate::str::contains("approvals/bob.jsonl"));

    // Assert: the approval is on record and the veto stands.
    let stored = fs::read_to_string(dir.path().join("approvals/bob.jsonl")).expect("bob's file");
    assert!(stored.contains("\"target\":\"fiat:leaf\""));
    assert!(stored.contains("\"label\":\"approve\""));
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("bob")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Declined (1)\n  fiat:leaf  by alice\n",
        ));
}

#[test]
fn a_declined_target_shows_as_declined_in_the_queue() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());

    // Act
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("bob")
        .arg("leaf")
        .arg("--decline")
        .arg("--comment")
        .arg("the assumption does not hold")
        .assert()
        .success()
        .stdout(predicate::str::contains("recorded decline of fiat:leaf"));

    // Assert: the veto is shown for information, and eval reports it too.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("bob")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Declined (1)\n  fiat:leaf  by bob\n",
        ));
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "declined by bob: the assumption does not hold",
        ));
}

#[test]
fn a_second_approval_appends_without_touching_the_first_record() {
    // Arrange: one approval on the leaf…
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("leaf")
        .arg("--approve")
        .assert()
        .success();
    let file = dir.path().join("approvals/alice.jsonl");
    let first = fs::read_to_string(&file).expect("the record file reads");

    // Act: …and a second on another target, by the same approver.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("branch")
        .arg("--approve")
        .assert()
        .success();

    // Assert: the file still starts with the first record, byte for byte.
    let after = fs::read_to_string(&file).expect("the record file reads");
    assert!(
        after.starts_with(&first),
        "existing lines are never rewritten"
    );
    assert_eq!(after.lines().count(), 2);
}

#[test]
fn the_key_id_defaults_to_the_approver_and_an_override_wins() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());

    // Act: one default record, one with --key-id.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("leaf")
        .arg("--approve")
        .assert()
        .success();
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("--key-id")
        .arg("alice-2026")
        .arg("branch")
        .arg("--approve")
        .assert()
        .success();

    // Assert
    let text = fs::read_to_string(dir.path().join("approvals/alice.jsonl"))
        .expect("the record file reads");
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].contains("\"key_id\":\"alice\""));
    assert!(lines[1].contains("\"key_id\":\"alice-2026\""));
}

#[test]
fn a_decline_without_a_comment_is_rejected_at_argument_parsing() {
    // Arrange & Act & Assert: the parser enforces the mandatory comment, so
    // no project is even loaded.
    inka()
        .arg("review")
        .arg("--as")
        .arg("bob")
        .arg("leaf")
        .arg("--decline")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--comment"));
}

#[test]
fn a_target_without_a_decision_is_rejected_at_argument_parsing() {
    inka()
        .arg("review")
        .arg("--as")
        .arg("bob")
        .arg("leaf")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--approve").or(predicate::str::contains("--decline")));
}

#[test]
fn an_unknown_target_is_an_error() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());

    // Act & Assert
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("nonesuch")
        .arg("--approve")
        .assert()
        .failure()
        .stderr(predicate::str::contains("no block named `nonesuch`"));
}

/// Rewrites the scenario's argument so the leaf carries `until: <phase>`.
/// The scenario's manifest declares `M0` and `M1`.
fn write_argument_with_deadline(dir: &Path, phase: &str) {
    let text = format!(
        "objective root {{\n  ```\n  the root claim\n  ```\n  supporters: branch\n}}\n\n\
         structure branch {{\n  ```\n  the branch claim\n  ```\n  supporters: leaf\n}}\n\n\
         fiat leaf {{\n  ```\n  taken as given\n  ```\n  until: {phase}\n}}\n"
    );
    fs::write(dir.join("argument/arg.inka"), text).expect("the argument writes");
}

/// Approves `root` as alice through the non-interactive form.
fn approve_root(dir: &Path) -> assert_cmd::assert::Assert {
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir)
        .arg("--as")
        .arg("alice")
        .arg("root")
        .arg("--approve")
        .assert()
}

#[test]
fn a_single_decision_is_recorded_though_another_node_names_an_undeclared_phase() {
    // Arrange: the project loads — only `inka check` rejects the phase — but
    // the argument as a whole cannot be evaluated.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    write_argument_with_deadline(dir.path(), "FM");

    // Act & Assert: a decision on one target does not wait on the others.
    approve_root(dir.path())
        .success()
        .stdout(predicate::str::contains(
            "recorded approve of objective:root",
        ));
    let stored = fs::read_to_string(dir.path().join("approvals/alice.jsonl"))
        .expect("the record file reads");
    assert_eq!(stored.lines().count(), 1);
}

#[test]
fn a_single_decision_is_recorded_when_another_node_names_a_declared_phase() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    write_argument_with_deadline(dir.path(), "M1");

    // Act & Assert
    approve_root(dir.path())
        .success()
        .stdout(predicate::str::contains(
            "recorded approve of objective:root",
        ));
    let stored = fs::read_to_string(dir.path().join("approvals/alice.jsonl"))
        .expect("the record file reads");
    assert_eq!(stored.lines().count(), 1);
}

#[test]
fn a_single_decision_is_refused_while_the_store_does_not_read() {
    // Arrange: another approver's file holds a line that is no record.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    fs::create_dir(dir.path().join("approvals")).expect("the approvals directory creates");
    fs::write(dir.path().join("approvals/bob.jsonl"), "not a record\n")
        .expect("the malformed file writes");

    // Act & Assert: nothing is recorded beside it.
    approve_root(dir.path())
        .failure()
        .stderr(predicate::str::contains("bob.jsonl"));
    assert!(!dir.path().join("approvals/alice.jsonl").exists());
}

#[test]
fn interactive_mode_without_a_terminal_is_refused_with_a_hint() {
    // Arrange & Act & Assert: a piped stdin must not silently consume the
    // queue; the refusal points at the non-interactive forms.
    inka()
        .arg("review")
        .arg("--path")
        .arg(workspace_fixture("dogfood"))
        .arg("--as")
        .arg("shimomura")
        .assert()
        .failure()
        .stderr(predicate::str::contains("standard input is not a terminal"))
        .stderr(predicate::str::contains("--list"));
}

#[test]
fn a_piped_queue_is_coloured_only_when_asked() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    let list = |color: &str| {
        let output = inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg("alice")
            .arg("--list")
            .arg("--color")
            .arg(color)
            .output()
            .expect("the command runs");
        String::from_utf8(output.stdout).expect("the queue is UTF-8")
    };

    // Act: standard output is a pipe in both runs.
    let auto = list("auto");
    let always = list("always");

    // Assert: a pipe gets no escape sequences unless colour is forced, and
    // forcing it yellows the unapproved heading without changing the text.
    assert!(!auto.contains('\u{1b}'), "{auto:?}");
    assert!(
        always.contains("\u{1b}[33m\u{1b}[1mUnapproved (3)\u{1b}[0m"),
        "{always:?}"
    );
    assert_eq!(console::strip_ansi_codes(&always), auto);
}

/// Writes a project of format 2: objective root → fiat leaf, with `doubt`
/// hung from the root as a defeater, and from the leaf too when asked.
fn format_2_project(dir: &Path, leaf_is_doubted: bool) {
    fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"review-format-2\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir_all(dir.join("argument")).expect("the argument directory creates");
    let on_leaf = if leaf_is_doubted {
        "    defeaters: doubt\n"
    } else {
        ""
    };
    let text = format!(
        "objective root {{\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}}\n\n\
         fiat leaf {{\n    ```\n    taken as given\n    ```\n{on_leaf}}}\n\n\
         fiat doubt {{\n    ```\n    the claim is too strong\n    ```\n}}\n"
    );
    fs::write(dir.join("argument/arg.inka"), text).expect("the argument writes");
}

#[test]
fn in_a_project_of_format_2_a_new_defeater_returns_the_node_it_hangs_from_and_no_other() {
    // Arrange: approve everything, the defeater included: a counterclaim is
    // a target like any other block.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    format_2_project(dir.path(), false);
    for id in ["root", "leaf", "doubt"] {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg("alice")
            .arg(id)
            .arg(if id == "doubt" {
                "--resolved"
            } else {
                "--accept"
            })
            .assert()
            .success()
            .stdout(predicate::str::contains("in records/alice.jsonl"));
    }
    // The counterclaim lists nothing, so nothing can defeat it: it stops
    // the root it hangs from, approved as it is.
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::starts_with("established 1/3"))
        .stdout(predicate::str::contains(
            "fiat:doubt: the counterclaim stands",
        ));

    // Act: hang the same counterclaim from the leaf as well.
    format_2_project(dir.path(), true);

    // Assert: the leaf's local view gained a defeater, so the leaf is stale.
    // The root, which lists the leaf, and the defeater keep their approvals.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::starts_with("1 target needs review\n"))
        .stdout(predicate::str::contains(
            "fiat:leaf  alice approved an earlier version\n",
        ))
        .stdout(predicate::str::contains("root").not())
        .stdout(predicate::str::contains("doubt").not());
}

#[test]
fn a_bind_of_a_project_that_imports_no_test_evidence_is_blocked_and_refused_for_that() {
    // Arrange: a copy of the fixture of format 1 that names no evidence file.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let fixture = local_fixture("no-evidence");
    fs::copy(fixture.join("inka.toml"), dir.path().join("inka.toml")).expect("copies");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::copy(
        fixture.join("argument").join("main.inka"),
        dir.path().join("argument").join("main.inka"),
    )
    .expect("copies");

    // Act & Assert: the queue says why it is blocked, in words of its own.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("--list")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "bind:tested  the project imports no test evidence: nothing provides \
             `tests/margin.rs::holds`\n",
        ));
    // And an approval is refused for that, with what to do.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("tested")
        .arg("--approve")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "bind `tested` has no imported evidence for `tests/margin.rs::holds`: the project \
             imports no test evidence; configure it under `[evidence]` first",
        ));
    assert!(!dir.path().join("approvals").exists());
}
