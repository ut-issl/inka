//! Subprocess tests for `inka review`: queue listing, the non-interactive
//! single-target form, argument-parsing guarantees, and the non-TTY refusal.
//!
//! The scenario tests drive a small three-node project in a temporary
//! directory through the binary alone — accept everything, watch the queue
//! empty, edit a description, watch exactly the target and its direct parent
//! come back — so the queue, the records and `inka eval` are exercised as one
//! workflow, the way a reviewer uses them.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::workspace_fixture;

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

/// Writes the three-node scenario project: objective root → structure branch
/// → fiat leaf.
fn scenario_project(dir: &Path) {
    fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n",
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
    // Arrange & Act: the dogfood's one bind is accepted and backed by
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
fn accepting_every_target_empties_the_queue_and_eval_is_clean() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());

    // Act: accept all three targets through the non-interactive form.
    for id in ["root", "branch", "leaf"] {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg("alice")
            .arg(id)
            .arg("--accept")
            .assert()
            .success()
            .stdout(predicate::str::contains("recorded accept of"))
            .stdout(predicate::str::contains("records/alice.jsonl"));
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
    // Arrange: a fully accepted project, then the leaf's contract changes.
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
            .arg("--accept")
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
            "Changed since accepted (2)\n  \
             fiat:leaf         ? alice on the command line accepted an earlier version\n  \
             structure:branch  ? alice on the command line accepted an earlier version\n",
        ))
        .stdout(predicate::str::contains("root").not());
}

#[test]
fn a_target_another_reviewer_accepted_is_still_queued_for_the_next_one() {
    // Arrange: alice accepts everything, bob only the leaf.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    let accept = |approver: &str, id: &str| {
        inka()
            .arg("review")
            .arg("--path")
            .arg(dir.path())
            .arg("--as")
            .arg(approver)
            .arg(id)
            .arg("--accept")
            .assert()
            .success();
    };
    for id in ["root", "branch", "leaf"] {
        accept("alice", id);
    }
    accept("bob", "leaf");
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

    // Act & Assert: bob is offered what only alice accepted, leaves first,
    // and not the leaf he accepted himself; alice has nothing left.
    list("bob").stdout(
        "2 targets need review\n\n\
         Accepted by others (2)\n  \
         structure:branch  by ? alice on the command line\n  \
         objective:root    by ? alice on the command line\n",
    );
    list("alice").stdout("nothing needs review\n");

    // And once bob has accepted them too, his queue is empty as well.
    accept("bob", "branch");
    accept("bob", "root");
    list("bob").stdout("nothing needs review\n");
}

#[test]
fn a_second_acceptance_appends_without_touching_the_first_record() {
    // Arrange: one acceptance on the leaf…
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("leaf")
        .arg("--accept")
        .assert()
        .success();
    let file = dir.path().join("records/alice.jsonl");
    let first = fs::read_to_string(&file).expect("the record file reads");

    // Act: …and a second on another target, by the same approver.
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir.path())
        .arg("--as")
        .arg("alice")
        .arg("branch")
        .arg("--accept")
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
fn a_target_without_a_decision_is_rejected_at_argument_parsing() {
    inka()
        .arg("review")
        .arg("--as")
        .arg("bob")
        .arg("leaf")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--accept"));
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
        .arg("--accept")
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

/// Accepts `root` as alice through the non-interactive form.
fn accept_root(dir: &Path) -> assert_cmd::assert::Assert {
    inka()
        .arg("review")
        .arg("--path")
        .arg(dir)
        .arg("--as")
        .arg("alice")
        .arg("root")
        .arg("--accept")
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
    accept_root(dir.path())
        .success()
        .stdout(predicate::str::contains(
            "recorded accept of objective:root",
        ));
    let stored =
        fs::read_to_string(dir.path().join("records/alice.jsonl")).expect("the record file reads");
    assert_eq!(stored.lines().count(), 1);
}

#[test]
fn a_single_decision_is_recorded_when_another_node_names_a_declared_phase() {
    // Arrange: the policy declares M0 and M1, and is accepted.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        dir.path().join("project.inkapolicy"),
        "phases { M0, M1 }\n\ncurrent M0\n",
    )
    .expect("the policy writes");
    write_argument_with_deadline(dir.path(), "M1");
    common::found_policy(dir.path(), "founder");

    // Act & Assert
    accept_root(dir.path())
        .success()
        .stdout(predicate::str::contains(
            "recorded accept of objective:root",
        ));
    let stored =
        fs::read_to_string(dir.path().join("records/alice.jsonl")).expect("the record file reads");
    assert_eq!(stored.lines().count(), 1);
}

#[test]
fn a_single_decision_is_refused_while_the_store_does_not_read() {
    // Arrange: another approver's file holds a line that is no record.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    scenario_project(dir.path());
    fs::create_dir(dir.path().join("records")).expect("the approvals directory creates");
    fs::write(dir.path().join("records/bob.jsonl"), "not a record\n")
        .expect("the malformed file writes");

    // Act & Assert: nothing is recorded beside it.
    accept_root(dir.path())
        .failure()
        .stderr(predicate::str::contains("bob.jsonl"));
    assert!(!dir.path().join("records/alice.jsonl").exists());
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
    // forcing it yellows the not accepted heading without changing the text.
    assert!(!auto.contains('\u{1b}'), "{auto:?}");
    assert!(
        always.contains("\u{1b}[33m\u{1b}[1mNot accepted (3)\u{1b}[0m"),
        "{always:?}"
    );
    assert_eq!(console::strip_ansi_codes(&always), auto);
}

/// Writes a project without a policy: objective root → fiat leaf, with `doubt`
/// hung from the root as a defeater, and from the leaf too when asked.
fn project_with_a_leaf(dir: &Path, leaf_is_doubted: bool) {
    fs::write(
        dir.join("inka.toml"),
        "[project]\nname = \"review-defeaters\"\n\n[values]\nfiles = []\n",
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
fn a_new_defeater_returns_the_node_it_hangs_from_and_no_other() {
    // Arrange: accept everything, the defeater included: a counterclaim is
    // a target like any other block.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    project_with_a_leaf(dir.path(), false);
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
    // the root it hangs from, accepted as it is.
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
    project_with_a_leaf(dir.path(), true);

    // Assert: the leaf's local view gained a defeater, so the leaf is stale.
    // The root, which lists the leaf, and the defeater keep their acceptances.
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
            "fiat:leaf  ? alice on the command line accepted an earlier version\n",
        ))
        .stdout(predicate::str::contains("root").not())
        .stdout(predicate::str::contains("doubt").not());
}
