//! Subprocess tests for `eval-clean` (`docs/en/design/cli.md` → Reviewing
//! the policy, A clean evaluation before the phase advances): `inka check`
//! on a rule that cannot ask it, and `inka review --policy` on an
//! acceptance of a new `current` while the evaluation fails, once it
//! passes, and after the argument is edited again. The check against the
//! history is in `history.rs`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;

mod common;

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

/// `root` rests on `cell`.
const ARGUMENT: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: cell\n}\n\n\
     fiat cell {\n    ```\n    the cell\n    ```\n}\n";

/// `carol` is the chief, who accepts the parts of the policy, and the
/// phase advances only after a clean evaluation.
const FIRST: &str = "role chief { carol }\nphases { draft, pdr }\ncurrent draft\n\n\
     accept policy {\n    require: role(chief)\n}\n\n\
     accept policy current {\n    require: eval-clean and role(chief)\n}\n";

/// A project with `ARGUMENT` under the policy `policy`, not accepted yet.
fn project_with(policy: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"phases\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(dir.path().join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    write(dir.path(), policy);
    dir
}

/// A project with `ARGUMENT` under the policy `FIRST`, formal as a first
/// version. No node is accepted.
fn project() -> tempfile::TempDir {
    let dir = project_with(FIRST);
    common::found_policy(dir.path(), "founder");
    dir
}

fn write(dir: &Path, policy: &str) {
    fs::write(dir.join("project.inkapolicy"), policy).expect("the policy writes");
}

/// The hash of the version of the policy in the file of `dir`.
fn version(dir: &Path) -> String {
    let argument = inka_core::argument::load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
    let policy = argument.policy_canonical.expect("a policy");
    policy.version.to_string()
}

/// What a run of `inka` with `args` gave: its exit code, what it printed
/// and what it said.
fn run(args: &[&str], dir: &Path) -> (Option<i32>, String, String) {
    let output = inka()
        .args(args)
        .arg("--path")
        .arg(dir)
        .output()
        .expect("inka runs");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("UTF-8"),
        String::from_utf8(output.stderr).expect("UTF-8"),
    )
}

/// `inka eval` of the project at `dir`.
fn evaluated(dir: &Path) -> (Option<i32>, String, String) {
    let output = inka().arg("eval").arg(dir).output().expect("inka runs");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("UTF-8"),
        String::from_utf8(output.stderr).expect("UTF-8"),
    )
}

/// Every file under `records/` of `dir`, with its content.
fn store(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn below(directory: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(directory).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                below(&path, files);
            } else {
                let content = fs::read(&path).expect("the file reads");
                files.insert(path, content);
            }
        }
    }
    let mut files = BTreeMap::new();
    below(&dir.join("records"), &mut files);
    files
}

#[test]
fn check_rejects_eval_clean_where_it_cannot_be_asked_at_the_predicate() {
    // Arrange: a rule on nodes asks it.
    let dir = project_with(&format!(
        "{FIRST}\naccept fiat * {{\n    require: any(1) or eval-clean\n}}\n"
    ));

    // Act
    let output = inka()
        .arg("check")
        .arg(dir.path())
        .output()
        .expect("inka runs");
    let said = common::with_forward_slashes(&String::from_utf8(output.stderr).expect("UTF-8"));

    // Assert: one error, at the predicate; the rule on `current` is not
    // reported.
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(
        said.contains(
            "Error: only a rule on the part `current` of the policy (`accept policy current`) \
             can ask for `eval-clean`: it asks that the evaluation passed when the acceptance \
             of a new `current` was recorded"
        ),
        "{said}"
    );
    assert!(said.contains("project.inkapolicy:14:24"), "{said}");
    assert_eq!(said.matches("Error:").count(), 1, "{said}");
}

#[test]
fn a_new_current_is_refused_while_the_evaluation_fails_recorded_once_it_passes_and_then_kept() {
    // Arrange: the first version is formal, no node is accepted, and the
    // phase is advanced in the file.
    let dir = project();
    let path = dir.path();
    let base = version(path);
    write(path, &FIRST.replace("current draft", "current pdr"));
    let before = store(path);

    // Act: the list of the parts, and the chief's acceptance.
    let (_, listed, _) = run(&["review", "--policy", "--as", "carol", "--list"], path);
    let accept = ["review", "--policy", "--as", "carol", "current", "--accept"];
    let (code, printed, refused) = run(&accept, path);

    // Assert: the list says that `eval-clean` is missing; the acceptance is
    // refused for the rule, with what is not established, and nothing is
    // written.
    assert!(
        listed.contains(
            "   current: the acceptances do not meet the rule `accept policy current` of that \
             version; the acceptances do not meet the rule `accept policy` of that version; \
             `eval-clean` is not met: no acceptance of it is recorded yet, and one is recorded \
             only while the evaluation passes\n"
        ),
        "{listed}"
    );
    assert_eq!((code, printed.as_str()), (Some(1), ""));
    assert_eq!(
        refused,
        format!(
            "error: the acceptance of `current` is not recorded: a rule of the version {base}, \
             which it replaces, asks for a clean evaluation (`eval-clean`), and the evaluation \
             under that version does not pass: established 0/2; blame: fiat:cell: no acceptance \
             covers the current content; objective:root: no acceptance covers the current \
             content\n"
        )
    );
    assert_eq!(store(path), before, "a refusal writes nothing");

    // Act: the argument is accepted, and the chief accepts again.
    for id in ["cell", "root"] {
        let (code, _, said) = run(&["review", "--as", "alice", id, "--accept"], path);
        assert_eq!(code, Some(0), "{said}");
    }
    let (code, recorded, said) = run(&accept, path);
    let formal = evaluated(path);

    // Assert: recorded, and the new version is formal: the evaluation is
    // clean.
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(
        recorded,
        format!("recorded accept of current, replacing version {base} in records/carol.jsonl\n")
    );
    assert_eq!(
        (formal.0, formal.1.as_str()),
        (Some(0), "established 2/2\n")
    );

    // Act: the argument is edited, and no longer evaluates clean.
    fs::write(
        path.join("argument").join("arg.inka"),
        ARGUMENT.replace("the cell", "another cell"),
    )
    .expect("the argument writes");
    let (code, report, said) = evaluated(path);

    // Assert: the argument is not established, and the policy is still
    // accepted: the phase that was advanced is not taken back.
    assert_eq!(code, Some(1), "{said}");
    assert!(report.starts_with("established 0/2\nblame:\n"), "{report}");
    assert!(!report.contains("the policy is not accepted"), "{report}");
}
