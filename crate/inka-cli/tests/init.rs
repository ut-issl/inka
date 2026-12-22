//! Subprocess tests for `inka init`: what it creates, that the result passes
//! the other commands as it stands, and that it never overwrites anything.

use std::fs;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

mod common;

fn inka() -> Command {
    Command::cargo_bin("inka").expect("the inka binary should build")
}

#[test]
fn init_creates_a_project_that_checks_and_is_formatted() {
    // Arrange
    let dir = TempDir::new().expect("create a temp dir");

    // Act & Assert: every created path is listed, directories first.
    inka()
        .current_dir(dir.path())
        .args(["init", "demo"])
        .assert()
        .success()
        .stdout(common::with_native_separators(
            "demo\ndemo/argument\ndemo/inka.toml\ndemo/values.toml\ndemo/argument/objective.inka\n\
             demo/.gitattributes\n",
        ))
        .stderr("");

    let project = dir.path().join("demo");
    // The one git rule inka writes: no conversion of the line endings of
    // the records, of the stored views and of the stored versions of the
    // policy.
    assert_eq!(
        fs::read_to_string(project.join(".gitattributes")).expect(".gitattributes is written"),
        "# Written by inka init. The records are compared with the git history byte\n\
         # for byte, so git must not convert their line endings.\n\
         records/*.jsonl -text\n\
         records/views/** -text\n\
         records/policies/** -text\n"
    );
    // The new project names the running version, so the commands below, run
    // by the same binary, compute it.
    let manifest =
        std::fs::read_to_string(project.join("inka.toml")).expect("inka.toml should be written");
    // A whole line, so a commented-out key would not pass for the key.
    let key = format!("inka-version = \"{}\"", env!("CARGO_PKG_VERSION"));
    assert!(manifest.lines().any(|line| line.trim() == key));
    // The project names no format, which a manifest does not write, and has
    // neither phases nor a policy: every target needs one acceptance from
    // anyone.
    assert_eq!(
        manifest,
        format!(
            "# inka project definition.\n\
             # The argument is read by convention: every *.inka under argument/.\n\
             \n\
             [project]\n\
             name = \"demo\"\n\
             # The version of inka this project uses. An inka of another version stops\n\
             # instead of computing; change this when the project moves to another one.\n\
             inka-version = \"{}\"\n\
             \n\
             [values]\n\
             # Values files resolving {{$var}} in descriptions.\n\
             files = [\"values.toml\"]\n",
            env!("CARGO_PKG_VERSION")
        )
    );
    assert!(!project.join("project.inkapolicy").exists());
    inka()
        .arg("check")
        .arg(&project)
        .assert()
        .success()
        .stdout("")
        .stderr("");
    inka()
        .args(["fmt", "--check"])
        .arg(&project)
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn the_name_defaults_to_the_directory_and_phases_are_declared_in_a_policy_to_be_accepted() {
    // Arrange
    let dir = TempDir::new().expect("create a temp dir");
    let project = dir.path().join("aocs-demo");
    fs::create_dir(&project).expect("create the project dir");

    // Act: the policy file is listed with the others, and the user is told
    // that it is to be accepted.
    inka()
        .current_dir(&project)
        .args(["init", "--phases", "BBM,EM,FM"])
        .assert()
        .success()
        .stdout(common::with_native_separators(
            "./argument\n./inka.toml\n./values.toml\n./project.inkapolicy\n\
             ./argument/objective.inka\n./.gitattributes\n",
        ))
        .stderr(format!(
            "note: {} declares the phases, and no one has accepted it yet: accept its parts with \
             `inka review --policy --as <reviewer>`, since the argument is not established while \
             its policy is not formal\n",
            common::with_native_separators("./project.inkapolicy")
        ));

    // Assert: the manifest names the policy and holds no phases; the policy
    // declares them, the first as the current one.
    let manifest = fs::read_to_string(project.join("inka.toml")).expect("read the manifest");
    assert!(manifest.contains("name = \"aocs-demo\"\n"), "{manifest}");
    assert!(
        manifest.contains("\n[policy]\n") && manifest.contains("\nfile = \"project.inkapolicy\"\n"),
        "{manifest}"
    );
    assert!(!manifest.contains("[phases]"), "{manifest}");
    assert!(!manifest.contains("format"), "{manifest}");
    assert_eq!(
        fs::read_to_string(project.join("project.inkapolicy")).expect("read the policy"),
        "// The phases of the project, in their order, and the phase it is in now.\n\
         // Advancing the phase is an edit of `current`, accepted like every part of\n\
         // this policy: `inka review --policy`.\n\
         phases { BBM, EM, FM }\n\
         \n\
         current BBM\n"
    );

    // The project checks and is formatted as it stands. It is not
    // established, and `eval` says that the policy is not accepted; once
    // its parts are accepted, nothing is said of it.
    inka()
        .arg("check")
        .arg(&project)
        .assert()
        .success()
        .stdout("")
        .stderr("");
    inka()
        .args(["fmt", "--check"])
        .arg(&project)
        .assert()
        .success()
        .stdout("");
    inka()
        .arg("eval")
        .arg(&project)
        .assert()
        .failure()
        .stdout(predicate::str::contains("the policy is not accepted"));
    for part in ["phases", "current", "list"] {
        inka()
            .env(
                "INKA_CONFIG_DIR",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
            )
            .args([
                "review", "--policy", part, "--accept", "--as", "alice", "--path",
            ])
            .arg(&project)
            .assert()
            .success();
    }
    inka()
        .arg("eval")
        .arg(&project)
        .assert()
        .stdout(predicate::str::contains("the policy is not accepted").not());
}

#[test]
fn an_explicit_name_is_written_as_given() {
    // Arrange
    let dir = TempDir::new().expect("create a temp dir");

    // Act
    inka()
        .current_dir(dir.path())
        .args(["init", "--name", "My \"Project\""])
        .assert()
        .success();

    // Assert
    let manifest = fs::read_to_string(dir.path().join("inka.toml")).expect("read the manifest");
    assert!(manifest.contains("name = 'My \"Project\"'\n"), "{manifest}");
    inka().arg("check").arg(dir.path()).assert().success();
}

#[test]
fn an_existing_file_is_never_overwritten() {
    // Arrange: a project with only its starter argument already in place.
    let dir = TempDir::new().expect("create a temp dir");
    let argument = dir.path().join("argument");
    fs::create_dir(&argument).expect("create argument/");
    fs::write(argument.join("objective.inka"), "mine").expect("write the argument");

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .arg("init")
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("objective.inka already exists"));
    assert_eq!(
        fs::read_to_string(argument.join("objective.inka")).expect("read back"),
        "mine"
    );
    assert!(!dir.path().join("inka.toml").exists());
    assert!(!dir.path().join("values.toml").exists());
}

#[test]
fn initialising_twice_fails_the_second_time() {
    // Arrange
    let dir = TempDir::new().expect("create a temp dir");
    inka()
        .current_dir(dir.path())
        .arg("init")
        .assert()
        .success();

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .arg("init")
        .assert()
        .failure()
        .stderr(predicate::str::contains("inka.toml already exists"));
}

#[test]
fn invalid_phases_are_rejected_before_anything_is_written() {
    for phases in ["M 0", "M0,M0", "0M"] {
        // Arrange
        let dir = TempDir::new().expect("create a temp dir");

        // Act & Assert
        inka()
            .current_dir(dir.path())
            .args(["init", "--phases", phases])
            .assert()
            .failure()
            .stdout("");
        assert_eq!(
            fs::read_dir(dir.path()).expect("list the dir").count(),
            0,
            "--phases {phases} wrote something"
        );
    }
}

#[test]
fn git_attributes_that_are_there_are_left_and_the_lines_to_add_are_said() {
    // Arrange: a directory that has attributes of its own, as the top of a
    // repository does.
    let dir = TempDir::new().expect("create a temp dir");
    fs::write(dir.path().join(".gitattributes"), "*.png binary\n").expect("write the attributes");

    // Act & Assert: the project is made, and the file is not touched.
    inka()
        .current_dir(dir.path())
        .arg("init")
        .assert()
        .success()
        .stdout(common::with_native_separators(
            "./argument\n./inka.toml\n./values.toml\n./argument/objective.inka\n",
        ))
        // The path is written as the machine writes one; the three patterns
        // are git's, which have `/` everywhere.
        .stderr(format!(
            "warning: {} already exists and is left as it is; add `records/*.jsonl -text`, \
             `records/views/** -text` and `records/policies/** -text` to it, so that git does \
             not convert the line endings of the records\n",
            common::with_native_separators("./.gitattributes")
        ));
    assert_eq!(
        fs::read_to_string(dir.path().join(".gitattributes")).expect("read back"),
        "*.png binary\n"
    );
}

#[test]
fn git_attributes_that_have_the_lines_already_are_left_without_a_word() {
    // Arrange
    let dir = TempDir::new().expect("create a temp dir");
    let attributes = "*.png binary\nrecords/*.jsonl -text\nrecords/views/** -text\n\
                      records/policies/** -text\n";
    fs::write(dir.path().join(".gitattributes"), attributes).expect("write the attributes");

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .arg("init")
        .assert()
        .success()
        .stderr("");
    assert_eq!(
        fs::read_to_string(dir.path().join(".gitattributes")).expect("read back"),
        attributes
    );
}

#[cfg(unix)]
#[test]
fn git_attributes_that_are_a_link_to_nothing_are_an_entry_that_is_left() {
    // Arrange: `.gitattributes` is a link to a file that is not there.
    let dir = TempDir::new().expect("create a temp dir");
    let link = dir.path().join(".gitattributes");
    std::os::unix::fs::symlink("not-there", &link).expect("the link creates");

    // Act & Assert: the project is made whole, the link is said and left.
    inka()
        .current_dir(dir.path())
        .arg("init")
        .assert()
        .success()
        .stdout("./argument\n./inka.toml\n./values.toml\n./argument/objective.inka\n")
        .stderr(predicate::str::starts_with(
            "warning: ./.gitattributes already exists and is left as it is; add ",
        ));
    assert_eq!(
        fs::read_link(&link).expect("the link is there"),
        std::path::Path::new("not-there")
    );
    inka().arg("check").arg(dir.path()).assert().success();
}
