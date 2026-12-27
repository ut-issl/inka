//! Subprocess tests for the check of record lines against the git history,
//! which `inka eval` makes, and of the versions of the policy with them.
//!
//! Each test builds its own git repository in a temporary directory. The
//! repository is made with an identity of its own and with none of the
//! machine's git configuration: no system or user configuration is read, so
//! commit signing, hooks, templates and `core.autocrlf` are what git ships
//! with, and they are switched off by name besides.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Process;

use assert_cmd::Command;
use inka_core::identity::test_issuer;
use inka_core::record::node::{NodeFields, Record};
use serde_json::Value;

use common::with_native_separators;

/// The variables of the environment that point git at a repository or at a
/// configuration: a test must not inherit one, from a hook that runs the
/// tests, say.
const INHERITED: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
];

/// A temporary directory with a git repository in it, `repo`, and what keeps
/// the machine's configuration away from it.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    /// A sandbox whose repository has no commit yet.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let sandbox = Self { dir };
        for name in ["home", "hooks", "template", "no-git", "repo"] {
            fs::create_dir(sandbox.root().join(name)).expect("a directory creates");
        }
        fs::write(sandbox.root().join("gitconfig"), "").expect("the configuration writes");
        let template = format!("--template={}", sandbox.root().join("template").display());
        sandbox.git(&sandbox.repo(), &["init", "--quiet", &template, "."]);
        sandbox
    }

    /// The directory everything is in.
    fn root(&self) -> PathBuf {
        self.dir.path().to_owned()
    }

    fn repo(&self) -> PathBuf {
        self.root().join("repo")
    }

    /// The project, which is not at the top of the repository.
    fn project(&self) -> PathBuf {
        self.repo().join("argued")
    }

    /// The environment every command of a test runs in.
    fn environment(&self) -> Vec<(&'static str, PathBuf)> {
        let root = self.root();
        vec![
            ("HOME", root.join("home")),
            ("XDG_CONFIG_HOME", root.join("home")),
            ("GIT_CONFIG_GLOBAL", root.join("gitconfig")),
            ("GIT_CONFIG_SYSTEM", root.join("gitconfig")),
            ("GIT_CONFIG_NOSYSTEM", PathBuf::from("1")),
            // No repository above the sandbox is found by the git of the
            // tests, wherever the temporary directory of the machine is.
            // inka does not pass it on to the git it runs.
            ("GIT_CEILING_DIRECTORIES", root),
        ]
    }

    /// Runs git in `dir` and returns what it printed. Panics when it fails.
    fn git(&self, dir: &Path, arguments: &[&str]) -> String {
        self.git_converting(dir, "false", arguments)
    }

    /// As [`Sandbox::git`], with git's conversion of line endings switched
    /// on as a machine with `core.autocrlf=true` has it: LF in the
    /// repository, CRLF in the working tree.
    fn git_crlf(&self, dir: &Path, arguments: &[&str]) -> String {
        self.git_converting(dir, "true", arguments)
    }

    fn git_converting(&self, dir: &Path, autocrlf: &str, arguments: &[&str]) -> String {
        let autocrlf = format!("core.autocrlf={autocrlf}");
        let hooks = format!("core.hooksPath={}", self.root().join("hooks").display());
        let mut command = Process::new("git");
        command.current_dir(dir);
        for name in INHERITED {
            command.env_remove(name);
        }
        command
            .envs(self.environment())
            .env("GIT_AUTHOR_NAME", "A Reviewer")
            .env("GIT_AUTHOR_EMAIL", "reviewer@example.invalid")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "A Reviewer")
            .env("GIT_COMMITTER_EMAIL", "reviewer@example.invalid")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .args(["-c", "user.name=A Reviewer"])
            .args(["-c", "user.email=reviewer@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["-c", "tag.gpgsign=false"])
            .args(["-c", &autocrlf])
            .args(["-c", "core.safecrlf=false"])
            .args(["-c", "core.fsmonitor=false"])
            .args(["-c", &hooks])
            .args(arguments);
        let output = command.output().expect("git runs");
        assert!(
            output.status.success(),
            "git {arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git prints UTF-8")
            .trim_end()
            .to_owned()
    }

    /// Commits everything in the working tree of `repo`, and returns the
    /// short id of the commit.
    fn commit_in(&self, repo: &Path, message: &str) -> String {
        self.git(repo, &["add", "--all"]);
        self.git(repo, &["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(repo, &["rev-parse", "--short", "HEAD"])
    }

    fn commit(&self, message: &str) -> String {
        self.commit_in(&self.repo(), message)
    }

    /// A fresh `inka` command, run in `dir`.
    fn inka(&self, dir: &Path) -> Command {
        let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
        command.current_dir(dir);
        command.env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        );
        for name in INHERITED {
            command.env_remove(name);
        }
        command.envs(self.environment());
        command
    }

    /// Records an accept of `id` by `approver` in the project at `project`.
    fn accept(&self, project: &Path, approver: &str, id: &str) {
        self.inka(project)
            .args(["review", "--path", ".", "--as", approver, id, "--accept"])
            .assert()
            .success();
    }

    /// `inka eval` of the project at `project`, with `arguments`.
    fn evaluated_with(&self, project: &Path, arguments: &[&str]) -> Evaluated {
        let output = self
            .inka(project)
            .arg("eval")
            .arg(".")
            .args(arguments)
            .output()
            .expect("inka runs");
        Evaluated {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("the report is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("the findings are UTF-8"),
        }
    }

    fn evaluated(&self) -> Evaluated {
        self.evaluated_with(&self.project(), &[])
    }

    fn records(&self, approver: &str) -> PathBuf {
        self.project().join(format!("records/{approver}.jsonl"))
    }
}

/// What one run of `inka eval` gave.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Evaluated {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Evaluated {
    /// Whether the evaluation ran to its report.
    fn completed(&self) -> bool {
        self.stdout.starts_with("established ")
    }

    /// Asserts that the evaluation stopped on exactly `errors`, each a line
    /// written with `/`, and printed no report.
    fn stopped_on(&self, errors: &[String]) {
        self.stopped_on_with(errors, &[]);
    }

    /// As [`Evaluated::stopped_on`], with `warnings` said after the errors.
    fn stopped_on_with(&self, errors: &[String], warnings: &[&str]) {
        let errors = errors
            .iter()
            .map(|error| format!("error: {}\n", with_native_separators(error)));
        let warnings = warnings
            .iter()
            .map(|warning| format!("warning: {}\n", with_native_separators(warning)));
        let said: String = errors.chain(warnings).collect();
        assert_eq!(self.stderr, said);
        assert_eq!(self.stdout, "");
        assert_eq!(self.code, Some(1));
    }
}

/// Writes a project without a policy at `project`: `root` rests on `leaf` and
/// `other`.
fn write_project(project: &Path) {
    fs::create_dir_all(project.join("argument")).expect("the directories create");
    fs::write(
        project.join("inka.toml"),
        "[project]\nname = \"argued\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::write(
        project.join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        other\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat other {\n    ```\n    taken as given as well\n    ```\n}\n",
    )
    .expect("the argument writes");
}

/// A repository with one commit: the project, with two records of `alice`.
fn committed() -> Sandbox {
    let sandbox = Sandbox::new();
    write_project(&sandbox.project());
    sandbox.accept(&sandbox.project(), "alice", "leaf");
    sandbox.accept(&sandbox.project(), "alice", "other");
    sandbox.commit("the project, with two records");
    sandbox
}

fn lines_of(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .expect("the file reads")
        .lines()
        .map(str::to_owned)
        .collect()
}

fn write_lines(path: &Path, lines: &[String]) {
    let mut content = lines.join("\n");
    if !lines.is_empty() {
        content.push('\n');
    }
    fs::write(path, content).expect("the file writes");
}

/// The files under `records/views` of `project`, sorted.
fn views(project: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(project.join("records/views"))
        .expect("the views are there")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    files.sort();
    files
}

/// The error for a line HEAD has and the working tree does not.
fn of_head(file: &str, line: usize) -> String {
    format!("./records/{file}: line {line} of HEAD is missing from the working tree")
}

/// The error for a line `parent` has and HEAD does not; `places` is where
/// it is missing.
fn of_parent(file: &str, line: usize, parent: &str, places: &str) -> String {
    format!("./records/{file}: line {line} of parent commit {parent} is missing {places}")
}

const FROM_HEAD: &str = "from HEAD";
const FROM_BOTH: &str = "from HEAD and from the working tree";

#[test]
fn deleting_a_committed_line_stops_the_evaluation_and_restoring_it_lets_it_run() {
    // Arrange
    let sandbox = committed();
    let before = sandbox.evaluated();
    assert!(before.completed(), "{before:?}");
    assert_eq!(before.stderr, "");
    let records = sandbox.records("alice");
    let lines = lines_of(&records);

    // Act: the last line is deleted, which nothing in the file shows.
    write_lines(&records, &lines[..1]);

    // Assert: the file and the line are named, and not the line's text.
    sandbox.evaluated().stopped_on(&[of_head("alice.jsonl", 2)]);

    // Act / Assert: the line is put back where it was.
    write_lines(&records, &lines);
    assert_eq!(sandbox.evaluated(), before);
}

#[test]
fn rewriting_a_committed_line_stops_the_evaluation() {
    // Arrange
    let sandbox = committed();
    let records = sandbox.records("alice");
    let mut lines = lines_of(&records);

    // Act: the first line is still a record, of another acceptance.
    assert!(lines[0].contains("\"accept\""), "{}", lines[0]);
    lines[0] = lines[0].replace("fiat:leaf", "fiat:other");
    write_lines(&records, &lines);

    // Assert
    let evaluated = sandbox.evaluated();
    evaluated.stopped_on(&[of_head("alice.jsonl", 1)]);
    assert!(!evaluated.stderr.contains("fiat:"), "{}", evaluated.stderr);
}

#[test]
fn every_missing_line_is_reported_in_the_order_of_files_and_lines() {
    // Arrange: a second approver, committed too.
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "bob", "leaf");
    sandbox.commit("a record of bob");

    // Act
    fs::write(sandbox.records("alice"), "").expect("the file writes");
    fs::write(sandbox.records("bob"), "").expect("the file writes");

    // Assert
    sandbox.evaluated().stopped_on(&[
        of_head("alice.jsonl", 1),
        of_head("alice.jsonl", 2),
        of_head("bob.jsonl", 1),
    ]);
}

#[test]
fn a_deletion_that_was_committed_stops_the_evaluation_until_the_line_is_committed_again() {
    // Arrange
    let sandbox = committed();
    let parent = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    let records = sandbox.records("alice");
    let lines = lines_of(&records);

    // Act / Assert: the deletion is committed; HEAD lacks the line too.
    write_lines(&records, &lines[..1]);
    sandbox.commit("a record removed");
    sandbox
        .evaluated()
        .stopped_on(&[of_parent("alice.jsonl", 2, &parent, FROM_BOTH)]);

    // Act / Assert: back in the working tree, the line is still missing
    // from HEAD.
    write_lines(&records, &lines);
    sandbox
        .evaluated()
        .stopped_on(&[of_parent("alice.jsonl", 2, &parent, FROM_HEAD)]);

    // Act / Assert: committed again, it is a line the parent does not have.
    sandbox.commit("the record put back");
    assert!(sandbox.evaluated().completed());
}

#[test]
fn deleting_a_line_that_is_in_no_commit_does_not_stop_the_evaluation() {
    // Arrange: one more record in alice's file, and a file of bob, neither
    // committed.
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.accept(&sandbox.project(), "bob", "leaf");
    let records = sandbox.records("alice");
    let lines = lines_of(&records);
    assert_eq!(lines.len(), 3);

    // Act
    write_lines(&records, &lines[..2]);
    fs::remove_file(sandbox.records("bob")).expect("the file removes");

    // Assert
    let evaluated = sandbox.evaluated();
    assert!(evaluated.completed(), "{evaluated:?}");
    assert_eq!(evaluated.stderr, "");
}

#[test]
fn a_line_added_between_committed_lines_does_not_stop_the_evaluation() {
    // Arrange
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "alice", "root");
    let records = sandbox.records("alice");
    let lines = lines_of(&records);

    // Act: the new line stands between the two committed ones.
    write_lines(
        &records,
        &[lines[0].clone(), lines[2].clone(), lines[1].clone()],
    );

    // Assert
    let evaluated = sandbox.evaluated();
    assert!(evaluated.completed(), "{evaluated:?}");
    assert_eq!(evaluated.stderr, "");
}

#[test]
fn a_record_file_that_is_gone_or_renamed_has_every_line_missing() {
    // Arrange
    let sandbox = committed();

    // Act: the file is given another name.
    fs::rename(sandbox.records("alice"), sandbox.records("alicia")).expect("the file renames");

    // Assert
    sandbox
        .evaluated()
        .stopped_on(&[of_head("alice.jsonl", 1), of_head("alice.jsonl", 2)]);

    // Act / Assert: so it is when the whole directory is gone.
    fs::remove_dir_all(sandbox.project().join("records")).expect("the directory removes");
    let evaluated = sandbox.evaluated();
    assert_eq!(evaluated.code, Some(1));
    assert!(
        evaluated.stderr.starts_with(&format!(
            "error: {}\n",
            with_native_separators(&of_head("alice.jsonl", 1))
        )),
        "{}",
        evaluated.stderr
    );
}

#[test]
fn a_stored_view_that_is_changed_or_removed_stops_the_evaluation() {
    // Arrange
    let sandbox = committed();
    let views = views(&sandbox.project());
    assert_eq!(views.len(), 2);
    let name = |view: &Path| {
        view.file_name()
            .expect("a view has a name")
            .to_string_lossy()
            .into_owned()
    };
    let content = fs::read(&views[0]).expect("the view reads");

    // Act: one byte more in the first, and the second removed.
    fs::write(&views[0], [content.as_slice(), b"\n"].concat()).expect("the view writes");
    fs::remove_file(&views[1]).expect("the view removes");

    // Assert: each is named by its path and the commit that has it.
    sandbox.evaluated().stopped_on(&[
        format!(
            "./records/views/{}: the stored view of HEAD is removed or changed in the working tree",
            name(&views[0])
        ),
        format!(
            "./records/views/{}: the stored view of HEAD is removed or changed in the working tree",
            name(&views[1])
        ),
    ]);

    // Act / Assert: the removal committed, the view is missing in HEAD too;
    // the bytes put back, the first view is as it was.
    fs::write(&views[0], &content).expect("the view writes");
    let parent = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    sandbox.commit("a view removed");
    sandbox.evaluated().stopped_on(&[format!(
        "./records/views/{}: the stored view of parent commit {parent} is removed or changed in \
         HEAD and in the working tree",
        name(&views[1])
    )]);
}

#[test]
fn every_parent_of_a_merge_is_compared() {
    // Arrange: two branches, each with a record of its own in alice's file.
    let sandbox = committed();
    let repo = sandbox.repo();
    let records = sandbox.records("alice");
    let base = lines_of(&records);
    sandbox.git(&repo, &["branch", "side"]);
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("a record on the first branch");
    let ours = lines_of(&records);
    sandbox.git(&repo, &["checkout", "--quiet", "side"]);
    sandbox
        .inka(&sandbox.project())
        .args(["review", "--path", ".", "--as", "alice", "root"])
        .args(["--hold", "--comment", "not yet"])
        .assert()
        .success();
    let side = sandbox.commit("a record on the second branch");
    let theirs = lines_of(&records);
    assert_eq!(theirs[..2], base[..]);
    assert_ne!(theirs[2], ours[2]);
    sandbox.git(&repo, &["checkout", "--quiet", "-"]);

    // Act: a merge that keeps the first branch's file and so drops the
    // record of the second.
    sandbox.git(
        &repo,
        &[
            "merge",
            "--quiet",
            "--strategy=ours",
            "-m",
            "merged",
            "side",
        ],
    );

    // Assert: the line is missing against the second parent.
    sandbox
        .evaluated()
        .stopped_on(&[of_parent("alice.jsonl", 3, &side, FROM_BOTH)]);

    // Act: the merge is made again with the lines of both.
    sandbox.git(&repo, &["reset", "--quiet", "--hard", "HEAD^"]);
    sandbox.git(
        &repo,
        &["merge", "--quiet", "--strategy=ours", "--no-commit", "side"],
    );
    write_lines(
        &records,
        &[
            ours[0].clone(),
            ours[1].clone(),
            ours[2].clone(),
            theirs[2].clone(),
        ],
    );
    sandbox.commit("merged, with the records of both");
    assert_eq!(
        sandbox
            .git(&repo, &["rev-list", "--parents", "-n", "1", "HEAD"])
            .split(' ')
            .count(),
        3,
        "the commit is a merge"
    );

    // Assert
    let evaluated = sandbox.evaluated();
    assert!(evaluated.completed(), "{evaluated:?}");
    assert_eq!(evaluated.stderr, "");
}

#[test]
fn a_repository_without_commits_has_nothing_to_compare_and_one_with_a_single_commit_is_checked() {
    // Arrange: a repository with no commit, and records in the working tree.
    let sandbox = Sandbox::new();
    write_project(&sandbox.project());
    sandbox.accept(&sandbox.project(), "alice", "leaf");

    // Act / Assert: the check is made, and holds.
    let unborn = sandbox.evaluated_with(&sandbox.project(), &["--json"]);
    assert_eq!(unborn.stderr, "");
    assert_eq!(history_check(&unborn), Value::from("made"));

    // Act / Assert: so it does on the first commit, which has no parent.
    sandbox.commit("the first commit");
    let first = sandbox.evaluated_with(&sandbox.project(), &["--json"]);
    assert_eq!(first.stderr, "");
    assert_eq!(history_check(&first), Value::from("made"));

    // Act / Assert: a line that commit has must be in the working tree.
    fs::write(sandbox.records("alice"), "").expect("the file writes");
    sandbox.evaluated().stopped_on(&[of_head("alice.jsonl", 1)]);
}

/// The `history_check` of a JSON report; `Null` when it has none.
fn history_check(evaluated: &Evaluated) -> Value {
    let report: Value = serde_json::from_str(&evaluated.stdout).expect("the report is JSON");
    report["history_check"].clone()
}

const NOT_CHECKED: &str = "warning: the records were not checked against the history";

#[test]
fn outside_a_repository_the_check_is_reported_as_not_made_and_the_evaluation_completes() {
    // Arrange: the same project in a repository and outside one.
    let sandbox = committed();
    let inside = sandbox.evaluated();
    let outside = sandbox.root().join("plain");
    write_project(&outside);
    fs::create_dir(outside.join("records")).expect("the directory creates");
    fs::copy(
        sandbox.records("alice"),
        outside.join("records/alice.jsonl"),
    )
    .expect("copies");

    // Act
    let evaluated = sandbox.evaluated_with(&outside, &[]);

    // Assert: one warning with the reason; the report and the exit code are
    // those of the checked project.
    assert_eq!(
        evaluated.stderr,
        format!("{NOT_CHECKED}: the project is not in a git repository\n")
    );
    assert_eq!(evaluated.stdout, inside.stdout);
    assert_eq!(evaluated.code, inside.code);
    assert_eq!(
        history_check(&sandbox.evaluated_with(&outside, &["--json"])),
        Value::from("not made")
    );
}

#[test]
fn in_a_shallow_clone_the_check_is_not_made_only_when_a_parent_cannot_be_read() {
    // Arrange: two commits, the second with one more record.
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");
    let full = sandbox.evaluated();
    let clone = |depth: &str, name: &str| {
        let template = format!("--template={}", sandbox.root().join("template").display());
        sandbox.git(
            &sandbox.root(),
            &[
                "clone",
                "--quiet",
                "--no-local",
                &template,
                "--depth",
                depth,
                "repo",
                name,
            ],
        );
        sandbox.root().join(name).join("argued")
    };

    // Act: the clone ends at HEAD, whose parent it names and does not have.
    let shallow = clone("1", "shallow");
    let evaluated = sandbox.evaluated_with(&shallow, &[]);

    // Assert
    assert_eq!(
        evaluated.stderr,
        format!("{NOT_CHECKED}: a parent commit of HEAD cannot be read\n")
    );
    assert_eq!(evaluated.stdout, full.stdout);
    assert_eq!(evaluated.code, full.code);
    assert_eq!(
        history_check(&sandbox.evaluated_with(&shallow, &["--json"])),
        Value::from("not made")
    );

    // Act / Assert: a shallow clone that has the parent is checked.
    let deeper = clone("2", "deeper");
    assert_eq!(sandbox.evaluated_with(&deeper, &[]), full);
    let records = deeper.join("records/alice.jsonl");
    let lines = lines_of(&records);
    write_lines(&records, &[lines[0].clone(), lines[2].clone()]);
    let evaluated = sandbox.evaluated_with(&deeper, &[]);
    assert_eq!(evaluated.code, Some(1));
    assert!(
        evaluated.stderr.contains("line 2 of HEAD is missing"),
        "{}",
        evaluated.stderr
    );
}

#[test]
fn without_git_the_check_is_reported_as_not_made_and_the_evaluation_completes() {
    // Arrange
    let sandbox = committed();
    let with_git = sandbox.evaluated();

    // Act: no `git` is on the path.
    let output = sandbox
        .inka(&sandbox.project())
        .env("PATH", sandbox.root().join("no-git"))
        .args(["eval", "."])
        .output()
        .expect("inka runs");

    // Assert
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("{NOT_CHECKED}: `git` cannot be run\n")
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), with_git.stdout);
    assert_eq!(output.status.code(), with_git.code);
}

#[test]
fn the_same_commit_evaluates_the_same_twice_and_in_a_separate_clone() {
    // Arrange: a history of two commits, the working tree as committed.
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");

    for arguments in [&[][..], &["--json"][..]] {
        // Act: twice in one working tree, and once in a clone of it.
        let first = sandbox.evaluated_with(&sandbox.project(), arguments);
        let second = sandbox.evaluated_with(&sandbox.project(), arguments);
        let name = format!("clone{}", arguments.len());
        let template = format!("--template={}", sandbox.root().join("template").display());
        sandbox.git(
            &sandbox.root(),
            &["clone", "--quiet", "--no-local", &template, "repo", &name],
        );
        let third = sandbox.evaluated_with(&sandbox.root().join(&name).join("argued"), arguments);

        // Assert: the same bytes on both streams, and the same exit code.
        assert_ne!(first.stdout, "");
        assert_eq!(first.stderr, "");
        assert_eq!(second, first);
        assert_eq!(third, first);
    }
}

#[test]
fn the_json_report_says_that_the_check_was_made() {
    // Arrange
    let sandbox = committed();

    // Act
    let evaluated = sandbox.evaluated_with(&sandbox.project(), &["--json"]);

    // Assert: after the counts.
    assert_eq!(history_check(&evaluated), Value::from("made"));
    assert!(
        evaluated.stdout.starts_with(
            "{\n  \"established\": 2,\n  \"total\": 3,\n  \"history_check\": \"made\",\n"
        ),
        "{}",
        evaluated.stdout
    );
}

#[test]
fn a_project_at_the_top_of_its_repository_is_checked() {
    // Arrange
    let sandbox = Sandbox::new();
    let project = sandbox.repo();
    write_project(&project);
    sandbox.accept(&project, "alice", "leaf");
    sandbox.commit("the project");

    // Act
    fs::write(project.join("records/alice.jsonl"), "").expect("the file writes");

    // Assert
    sandbox
        .evaluated_with(&project, &[])
        .stopped_on(&[of_head("alice.jsonl", 1)]);
}

#[test]
fn a_staged_deletion_is_not_looked_at_when_the_working_tree_has_the_line() {
    // Arrange: the deletion of a committed line is staged, and the line is
    // back in the working tree, which the index does not know.
    let sandbox = committed();
    let before = sandbox.evaluated();
    let records = sandbox.records("alice");
    let lines = lines_of(&records);
    write_lines(&records, &lines[..1]);
    sandbox.git(&sandbox.repo(), &["add", "--all"]);
    write_lines(&records, &lines);
    assert_ne!(
        sandbox.git(&sandbox.repo(), &["diff", "--cached", "--name-only"]),
        ""
    );

    // Act / Assert: the check is made, and nothing is missing.
    assert_eq!(sandbox.evaluated(), before);
    let report = sandbox.evaluated_with(&sandbox.project(), &["--json"]);
    assert_eq!(report.stderr, "");
    assert_eq!(history_check(&report), Value::from("made"));
}

#[test]
fn in_a_clone_that_lacks_the_parent_no_part_of_the_check_is_made() {
    // Arrange: two commits, and a clone that ends at the second.
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git(
        &sandbox.root(),
        &[
            "clone",
            "--quiet",
            "--no-local",
            &template,
            "--depth",
            "1",
            "repo",
            "shallow",
        ],
    );
    let shallow = sandbox.root().join("shallow").join("argued");

    // Act: a line the commit at HEAD has is deleted from the working tree.
    let records = shallow.join("records").join("alice.jsonl");
    let lines = lines_of(&records);
    write_lines(&records, &lines[..2]);

    // Assert: the evaluation gives its report, with the warning, and says
    // that the check was not made: HEAD is not held against the working
    // tree alone.
    let evaluated = sandbox.evaluated_with(&shallow, &[]);
    assert!(evaluated.completed(), "{evaluated:?}");
    assert_eq!(
        evaluated.stderr,
        format!("{NOT_CHECKED}: a parent commit of HEAD cannot be read\n")
    );
    assert_eq!(
        history_check(&sandbox.evaluated_with(&shallow, &["--json"])),
        Value::from("not made")
    );
}

#[test]
fn the_variables_that_point_git_at_another_repository_do_not_move_the_check() {
    // Arrange: another repository, without a commit, which the environment
    // names.
    let sandbox = committed();
    let other = sandbox.root().join("other");
    fs::create_dir(&other).expect("the directory creates");
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git(&other, &["init", "--quiet", &template, "."]);
    let evaluated = || {
        let output = sandbox
            .inka(&sandbox.project())
            .env("GIT_DIR", other.join(".git"))
            .env("GIT_WORK_TREE", &other)
            .env("GIT_INDEX_FILE", other.join(".git").join("index"))
            .env("GIT_OBJECT_DIRECTORY", other.join(".git").join("objects"))
            .env("GIT_COMMON_DIR", other.join(".git"))
            .env("GIT_NAMESPACE", "elsewhere")
            .env("GIT_PREFIX", "elsewhere/")
            // The top of the project's repository as the ceiling of the
            // search, which hides it from a project below it; and ways to
            // read a path that git refuses beside the literal one.
            .env("GIT_CEILING_DIRECTORIES", sandbox.repo())
            .env("GIT_GLOB_PATHSPECS", "1")
            .env("GIT_ICASE_PATHSPECS", "1")
            .args(["eval", ".", "--json"])
            .output()
            .expect("inka runs");
        Evaluated {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("the report is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("the findings are UTF-8"),
        }
    };

    // Act / Assert: the history is the project's, as without them.
    let clean = evaluated();
    assert_eq!(
        clean,
        sandbox.evaluated_with(&sandbox.project(), &["--json"])
    );
    assert_eq!(history_check(&clean), Value::from("made"));

    // Act / Assert: and a committed line that is deleted is missed.
    let records = sandbox.records("alice");
    let lines = lines_of(&records);
    write_lines(&records, &lines[..1]);
    evaluated().stopped_on(&[of_head("alice.jsonl", 2)]);
}

#[test]
fn a_head_whose_commit_cannot_be_read_is_not_a_branch_without_commits() {
    // Arrange: the commit HEAD names is taken out of the repository.
    let sandbox = committed();
    let before = sandbox.evaluated();
    let head = sandbox.git(&sandbox.repo(), &["rev-parse", "HEAD"]);
    let object = sandbox
        .repo()
        .join(".git")
        .join("objects")
        .join(&head[..2])
        .join(&head[2..]);
    // git keeps its objects read-only, which stops a removal on Windows.
    let mut permissions = fs::metadata(&object)
        .expect("the object is there")
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&object, permissions).expect("the permissions set");
    fs::remove_file(&object).expect("the object removes");

    // Act
    let evaluated = sandbox.evaluated();

    // Assert: the check is not made, which is said, and the evaluation
    // goes on.
    assert_eq!(
        evaluated.stderr,
        format!("{NOT_CHECKED}: the commit at HEAD cannot be read\n")
    );
    assert_eq!(evaluated.stdout, before.stdout);
    assert_eq!(
        history_check(&sandbox.evaluated_with(&sandbox.project(), &["--json"])),
        Value::from("not made")
    );
}

#[test]
fn a_manifest_that_is_not_in_the_repository_does_not_keep_a_dropped_line_from_being_an_error() {
    // Arrange: a commit drops a record line of its parent and changes the
    // manifest; then the manifest of the parent is taken out of the
    // repository, as an object a partial clone lacks is. Everything the
    // commits hold under `records/` is still there.
    let sandbox = committed();
    let parent = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    let manifest = sandbox.git(&sandbox.repo(), &["rev-parse", "HEAD:argued/inka.toml"]);
    let records = sandbox.records("alice");
    let lines = lines_of(&records);
    write_lines(&records, &lines[..1]);
    let path = sandbox.project().join("inka.toml");
    let text = fs::read_to_string(&path).expect("the manifest reads");
    fs::write(&path, text.replace("files = []", "files  = []")).expect("the manifest writes");
    sandbox.commit("a line is dropped");
    let object = sandbox
        .repo()
        .join(".git")
        .join("objects")
        .join(&manifest[..2])
        .join(&manifest[2..]);
    // git keeps its objects read-only, which stops a removal on Windows.
    let mut permissions = fs::metadata(&object)
        .expect("the object is there")
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&object, permissions).expect("the permissions set");
    fs::remove_file(&object).expect("the object removes");

    // Act
    let evaluated = sandbox.evaluated();

    // Assert: the line is an error, as it is when the manifest reads, and
    // the versions of the policy alone are said not to be checked.
    assert_eq!(
        evaluated.stderr,
        with_native_separators(&format!(
            "error: {}\n\
             warning: ./inka.toml: the manifests of HEAD and of its parents, or the policy files \
             they name, could not be read from the history (a parent commit of HEAD cannot be \
             read), so the versions of the policy of HEAD were not checked against the history\n",
            of_parent("alice.jsonl", 2, &parent, FROM_BOTH)
        ))
    );
    assert_eq!(evaluated.stdout, "");
    assert_eq!(evaluated.code, Some(1));
}

#[cfg(unix)]
#[test]
fn a_records_directory_that_is_a_link_into_another_repository_is_checked_in_the_projects() {
    // Arrange: another repository, without a commit, with a directory for
    // records of its own.
    let sandbox = committed();
    let other = sandbox.root().join("other");
    fs::create_dir_all(other.join("records")).expect("the directories create");
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git(&other, &["init", "--quiet", &template, "."]);

    // Act: the project's `records/` is replaced by a link to it.
    let records = sandbox.project().join("records");
    fs::remove_dir_all(&records).expect("the directory removes");
    std::os::unix::fs::symlink(other.join("records"), &records).expect("the link creates");

    // Assert: the history is the project's, and what it holds is missing.
    let evaluated = sandbox.evaluated();
    assert_eq!(evaluated.code, Some(1));
    assert_eq!(evaluated.stdout, "");
    assert!(
        evaluated.stderr.starts_with(&format!(
            "error: {}\nerror: {}\n",
            of_head("alice.jsonl", 1),
            of_head("alice.jsonl", 2)
        )),
        "{}",
        evaluated.stderr
    );
}

// A name that is not UTF-8 is one a file system of Linux takes; those of
// macOS and Windows do not.
#[cfg(target_os = "linux")]
#[test]
fn a_project_under_a_directory_whose_name_is_not_utf8_is_checked() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;

    // Arrange
    let sandbox = Sandbox::new();
    let project = sandbox
        .repo()
        .join(OsString::from_vec(b"argu\xffed".to_vec()));
    write_project(&project);
    sandbox.accept(&project, "alice", "leaf");
    sandbox.commit("the project");
    assert_eq!(
        history_check(&sandbox.evaluated_with(&project, &["--json"])),
        Value::from("made")
    );

    // Act
    fs::write(project.join("records").join("alice.jsonl"), "").expect("the file writes");

    // Assert
    sandbox
        .evaluated_with(&project, &[])
        .stopped_on(&[of_head("alice.jsonl", 1)]);
}

/// What `inka eval .` says besides, of a commit whose records it cannot
/// read for a link: the records on parts of the policy are read from them,
/// whether the project has a policy or not.
const RECORDS_OF_HEAD_UNREAD: &str = "./records: the records of HEAD cannot be read, so the \
                                      versions of the policy they name were not checked against \
                                      the history";

/// What `inka eval .` says once after the errors when every one of them is
/// of line endings.
const LINE_ENDINGS_HELP: &str = "\
help: nothing is missing from these files. They have CRLF line endings in the working tree where HEAD has LF, which git's line-ending conversion writes.
  Run `inka fmt .` to give the record files LF line endings again, in place. Do not stage or commit a record before that, and do not delete `records/`.
  So that git does not convert them again, add these three lines to `.gitattributes` in the project directory:
      records/*.jsonl -text
      records/views/** -text
      records/policies/** -text
";

/// What it says instead when something else is reported too.
const LINE_ENDINGS_AND_MORE_HELP: &str = "\
help: some of these files have CRLF line endings in the working tree where HEAD has LF, which git's line-ending conversion writes, and something else is reported as well.
  Put back what is missing or changed first. Do not stage or commit a record until `inka eval` reports line endings alone.
";

const CRLF: &str = "the working tree has CRLF line endings where HEAD has LF: git's line-ending \
                    conversion wrote the file so, and a record is compared byte for byte";

/// The `.gitattributes` `inka init` writes into a new project.
fn attributes_of_a_new_project(sandbox: &Sandbox) -> String {
    sandbox
        .inka(&sandbox.root())
        .args(["init", "fresh"])
        .assert()
        .success();
    let fresh = sandbox.root().join("fresh");
    let attributes = fs::read_to_string(fresh.join(".gitattributes")).expect("the file is there");
    fs::remove_dir_all(fresh).expect("the directory removes");
    attributes
}

/// A clone of the sandbox's repository made as on a machine that converts
/// line endings; returns the project in it.
fn clone_converting(sandbox: &Sandbox, name: &str) -> PathBuf {
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git_crlf(
        &sandbox.root(),
        &["clone", "--quiet", "--no-local", &template, "repo", name],
    );
    sandbox.root().join(name).join("argued")
}

#[test]
fn the_attributes_of_a_new_project_keep_the_records_from_conversion_wherever_the_project_is() {
    for at_the_top in [false, true] {
        // Arrange: a project with the attributes `inka init` writes, below
        // the top of its repository and at it.
        let sandbox = Sandbox::new();
        let project = if at_the_top {
            sandbox.repo()
        } else {
            sandbox.project()
        };
        write_project(&project);
        fs::write(
            project.join(".gitattributes"),
            attributes_of_a_new_project(&sandbox),
        )
        .expect("the attributes write");
        sandbox.accept(&project, "alice", "leaf");
        sandbox.commit("the project");
        let view = views(&project).remove(0);
        let view = view
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();

        // Act: what git says of a record file and of a stored view.
        let attributes = sandbox.git(
            &project,
            &[
                "check-attr",
                "text",
                "--",
                "records/alice.jsonl",
                &format!("records/views/{view}"),
                "inka.toml",
            ],
        );

        // Assert: no conversion for the two, and nothing said of the rest.
        assert_eq!(
            attributes.lines().collect::<Vec<_>>(),
            [
                "records/alice.jsonl: text: unset".to_owned(),
                format!("records/views/{view}: text: unset"),
                "inka.toml: text: unspecified".to_owned(),
            ]
        );
    }
}

#[test]
fn a_converting_clone_of_a_project_with_the_attributes_evaluates() {
    // Arrange
    let sandbox = Sandbox::new();
    write_project(&sandbox.project());
    fs::write(
        sandbox.project().join(".gitattributes"),
        attributes_of_a_new_project(&sandbox),
    )
    .expect("the attributes write");
    sandbox.accept(&sandbox.project(), "alice", "leaf");
    sandbox.accept(&sandbox.project(), "alice", "other");
    sandbox.commit("the project");
    let original = sandbox.evaluated();

    // Act
    let clone = clone_converting(&sandbox, "converted");

    // Assert: the conversion is on, and the records are as committed.
    let manifest = fs::read(clone.join("inka.toml")).expect("the manifest reads");
    assert!(
        manifest.windows(2).any(|pair| pair == b"\r\n"),
        "the clone converts"
    );
    for file in views(&clone)
        .into_iter()
        .chain([clone.join("records").join("alice.jsonl")])
    {
        let content = fs::read(&file).expect("the file reads");
        assert!(!content.contains(&b'\r'), "{}", file.display());
    }
    assert_eq!(sandbox.evaluated_with(&clone, &[]), original);
}

/// The errors of line endings for the record file of `alice` and for each
/// of `views`, as `inka eval` prints them.
fn errors_of_line_endings(views: &[String]) -> String {
    let mut errors = vec![format!("./records/alice.jsonl: {CRLF}")];
    errors.extend(
        views
            .iter()
            .map(|view| format!("./records/views/{view}: {CRLF}")),
    );
    let errors: Vec<String> = errors
        .iter()
        .map(|error| format!("error: {}\n", with_native_separators(error)))
        .collect();
    errors.concat()
}

/// The names of the stored views of `project`, sorted.
fn names_of_views(project: &Path) -> Vec<String> {
    views(project)
        .iter()
        .map(|view| {
            view.file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// Every file under `dir`, with its bytes.
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).expect("the directory lists") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            let content = fs::read(&path).expect("the file reads");
            files.push((path, content));
        }
    }
    files.sort();
    files
}

/// `content` without the carriage return before each line feed.
fn without_crlf(content: &[u8]) -> Vec<u8> {
    let mut with_lf = Vec::with_capacity(content.len());
    for (index, &byte) in content.iter().enumerate() {
        if byte != b'\r' || content.get(index + 1) != Some(&b'\n') {
            with_lf.push(byte);
        }
    }
    with_lf
}

#[test]
fn a_converting_clone_without_the_attributes_stops_with_one_error_a_file_and_what_is_safe() {
    // The conversion git is set to when the records are committed at the
    // end: with the attributes in place it changes nothing.
    for at_the_commit in ["true", "input", "false"] {
        // Arrange: a project without the attributes, cloned with the
        // conversion on. In the clone, and not committed: one more record
        // of alice, a record file git does not track, and one it ignores.
        let sandbox = committed();
        let committed_views = names_of_views(&sandbox.project());
        let committed_lines = lines_of(&sandbox.records("alice"));
        let clone = clone_converting(&sandbox, "converted");
        let records = clone.join("records").join("alice.jsonl");
        let converted = fs::read(&records).expect("the records read");
        assert!(
            converted.windows(2).any(|pair| pair == b"\r\n"),
            "the clone converts"
        );
        sandbox.accept(&clone, "alice", "root");
        sandbox.accept(&clone, "carol", "leaf");
        fs::write(clone.join(".gitignore"), "records/dave.jsonl\n").expect("the rule writes");
        sandbox.accept(&clone, "dave", "leaf");
        let appended = lines_of(&records).remove(2);
        // The two that git does not convert have CRLF too, as an editor
        // that converts writes them.
        for name in ["carol.jsonl", "dave.jsonl"] {
            let path = clone.join("records").join(name);
            let content = fs::read_to_string(&path).expect("the file reads");
            fs::write(&path, content.replace('\n', "\r\n")).expect("the file writes");
        }
        let before = files_under(&clone.join("records"));
        let head = sandbox.git(&clone, &["rev-parse", "HEAD"]);

        // Act
        let evaluated = sandbox.evaluated_with(&clone, &[]);

        // Assert: one error for each file git converted, no line, and
        // after them what is wrong and what is safe, once.
        assert_eq!(
            evaluated.stderr,
            format!(
                "{}{LINE_ENDINGS_HELP}",
                errors_of_line_endings(&committed_views)
            )
        );
        assert_eq!(evaluated.stdout, "");
        assert_eq!(evaluated.code, Some(1));

        // Act / Assert: `inka fmt --check` names every record file with
        // CRLF, after the argument file git converted as well, and writes
        // nothing.
        let mut with_crlf: Vec<String> = vec!["./argument/arg.inka".to_owned()];
        with_crlf.extend(
            ["alice.jsonl", "carol.jsonl", "dave.jsonl"]
                .iter()
                .map(|name| format!("./records/{name}")),
        );
        with_crlf.extend(
            committed_views
                .iter()
                .map(|view| format!("./records/views/{view}")),
        );
        let listed: String = with_crlf
            .iter()
            .map(|path| with_native_separators(path) + "\n")
            .collect();
        sandbox
            .inka(&clone)
            .args(["fmt", "--check", "."])
            .assert()
            .failure()
            .stdout(listed)
            .stderr("");
        assert_eq!(files_under(&clone.join("records")), before);

        // Act: what it says, and no more: `inka fmt` of the project, as
        // the help names it. Nothing is staged, committed, deleted or
        // checked out.
        sandbox
            .inka(&clone)
            .args(["fmt", "."])
            .assert()
            .success()
            .stdout("")
            .stderr("");

        // Assert: the evaluation runs, and nothing is lost: every file under
        // `records/` — the record of alice that was not committed, the file
        // git does not track and the one it ignores among them — is as it
        // was but for the carriage return before each line feed, and no
        // commit was made.
        let evaluated = sandbox.evaluated_with(&clone, &[]);
        assert!(evaluated.completed(), "{evaluated:?}");
        assert_eq!(evaluated.stderr, "");
        let with_lf: Vec<(PathBuf, Vec<u8>)> = before
            .iter()
            .map(|(path, content)| (path.clone(), without_crlf(content)))
            .collect();
        assert_eq!(files_under(&clone.join("records")), with_lf);
        let mut expected = committed_lines.clone();
        expected.push(appended.clone());
        assert_eq!(lines_of(&records), expected);
        assert_eq!(sandbox.git(&clone, &["rev-parse", "HEAD"]), head);
        sandbox
            .inka(&clone)
            .args(["fmt", "--check", "."])
            .assert()
            .success()
            .stdout("")
            .stderr("");

        // Act: the three lines are put in `.gitattributes`, as the help
        // says, and now the records are committed, whatever git is set to.
        fs::write(
            clone.join(".gitattributes"),
            "records/*.jsonl -text\nrecords/views/** -text\nrecords/policies/** -text\n",
        )
        .expect("the attributes write");
        sandbox.git_converting(&clone, at_the_commit, &["add", "--all"]);
        sandbox.git_converting(
            &clone,
            at_the_commit,
            &["commit", "--quiet", "-m", "the records of today"],
        );

        // Assert: the commit has the lines that were committed before,
        // byte for byte, and the new one after them; no carriage return.
        let stored = sandbox.git(
            &clone,
            &["cat-file", "blob", "HEAD:argued/records/alice.jsonl"],
        );
        assert!(!stored.contains('\r'), "{at_the_commit}");
        assert_eq!(
            stored.lines().collect::<Vec<_>>(),
            expected.iter().map(String::as_str).collect::<Vec<_>>(),
            "{at_the_commit}"
        );
        let evaluated = sandbox.evaluated_with(&clone, &[]);
        assert!(evaluated.completed(), "{at_the_commit}: {evaluated:?}");
        assert_eq!(evaluated.stderr, "", "{at_the_commit}");
    }
}

/// Gives the file at `path` a carriage return before each line feed.
fn to_crlf(path: &Path) {
    let content = fs::read_to_string(path).expect("the file reads");
    fs::write(path, content.replace('\n', "\r\n")).expect("the file writes");
}

#[test]
fn fmt_leaves_a_file_committed_with_crlf_as_it_is_and_gives_the_others_lf() {
    // Arrange: the records of bob and the stored view committed with CRLF,
    // as they are, with the conversion off and `-text`; the records of
    // alice committed with LF, and with CRLF in the working tree alone.
    let sandbox = Sandbox::new();
    let project = sandbox.project();
    write_project(&project);
    sandbox.accept(&project, "alice", "leaf");
    sandbox.accept(&project, "bob", "leaf");
    sandbox.accept(&project, "bob", "other");
    fs::write(
        project.join(".gitattributes"),
        "records/*.jsonl -text\nrecords/views/** -text\n",
    )
    .expect("the attributes write");
    let view = views(&project).remove(0);
    to_crlf(&sandbox.records("bob"));
    to_crlf(&view);
    sandbox.commit("the records, of bob with CRLF");
    let stored = sandbox.git(
        &project,
        &["cat-file", "blob", "HEAD:argued/records/bob.jsonl"],
    );
    assert!(stored.contains("\r\n"), "the commit has CRLF");
    to_crlf(&sandbox.records("alice"));
    let before = files_under(&project.join("records"));
    let head = sandbox.git(&project, &["rev-parse", "HEAD"]);
    let name = |path: &Path| {
        let below = path.strip_prefix(&project).expect("in the project");
        let below = below.to_string_lossy().replace('\\', "/");
        with_native_separators(&format!("./{below}\n"))
    };

    // Act / Assert: `--check` lists the records of alice alone.
    sandbox
        .inka(&project)
        .args(["fmt", "--check", "."])
        .assert()
        .failure()
        .stdout(name(&sandbox.records("alice")))
        .stderr("");

    // Act
    sandbox
        .inka(&project)
        .args(["fmt", "."])
        .assert()
        .success()
        .stdout("")
        .stderr("");

    // Assert: the records of alice have LF, the files committed with CRLF
    // are as they were, nothing was committed, and the evaluation runs.
    let expected: Vec<(PathBuf, Vec<u8>)> = before
        .iter()
        .map(|(path, content)| {
            if *path == sandbox.records("alice") {
                (path.clone(), without_crlf(content))
            } else {
                (path.clone(), content.clone())
            }
        })
        .collect();
    assert_eq!(files_under(&project.join("records")), expected);
    assert_eq!(sandbox.git(&project, &["rev-parse", "HEAD"]), head);
    let evaluated = sandbox.evaluated();
    assert!(evaluated.completed(), "{evaluated:?}");
    assert_eq!(evaluated.stderr, "");

    // Act / Assert: outside a repository every file with CRLF is listed.
    let outside = sandbox.root().join("outside");
    fs::create_dir_all(outside.join("argument")).expect("the directories create");
    for (path, content) in files_under(&project) {
        let below = path.strip_prefix(&project).expect("in the project");
        if below.starts_with(".gitattributes") {
            continue;
        }
        let copy = outside.join(below);
        fs::create_dir_all(copy.parent().expect("a parent")).expect("the directories create");
        fs::write(copy, content).expect("the copy writes");
    }
    to_crlf(&outside.join("records").join("alice.jsonl"));
    let listed = [
        name(&sandbox.records("alice")),
        name(&sandbox.records("bob")),
        name(&view),
    ];
    sandbox
        .inka(&outside)
        .args(["fmt", "--check", "."])
        .assert()
        .failure()
        .stdout(listed.concat())
        .stderr("");
}

#[test]
fn when_a_line_is_missing_too_nothing_is_said_of_staging_before_it_is_put_back() {
    // Arrange: a clone made with the conversion on, where the second of the
    // two committed records of alice is deleted.
    let sandbox = committed();
    let committed_views = names_of_views(&sandbox.project());
    let clone = clone_converting(&sandbox, "converted");
    let records = clone.join("records").join("alice.jsonl");
    let content = fs::read_to_string(&records).expect("the records read");
    let first: Vec<&str> = content.split_inclusive('\n').take(1).collect();
    assert!(first[0].ends_with("\r\n"), "the clone converts");
    fs::write(&records, first[0]).expect("the records write");

    // Act
    let evaluated = sandbox.evaluated_with(&clone, &[]);

    // Assert: the line that is missing is named, before the line endings
    // of its file; and the help is the one that asks for it back.
    let missing = format!(
        "error: {}\n",
        with_native_separators(&of_head("alice.jsonl", 2))
    );
    assert_eq!(
        evaluated.stderr,
        format!(
            "{missing}{}{LINE_ENDINGS_AND_MORE_HELP}",
            errors_of_line_endings(&committed_views)
        )
    );
    assert!(!evaluated.stderr.contains(".gitattributes"));
    assert_eq!(evaluated.stdout, "");
    assert_eq!(evaluated.code, Some(1));
}

/// Commits, in the sandbox's repository, a symbolic link at `path` from the
/// top, by building the entry: no link is made in the file system, so this
/// runs where there are none.
fn commit_a_link_at(sandbox: &Sandbox, path: &str) -> String {
    let repo = sandbox.repo();
    let target = sandbox.root().join("target.txt");
    fs::write(&target, "../shared/elsewhere").expect("the target writes");
    let target = target.display().to_string();
    let blob = sandbox.git(&repo, &["hash-object", "-w", "--no-filters", &target]);
    let entry = format!("120000,{blob},{path}");
    sandbox.git(&repo, &["update-index", "--add", "--cacheinfo", &entry]);
    sandbox.git(&repo, &["commit", "--quiet", "-m", "a link"]);
    sandbox.head_id()
}

impl Sandbox {
    fn head_id(&self) -> String {
        self.git(&self.repo(), &["rev-parse", "--short", "HEAD"])
    }
}

const LINKED_FILE: &str = "a record file committed as a symbolic link cannot be checked against \
                           the history; commit the file itself";

#[test]
fn a_record_file_committed_as_a_symbolic_link_stops_the_evaluation() {
    // Arrange: a commit that has a link where a record file goes.
    let sandbox = committed();
    let linking = commit_a_link_at(&sandbox, "argued/records/bob.jsonl");

    // Act / Assert: the path and the commit are named.
    sandbox.evaluated().stopped_on_with(
        &[format!(
            "./records/bob.jsonl: a symbolic link in HEAD: {LINKED_FILE}"
        )],
        &[RECORDS_OF_HEAD_UNREAD],
    );

    // Act / Assert: a commit later, it is the parent that has the link.
    sandbox.git(
        &sandbox.repo(),
        &["rm", "--quiet", "--cached", "argued/records/bob.jsonl"],
    );
    sandbox.git(&sandbox.repo(), &["commit", "--quiet", "-m", "no link"]);
    sandbox.evaluated().stopped_on_with(
        &[format!(
            "./records/bob.jsonl: a symbolic link in parent commit {linking}: {LINKED_FILE}"
        )],
        &[
            "./records: the records of a parent commit of HEAD cannot be read, so the versions \
             of the policy of HEAD were not checked against the history",
        ],
    );

    // Act / Assert: and one more, no commit that is compared has it.
    sandbox.commit("nothing new");
    let evaluated = sandbox.evaluated();
    assert!(evaluated.completed(), "{evaluated:?}");
    assert_eq!(evaluated.stderr, "");
}

#[test]
fn a_records_directory_committed_as_a_symbolic_link_stops_the_evaluation() {
    // Arrange: a project without records, and a commit that has a link
    // where their directory goes.
    let sandbox = Sandbox::new();
    write_project(&sandbox.project());
    sandbox.commit("the project");
    commit_a_link_at(&sandbox, "argued/records");

    // Act / Assert
    sandbox.evaluated().stopped_on_with(
        &[
            "./records: a symbolic link in HEAD: a directory of records committed as a symbolic \
             link cannot be checked against the history; commit the directory itself"
                .to_owned(),
        ],
        &[RECORDS_OF_HEAD_UNREAD],
    );
}

#[cfg(unix)]
#[test]
fn a_record_file_that_is_a_link_in_the_working_tree_alone_is_compared_by_what_it_leads_to() {
    // Arrange: the committed record file is moved, and a link put in its
    // place, which is not committed.
    let sandbox = committed();
    let before = sandbox.evaluated();
    let records = sandbox.records("alice");
    let moved = sandbox.root().join("alice.txt");
    fs::rename(&records, &moved).expect("the file moves");
    std::os::unix::fs::symlink(&moved, &records).expect("the link creates");

    // Act / Assert: the same lines are read through the link.
    assert_eq!(sandbox.evaluated(), before);

    // Act / Assert: and a line deleted behind it is missed.
    let lines = lines_of(&moved);
    write_lines(&moved, &lines[..1]);
    sandbox.evaluated().stopped_on(&[of_head("alice.jsonl", 2)]);

    // Act / Assert: once the link is committed, it is the link that stops
    // the evaluation.
    write_lines(&moved, &lines);
    let parent = sandbox.head_id();
    sandbox.commit("the record file as a link");
    sandbox.evaluated().stopped_on_with(
        &[
            of_parent("alice.jsonl", 1, &parent, FROM_HEAD),
            of_parent("alice.jsonl", 2, &parent, FROM_HEAD),
            format!("./records/alice.jsonl: a symbolic link in HEAD: {LINKED_FILE}"),
        ],
        &[RECORDS_OF_HEAD_UNREAD],
    );
}

/// Takes the object `id` out of the sandbox's repository.
fn remove_object(sandbox: &Sandbox, id: &str) {
    let object = sandbox
        .repo()
        .join(".git")
        .join("objects")
        .join(&id[..2])
        .join(&id[2..]);
    // git keeps its objects read-only, which stops a removal on Windows.
    let mut permissions = fs::metadata(&object)
        .expect("the object is there")
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&object, permissions).expect("the permissions set");
    fs::remove_file(&object).expect("the object removes");
}

#[test]
fn a_file_that_cannot_be_read_is_said_of_the_commit_that_has_it() {
    // Arrange: one commit, whose record file is taken out of the
    // repository.
    let sandbox = committed();
    let of_head = sandbox.git(
        &sandbox.repo(),
        &["rev-parse", "HEAD:argued/records/alice.jsonl"],
    );
    remove_object(&sandbox, &of_head);

    // Act / Assert: there is no parent, and none is named.
    assert_eq!(
        sandbox.evaluated().stderr,
        format!("{NOT_CHECKED}: the commit at HEAD cannot be read\n")
    );

    // Arrange: two commits, and the record file of the first, which the
    // second has with one more line, taken out.
    let sandbox = committed();
    let of_parent = sandbox.git(
        &sandbox.repo(),
        &["rev-parse", "HEAD:argued/records/alice.jsonl"],
    );
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");
    remove_object(&sandbox, &of_parent);

    // Act / Assert
    assert_eq!(
        sandbox.evaluated().stderr,
        format!("{NOT_CHECKED}: a parent commit of HEAD cannot be read\n")
    );
}

#[cfg(unix)]
#[test]
fn a_pipe_in_the_place_of_a_record_file_is_not_opened() {
    // Arrange: the committed record file is replaced by a pipe nobody
    // writes to, which a read would wait on for ever.
    let sandbox = committed();
    let records = sandbox.records("alice");
    fs::remove_file(&records).expect("the file removes");
    let made = Process::new("mkfifo")
        .arg(&records)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());

    // Act / Assert: the evaluation ends, with the lines missing as those of
    // a file that is gone.
    sandbox
        .evaluated()
        .stopped_on(&[of_head("alice.jsonl", 1), of_head("alice.jsonl", 2)]);
}

/// The error for a line `parent` has and `commit`, of a range, does not.
fn removed_by(file: &str, line: usize, parent: &str, commit: &str) -> String {
    format!(
        "./records/{file}: line {line} of parent commit {parent} is missing from commit {commit}"
    )
}

impl Sandbox {
    /// The short id of the commit HEAD names.
    fn head(&self) -> String {
        self.git(&self.repo(), &["rev-parse", "--short", "HEAD"])
    }

    /// Places a hold of `approver` on `id`, with `comment`.
    fn hold(&self, approver: &str, id: &str, comment: &str) {
        self.inka(&self.project())
            .args(["review", "--path", ".", "--as", approver, id])
            .args(["--hold", "--comment", comment])
            .assert()
            .success();
    }

    /// Asserts that `inka eval --since <since>` of the project at `project`
    /// stopped on exactly `error`, a line written with `/`, with no report.
    fn refused_since(&self, project: &Path, since: &str, error: &str) {
        self.evaluated_with(project, &["--since", since])
            .stopped_on(&[error.to_owned()]);
    }
}

#[test]
fn since_passes_on_a_history_with_only_appended_lines() {
    // Arrange: three commits after the first, two of which append a record.
    let sandbox = committed();
    let base = sandbox.head();
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");
    fs::write(sandbox.repo().join("notes.txt"), "nothing of the records\n").expect("writes");
    sandbox.commit("no record");
    sandbox.accept(&sandbox.project(), "bob", "leaf");
    sandbox.commit("a record of bob");
    let plain = sandbox.evaluated();
    assert!(plain.completed(), "{plain:?}");

    // Act / Assert: the range is clean, and the ordinary evaluation follows.
    let project = sandbox.project();
    assert_eq!(sandbox.evaluated_with(&project, &["--since", &base]), plain);
    // A range without a commit is clean too, and a filter goes with it.
    assert_eq!(
        sandbox.evaluated_with(&project, &["--since", "HEAD"]),
        plain
    );
    let filtered = sandbox.evaluated_with(&project, &["--since", &base, "--tag", "none"]);
    assert_eq!(
        filtered,
        sandbox.evaluated_with(&project, &["--tag", "none"])
    );

    // Act / Assert: the JSON says what range was checked, by short ids.
    let report = sandbox.evaluated_with(&project, &["--since", "HEAD~3", "--json"]);
    let report: Value = serde_json::from_str(&report.stdout).expect("the report is JSON");
    assert_eq!(report["history_check"], "made");
    assert_eq!(
        report["history_range"],
        serde_json::json!({ "since": base, "head": sandbox.head() })
    );
    let without = sandbox.evaluated_with(&project, &["--json"]);
    assert!(
        !without.stdout.contains("history_range"),
        "{}",
        without.stdout
    );
}

#[test]
fn since_fails_on_a_line_removed_in_a_middle_commit_and_names_that_commit() {
    // Arrange: a commit that appends, one that removes the first line, and
    // one that appends again.
    let sandbox = committed();
    let base = sandbox.head();
    let records = sandbox.records("alice");
    sandbox.accept(&sandbox.project(), "alice", "root");
    let appended = sandbox.commit("one more record");
    let lines = lines_of(&records);
    write_lines(&records, &lines[1..]);
    let removing = sandbox.commit("a record removed");
    sandbox.accept(&sandbox.project(), "bob", "leaf");
    sandbox.commit("a record of bob");

    // Act / Assert: the check of one step does not see it.
    let plain = sandbox.evaluated();
    assert!(plain.completed(), "{plain:?}");

    // Act / Assert: the check of the range does, and names the commit.
    let project = sandbox.project();
    sandbox.refused_since(
        &project,
        &base,
        &removed_by("alice.jsonl", 1, &appended, &removing),
    );

    // Act / Assert: the commit `--since` names is itself not checked.
    assert_eq!(
        sandbox.evaluated_with(&project, &["--since", &removing]),
        plain
    );
}

#[test]
fn since_reports_every_commit_that_removed_something_oldest_first_and_every_parent_of_a_merge() {
    // Arrange: a commit that removes a stored view, then two branches that
    // each append a record, merged with the file of the first alone.
    let sandbox = committed();
    let repo = sandbox.repo();
    let base = sandbox.head();
    let view = views(&sandbox.project()).remove(0);
    fs::remove_file(&view).expect("the view removes");
    let removing = sandbox.commit("a view removed");
    sandbox.git(&repo, &["branch", "side"]);
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("a record on the first branch");
    sandbox.git(&repo, &["checkout", "--quiet", "side"]);
    sandbox.hold("alice", "root", "not yet");
    let side = sandbox.commit("a record on the second branch");
    sandbox.git(&repo, &["checkout", "--quiet", "-"]);
    sandbox.git(
        &repo,
        &[
            "merge",
            "--quiet",
            "--strategy=ours",
            "-m",
            "merged",
            "side",
        ],
    );
    let merge = sandbox.head();

    // Act
    let evaluated = sandbox.evaluated_with(&sandbox.project(), &["--since", &base]);

    // Assert
    let name = view
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    evaluated.stopped_on(&[
        format!(
            "./records/views/{name}: the stored view of parent commit {base} is removed or changed \
             in commit {removing}"
        ),
        removed_by("alice.jsonl", 3, &side, &merge),
    ]);
}

#[test]
fn since_is_refused_when_the_range_cannot_be_named() {
    // Arrange: a branch that is not merged into HEAD.
    let sandbox = committed();
    let repo = sandbox.repo();
    let project = sandbox.project();
    sandbox.git(&repo, &["branch", "side"]);
    sandbox.commit("on the first branch");
    sandbox.git(&repo, &["checkout", "--quiet", "side"]);
    sandbox.commit("on the second branch");
    sandbox.git(&repo, &["checkout", "--quiet", "-"]);

    // Act / Assert: no such commit, with a name that looks like a flag too.
    for given in ["nowhere", "--all"] {
        let since = format!("--since={given}");
        sandbox.evaluated_with(&project, &[&since]).stopped_on(&[format!(
            "the records cannot be checked since `{given}`: it names no commit in the repository"
        )]);
    }

    // Act / Assert: a commit that HEAD does not come from.
    sandbox.refused_since(
        &project,
        "side",
        "the records cannot be checked since `side`: it is not an ancestor of HEAD",
    );

    // Act / Assert: no repository.
    let outside = sandbox.root().join("plain");
    write_project(&outside);
    sandbox.refused_since(
        &outside,
        "HEAD",
        "the records cannot be checked since `HEAD`: the project is not in a git repository",
    );
}

#[test]
fn since_is_an_error_in_a_shallow_clone_that_lacks_a_commit_of_the_range() {
    // Arrange: two branches that each append a record, merged with the
    // records of both.
    let sandbox = committed();
    let repo = sandbox.repo();
    let records = sandbox.records("alice");
    let base = sandbox.git(&repo, &["rev-parse", "HEAD"]);
    sandbox.git(&repo, &["branch", "side"]);
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("a record on the first branch");
    let first = sandbox.git(&repo, &["rev-parse", "HEAD"]);
    let ours = lines_of(&records);
    sandbox.git(&repo, &["checkout", "--quiet", "side"]);
    sandbox.hold("alice", "root", "not yet");
    let side = sandbox.commit("a record on the second branch");
    let theirs = lines_of(&records);
    sandbox.git(&repo, &["checkout", "--quiet", "-"]);
    sandbox.git(
        &repo,
        &["merge", "--quiet", "--strategy=ours", "--no-commit", "side"],
    );
    write_lines(&records, &[ours.clone(), vec![theirs[2].clone()]].concat());
    sandbox.commit("merged, with the records of both");
    let full = sandbox.evaluated_with(&sandbox.project(), &["--since", &base]);
    assert!(full.completed(), "{full:?}");

    // Act: a clone with the merge and its two parents, and nothing before.
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git(
        &sandbox.root(),
        &[
            "clone",
            "--quiet",
            "--no-local",
            &template,
            "--depth",
            "2",
            "repo",
            "shallow",
        ],
    );
    let shallow = sandbox.root().join("shallow").join("argued");

    // Assert: the commit the range starts after is not there.
    sandbox.refused_since(
        &shallow,
        &base,
        &format!(
            "the records cannot be checked since `{base}`: it names no commit in the repository"
        ),
    );
    // Assert: a commit of the range whose parent is not there is an error,
    // and no warning.
    sandbox.refused_since(
        &shallow,
        &first,
        &format!(
            "the records cannot be checked since `{first}`: commit {side} or a parent of it cannot \
             be read"
        ),
    );
}

#[test]
fn since_reads_the_projects_repository_whatever_the_environment_names() {
    // Arrange: a line removed in a middle commit, and another repository,
    // without a commit, which the environment names.
    let sandbox = committed();
    let base = sandbox.head();
    let records = sandbox.records("alice");
    let lines = lines_of(&records);
    write_lines(&records, &lines[1..]);
    let removing = sandbox.commit("a record removed");
    sandbox.accept(&sandbox.project(), "bob", "leaf");
    sandbox.commit("a record of bob");
    let other = sandbox.root().join("other");
    fs::create_dir(&other).expect("the directory creates");
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git(&other, &["init", "--quiet", &template, "."]);

    // Act
    let output = sandbox
        .inka(&sandbox.project())
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_WORK_TREE", &other)
        // The top of the project's repository as the ceiling of the search,
        // and a way to read a path that git refuses beside the literal one.
        .env("GIT_CEILING_DIRECTORIES", sandbox.repo())
        .env("GIT_NOGLOB_PATHSPECS", "1")
        .args(["eval", ".", "--since", &base])
        .output()
        .expect("inka runs");

    // Assert: the range is the project's, and the commit is named.
    Evaluated {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).expect("the report is UTF-8"),
        stderr: String::from_utf8(output.stderr).expect("the findings are UTF-8"),
    }
    .stopped_on(&[removed_by("alice.jsonl", 1, &base, &removing)]);
}

#[test]
fn since_is_an_error_when_the_commit_at_head_cannot_be_read() {
    // Arrange: two commits, and the second taken out of the repository.
    let sandbox = committed();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "HEAD"]);
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");
    let head = sandbox.git(&sandbox.repo(), &["rev-parse", "HEAD"]);
    let object = sandbox
        .repo()
        .join(".git")
        .join("objects")
        .join(&head[..2])
        .join(&head[2..]);
    let mut permissions = fs::metadata(&object)
        .expect("the object is there")
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&object, permissions).expect("the permissions set");
    fs::remove_file(&object).expect("the object removes");

    // Act / Assert: an error, where the check of one step warns.
    sandbox.refused_since(
        &sandbox.project(),
        &base,
        &format!("the records cannot be checked since `{base}`: the commit at HEAD cannot be read"),
    );
}

// A name that is not UTF-8 is one a file system of Linux takes; those of
// macOS and Windows do not.
#[cfg(target_os = "linux")]
#[test]
fn since_checks_a_project_under_a_directory_whose_name_is_not_utf8() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;

    // Arrange: a commit that removes a record line.
    let sandbox = Sandbox::new();
    let project = sandbox
        .repo()
        .join(OsString::from_vec(b"argu\xffed".to_vec()));
    write_project(&project);
    sandbox.accept(&project, "alice", "leaf");
    sandbox.accept(&project, "alice", "other");
    let base = sandbox.commit("the project");
    let records = project.join("records").join("alice.jsonl");
    let lines = lines_of(&records);
    write_lines(&records, &lines[1..]);
    let removing = sandbox.commit("a record removed");

    // Act / Assert
    sandbox.refused_since(
        &project,
        &base,
        &removed_by("alice.jsonl", 1, &base, &removing),
    );
}

#[test]
fn since_names_a_commit_of_the_range_that_has_a_record_file_as_a_symbolic_link() {
    // Arrange: a commit that has a link where a record file goes, one that
    // takes it away, and one more.
    let sandbox = committed();
    let base = sandbox.head();
    let linking = commit_a_link_at(&sandbox, "argued/records/bob.jsonl");
    sandbox.git(
        &sandbox.repo(),
        &["rm", "--quiet", "--cached", "argued/records/bob.jsonl"],
    );
    sandbox.git(&sandbox.repo(), &["commit", "--quiet", "-m", "no link"]);
    sandbox.commit("nothing new");

    // Act / Assert: the check of one step does not see it.
    let plain = sandbox.evaluated();
    assert!(plain.completed(), "{plain:?}");

    // Act / Assert: the check of the range names the commit, and says of
    // it, and of the step after it, that the records on parts of the policy
    // were not read.
    let next = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD~1"]);
    sandbox
        .evaluated_with(&sandbox.project(), &["--since", &base])
        .stopped_on(&[
            format!(
                "./records: the records of commit {linking} cannot be read, so the versions of \
                 the policy they name were not checked against the history"
            ),
            format!("./records/bob.jsonl: a symbolic link in commit {linking}: {LINKED_FILE}"),
            format!(
                "./records: the records of its parent commit {linking} cannot be read, so the \
                 versions of the policy of commit {} were not checked against the history",
                next.trim()
            ),
        ]);
}

#[test]
fn since_is_an_error_in_a_shallow_clone_cut_at_a_commit_that_changes_no_record() {
    for deleted_at_the_edge in [false, true] {
        // Arrange: a branch that removes every record, and then, or not, a
        // commit that changes no record; merged with the records of the
        // first branch alone.
        let sandbox = committed();
        let repo = sandbox.repo();
        sandbox.git(&repo, &["branch", "side"]);
        sandbox.accept(&sandbox.project(), "alice", "root");
        sandbox.commit("a record on the first branch");
        let first = sandbox.git(&repo, &["rev-parse", "HEAD"]);
        sandbox.git(&repo, &["checkout", "--quiet", "side"]);
        fs::remove_dir_all(sandbox.project().join("records")).expect("the records remove");
        let deleting = sandbox.commit("every record removed");
        let edge = if deleted_at_the_edge {
            deleting.clone()
        } else {
            fs::write(repo.join("notes.txt"), "nothing of the records\n").expect("writes");
            sandbox.commit("no record")
        };
        sandbox.git(&repo, &["checkout", "--quiet", "-"]);
        sandbox.git(
            &repo,
            &[
                "merge",
                "--quiet",
                "--strategy=ours",
                "-m",
                "merged",
                "side",
            ],
        );

        // Act / Assert: with the whole history, the commit that removed
        // the records is named.
        let full = sandbox.evaluated_with(&sandbox.project(), &["--since", &first]);
        assert_eq!(full.code, Some(1));
        assert!(
            full.stderr
                .contains(&format!("is missing from commit {deleting}\n")),
            "{}",
            full.stderr
        );

        // Act: a clone with the merge and its two parents. The commit at
        // its edge on the second branch has no record, so nothing of it is
        // read for the records.
        let template = format!("--template={}", sandbox.root().join("template").display());
        sandbox.git(
            &sandbox.root(),
            &[
                "clone",
                "--quiet",
                "--no-local",
                &template,
                "--depth",
                "2",
                "repo",
                "shallow",
            ],
        );
        let shallow = sandbox.root().join("shallow").join("argued");

        // Assert: the range is not reported clean. The parent the edge
        // names is not there, and that is an error.
        sandbox.refused_since(
            &shallow,
            &first,
            &format!(
                "the records cannot be checked since `{first}`: commit {edge} or a parent of it \
                 cannot be read"
            ),
        );
    }
}

#[test]
fn since_names_the_commit_of_the_range_whose_file_cannot_be_read() {
    // Arrange: two commits after the first, each with one more record, and
    // the record file of the middle one taken out of the repository.
    let sandbox = committed();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "HEAD"]);
    sandbox.accept(&sandbox.project(), "alice", "root");
    let middle = sandbox.commit("one more record");
    let of_the_middle = sandbox.git(
        &sandbox.repo(),
        &["rev-parse", "HEAD:argued/records/alice.jsonl"],
    );
    sandbox.accept(&sandbox.project(), "bob", "leaf");
    sandbox.hold("alice", "leaf", "not yet");
    sandbox.commit("two more records");
    remove_object(&sandbox, &of_the_middle);

    // Act / Assert: an error that names that commit.
    sandbox.refused_since(
        &sandbox.project(),
        &base,
        &format!(
            "the records cannot be checked since `{base}`: commit {middle} or a parent of it \
             cannot be read"
        ),
    );
}

// --- The records a key signed, with `--signed-by` -----------------------------

/// The SHA-256 fingerprint of the test device key `device`, as a record's
/// `key_id` holds it.
fn fingerprint(device: u8) -> String {
    test_issuer::device_key(device)
        .public_key()
        .fingerprint(ssh_key::HashAlg::Sha256)
        .to_string()
}

impl Sandbox {
    /// The line of an accept of `id` by `approver` at `timestamp`, signed
    /// with the test device key `device` under a certificate of the test
    /// issuer. Made from the accept `inka review` writes for another
    /// approver, whose file is then removed.
    fn signed_accept(&self, approver: &str, id: &str, timestamp: &str, device: u8) -> String {
        self.accept(&self.project(), "scratch", id);
        let scratch = self.records("scratch");
        let written = lines_of(&scratch).pop().expect("the accept is written");
        fs::remove_file(&scratch).expect("the file is removed");
        let written = serde_json::from_str::<Record>(&written).expect("the accept reads");
        let signed = test_issuer::signed(
            NodeFields {
                reviewer: approver.to_owned(),
                timestamp: timestamp.parse().expect("a timestamp"),
                signature: None,
                ..written.fields()
            },
            "1001",
            device,
        );
        serde_json::to_string(&signed).expect("JSON")
    }

    /// Appends `lines` to the records of `approver`.
    fn append(&self, approver: &str, lines: &[String]) {
        let records = self.records(approver);
        let mut all = if records.exists() {
            lines_of(&records)
        } else {
            Vec::new()
        };
        all.extend_from_slice(lines);
        write_lines(&records, &all);
    }

    /// `inka eval --signed-by` of the project at `project` for the key of
    /// the test device key `device`, with `arguments`.
    fn signed_by(&self, project: &Path, device: u8, arguments: &[&str]) -> Evaluated {
        let key = fingerprint(device);
        let mut all = vec!["--signed-by", key.as_str()];
        all.extend_from_slice(arguments);
        self.evaluated_with(project, &all)
    }
}

/// A repository whose records the key of device 1 signed three of: two in
/// two commits after the first, one in the working tree alone. The key of
/// device 2 signed another, and `alice`'s records are not signed. Returns the
/// two commits.
fn signed_records() -> (Sandbox, String, String) {
    let sandbox = committed();
    let first = sandbox.signed_accept("iwata", "root", "2026-12-08T10:02:11Z", 1);
    let other = sandbox.signed_accept("noda", "leaf", "2026-12-07T00:00:00Z", 2);
    sandbox.append("iwata", &[first]);
    sandbox.append("noda", &[other]);
    let added = sandbox.commit("two signed records");
    // Signed before the one above, and added after it.
    let earlier = sandbox.signed_accept("iwata", "leaf", "2026-12-07T08:30:00Z", 1);
    sandbox.append("iwata", &[earlier]);
    let later = sandbox.commit("one more signed record");
    let pending = sandbox.signed_accept("iwata", "other", "2026-12-12T09:15:40Z", 1);
    sandbox.append("iwata", &[pending]);
    (sandbox, added, later)
}

#[test]
fn signed_by_lists_the_records_of_the_key_alone_each_with_the_commit_that_added_it() {
    // Arrange
    let (sandbox, added, later) = signed_records();

    // Act
    let listed = sandbox.signed_by(&sandbox.project(), 1, &[]);

    // Assert: in the order of their timestamps; the line in the working tree
    // alone is not committed.
    let file = with_native_separators("records/iwata.jsonl");
    assert_eq!(
        listed,
        Evaluated {
            code: Some(0),
            stdout: format!(
                "3 records signed by {key}\n\
                 \x20 2026-12-07T08:30:00Z  accept  fiat:leaf       {later:<13}  {file}:2\n\
                 \x20 2026-12-08T10:02:11Z  accept  objective:root  {added:<13}  {file}:1\n\
                 \x20 2026-12-12T09:15:40Z  accept  fiat:other      not committed  {file}:3\n",
                key = fingerprint(1),
            ),
            stderr: String::new(),
        }
    );

    // Act / Assert: the other key's record alone.
    let other = sandbox.signed_by(&sandbox.project(), 2, &[]);
    assert_eq!(
        other.stdout,
        format!(
            "1 record signed by {}\n  2026-12-07T00:00:00Z  accept  fiat:leaf  {added}  {}:1\n",
            fingerprint(2),
            with_native_separators("records/noda.jsonl"),
        )
    );
}

#[test]
fn signed_by_gives_the_same_items_as_json() {
    // Arrange
    let (sandbox, added, later) = signed_records();

    // Act
    let listed = sandbox.signed_by(&sandbox.project(), 1, &["--json"]);

    // Assert
    assert_eq!(listed.code, Some(0));
    let file = with_native_separators("records/iwata.jsonl");
    let json: Value = serde_json::from_str(&listed.stdout).expect("the list is JSON");
    assert_eq!(
        json,
        serde_json::json!([
            {
                "timestamp": "2026-12-07T08:30:00Z",
                "label": "accept",
                "target": "fiat:leaf",
                "commit": later,
                "commit_status": "committed",
                "file": file,
                "line": 2
            },
            {
                "timestamp": "2026-12-08T10:02:11Z",
                "label": "accept",
                "target": "objective:root",
                "commit": added,
                "commit_status": "committed",
                "file": file,
                "line": 1
            },
            {
                "timestamp": "2026-12-12T09:15:40Z",
                "label": "accept",
                "target": "fiat:other",
                "commit": null,
                "commit_status": "not committed",
                "file": file,
                "line": 3
            }
        ])
    );
}

#[test]
fn signed_by_a_key_that_signed_nothing_lists_none() {
    // Arrange
    let (sandbox, _, _) = signed_records();

    // Act / Assert
    assert_eq!(
        sandbox.signed_by(&sandbox.project(), 3, &[]),
        Evaluated {
            code: Some(0),
            stdout: format!("0 records signed by {}\n", fingerprint(3)),
            stderr: String::new(),
        }
    );
    assert_eq!(
        sandbox.signed_by(&sandbox.project(), 3, &["--json"]).stdout,
        "[]\n"
    );
}

#[test]
fn signed_by_takes_a_fingerprint_alone_and_not_with_since_or_tag() {
    // Arrange
    let (sandbox, _, _) = signed_records();

    // Act / Assert: usage errors, and nothing listed.
    for arguments in [
        &["--signed-by", "nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8"][..],
        &["--signed-by", "iwata"][..],
    ] {
        let refused = sandbox.evaluated_with(&sandbox.project(), arguments);
        assert_eq!(refused.code, Some(2), "{refused:?}");
        assert_eq!(refused.stdout, "");
    }
    for arguments in [&["--since", "HEAD~1"][..], &["--tag", "mass"][..]] {
        let refused = sandbox.signed_by(&sandbox.project(), 1, arguments);
        assert_eq!(refused.code, Some(2), "{refused:?}");
        assert_eq!(refused.stdout, "");
    }
}

const COMMITS_NOT_READ: &str =
    "warning: the commits that added the records were not read from the history";

/// The list of the key of device 1 with every commit unknown.
fn listed_unknown() -> String {
    let file = with_native_separators("records/iwata.jsonl");
    format!(
        "3 records signed by {}\n\
         \x20 2026-12-07T08:30:00Z  accept  fiat:leaf       unknown  {file}:2\n\
         \x20 2026-12-08T10:02:11Z  accept  objective:root  unknown  {file}:1\n\
         \x20 2026-12-12T09:15:40Z  accept  fiat:other      unknown  {file}:3\n",
        fingerprint(1)
    )
}

#[test]
fn signed_by_says_unknown_and_why_when_the_history_cannot_be_read() {
    // Arrange: the same records outside a repository.
    let (sandbox, _, _) = signed_records();
    let outside = sandbox.root().join("plain");
    write_project(&outside);
    fs::create_dir(outside.join("records")).expect("the directory creates");
    fs::copy(
        sandbox.records("iwata"),
        outside.join("records/iwata.jsonl"),
    )
    .expect("copies");

    // Act
    let listed = sandbox.signed_by(&outside, 1, &[]);

    // Assert
    assert_eq!(
        listed,
        Evaluated {
            code: Some(0),
            stdout: listed_unknown(),
            stderr: format!("{COMMITS_NOT_READ}: the project is not in a git repository\n"),
        }
    );
    let json: Value = serde_json::from_str(&sandbox.signed_by(&outside, 1, &["--json"]).stdout)
        .expect("the list is JSON");
    assert_eq!(json[0]["commit"], Value::Null);
    assert_eq!(json[0]["commit_status"], "unknown");

    // Act / Assert: without `git`.
    let output = sandbox
        .inka(&sandbox.project())
        .env("PATH", sandbox.root().join("no-git"))
        .args(["eval", ".", "--signed-by", &fingerprint(1)])
        .output()
        .expect("inka runs");
    assert_eq!(String::from_utf8_lossy(&output.stdout), listed_unknown());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("{COMMITS_NOT_READ}: `git` cannot be run\n")
    );
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn signed_by_in_a_shallow_clone_says_unknown_unless_the_commits_are_there() {
    // Arrange: the records committed, in a full clone and in one of depth 1.
    let (sandbox, added, later) = signed_records();
    sandbox.commit("the last signed record");
    let clone = |depth: Option<&str>, name: &str| {
        let template = format!("--template={}", sandbox.root().join("template").display());
        let mut arguments = vec!["clone", "--quiet", "--no-local", template.as_str()];
        if let Some(depth) = depth {
            arguments.extend(["--depth", depth]);
        }
        arguments.extend(["repo", name]);
        sandbox.git(&sandbox.root(), &arguments);
        sandbox.root().join(name).join("argued")
    };

    // Act: HEAD's parent is not in the shallow clone, and HEAD would seem to
    // have added every line.
    let shallow = sandbox.signed_by(&clone(Some("1"), "shallow"), 1, &[]);

    // Assert
    assert_eq!(shallow.code, Some(0));
    assert_eq!(
        shallow.stderr,
        format!("{COMMITS_NOT_READ}: an earlier commit of the history cannot be read\n")
    );
    assert!(shallow.stdout.contains("  unknown  "), "{}", shallow.stdout);
    assert!(!shallow.stdout.contains(&added), "{}", shallow.stdout);

    // Act / Assert: a full clone names the commits.
    let full = sandbox.signed_by(&clone(None, "full"), 1, &[]);
    assert_eq!(full.stderr, "");
    assert!(
        full.stdout.contains(&format!("  {added}  ")),
        "{}",
        full.stdout
    );
    assert!(
        full.stdout.contains(&format!("  {later}  ")),
        "{}",
        full.stdout
    );
}

#[test]
fn signed_by_names_the_commits_whatever_textconv_driver_the_repository_configures() {
    // Arrange: a driver that shows every record file in capitals, which
    // `git blame` would compare in place of the lines themselves.
    let (sandbox, added, later) = signed_records();
    let without = sandbox.signed_by(&sandbox.project(), 1, &[]);
    fs::write(
        sandbox.repo().join(".gitattributes"),
        "*.jsonl diff=upper\n",
    )
    .expect("the attributes write");
    sandbox.git(
        &sandbox.repo(),
        &["config", "diff.upper.textconv", "tr a-z A-Z"],
    );

    // Act
    let listed = sandbox.signed_by(&sandbox.project(), 1, &[]);

    // Assert: the commits are named as without the driver.
    assert_eq!(listed, without);
    assert!(
        listed.stdout.contains(&format!("  {added}  ")),
        "{}",
        listed.stdout
    );
    assert!(
        listed.stdout.contains(&format!("  {later}  ")),
        "{}",
        listed.stdout
    );
}

/// Asserts that `inka eval --signed-by` of the key of device 1 stopped with
/// exit code 1, listed nothing, and said `diagnostic`.
fn refused_listing(sandbox: &Sandbox, diagnostic: &str) {
    let refused = sandbox.signed_by(&sandbox.project(), 1, &[]);
    assert_eq!(refused.code, Some(1), "{refused:?}");
    assert_eq!(refused.stdout, "", "{refused:?}");
    assert!(
        refused.stderr.contains(&with_native_separators(diagnostic)),
        "{refused:?}"
    );
}

#[test]
fn signed_by_lists_nothing_for_a_project_that_is_refused() {
    // Arrange: a manifest with a key it does not have.
    let (sandbox, _, _) = signed_records();
    let manifest = sandbox.project().join("inka.toml");
    let text = fs::read_to_string(&manifest).expect("the manifest reads");
    fs::write(
        &manifest,
        text.replace("name = \"argued\"\n", "name = \"argued\"\nowner = \"x\"\n"),
    )
    .expect("the manifest writes");

    // Act / Assert
    refused_listing(&sandbox, "unknown field `owner`");
}

#[test]
fn signed_by_lists_nothing_when_a_record_of_another_key_does_not_verify() {
    // Arrange: the record of the key of device 2 changed after it was
    // signed. The key asked for did not sign it.
    let (sandbox, _, _) = signed_records();
    let records = sandbox.records("noda");
    let changed: Vec<String> = lines_of(&records)
        .iter()
        .map(|line| line.replace("2026-12-07T00:00:00Z", "2026-12-07T00:00:01Z"))
        .collect();
    write_lines(&records, &changed);

    // Act / Assert: the store does not load, whichever key signed the line.
    refused_listing(
        &sandbox,
        "records/noda.jsonl:1: the signature of the record does not verify",
    );
}

#[test]
fn signed_by_lists_nothing_when_a_line_of_the_store_is_malformed() {
    // Arrange: a line that is no record, in a file the key asked for has no
    // record in.
    let (sandbox, _, _) = signed_records();
    sandbox.append("noda", &["not a record".to_owned()]);

    // Act / Assert
    refused_listing(&sandbox, "records/noda.jsonl:2");
}

/// The first version of the policy of the tests of the versions: `carol` is
/// the chief, whom every change of the policy asks for, and `alice` the
/// lead.
const FIRST_POLICY: &str = "\
role chief { carol }
role lead { alice }
phases { M0 }
current M0

accept policy {
    require: role(chief)
}
";

/// Writes the policy file of the project at `project`.
fn write_policy(project: &Path, policy: &str) {
    fs::write(project.join("project.inkapolicy"), policy).expect("the policy writes");
}

/// The hash of the version of the policy in the file of the project at
/// `project`.
fn policy_version(project: &Path) -> inka_core::hash::ViewHash {
    inka_core::argument::load_argument(project)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
        .policy_canonical
        .expect("the project has a policy")
        .version
}

/// A repository with one commit: the project, whose policy
/// `FIRST_POLICY` is formal as a first version.
fn committed_with_a_policy() -> Sandbox {
    let sandbox = Sandbox::new();
    let project = sandbox.project();
    write_project(&project);
    fs::write(
        project.join("inka.toml"),
        "[project]\nname = \"argued\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write_policy(&project, FIRST_POLICY);
    common::found_policy(&project, "founder");
    sandbox.commit("the project, with its first policy");
    sandbox
}

#[test]
fn a_record_that_names_the_version_before_its_reviewer_left_a_role_fails_eval_and_eval_since() {
    // Arrange: the second version, in which alice is not the lead, is
    // formal by the chief's acceptances. Alice then accepts `leaf` with the
    // first version in the policy file, and the file is put back.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    let first = policy_version(&project);
    let second = FIRST_POLICY.replace("{ alice }", "{ bob }");
    write_policy(&project, &second);
    common::accept_parts(
        &project,
        "carol",
        &["role:lead"],
        usize::MAX,
        inka_core::recording::Replaced::Version(first),
    );
    let replaced = sandbox.commit("alice is no longer the lead");
    let clean = sandbox.evaluated_with(&project, &["--since", &base]);
    write_policy(&project, FIRST_POLICY);
    sandbox.accept(&project, "alice", "leaf");
    write_policy(&project, &second);
    let added = sandbox.commit("an acceptance of alice");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: the range held before the line was added; with it, both
    // name the line by its file, its number and its commit, and stop.
    assert!(clean.completed(), "{clean:?}");
    assert_eq!(
        by_eval.stderr,
        with_native_separators(
            "error: ./records/alice.jsonl: line 1, which HEAD adds, names a version of the \
             policy that has been replaced in HEAD and in a parent commit of HEAD: a record \
             names the version it is written under\n"
        )
    );
    assert_eq!((by_eval.stdout.as_str(), by_eval.code), ("", Some(1)));
    assert_eq!(
        since.stderr,
        with_native_separators(&format!(
            "error: ./records/alice.jsonl: line 1, which commit {added} adds, names a version \
             of the policy that has been replaced in commit {added} and in its parent commit \
             {replaced}: a record names the version it is written under\n"
        ))
    );
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
}

/// Writes a hold of `mallory` on the role `lead` of the policy in the file
/// of the project at `project` that names no version, past the rules of
/// recording, as a hold written by hand.
fn hold_naming_no_version(project: &Path) {
    use inka_core::record::node::{Frontend, Label};
    use inka_core::record::part::{Part, PartFields, PartRecord};

    let policy = inka_core::argument::load_argument(project)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
        .policy_canonical
        .expect("the project has a policy");
    let view_hash = (policy.parts.iter())
        .find(|part| part.name == "role:lead")
        .expect("the part")
        .hash;
    let record = PartRecord::new(PartFields {
        part: Part::Role("lead".to_owned()),
        view_hash,
        label: Label::Hold,
        comment: Some("not this lead".to_owned()),
        re: None,
        reviewer: "mallory".to_owned(),
        timestamp: "2026-12-07T23:00:00Z".parse().expect("a timestamp"),
        phase: Some("draft".to_owned()),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    inka_core::records::record_on_parts(
        &inka_core::storage::WorkingTree::new(project),
        &inka_core::records::store_dir(project),
        (policy.version, &policy.text),
        &[record],
    )
    .expect("the record is written");
}

#[test]
fn a_hold_on_a_part_that_names_no_version_fails_eval_and_eval_since_in_the_step_that_adds_it() {
    // Arrange: the second version is formal by the chief's acceptances. A
    // hold on its changed part is then written by hand, naming no version,
    // which keeps it from being formal; and a commit after it changes
    // nothing of the records.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    let first = policy_version(&project);
    write_policy(&project, &FIRST_POLICY.replace("{ alice }", "{ bob }"));
    common::accept_parts(
        &project,
        "carol",
        &["role:lead"],
        usize::MAX,
        inka_core::recording::Replaced::Version(first),
    );
    sandbox.commit("alice is no longer the lead");
    hold_naming_no_version(&project);
    let added = sandbox.commit("a hold that names no version");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);
    fs::write(project.join("note.txt"), "a note\n").expect("the note writes");
    sandbox.commit("a note");
    let after = sandbox.evaluated();
    let since_the_hold = sandbox.evaluated_with(&project, &["--since", &added]);
    let since_before_it = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: both name the line by its file, its number, its commit and
    // its part, and stop.
    let refused = |commit: &str| {
        with_native_separators(&format!(
            "error: ./records/mallory.jsonl: line 1, which {commit} adds, is a hold on the \
             part `role:lead` of the policy and names no formal version, while a formal \
             version has that part: a hold on a part names the version it is placed under, \
             and one that names none keeps every version that has the part from being formal\n"
        ))
    };
    assert_eq!(by_eval.stderr, refused("HEAD"));
    assert_eq!((by_eval.stdout.as_str(), by_eval.code), ("", Some(1)));
    assert_eq!(since.stderr, refused(&format!("commit {added}")));
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
    // The hold fails the step that adds it and no step after it: with the
    // hold in a parent, the check says nothing of it, and the evaluation
    // runs and reports the policy as not accepted, with the hold. A range
    // that has the step in it still fails.
    assert_eq!(after.stderr, "", "{after:?}");
    assert!(
        after.stdout.contains("the policy is not accepted") && after.stdout.contains("mallory"),
        "{after:?}"
    );
    assert_eq!(since_the_hold, after);
    assert_eq!(since_before_it.stderr, refused(&format!("commit {added}")));
}

#[test]
fn since_fails_on_the_step_that_restarts_the_policy_and_not_on_the_steps_after_it() {
    // Arrange: the chief has left. A commit has a policy with a new chief,
    // accepted again under no policy; the next has a record; the last puts
    // the first version back in the file, and changes nothing else.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    write_policy(&project, &FIRST_POLICY.replace("{ carol }", "{ dave }"));
    common::accept_parts(
        &project,
        "dave",
        &["role:chief"],
        usize::MAX,
        inka_core::recording::Replaced::None,
    );
    let restarted = sandbox.commit("a restart of the policy");
    let at_the_restart = sandbox.evaluated();
    sandbox.accept(&project, "alice", "leaf");
    let after = sandbox.commit("a record after the restart");

    // Act
    let over_the_restart = sandbox.evaluated_with(&project, &["--since", &base]);
    let after_it = sandbox.evaluated_with(&project, &["--since", &restarted]);
    let by_eval = sandbox.evaluated();
    write_policy(&project, FIRST_POLICY);
    let back = sandbox.commit("the first version again");
    let put_back = sandbox.evaluated_with(&project, &["--since", &after]);

    // Assert: the restart fails its own step, in `eval` at that commit and
    // in a range that has it, and no step after it; a step that only puts
    // a version the restart left behind back in the file is read, and fails
    // in its turn.
    // Each of them stops the evaluation: no report is printed.
    let restart = |commit: &str, parents: &str| {
        format!(
            "./project.inkapolicy: the policy of {commit} is formal and rests on no version \
             that is formal in {parents}: it is a restart of the policy, which fails the check \
             of the step that makes it"
        )
    };
    at_the_restart.stopped_on(&[restart("HEAD", "a parent commit of HEAD")]);
    over_the_restart.stopped_on(&[restart(
        &format!("commit {restarted}"),
        &format!("its parent commit {base}"),
    )]);
    assert!(after_it.completed(), "{after_it:?}");
    assert!(by_eval.completed(), "{by_eval:?}");
    put_back.stopped_on(&[format!(
        "./project.inkapolicy: the policy of commit {back} is a version that has been replaced \
         in its parent commit {after}: it is put back, which fails the check of the step that \
         does it"
    )]);
}

#[test]
fn outside_a_repository_the_versions_are_reported_as_not_checked_and_the_evaluation_completes() {
    // Arrange: a project with a formal policy, in no
    // repository.
    let sandbox = committed_with_a_policy();
    let outside = sandbox.root().join("plain");
    write_project(&outside);
    for name in ["inka.toml", "project.inkapolicy"] {
        fs::copy(sandbox.project().join(name), outside.join(name)).expect("copies");
    }
    common::found_policy(&outside, "founder");

    // Act
    let evaluated = sandbox.evaluated_with(&outside, &[]);

    // Assert: the check is said not to be made, and the report follows.
    assert!(
        evaluated.stderr.contains(&format!(
            "{NOT_CHECKED}: the project is not in a git repository\n"
        )),
        "{evaluated:?}"
    );
    assert!(evaluated.completed(), "{evaluated:?}");
}

/// What `inka eval` says of a project whose manifest names `file`, a path
/// with a `..` in it, as its policy file.
fn through_a_parent(file: &str) -> String {
    format!(
        "error: invalid ./inka.toml: policy.file `{file}` has a `..` component: the check \
         against the history reads the policy file of a commit as one file beside the records, \
         and a name that `..` steps back over is read with everything under it, so one file \
         missing there would leave the versions of the policy unchecked; name the file by its \
         path from the project directory, without `..`\n"
    )
}

#[test]
fn a_policy_file_outside_the_project_is_refused_and_a_commit_that_names_one_is_not_checked() {
    // Arrange: the policy file is moved out of the project, into the
    // directory above it, and the manifest names it there, in one commit.
    // The history of the project does not hold it. The next commit puts
    // both back.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.head();
    fs::rename(
        project.join("project.inkapolicy"),
        sandbox.repo().join("outside.inkapolicy"),
    )
    .expect("the policy moves");
    let manifest = fs::read_to_string(project.join("inka.toml")).expect("the manifest reads");
    fs::write(
        project.join("inka.toml"),
        manifest.replace("project.inkapolicy", "../outside.inkapolicy"),
    )
    .expect("the manifest writes");
    let moved = sandbox.commit("the policy, outside the project");
    let while_outside = sandbox.evaluated();
    fs::rename(
        sandbox.repo().join("outside.inkapolicy"),
        project.join("project.inkapolicy"),
    )
    .expect("the policy moves back");
    fs::write(project.join("inka.toml"), manifest).expect("the manifest writes");
    let back = sandbox.commit("the policy, in the project again");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: the project is not loaded with such a manifest. Of the
    // commit that holds one, `eval` says that the versions were not checked
    // and goes on, as when the history cannot be read; over a range it is
    // an error, as a commit whose records cannot be read is.
    assert_eq!(
        while_outside.stderr,
        with_native_separators(&through_a_parent("../outside.inkapolicy"))
            .replace("..\\outside.inkapolicy", "../outside.inkapolicy")
    );
    assert_eq!(
        (while_outside.stdout.as_str(), while_outside.code),
        ("", Some(1))
    );
    assert_eq!(
        by_eval.stderr,
        with_native_separators(
            "warning: ./inka.toml: the policy file the manifest of a parent commit of HEAD \
             names cannot be read from that commit, so the versions of the policy of HEAD were \
             not checked against the history\n"
        )
    );
    assert!(by_eval.completed(), "{by_eval:?}");
    assert_eq!(
        since.stderr,
        with_native_separators(&format!(
            "error: ./inka.toml: the policy file the manifest of commit {moved} names cannot \
             be read from that commit, so the versions of the policy were not checked against \
             the history\n\
             error: ./inka.toml: the policy file the manifest of its parent commit {moved} \
             names cannot be read from that commit, so the versions of the policy of commit \
             {back} were not checked against the history\n"
        ))
    );
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
}

#[test]
fn a_manifest_committed_as_a_submodule_is_a_manifest_that_is_not_read_and_not_one_that_is_gone() {
    // Arrange: a formal policy; then a commit that holds a submodule where
    // the manifest goes, and one that holds the manifest again. The
    // working tree has the manifest throughout.
    let sandbox = committed_with_a_policy();
    let (repo, project) = (sandbox.repo(), sandbox.project());
    let base = sandbox.head();
    let commit = sandbox.git(&repo, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{commit},argued/inka.toml");
    sandbox.git(&repo, &["update-index", "--add", "--cacheinfo", &entry]);
    sandbox.git(&repo, &["commit", "--quiet", "-m", "a submodule"]);
    let listed = sandbox.git(&repo, &["ls-tree", "HEAD", "argued/inka.toml"]);
    assert!(listed.starts_with("160000 commit "), "{listed}");
    let submodule = sandbox.head();

    // Act
    let by_eval = sandbox.evaluated();
    sandbox.git(&repo, &["add", "argued/inka.toml"]);
    sandbox.git(&repo, &["commit", "--quiet", "-m", "the manifest again"]);
    let back = sandbox.head();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: nothing of the submodule is read, and the commit is not
    // taken for one whose policy is removed: its versions are said not to
    // be checked, as a warning by `eval`, which goes on, and as an error
    // over a range, of the commit and of the one after it.
    assert_eq!(
        by_eval.stderr,
        with_native_separators(
            "warning: ./inka.toml: the manifest of HEAD cannot be read from that commit, so \
             the versions of the policy were not checked against the history\n"
        )
    );
    assert!(by_eval.completed(), "{by_eval:?}");
    since.stopped_on(&[
        format!(
            "./inka.toml: the manifest of commit {submodule} cannot be read from that commit, \
             so the versions of the policy were not checked against the history"
        ),
        format!(
            "./inka.toml: the manifest of its parent commit {submodule} cannot be read from \
             that commit, so the versions of the policy of commit {back} were not checked \
             against the history"
        ),
    ]);
}

#[test]
fn since_head_in_a_clone_that_ends_at_head_reads_no_parent_for_the_empty_range() {
    // Arrange: two commits, and a clone of depth 1: HEAD names a parent
    // the clone does not have.
    let sandbox = committed();
    sandbox.accept(&sandbox.project(), "alice", "root");
    sandbox.commit("one more record");
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "HEAD~1"]);
    let template = format!("--template={}", sandbox.root().join("template").display());
    sandbox.git(
        &sandbox.root(),
        &[
            "clone",
            "--quiet",
            "--no-local",
            &template,
            "--depth",
            "1",
            "repo",
            "shallow",
        ],
    );
    let shallow = sandbox.root().join("shallow").join("argued");

    // Act: the range after HEAD, which has no commit; and a range that
    // has one.
    let empty = sandbox.evaluated_with(&shallow, &["--since", "HEAD"]);
    let without = sandbox.evaluated_with(&shallow, &[]);

    // Assert: the empty range is read, and the ordinary check that follows
    // says of the parent what it says without `--since`. A range with a
    // commit is still an error.
    assert_eq!(
        empty.stderr,
        format!("{NOT_CHECKED}: a parent commit of HEAD cannot be read\n")
    );
    assert_eq!(empty, without);
    assert!(empty.completed(), "{empty:?}");
    sandbox.refused_since(
        &shallow,
        &base,
        &format!(
            "the records cannot be checked since `{base}`: it names no commit in the repository"
        ),
    );
}

#[test]
fn a_policy_that_does_not_parse_in_an_earlier_commit_is_not_passed_over_by_a_range() {
    // Arrange: a formal policy; a commit whose policy file does not parse;
    // and a commit that puts the policy back, so that the working tree
    // loads.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.head();
    write_policy(&project, "role {\n");
    let broken = sandbox.commit("a policy that does not parse");
    write_policy(&project, FIRST_POLICY);
    let mended = sandbox.commit("the policy again");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: the step from the commit that cannot supply its policy is
    // said not to be checked, and the evaluation goes on; over the range
    // both steps the commit is part of are errors.
    assert_eq!(
        by_eval.stderr,
        with_native_separators(
            "warning: ./inka.toml: the policy file the manifest of a parent commit of HEAD \
             names cannot be read from that commit, so the versions of the policy of HEAD were \
             not checked against the history\n"
        )
    );
    assert!(by_eval.completed(), "{by_eval:?}");
    assert_eq!(
        since.stderr,
        with_native_separators(&format!(
            "error: ./inka.toml: the policy file the manifest of commit {broken} names cannot \
             be read from that commit, so the versions of the policy were not checked against \
             the history\n\
             error: ./inka.toml: the policy file the manifest of its parent commit {broken} \
             names cannot be read from that commit, so the versions of the policy of commit \
             {mended} were not checked against the history\n"
        ))
    );
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
}

#[test]
fn a_manifest_that_does_not_parse_in_an_earlier_commit_is_not_passed_over_by_a_range() {
    // Arrange: a formal policy; a commit whose manifest is no TOML; and a
    // commit that puts the manifest back.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.head();
    let manifest = fs::read_to_string(project.join("inka.toml")).expect("the manifest reads");
    fs::write(project.join("inka.toml"), "[project\n").expect("the manifest writes");
    let broken = sandbox.commit("a manifest that does not parse");
    fs::write(project.join("inka.toml"), manifest).expect("the manifest writes");
    let mended = sandbox.commit("the manifest again");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert
    assert_eq!(
        by_eval.stderr,
        with_native_separators(
            "warning: ./inka.toml: the manifest of a parent commit of HEAD cannot be read from \
             that commit, so the versions of the policy of HEAD were not checked against the \
             history\n"
        )
    );
    assert!(by_eval.completed(), "{by_eval:?}");
    assert_eq!(
        since.stderr,
        with_native_separators(&format!(
            "error: ./inka.toml: the manifest of commit {broken} cannot be read from that \
             commit, so the versions of the policy were not checked against the history\n\
             error: ./inka.toml: the manifest of its parent commit {broken} cannot be read \
             from that commit, so the versions of the policy of commit {mended} were not \
             checked against the history\n"
        ))
    );
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
}

#[cfg(unix)]
#[test]
fn a_policy_path_that_steps_back_over_a_committed_link_is_said_not_to_be_checked() {
    // Arrange: `sub` is a symbolic link to `nested/child`, and the manifest
    // of one commit names `sub/../project.inkapolicy`: the disk follows the
    // link and leads to `nested/project.inkapolicy`, and the commit holds
    // another file at `project.inkapolicy`. The next commit names the
    // file itself again.
    let sandbox = committed_with_a_policy();
    let project = sandbox.project();
    let base = sandbox.head();
    fs::create_dir_all(project.join("nested/child")).expect("the directories create");
    fs::write(project.join("nested/child/kept"), "").expect("the file writes");
    fs::copy(
        project.join("project.inkapolicy"),
        project.join("nested/project.inkapolicy"),
    )
    .expect("the policy copies");
    std::os::unix::fs::symlink("nested/child", project.join("sub")).expect("the link creates");
    let manifest = fs::read_to_string(project.join("inka.toml")).expect("the manifest reads");
    fs::write(
        project.join("inka.toml"),
        manifest.replace("project.inkapolicy", "sub/../project.inkapolicy"),
    )
    .expect("the manifest writes");
    let linked = sandbox.commit("the policy, named through a link");
    let while_linked = sandbox.evaluated();
    fs::write(project.join("inka.toml"), manifest).expect("the manifest writes");
    let back = sandbox.commit("the policy, named by its path again");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: the project is not loaded with such a manifest; and of the
    // commit that holds one, the file it holds at the path taken name by
    // name is not read in the place of the one the disk leads to.
    assert_eq!(
        while_linked.stderr,
        through_a_parent("sub/../project.inkapolicy")
    );
    assert_eq!(
        (while_linked.stdout.as_str(), while_linked.code),
        ("", Some(1))
    );
    assert_eq!(
        by_eval.stderr,
        "warning: ./inka.toml: the policy file the manifest of a parent commit of HEAD names \
         cannot be read from that commit, so the versions of the policy of HEAD were not \
         checked against the history\n"
    );
    assert!(by_eval.completed(), "{by_eval:?}");
    assert_eq!(
        since.stderr,
        format!(
            "error: ./inka.toml: the policy file the manifest of commit {linked} names cannot \
             be read from that commit, so the versions of the policy were not checked against \
             the history\n\
             error: ./inka.toml: the policy file the manifest of its parent commit {linked} \
             names cannot be read from that commit, so the versions of the policy of commit \
             {back} were not checked against the history\n"
        )
    );
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
}

/// The error for the commit `commit` whose policy does not continue from
/// the version in force in its first parent, named `first`.
fn not_continued(commit: &str, first: &str) -> String {
    format!(
        "./project.inkapolicy: the version of the policy in {commit} is not the one in force in \
         {first}, nor based on it: the change must be accepted under the version in force"
    )
}

/// Two branches that part at the first version of the policy, each of
/// which made a version of its own formal by the chief's acceptance: bob is
/// the lead on the branch that is checked out, erin on `side`.
struct TwoBranches {
    sandbox: Sandbox,
    /// The short ids of the commit the branches part at and of the commit
    /// of each branch.
    base: String,
    ours: String,
    theirs: String,
    /// The policy of `side`.
    with_erin: String,
    /// The lines of the chief's record file with the acceptances of both.
    of_both: Vec<String>,
}

fn two_branches_with_a_policy_each() -> TwoBranches {
    let sandbox = committed_with_a_policy();
    let (repo, project) = (sandbox.repo(), sandbox.project());
    let base = sandbox.head();
    let first = policy_version(&project);
    let accept = |policy: &str| {
        write_policy(&project, policy);
        common::accept_parts(
            &project,
            "carol",
            &["role:lead"],
            usize::MAX,
            inka_core::recording::Replaced::Version(first),
        );
        lines_of(&sandbox.records("carol"))
    };
    sandbox.git(&repo, &["branch", "side"]);
    let mut of_both = accept(&FIRST_POLICY.replace("{ alice }", "{ bob }"));
    let ours = sandbox.commit("bob is the lead");
    sandbox.git(&repo, &["checkout", "--quiet", "side"]);
    let with_erin = FIRST_POLICY.replace("{ alice }", "{ erin }");
    let of_side = accept(&with_erin);
    let theirs = sandbox.commit("erin is the lead");
    sandbox.git(&repo, &["checkout", "--quiet", "-"]);
    let of_side: Vec<String> = (of_side.into_iter())
        .filter(|line| !of_both.contains(line))
        .collect();
    of_both.extend(of_side);
    TwoBranches {
        sandbox,
        base,
        ours,
        theirs,
        with_erin,
        of_both,
    }
}

impl TwoBranches {
    /// Merges `commit` into the branch that is checked out, and returns the
    /// short id of the merge: it has the records and the stored versions of
    /// both branches, and the policy of the branch it is made on, or
    /// `policy` when one is given.
    fn merge(&self, commit: &str, policy: Option<&str>) -> String {
        let (sandbox, repo) = (&self.sandbox, self.sandbox.repo());
        sandbox.git(
            &repo,
            &["merge", "--quiet", "--strategy=ours", "--no-commit", commit],
        );
        sandbox.git(
            &repo,
            &["checkout", commit, "--", "argued/records/policies"],
        );
        write_lines(&sandbox.records("carol"), &self.of_both);
        if let Some(policy) = policy {
            write_policy(&sandbox.project(), policy);
        }
        sandbox.commit("merged")
    }
}

#[test]
fn putting_a_formal_version_of_another_branch_in_the_file_fails_eval_and_eval_since() {
    // Arrange: the merge of the two branches keeps the policy of the
    // branch it is made on. A later commit puts the policy of the other
    // branch in the file: it is formal by the records the merge brought,
    // which name the first version.
    let branches = two_branches_with_a_policy_each();
    let (sandbox, project) = (&branches.sandbox, branches.sandbox.project());
    let merged = branches.merge(&branches.theirs, None);
    let of_the_merge = sandbox.evaluated();
    let over_the_merge = sandbox.evaluated_with(&project, &["--since", &branches.base]);
    write_policy(&project, &branches.with_erin);
    let switched = sandbox.commit("erin is the lead after all");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &branches.base]);

    // Assert: the merge and the ordinary change of each branch hold; the
    // switch stops both, named by its commit and its parent.
    assert!(of_the_merge.completed(), "{of_the_merge:?}");
    assert!(over_the_merge.completed(), "{over_the_merge:?}");
    by_eval.stopped_on(&[not_continued("HEAD", "the first parent commit of HEAD")]);
    since.stopped_on(&[not_continued(
        &format!("commit {switched}"),
        &format!("its parent commit {merged}"),
    )]);
}

#[test]
fn a_merge_that_takes_the_policy_of_the_merged_branch_fails_and_one_that_keeps_its_own_holds() {
    // Arrange: `side` merges the other branch and keeps its own policy;
    // the other branch merges `side`, and takes the policy of `side`. The
    // two merges hold the same files.
    let branches = two_branches_with_a_policy_each();
    let (sandbox, repo, project) = (
        &branches.sandbox,
        branches.sandbox.repo(),
        branches.sandbox.project(),
    );
    sandbox.git(&repo, &["checkout", "--quiet", "side"]);
    branches.merge(&branches.ours, None);

    // Act
    let keeping = sandbox.evaluated();
    let over_keeping = sandbox.evaluated_with(&project, &["--since", &branches.base]);
    sandbox.git(&repo, &["checkout", "--quiet", "-"]);
    let taking = branches.merge(&branches.theirs, Some(&branches.with_erin));
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &branches.base]);

    // Assert: the first parent alone says which version is in force.
    assert!(keeping.completed(), "{keeping:?}");
    assert!(over_keeping.completed(), "{over_keeping:?}");
    by_eval.stopped_on(&[not_continued("HEAD", "the first parent commit of HEAD")]);
    since.stopped_on(&[not_continued(
        &format!("commit {taking}"),
        &format!("its first parent commit {}", branches.ours),
    )]);
}

#[test]
fn a_stored_version_committed_with_crlf_is_not_said_to_be_repaired_by_fmt() {
    // Arrange: a project with two stored versions of the policy
    // that have CRLF line endings. HEAD holds the first with them; the
    // second is in the working tree alone.
    let sandbox = Sandbox::new();
    let project = sandbox.project();
    for directory in ["argument", "records/policies"] {
        fs::create_dir_all(project.join(directory)).expect("the directories create");
    }
    fs::write(
        project.join("inka.toml"),
        "[project]\nname = \"argued\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        project.join("argument/main.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: a\n}\n\n\
         fiat a {\n    ```\n    a leaf\n    ```\n}\n",
    )
    .expect("the argument writes");
    let committed = "phases { P0, P1 }\ncurrent P0\n";
    let later = "phases { P0, P1 }\ncurrent P1\n";
    fs::write(project.join("project.inkapolicy"), later).expect("the policy writes");
    let stored = |text: &str| {
        let hash = inka_core::policy::canonical::version_hash(text).to_string();
        let hex = hash.strip_prefix("sha256:").expect("a digest");
        let path = project.join(format!("records/policies/{hex}.inkapolicy"));
        fs::write(&path, text.replace('\n', "\r\n")).expect("the stored version writes");
        path
    };
    let of_head = stored(committed);
    sandbox.commit("a stored version with CRLF line endings");
    let of_the_working_tree = stored(later);
    let name = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .expect("a name")
            .to_owned()
    };

    // Act
    let checked = sandbox
        .inka(&project)
        .args(["check", "."])
        .output()
        .expect("inka runs");
    let stderr = String::from_utf8(checked.stderr).expect("the findings are UTF-8");

    // Assert: `inka fmt` is named for the version it gives LF line endings,
    // and not for the one HEAD holds with CRLF.
    assert_eq!(checked.status.code(), Some(1), "{stderr}");
    let of = |path: &Path| {
        let name = name(path);
        stderr
            .lines()
            .find(|line| line.contains(&name))
            .unwrap_or_else(|| panic!("no error names {name}: {stderr}"))
            .split_once(&format!("{name}: "))
            .expect("a message")
            .1
            .to_owned()
    };
    assert_eq!(
        of(&of_head),
        "the stored version of the policy has CRLF line endings and matches its name with LF: \
         nothing else of it was edited; HEAD holds it with CRLF line endings too, so it was \
         committed with them, and `inka fmt`, which leaves a file as HEAD holds it, does not \
         repair it"
    );
    assert_eq!(
        of(&of_the_working_tree),
        "the stored version of the policy has CRLF line endings, which git's line-ending \
         conversion writes, and matches its name with LF: nothing of it was edited; run \
         `inka fmt` to give it LF line endings again, and add `records/policies/** -text` to \
         `.gitattributes` in the project directory, so that git does not convert it again"
    );

    // Act / Assert: `inka fmt` does as the check said of each.
    sandbox.inka(&project).args(["fmt", "."]).assert().success();
    assert_eq!(
        fs::read_to_string(&of_head).expect("the file reads"),
        committed.replace('\n', "\r\n")
    );
    assert_eq!(
        fs::read_to_string(&of_the_working_tree).expect("the file reads"),
        later
    );
}

/// The first version of the policy of the tests of `eval-clean`: `carol`
/// is the chief, and the phase advances only after a clean evaluation.
const CLEAN_POLICY: &str = "\
role chief { carol }
phases { M0, M1 }
current M0

accept policy {
    require: role(chief)
}

accept policy current {
    require: eval-clean and role(chief)
}
";

/// A repository with one commit: the project, whose policy `CLEAN_POLICY`
/// is formal as a first version, with the manifest `manifest`. No node is
/// accepted. `more` are further files of the project, each by its name and
/// its content.
fn committed_asking_eval_clean(manifest: &str, more: &[(&str, &str)]) -> Sandbox {
    let sandbox = Sandbox::new();
    let project = sandbox.project();
    write_project(&project);
    fs::write(project.join("inka.toml"), manifest).expect("the manifest writes");
    for (name, content) in more {
        fs::write(project.join(name), content).expect("the file writes");
    }
    write_policy(&project, CLEAN_POLICY);
    common::found_policy(&project, "founder");
    sandbox.commit("the project, with its first policy");
    sandbox
}

/// The manifest of a project that names its policy and no other file.
const MANIFEST_WITH_A_POLICY: &str = "[project]\nname = \"argued\"\n\n[values]\nfiles = []\n\n\
                                      [policy]\nfile = \"project.inkapolicy\"\n";

/// Advances the phase in the policy file of the project at `project`, and
/// writes the acceptance of the new `current` by `carol` that names the
/// version `replaced`, past the rules of recording: by hand, or by a tool
/// that does not evaluate.
fn advance_by_hand(project: &Path, replaced: inka_core::hash::ViewHash) {
    use inka_core::record::node::{Frontend, Label};
    use inka_core::record::part::{Part, PartFields, PartRecord};

    write_policy(project, &CLEAN_POLICY.replace("current M0", "current M1"));
    let policy = inka_core::argument::load_argument(project)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
        .policy_canonical
        .expect("the project has a policy");
    let view_hash = (policy.parts.iter())
        .find(|part| part.name == "current")
        .expect("the part")
        .hash;
    let record = PartRecord::new(PartFields {
        part: Part::Current,
        view_hash,
        label: Label::Accept,
        comment: None,
        re: None,
        reviewer: "carol".to_owned(),
        timestamp: "2026-12-07T23:00:00Z".parse().expect("a timestamp"),
        phase: Some("M1".to_owned()),
        until: None,
        policy_hash: Some(replaced.to_string()),
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    inka_core::records::record_on_parts(
        &inka_core::storage::WorkingTree::new(project),
        &inka_core::records::store_dir(project),
        (policy.version, &policy.text),
        &[record],
    )
    .expect("the record is written");
}

/// What is said of the acceptance of `current` in the first line of the
/// file of `carol`, which `commit` adds under a version that asks
/// `eval-clean`, up to what is said of the evaluation. The path is in the
/// separators of the machine; what follows it has slashes of its own.
fn acceptance_of_current(commit: &str) -> String {
    format!(
        "{}: line 1, which {commit} adds, is an acceptance of the part `current` of the policy \
         under a version whose rule asks for a clean evaluation (`eval-clean`), and",
        with_native_separators("./records/carol.jsonl")
    )
}

#[test]
fn an_acceptance_of_current_added_while_the_commit_does_not_evaluate_clean_fails_its_step() {
    // Arrange: the first version asks `eval-clean` of `current`, and no
    // node is accepted. A commit advances the phase with an acceptance of
    // the chief written by hand; the next one changes no record.
    let sandbox = committed_asking_eval_clean(MANIFEST_WITH_A_POLICY, &[]);
    let project = sandbox.project();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    advance_by_hand(&project, policy_version(&project));
    let added = sandbox.commit("the phase advances");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);
    fs::write(project.join("note.txt"), "a note\n").expect("the note writes");
    sandbox.commit("a note");
    let after = sandbox.evaluated();
    let since_the_step = sandbox.evaluated_with(&project, &["--since", &added]);
    let since_before_it = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: both name the line by its file, its number and its commit,
    // with what the evaluation of that commit says first, and stop.
    let refused = |commit: &str| {
        format!(
            "error: {} the argument of {commit} does not pass the evaluation under that \
             version (established 0/3): such an acceptance is recorded only while the \
             evaluation passes\n",
            acceptance_of_current(commit)
        )
    };
    assert_eq!(by_eval.stderr, refused("HEAD"));
    assert_eq!((by_eval.stdout.as_str(), by_eval.code), ("", Some(1)));
    assert_eq!(since.stderr, refused(&format!("commit {added}")));
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
    // It fails the step that adds it and no step after it. The evaluation
    // that then runs trusts the record: the policy is formal, and the
    // argument is not established.
    assert_eq!(after.stderr, "", "{after:?}");
    assert!(
        after.stdout.starts_with("established 0/3\nblame:\n"),
        "{after:?}"
    );
    assert!(
        !after.stdout.contains("the policy is not accepted"),
        "{after:?}"
    );
    assert_eq!(since_the_step, after);
    assert_eq!(since_before_it.stderr, refused(&format!("commit {added}")));
}

#[test]
fn an_acceptance_of_current_added_in_a_commit_that_evaluates_clean_passes() {
    // Arrange: every node is accepted in the commit that advances the
    // phase, in which the acceptance of the chief is written by hand.
    let sandbox = committed_asking_eval_clean(MANIFEST_WITH_A_POLICY, &[]);
    let project = sandbox.project();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    let first = policy_version(&project);
    for id in ["leaf", "other", "root"] {
        sandbox.accept(&project, "alice", id);
    }
    advance_by_hand(&project, first);
    sandbox.commit("the phase advances on an accepted argument");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert
    assert_eq!(
        (
            by_eval.stdout.as_str(),
            by_eval.stderr.as_str(),
            by_eval.code
        ),
        ("established 3/3\n", "", Some(0))
    );
    assert_eq!(since, by_eval);
}

#[test]
fn an_acceptance_of_current_in_a_commit_that_cannot_be_evaluated_is_said_not_to_be_checked() {
    // Arrange: the project imports evidence from a file git ignores, so
    // the commit that advances the phase does not hold it. The working
    // tree does, and evaluates clean.
    let sandbox = committed_asking_eval_clean(
        &format!("{MANIFEST_WITH_A_POLICY}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        &[
            (".gitignore", "evidence.json\n"),
            ("evidence.json", "{ \"v\": 1, \"tests\": [] }\n"),
        ],
    );
    let project = sandbox.project();
    let base = sandbox.git(&sandbox.repo(), &["rev-parse", "--short", "HEAD"]);
    let first = policy_version(&project);
    for id in ["leaf", "other", "root"] {
        sandbox.accept(&project, "alice", id);
    }
    advance_by_hand(&project, first);
    let added = sandbox.commit("the phase advances, without the evidence");

    // Act
    let by_eval = sandbox.evaluated();
    let since = sandbox.evaluated_with(&project, &["--since", &base]);

    // Assert: `inka eval` says that the acceptance was not checked, as a
    // warning, and goes on; under `--since` it is an error. The working
    // tree is not read in the place of the commit.
    let not_checked = |commit: &str| {
        format!(
            "{} {commit} cannot be evaluated (what it holds does not load as a project: cannot \
             read test evidence file `evidence.json`: no such file), so the acceptance was not \
             checked against the history\n",
            acceptance_of_current(commit)
        )
    };
    assert_eq!(by_eval.stderr, format!("warning: {}", not_checked("HEAD")));
    assert_eq!(
        (by_eval.stdout.as_str(), by_eval.code),
        ("established 3/3\n", Some(0))
    );
    assert_eq!(
        since.stderr,
        format!("error: {}", not_checked(&format!("commit {added}")))
    );
    assert_eq!((since.stdout.as_str(), since.code), ("", Some(1)));
}
