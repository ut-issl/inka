//! The `review-loop` fixture evaluates as its README says, and restructuring
//! it — a rename that leaves a text alone, the removal of a held node —
//! loses no acceptance and no hold.
//!
//! Each test runs on a copy of the fixture outside the repository, so what
//! `inka eval` says does not depend on the git history of the checkout.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::{outside_the_repository, workspace_fixture};

/// What `inka eval` says of a project outside any git repository.
const NO_REPOSITORY: &str = "warning: the records were not checked against the history: the \
                             project is not in a git repository\n";

fn inka() -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    // No key of the person running the tests signs what they record.
    command.env(
        "INKA_CONFIG_DIR",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
    );
    command
}

/// A copy of the fixture outside the repository.
fn copy() -> tempfile::TempDir {
    outside_the_repository(&workspace_fixture("review-loop"))
}

fn eval(dir: &Path) -> String {
    let output = inka()
        .arg("eval")
        .arg(dir)
        .output()
        .expect("inka eval runs");
    assert_eq!(String::from_utf8_lossy(&output.stderr), NO_REPOSITORY);
    assert_eq!(output.status.code(), Some(1), "the argument does not pass");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// Rewrites the argument file of `dir` with `edit`.
fn edit_argument(dir: &Path, edit: impl FnOnce(String) -> String) {
    let path = dir.join("argument/mission.inka");
    let text = fs::read_to_string(&path).expect("the argument reads");
    fs::write(&path, edit(text)).expect("the argument writes");
}

#[test]
fn the_fixture_checks_and_evaluates_as_its_readme_says() {
    let dir = copy();
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stdout("");

    let said = eval(dir.path());

    assert!(
        said.starts_with(
            "established 5/9\nblame:\n\
             \x20 structure:link: on hold by ? carol on the command line, placed on fiat:ground: the 34 m antenna is not \
             booked yet\n\
             \x20 fiat:margin: on hold by ? bob on the command line, placed on fiat:margin: the margin is computed for \
             clear weather only\n\
             \x20 objective:mission: no acceptance covers the current content\n\
             \x20 fiat:pointing_doubt: on hold by ? alice in inka review, placed on fiat:pointing_doubt: registered \
             from source\n\
             \x20 fiat:pointing_doubt: the counterclaim stands: it lists nothing that could defeat \
             it, so it stops the node it hangs from\nholds:\n"
        ),
        "{said}"
    );
    // A hold that survives an edit, and one that moved to the node that
    // listed its own.
    assert!(
        said.contains("by ? bob on the command line on fiat:margin: the margin is computed for clear weather only (in force on margin)\n"),
        "{said}"
    );
    assert!(
        said.contains(
            "by ? carol on the command line on fiat:ground: the 34 m antenna is not booked yet (hold without a target, \
             in force on link)\n"
        ),
        "{said}"
    );
}

#[test]
fn a_rename_that_leaves_the_text_alone_loses_no_acceptance() {
    // Arrange: `array` is called `solar_array`, its text as it was.
    let dir = copy();
    edit_argument(dir.path(), |text| {
        text.replace("\n        array,\n", "\n        solar_array,\n")
            .replace("fiat array {", "fiat solar_array {")
    });

    // Act
    let said = eval(dir.path());

    // Assert: the acceptances of `array` count for `solar_array`, and
    // `power` stays established on them.
    assert!(said.starts_with("established 5/9\n"), "{said}");
    assert!(!said.contains("solar_array"), "{said}");
    assert!(!said.contains("structure:power"), "{said}");
}

#[test]
fn removing_a_held_node_moves_its_hold_to_the_node_that_listed_it() {
    // Arrange: the counterclaim nothing answers, which alice's hold is on,
    // leaves the argument.
    let dir = copy();
    edit_argument(dir.path(), |text| {
        let text = text.replace("    defeaters: pointing_doubt\n", "");
        let start = text
            .find("fiat pointing_doubt {")
            .expect("the block is there");
        let end = text[start..].find("}\n").expect("the block ends") + start + 2;
        format!("{}{}", &text[..start], text[end..].trim_start_matches('\n'))
    });
    inka().arg("check").arg(dir.path()).assert().success();

    // Act
    let said = eval(dir.path());

    // Assert: the hold is in force on `link`, which listed the node, and
    // every other hold and acceptance is as it was.
    assert!(
        said.contains(
            "by ? alice in inka review on fiat:pointing_doubt: registered from source (hold without a target, in \
             force on link)\n"
        ),
        "{said}"
    );
    assert!(said.starts_with("established 5/8\n"), "{said}");
    assert!(
        said.contains("by ? bob on the command line on fiat:margin: the margin is computed for clear weather only (in force on margin)\n"),
        "{said}"
    );
    assert!(
        predicate::str::contains("in force on link)")
            .count(2)
            .eval(&said),
        "{said}"
    );
}
