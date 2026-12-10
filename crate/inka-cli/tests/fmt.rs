//! Subprocess tests for `inka fmt`: what it writes, what `--check` reports,
//! and the exit status of each, run against scratch projects so the
//! checked-in files are never touched.

use std::fs;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

mod common;
use common::{local_fixture, workspace_fixture};

fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

/// A scratch project: the `mixed` fixture's manifest, listing `values_files`
/// as its values files, with the given argument files.
fn project_with_values(values_files: &[&str], files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().expect("create a temp dir");
    let manifest =
        fs::read_to_string(local_fixture("mixed").join("inka.toml")).expect("read the manifest");
    let listed: Vec<String> = values_files
        .iter()
        .map(|file| format!("{file:?}"))
        .collect();
    let manifest = manifest.replace("files = []", &format!("files = [{}]", listed.join(", ")));
    fs::write(dir.path().join("inka.toml"), manifest).expect("write the manifest");
    let argument = dir.path().join("argument");
    fs::create_dir(&argument).expect("create argument/");
    for (name, text) in files {
        fs::write(argument.join(name), text).expect("write an argument file");
    }
    dir
}

fn project(files: &[(&str, &str)]) -> TempDir {
    project_with_values(&[], files)
}

fn read(dir: &TempDir, name: &str) -> String {
    fs::read_to_string(dir.path().join("argument").join(name)).expect("read back")
}

const UNFORMATTED: &str = "fiat leaf {\n  ```\n  taken as given\n  ```\n}\n";
const FORMATTED: &str = "fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";

#[test]
fn the_shared_fixtures_are_formatted() {
    for name in ["aocs", "dogfood"] {
        inka()
            .args(["fmt", "--check"])
            .arg(workspace_fixture(name))
            .assert()
            .success()
            .stdout("")
            .stderr("");
    }
}

#[test]
fn check_lists_an_unformatted_file_fails_and_writes_nothing() {
    // Arrange
    let dir = project(&[("leaf.inka", UNFORMATTED), ("done.inka", FORMATTED)]);

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(common::with_native_separators("./argument/leaf.inka\n"))
        .stderr("");
    assert_eq!(read(&dir, "leaf.inka"), UNFORMATTED);
}

#[test]
fn fmt_rewrites_unformatted_files_and_then_check_passes() {
    // Arrange
    let dir = project(&[("leaf.inka", UNFORMATTED)]);

    // Act
    inka()
        .arg("fmt")
        .arg(dir.path())
        .assert()
        .success()
        .stdout("")
        .stderr("");

    // Assert
    assert_eq!(read(&dir, "leaf.inka"), FORMATTED);
    inka()
        .args(["fmt", "--check"])
        .arg(dir.path())
        .assert()
        .success();
}

#[test]
fn the_fixtures_with_defeaters_are_formatted() {
    for name in [
        "defeaters",
        "both-sides",
        "defeater-cycle",
        "undefined-defeater",
    ] {
        inka()
            .args(["fmt", "--check"])
            .arg(local_fixture(name))
            .assert()
            .success()
            .stdout("")
            .stderr("");
    }
}

#[test]
fn fmt_rewrites_children_to_supporters_and_leaves_the_rest_alone() {
    // Arrange: a file in the canonical layout but for the name of the list.
    let with = |keyword: &str| {
        format!(
            "objective root {{\n    ```\n    the root claim\n    ```\n    // one per hazard\n    \
             {keyword}:\n        // the first\n        a,\n        b\n}}\n\n\
             structure a {{\n    ```\n    a\n    ```\n    {keyword}: b\n}}\n\n\
             fiat b {{\n    ```\n    b\n    ```\n}}\n"
        )
    };
    let dir = project(&[("main.inka", &with("children"))]);

    // Act & Assert: `--check` lists the file, and `fmt` rewrites the name.
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(common::with_native_separators("./argument/main.inka\n"));
    inka().arg("fmt").arg(dir.path()).assert().success();
    assert_eq!(read(&dir, "main.inka"), with("supporters"));
    inka()
        .args(["fmt", "--check"])
        .arg(dir.path())
        .assert()
        .success()
        .stdout("");
}

#[test]
fn fmt_lays_defeaters_out_whatever_the_format_of_the_project() {
    // Arrange: the scratch project is of format 1, where `check` rejects
    // `defeaters:`; how the file is laid out does not depend on that.
    let source = "fiat a {\ndefeaters: b, // why b\n c\nuntil: P1\n```\na\n```\n}\n";
    let dir = project(&[("main.inka", source)]);

    // Act
    inka().arg("fmt").arg(dir.path()).assert().success();

    // Assert
    assert_eq!(
        read(&dir, "main.inka"),
        concat!(
            "fiat a {\n",
            "    ```\n",
            "    a\n",
            "    ```\n",
            "    defeaters:\n",
            "        // why b\n",
            "        b,\n",
            "        c\n",
            "    until: P1\n",
            "}\n",
        )
    );
}

#[cfg(unix)]
#[test]
fn a_rewritten_file_keeps_its_permissions_and_leaves_no_temporary_file() {
    use std::os::unix::fs::PermissionsExt;

    // Arrange
    let dir = project(&[("leaf.inka", UNFORMATTED)]);
    let path = dir.path().join("argument/leaf.inka");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("set permissions");

    // Act
    inka().arg("fmt").arg(dir.path()).assert().success();

    // Assert
    assert_eq!(read(&dir, "leaf.inka"), FORMATTED);
    let mode = fs::metadata(&path).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    let names: Vec<_> = fs::read_dir(dir.path().join("argument"))
        .expect("list argument/")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["leaf.inka"]);
}

#[test]
fn a_file_that_does_not_parse_is_reported_untouched_while_the_others_are_formatted() {
    // Arrange
    let broken = "fiat broken {\n  ```\n  x\n  ```\n  reason: gone\n}\n";
    let dir = project(&[("broken.inka", broken), ("leaf.inka", UNFORMATTED)]);

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "fmt"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown property `reason`"));
    assert_eq!(read(&dir, "broken.inka"), broken);
    assert_eq!(read(&dir, "leaf.inka"), FORMATTED);
}

#[test]
fn check_reports_a_file_that_does_not_parse() {
    // Arrange
    let dir = project(&[("broken.inka", "fiat {\n")]);

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "fmt", "--check"])
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("expected a block identifier"));
}

#[test]
fn a_project_whose_values_cannot_load_is_not_formatted() {
    // Arrange
    let dir = project_with_values(&["missing.toml"], &[("leaf.inka", UNFORMATTED)]);

    // Act & Assert
    inka()
        .arg("fmt")
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("missing.toml"));
    assert_eq!(read(&dir, "leaf.inka"), UNFORMATTED);
}

#[test]
fn a_fence_is_reindented_only_when_its_contract_survives() {
    // Arrange: `list` spans lines, so moving a fence that interpolates it
    // would shift the rendered text's indent and change its view hash.
    let source = concat!(
        "fiat listed {\n",
        "```\n",
        "{$list}\n",
        "```\n",
        "}\n",
        "\n",
        "fiat limited {\n",
        "```\n",
        "at most {$limit}\n",
        "```\n",
        "}\n",
    );
    let dir = project_with_values(&["values.toml"], &[("main.inka", source)]);
    fs::write(
        dir.path().join("values.toml"),
        "list = \"- a\\n- b\"\nlimit = \"5 m\"\n",
    )
    .expect("write the values");

    // Act
    inka().arg("fmt").arg(dir.path()).assert().success();

    // Assert
    assert_eq!(
        read(&dir, "main.inka"),
        concat!(
            "fiat listed {\n",
            "    ```\n",
            "{$list}\n",
            "    ```\n",
            "}\n",
            "\n",
            "fiat limited {\n",
            "    ```\n",
            "    at most {$limit}\n",
            "    ```\n",
            "}\n",
        )
    );
}

/// A formatted project of `format` with `files` besides, each by its path
/// written with `/`.
fn project_of_format(format: u8, files: &[(&str, &[u8])]) -> TempDir {
    let dir = project(&[("leaf.inka", FORMATTED)]);
    let manifest = fs::read_to_string(dir.path().join("inka.toml")).expect("read the manifest");
    let manifest = manifest.replacen("[project]\n", &format!("[project]\nformat = {format}\n"), 1);
    fs::write(dir.path().join("inka.toml"), manifest).expect("write the manifest");
    for (path, content) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("create the directories");
        fs::write(path, content).expect("write a file");
    }
    dir
}

#[test]
fn fmt_gives_the_record_files_of_format_2_lf_line_endings_and_changes_nothing_else() {
    // Arrange: a record file with CRLF, and with carriage returns that no
    // line feed follows, in a line and at the end of the last one; a stored
    // view with CRLF; and files that are left as they are.
    let dir = project_of_format(
        2,
        &[
            ("records/alice.jsonl", b"one\r\ntw\ro\r\nthree\r"),
            ("records/bob.jsonl", b"one\ntwo\n"),
            ("records/views/ab.json", b"{\r\n  \"a\": 1\r\n}\r\n"),
            ("records/notes.txt", b"notes\r\n"),
            ("approvals/carol.jsonl", b"one\r\n"),
        ],
    );
    let read_back = |path: &str| fs::read(dir.path().join(path)).expect("read back");

    // Act & Assert: `--check` names the two, and writes nothing.
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(common::with_native_separators(
            "./records/alice.jsonl\n./records/views/ab.json\n",
        ))
        .stderr("");
    assert_eq!(read_back("records/alice.jsonl"), b"one\r\ntw\ro\r\nthree\r");

    // Act & Assert: `fmt` says nothing of them, as of an argument file.
    inka()
        .current_dir(dir.path())
        .arg("fmt")
        .assert()
        .success()
        .stdout("")
        .stderr("");

    // Assert: only the carriage return before each line feed is gone.
    assert_eq!(read_back("records/alice.jsonl"), b"one\ntw\ro\nthree\r");
    assert_eq!(read_back("records/views/ab.json"), b"{\n  \"a\": 1\n}\n");
    assert_eq!(read_back("records/bob.jsonl"), b"one\ntwo\n");
    assert_eq!(read_back("records/notes.txt"), b"notes\r\n");
    assert_eq!(read_back("approvals/carol.jsonl"), b"one\r\n");
    assert_eq!(read(&dir, "leaf.inka"), FORMATTED);
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn the_records_of_a_project_of_format_1_are_left_byte_for_byte() {
    // Arrange: the records of format 1 with CRLF, and a directory of the
    // records of format 2, which format 1 does not read.
    let dir = project_of_format(
        1,
        &[
            ("approvals/alice.jsonl", b"one\r\ntwo\r\n"),
            ("records/alice.jsonl", b"one\r\n"),
        ],
    );

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .success()
        .stdout("")
        .stderr("");
    inka()
        .current_dir(dir.path())
        .arg("fmt")
        .assert()
        .success()
        .stdout("")
        .stderr("");
    let read_back = |path: &str| fs::read(dir.path().join(path)).expect("read back");
    assert_eq!(read_back("approvals/alice.jsonl"), b"one\r\ntwo\r\n");
    assert_eq!(read_back("records/alice.jsonl"), b"one\r\n");
}

#[test]
fn a_rewrite_takes_the_lock_of_the_project_and_a_check_or_a_formatted_project_does_not() {
    // Arrange
    let unformatted = project(&[("leaf.inka", UNFORMATTED)]);
    let checked = project(&[("leaf.inka", UNFORMATTED)]);
    let formatted = project(&[("leaf.inka", FORMATTED)]);

    // Act
    inka().arg("fmt").arg(unformatted.path()).assert().success();
    inka()
        .args(["fmt", "--check"])
        .arg(checked.path())
        .assert()
        .failure();
    inka().arg("fmt").arg(formatted.path()).assert().success();

    // Assert: the lock file is what a write leaves, and it is empty.
    let lock = fs::read(unformatted.path().join(".inka.lock")).expect("the lock file is left");
    assert_eq!(lock, b"");
    assert!(!checked.path().join(".inka.lock").exists());
    assert!(!formatted.path().join(".inka.lock").exists());
}
