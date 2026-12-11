//! Subprocess tests for `inka policy canon`: the canonical form, the hashes,
//! and what happens when the file cannot be read or does not parse.

use std::fs;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

fn policy_file(text: &str) -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().expect("create a temp dir");
    let path = dir.path().join("project.inkapolicy");
    fs::write(&path, text).expect("write the policy");
    (dir, path)
}

const LOOSE: &str = "role lead {bob,alice}\naccept * { require: role(lead) }\n";

#[test]
fn canon_prints_the_canonical_form() {
    // Arrange
    let (_dir, path) = policy_file(LOOSE);

    // Act & Assert
    inka()
        .args(["policy", "canon"])
        .arg(&path)
        .assert()
        .success()
        .stdout("role lead { alice, bob }\n\naccept * {\n    require: role(lead, 1)\n}\n")
        .stderr("");
}

#[test]
fn canon_with_hashes_prints_the_version_and_every_part() {
    // Arrange
    let (_dir, path) = policy_file(LOOSE);

    // Act
    let output = inka()
        .args(["policy", "canon", "--hashes"])
        .arg(&path)
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();

    // Assert
    let text = String::from_utf8(output).expect("the output is UTF-8");
    let names: Vec<&str> = text
        .lines()
        .map(|line| {
            let (hash, name) = line.split_once(' ').expect("a hash and a name");
            assert!(hash.starts_with("sha256:") && hash.len() == 71, "{line}");
            name
        })
        .collect();
    assert_eq!(names, ["version", "role:lead", "rule:accept *", "list"]);
}

#[test]
fn canon_reports_a_policy_that_does_not_parse_and_fails() {
    // Arrange
    let (_dir, path) = policy_file("role lead { bob alice }\n");

    // Act & Assert
    inka()
        .args(["policy", "canon"])
        .arg(&path)
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains(
            "expected `,` or `}`, found `alice`",
        ));
}

#[test]
fn canon_reports_a_file_it_cannot_read_and_fails() {
    // Arrange
    let dir = TempDir::new().expect("create a temp dir");

    // Act & Assert
    inka()
        .args(["policy", "canon"])
        .arg(dir.path().join("missing.inkapolicy"))
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("cannot read"));
}
