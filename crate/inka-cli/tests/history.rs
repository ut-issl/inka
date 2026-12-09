//! Subprocess tests for the check of record lines against the git history,
//! which `inka eval` makes in a project of format 2.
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
use serde_json::Value;

use common::{local_fixture, with_native_separators};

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
            // No repository above the sandbox is found, wherever the
            // temporary directory of the machine is.
            ("GIT_CEILING_DIRECTORIES", root),
        ]
    }

    /// Runs git in `dir` and returns what it printed. Panics when it fails.
    fn git(&self, dir: &Path, arguments: &[&str]) -> String {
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
            .args(["-c", "core.autocrlf=false"])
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

/// What every command says first of a project of format 2.
const EXPERIMENTAL: &str = "warning: project format 2 is experimental: what inka does under it changes \
                            between releases until the format is complete\n";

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
        let errors: Vec<String> = errors
            .iter()
            .map(|error| format!("error: {}\n", with_native_separators(error)))
            .collect();
        let errors = errors.concat();
        assert_eq!(self.stderr, format!("{EXPERIMENTAL}{errors}"));
        assert_eq!(self.stdout, "");
        assert_eq!(self.code, Some(1));
    }
}

/// Writes a project of format 2 at `project`: `root` rests on `leaf` and
/// `other`.
fn write_project(project: &Path) {
    fs::create_dir_all(project.join("argument")).expect("the directories create");
    fs::write(
        project.join("inka.toml"),
        "[project]\nname = \"argued\"\nformat = 2\n\n[phases]\norder = [\"M0\", \"M1\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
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
    assert_eq!(before.stderr, EXPERIMENTAL);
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

    // Act: the first line is still a record, of another approval.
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
    assert_eq!(evaluated.stderr, EXPERIMENTAL);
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
    assert_eq!(evaluated.stderr, EXPERIMENTAL);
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
            "{EXPERIMENTAL}error: {}\n",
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
    assert_eq!(evaluated.stderr, EXPERIMENTAL);
}

#[test]
fn a_repository_without_commits_has_nothing_to_compare_and_one_with_a_single_commit_is_checked() {
    // Arrange: a repository with no commit, and records in the working tree.
    let sandbox = Sandbox::new();
    write_project(&sandbox.project());
    sandbox.accept(&sandbox.project(), "alice", "leaf");

    // Act / Assert: the check is made, and holds.
    let unborn = sandbox.evaluated_with(&sandbox.project(), &["--json"]);
    assert_eq!(unborn.stderr, EXPERIMENTAL);
    assert_eq!(history_check(&unborn), Value::from("made"));

    // Act / Assert: so it does on the first commit, which has no parent.
    sandbox.commit("the first commit");
    let first = sandbox.evaluated_with(&sandbox.project(), &["--json"]);
    assert_eq!(first.stderr, EXPERIMENTAL);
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
        format!("{EXPERIMENTAL}{NOT_CHECKED}: the project is not in a git repository\n")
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
        format!("{EXPERIMENTAL}{NOT_CHECKED}: a parent commit of HEAD cannot be read\n")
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
        format!("{EXPERIMENTAL}{NOT_CHECKED}: `git` cannot be run\n")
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
        assert_eq!(first.stderr, EXPERIMENTAL);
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
fn a_project_of_format_1_is_not_checked_and_says_nothing_of_the_history() {
    // Arrange: a project of format 1 in a repository and the same outside
    // one, each with a committed record line deleted.
    let sandbox = Sandbox::new();
    let fixture = local_fixture("unestablished");
    let copy = |project: &Path| {
        for directory in ["argument", "approvals"] {
            fs::create_dir_all(project.join(directory)).expect("the directory creates");
        }
        for file in [
            "inka.toml",
            "evidence.json",
            "argument/main.inka",
            "approvals/iwata.jsonl",
            "approvals/sato.jsonl",
        ] {
            fs::copy(fixture.join(file), project.join(file)).expect("the file copies");
        }
    };
    let inside = sandbox.project();
    let outside = sandbox.root().join("plain");
    copy(&inside);
    copy(&outside);
    sandbox.commit("a project of format 1");
    for project in [&inside, &outside] {
        let records = project.join("approvals/iwata.jsonl");
        let lines = lines_of(&records);
        assert!(lines.len() > 1);
        write_lines(&records, &lines[..lines.len() - 1]);
    }

    for arguments in [&[][..], &["--json"][..]] {
        // Act
        let checked = sandbox.evaluated_with(&inside, arguments);
        let plain = sandbox.evaluated_with(&outside, arguments);

        // Assert: the same bytes with a history and without one, and no
        // word of the check.
        assert_ne!(checked.stdout, "");
        assert_eq!(checked, plain);
        assert!(!checked.stderr.contains("history"), "{}", checked.stderr);
        assert!(
            !checked.stdout.contains("history_check"),
            "{}",
            checked.stdout
        );
    }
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
    assert_eq!(report.stderr, EXPERIMENTAL);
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
        format!("{EXPERIMENTAL}{NOT_CHECKED}: a parent commit of HEAD cannot be read\n")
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
        format!("{EXPERIMENTAL}{NOT_CHECKED}: the commit at HEAD cannot be read\n")
    );
    assert_eq!(evaluated.stdout, before.stdout);
    assert_eq!(
        history_check(&sandbox.evaluated_with(&sandbox.project(), &["--json"])),
        Value::from("not made")
    );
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
            "{EXPERIMENTAL}error: {}\nerror: {}\n",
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
