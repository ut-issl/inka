//! Subprocess tests for `project.inka-version`: an inka of another version
//! computes nothing for the project, whichever command is asked.
//!
//! The `other-version` fixture names version 0.0.0, which no inka is, and a
//! values file that does not exist. A command that read anything past the
//! manifest would report the missing file; reporting the version alone shows
//! it stopped first.

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::{local_fixture, workspace_fixture};

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

/// The message every command gives for the `other-version` fixture.
fn names_both_versions() -> impl Predicate<str> {
    predicate::str::contains("the project uses inka 0.0.0")
        .and(predicate::str::contains(format!(
            "this is inka {}",
            env!("CARGO_PKG_VERSION")
        )))
        .and(predicate::str::contains("missing.toml").not())
}

#[test]
fn a_project_that_names_no_version_is_computed() {
    // Assert: the checked-in example names none, and any inka reads it.
    inka()
        .arg("check")
        .arg(workspace_fixture("dogfood"))
        .assert()
        .success();
}

#[test]
fn check_stops_on_another_version() {
    inka()
        .current_dir(local_fixture("other-version"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn eval_stops_on_another_version() {
    inka()
        .current_dir(local_fixture("other-version"))
        .args(["eval", "."])
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn review_stops_on_another_version() {
    inka()
        .current_dir(local_fixture("other-version"))
        .args(["review", "--as", "alice", "--list"])
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn serve_stops_on_another_version_before_listening() {
    // Assert: the command exits instead of serving, so `assert` returns.
    inka()
        .current_dir(local_fixture("other-version"))
        .args(["serve", ".", "--port", "0"])
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions())
        .stderr(predicate::str::contains("inka serve: http://").not());
}

#[test]
fn fmt_stops_on_another_version() {
    inka()
        .current_dir(local_fixture("other-version"))
        .args(["fmt", "--check", "."])
        .assert()
        .failure()
        .stderr(names_both_versions());
}

#[test]
fn export_stops_on_another_version() {
    inka()
        .current_dir(local_fixture("other-version"))
        .args(["export", "."])
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn check_reports_a_malformed_version() {
    inka()
        .current_dir(local_fixture("malformed-version"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "project.inka-version `latest` is not a version",
        ));
}
