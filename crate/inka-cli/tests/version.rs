//! Subprocess tests for `project.inka-version`: an inka of another version
//! computes nothing for the project, whichever command is asked.
//!
//! The projects are written to a temporary directory, not checked in: a
//! project no inka may compute cannot sit among the fixtures, which CI formats
//! one by one. The one of another version names 0.0.0, which no inka is, and a
//! values file that does not exist. A command that read anything past the
//! manifest would report the missing file; reporting the version alone shows
//! it stopped first.

use std::fs;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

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

/// A project whose manifest names `version` and the values file `values`.
fn project(version: &str, values: &str) -> TempDir {
    let dir = TempDir::new().expect("create a temp dir");
    fs::write(
        dir.path().join("inka.toml"),
        format!(
            "[project]\nname = \"demo\"\ninka-version = \"{version}\"\n\n\
             [phases]\norder = [\"P0\"]\ncurrent = \"P0\"\n\n\
             [values]\nfiles = [{values}]\n"
        ),
    )
    .expect("write inka.toml");
    fs::create_dir(dir.path().join("argument")).expect("create argument/");
    fs::write(
        dir.path().join("argument/main.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: a\n}\n\n\
         fiat a {\n    ```\n    a supported leaf\n    ```\n}\n",
    )
    .expect("write the argument");
    dir
}

/// A project of version 0.0.0 whose values file is missing.
fn other_version() -> TempDir {
    project("0.0.0", "\"missing.toml\"")
}

/// The message every command gives for [`other_version`].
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
fn a_project_that_names_the_running_version_is_computed() {
    let dir = project(env!("CARGO_PKG_VERSION"), "");
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stderr("");
}

#[test]
fn check_stops_on_another_version() {
    let dir = other_version();
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn eval_stops_on_another_version() {
    let dir = other_version();
    inka()
        .arg("eval")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn review_stops_on_another_version() {
    let dir = other_version();
    inka()
        .current_dir(dir.path())
        .args(["review", "--as", "alice", "--list"])
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn serve_stops_on_another_version_before_listening() {
    // Assert: the command exits instead of serving, so `assert` returns.
    let dir = other_version();
    inka()
        .arg("serve")
        .arg(dir.path())
        .args(["--port", "0"])
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions())
        .stderr(predicate::str::contains("inka serve: http://").not());
}

#[test]
fn serve_stops_on_another_version_whatever_else_the_manifest_gets_wrong() {
    // Arrange: the phase order is empty, which this inka rejects, and the
    // manifest names another version. The version is what stops the server:
    // an invalid manifest alone would only be shown as a finding.
    let dir = other_version();
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\ninka-version = \"0.0.0\"\n\n\
         [phases]\norder = []\ncurrent = \"P0\"\n\n[values]\nfiles = []\n",
    )
    .expect("write inka.toml");

    // Act & Assert
    inka()
        .arg("serve")
        .arg(dir.path())
        .args(["--port", "0"])
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("the project uses inka 0.0.0"))
        .stderr(predicate::str::contains("inka serve: http://").not());
}

#[test]
fn fmt_stops_on_another_version() {
    let dir = other_version();
    inka()
        .args(["fmt", "--check"])
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(names_both_versions());
}

#[test]
fn export_stops_on_another_version() {
    let dir = other_version();
    inka()
        .arg("export")
        .arg(dir.path())
        .assert()
        .failure()
        .stdout("")
        .stderr(names_both_versions());
}

#[test]
fn check_reports_a_malformed_version() {
    let dir = project("latest", "");
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "project.inka-version `latest` is not a version",
        ));
}
