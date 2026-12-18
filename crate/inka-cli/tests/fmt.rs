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
fn fmt_refuses_children_naming_supporters_and_writes_nothing() {
    // Arrange: a file that writes the list under its earlier name.
    let source = "objective root {\n    ```\n    the root claim\n    ```\n    children: a\n}\n\n\
                  fiat a {\n    ```\n    a\n    ```\n}\n";
    let dir = project(&[("main.inka", source)]);

    // Act & Assert: the file does not parse, which is said; nothing is
    // rewritten.
    inka()
        .arg("fmt")
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`children:` is no longer read: write `supporters:`",
        ));
    assert_eq!(read(&dir, "main.inka"), source);
}

#[test]
fn fmt_lays_defeaters_out_whatever_the_format_of_the_project() {
    // Arrange: how the file is laid out does not depend on the format the
    // project names.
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
fn a_project_whose_path_starts_with_a_dash_is_formatted_after_the_end_of_the_options() {
    // Arrange: the command `inka eval` names for such a project.
    let parent = TempDir::new().expect("create a temp dir");
    let dir = project_of_format(2, &[("records/alice.jsonl", b"one\r\n")]);
    let project = parent.path().join("-proj");
    fs::rename(dir.path(), &project).expect("move the project");

    // Act
    inka()
        .current_dir(parent.path())
        .args(["fmt", "--", "-proj"])
        .assert()
        .success()
        .stdout("")
        .stderr("");

    // Assert
    let records = fs::read(project.join("records").join("alice.jsonl")).expect("read back");
    assert_eq!(records, b"one\n");
}

#[cfg(unix)]
#[test]
fn a_view_that_is_a_link_to_an_argument_file_is_not_rewritten_in_two_ways() {
    // Arrange: an argument file that is not formatted and has CRLF, and a
    // stored view that is a link to it.
    let dir = project_of_format(2, &[]);
    let leaf = dir.path().join("argument").join("leaf.inka");
    let crlf = UNFORMATTED.replace('\n', "\r\n");
    fs::write(&leaf, &crlf).expect("write the argument");
    let views = dir.path().join("records").join("views");
    fs::create_dir_all(&views).expect("create the views");
    std::os::unix::fs::symlink("../../argument/leaf.inka", views.join("alias.json"))
        .expect("make the link");

    // Act / Assert: the two are named, and nothing is written.
    inka()
        .current_dir(dir.path())
        .arg("fmt")
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains(
            "./argument/leaf.inka and ./records/views/alias.json are one file, which `inka fmt` \
             would rewrite in two ways; nothing was written",
        ));
    assert_eq!(fs::read_to_string(&leaf).expect("read back"), crlf);
}

#[cfg(unix)]
#[test]
fn a_directory_of_views_that_links_lead_to_twice_is_listed_once() {
    // Arrange: below `records/views/`, two links at each level to the
    // directory of the next, and a view with CRLF at the bottom. Listing a
    // directory each time a link leads to it would take 2^10 listings.
    //
    // The depth is bounded: the path of the view goes through a link at
    // every level, and a system resolves only so many links in one path —
    // macOS gives up after a few more than 16 here, where the temporary
    // directory is itself reached through a link — and fails with a loop.
    const LEVELS: usize = 10;
    let dir = project_of_format(2, &[]);
    let views = dir.path().join("records").join("views");
    fs::create_dir_all(&views).expect("create the views");
    let level = |at: usize| dir.path().join("elsewhere").join(format!("d{at}"));
    for at in 1..=LEVELS {
        fs::create_dir_all(level(at)).expect("create a level");
    }
    for (from, to) in std::iter::once((views.clone(), level(1)))
        .chain((1..LEVELS).map(|at| (level(at), level(at + 1))))
    {
        for name in ["a", "b"] {
            std::os::unix::fs::symlink(&to, from.join(name)).expect("make a link");
        }
    }
    let view = level(LEVELS).join("v.json");
    fs::write(&view, "{\r\n}\r\n").expect("write the view");

    // Act / Assert: the view is listed once, by the first of its paths.
    let path = format!("./records/views/{}v.json\n", "a/".repeat(LEVELS));
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(path)
        .stderr("");
    inka()
        .current_dir(dir.path())
        .arg("fmt")
        .assert()
        .success()
        .stdout("")
        .stderr("");
    assert_eq!(fs::read(&view).expect("read back"), b"{\n}\n");
}

#[cfg(unix)]
#[test]
fn a_record_file_or_view_whose_kind_cannot_be_found_out_fails_the_run() {
    use std::os::unix::fs::PermissionsExt;

    // The directory of the record files, then that of the views, can be
    // listed and not searched.
    for (closed, file) in [
        ("records", "records/alice.jsonl"),
        ("records/views", "records/views/ab.json"),
    ] {
        // Arrange
        let dir = project_of_format(2, &[(file, b"one\r\n")]);
        let closed = dir.path().join(closed);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o600)).expect("close it");
        let open = || {
            fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).expect("open it");
        };
        if fs::metadata(dir.path().join(file)).is_ok() {
            // Run as root, which searches every directory.
            open();
            return;
        }

        // Act / Assert: both name the file, and neither passes over it.
        let named = || {
            predicate::str::contains(format!("./{file}"))
                .and(predicate::str::contains("permission denied"))
        };
        inka()
            .current_dir(dir.path())
            .args(["fmt", "--check"])
            .assert()
            .failure()
            .stderr(named());
        inka()
            .current_dir(dir.path())
            .arg("fmt")
            .assert()
            .failure()
            .stderr(named());
        open();
        assert_eq!(
            fs::read(dir.path().join(file)).expect("read back"),
            b"one\r\n"
        );
    }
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

const POLICY_UNFORMATTED: &str =
    "// The policy.\n\nrole   lead {bob,alice}\naccept * { require: role(lead) }\n";
const POLICY_FORMATTED: &str =
    "// The policy.\n\nrole lead { bob, alice }\n\naccept * {\n    require: role(lead)\n}\n";

#[test]
fn check_lists_an_unformatted_policy_file_in_the_project_root() {
    // Arrange
    let dir = project(&[("done.inka", FORMATTED)]);
    fs::write(dir.path().join("project.inkapolicy"), POLICY_UNFORMATTED).expect("write the policy");

    // Act & Assert
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(common::with_native_separators("./project.inkapolicy\n"))
        .stderr("");
    let after = fs::read_to_string(dir.path().join("project.inkapolicy")).expect("read back");
    assert_eq!(after, POLICY_UNFORMATTED);
}

#[test]
fn fmt_lays_out_a_policy_file_keeping_its_order_and_comments() {
    // Arrange
    let dir = project(&[("done.inka", FORMATTED)]);
    fs::write(dir.path().join("project.inkapolicy"), POLICY_UNFORMATTED).expect("write the policy");

    // Act
    inka()
        .arg("fmt")
        .arg(dir.path())
        .assert()
        .success()
        .stdout("")
        .stderr("");

    // Assert
    let after = fs::read_to_string(dir.path().join("project.inkapolicy")).expect("read back");
    assert_eq!(after, POLICY_FORMATTED);
    inka()
        .args(["fmt", "--check"])
        .arg(dir.path())
        .assert()
        .success();
}

#[test]
fn a_policy_file_that_does_not_parse_is_reported_and_left_alone() {
    // Arrange
    let dir = project(&[("leaf.inka", UNFORMATTED)]);
    let broken = "role lead { bob alice }\n";
    fs::write(dir.path().join("project.inkapolicy"), broken).expect("write the policy");

    // Act
    inka()
        .arg("fmt")
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "expected `,` or `}`, found `alice`",
        ));

    // Assert
    let after = fs::read_to_string(dir.path().join("project.inkapolicy")).expect("read back");
    assert_eq!(after, broken);
    assert_eq!(read(&dir, "leaf.inka"), FORMATTED);
}

#[test]
fn the_policy_a_project_of_format_3_names_is_formatted_where_it_is() {
    // Arrange: the policy lies under `config/`, where the walk of the root
    // does not look.
    let dir = project(&[("done.inka", FORMATTED)]);
    let manifest = dir.path().join("inka.toml");
    fs::write(
        &manifest,
        "[project]\nname = \"demo\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"config/review.inkapolicy\"\n",
    )
    .expect("write the manifest");
    fs::create_dir(dir.path().join("config")).expect("create config/");
    fs::write(
        dir.path().join("config/review.inkapolicy"),
        POLICY_UNFORMATTED,
    )
    .expect("write the policy");

    // Act & Assert: `--check` lists it, and `fmt` lays it out.
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(common::with_native_separators(
            "./config/review.inkapolicy\n",
        ));
    inka().arg("fmt").arg(dir.path()).assert().success();
    let after = fs::read_to_string(dir.path().join("config/review.inkapolicy")).expect("read back");
    assert_eq!(after, POLICY_FORMATTED);
}

#[test]
fn the_policy_a_project_of_format_3_names_in_the_root_is_formatted_once() {
    // Arrange
    let dir = project(&[("done.inka", FORMATTED)]);
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write the manifest");
    fs::write(dir.path().join("project.inkapolicy"), POLICY_UNFORMATTED).expect("write the policy");

    // Act & Assert: listed once.
    inka()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .failure()
        .stdout(common::with_native_separators("./project.inkapolicy\n"));
}

#[test]
fn a_stored_version_of_the_policy_with_crlf_is_reported_by_check_and_repaired_by_fmt() {
    // Arrange: a project of format 3 with a stored version of its policy
    // that a checkout gave CRLF line endings.
    let dir = project(&[(
        "main.inka",
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: a\n}\n\n\
         fiat a {\n    ```\n    a leaf\n    ```\n}\n",
    )]);
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write the manifest");
    let text = "phases { P0, P1 }\ncurrent P0\n";
    fs::write(dir.path().join("project.inkapolicy"), text).expect("write the policy");
    let hash = inka_core::policy::canonical::version_hash(text).to_string();
    let hex = hash.strip_prefix("sha256:").expect("a digest");
    let policies = dir.path().join("records/policies");
    fs::create_dir_all(&policies).expect("create records/policies/");
    let stored = policies.join(format!("{hex}.inkapolicy"));
    fs::write(&stored, text.replace('\n', "\r\n")).expect("write the stored version");

    // Act & Assert: the check says it is the line endings, and what to do.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(format!(
            "{hex}.inkapolicy: the stored version of the policy has CRLF line endings, which \
             git's line-ending conversion writes, and matches its name with LF: nothing of it \
             was edited; run `inka fmt` to give it LF line endings again, and add \
             `records/policies/** -text` to `.gitattributes` in the project directory, so that \
             git does not convert it again"
        )));

    // Act & Assert: `inka fmt` gives the LF back, and the check passes.
    inka().arg("fmt").arg(dir.path()).assert().success();
    assert_eq!(fs::read_to_string(&stored).expect("read back"), text);
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("error").not());
}
