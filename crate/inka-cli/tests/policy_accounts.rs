//! Subprocess tests for `inka policy accounts`, which rewrites the names in
//! the roles of a policy as `id(...)` (`docs/en/design/cli.md` → Converting
//! names to accounts). GitHub is a stand-in on a port of this machine: the
//! binary the tests run trusts the test issuer, and asks only the API
//! `INKA_GITHUB_API_URL` names.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Output;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use inka_core::identity::Provider;

mod common;

/// A fresh `inka` command bound to the crate's built binary, with no device
/// and no GitHub to ask.
fn inka() -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    command
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .env_remove("INKA_GITHUB_API_URL");
    command
}

/// `root` rests on `leaf`, a `#power` node.
const ARGUMENT: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
     fiat leaf #power {\n    ```\n    the leaf is given\n    ```\n}\n";

/// `carol` is the chief, who accepts the parts of the policy; the leads
/// are two GitHub names and a Google one.
const POLICY: &str = "role chief { carol }\nrole lead { alice, bob, \"dana@example.com\" }\n\n\
     accept policy {\n    require: role(chief)\n}\n\n\
     accept * #power {\n    require: role(lead)\n}\n";

/// The rules of `POLICY`, which a conversion leaves as they are.
const RULES: &str = "accept policy {\n    require: role(chief)\n}\n\n\
     accept * #power {\n    require: role(lead)\n}\n";

/// A project of format 3 with `ARGUMENT` under `POLICY`, formal as a first
/// version by unsigned records.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"accounts\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(dir.path().join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    fs::write(dir.path().join("project.inkapolicy"), POLICY).expect("the policy writes");
    common::found_policy(dir.path(), "founder");
    dir
}

fn policy(dir: &Path) -> String {
    fs::read_to_string(dir.join("project.inkapolicy")).expect("the policy reads")
}

/// `reviewer` accepts the node `target`, signed on a device whose
/// certificate names `account` at `provider`.
fn accept_signed(dir: &Path, reviewer: &str, provider: Provider, account: &str, target: &str) {
    let config = common::device_of(reviewer, provider, account, 0, u64::MAX);
    inka()
        .env("INKA_CONFIG_DIR", config.path())
        .args(["review", "--path"])
        .arg(dir)
        .args([target, "--accept"])
        .assert()
        .success();
}

/// Runs `inka policy accounts --path <dir>` with `args`, GitHub's API being
/// at `api` when one is given.
fn accounts(dir: &Path, api: Option<&str>, args: &[&str]) -> Output {
    let mut command = inka();
    command.args(["policy", "accounts", "--path"]).arg(dir);
    if let Some(api) = api {
        command.env("INKA_GITHUB_API_URL", api);
    }
    command.args(args).output().expect("inka runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("UTF-8")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("UTF-8")
}

/// What `inka eval` prints for `dir`, on both streams.
fn evaluated(dir: &Path) -> String {
    let output = inka()
        .arg("eval")
        .arg(dir)
        .output()
        .expect("inka eval runs");
    format!("{}{}", stdout(&output), stderr(&output))
}

/// GitHub's `GET /users/<login>`, on a port of this machine, until the test
/// ends: the status and the body set for a login, and 404 for any other.
struct GitHub {
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
    headers: Arc<Mutex<Vec<String>>>,
}

impl GitHub {
    fn start(users: &[(&str, u16, &str)]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let users: HashMap<String, (u16, String)> = users
            .iter()
            .map(|&(login, status, body)| (format!("/users/{login}"), (status, body.to_owned())))
            .collect();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let headers = Arc::new(Mutex::new(Vec::new()));
        let (heard, sent) = (Arc::clone(&asked), Arc::clone(&headers));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                answer(stream, &users, &heard, &sent);
            }
        });
        Self {
            url,
            asked,
            headers,
        }
    }

    /// The paths asked, in order.
    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("the requests").clone()
    }

    /// The names of the headers of every request, in lower case.
    fn headers(&self) -> Vec<String> {
        self.headers.lock().expect("the headers").clone()
    }
}

fn answer(
    stream: TcpStream,
    users: &HashMap<String, (u16, String)>,
    asked: &Mutex<Vec<String>>,
    headers: &Mutex<Vec<String>>,
) {
    let mut reader = BufReader::new(stream.try_clone().expect("the stream clones"));
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(0) | Err(_) => break,
            Ok(_) if header == "\r\n" => break,
            Ok(_) => {
                let name = header.split(':').next().unwrap_or_default();
                headers
                    .lock()
                    .expect("the headers")
                    .push(name.to_ascii_lowercase());
            }
        }
    }
    let mut words = first.split_whitespace();
    let method = words.next().unwrap_or_default();
    let path = words.next().unwrap_or_default().to_owned();
    asked
        .lock()
        .expect("the requests")
        .push(format!("{method} {path}"));
    let (status, body) = users
        .get(&path)
        .cloned()
        .unwrap_or((404, r#"{"message":"Not Found"}"#.to_owned()));
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

#[test]
fn a_name_with_a_signed_record_is_converted_without_the_network() {
    // Arrange: alice has signed a record; no one else has.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let records = || fs::read_to_string(path.join("records/alice.jsonl")).expect("alice's records");
    let before = records();
    let files = || {
        fs::read_dir(path.join("records"))
            .expect("the store lists")
            .count()
    };
    let stored = files();

    // Act: no `--online`, and no GitHub the binary could ask.
    let output = accounts(path, None, &[]);

    // Assert: one line for each member, and the name kept as a comment.
    assert!(output.status.success(), "{output:?}");
    assert_eq!(stderr(&output), "");
    assert_eq!(
        stdout(&output),
        "role `chief`: `carol` is left: no record is signed under it; `--online` asks GitHub\n\
         role `lead`: `alice` becomes `id(github:583231)`, from a signed record\n\
         role `lead`: `bob` is left: no record is signed under it; `--online` asks GitHub\n\
         role `lead`: `dana@example.com` is left: no record is signed under it, and Google gives \
         no number for an address\n\
         wrote `project.inkapolicy`: 1 converted, 3 left\n\
         the version in the file is not formal until `role:lead` is accepted again: run `inka \
         review --policy`\n"
    );
    assert_eq!(
        policy(path),
        format!(
            "role chief {{ carol }}\n\n\
             role lead {{\n    // alice\n    id(github:583231),\n    bob,\n    \"dana@example.com\"\n}}\n\n\
             {RULES}"
        )
    );
    // No record is written.
    assert_eq!(records(), before);
    assert_eq!(files(), stored);
}

#[test]
fn the_converted_role_is_not_formal_until_it_is_accepted_again() {
    // Arrange
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let formal = evaluated(path);
    assert!(!formal.contains("is not formal"), "{formal}");

    // Act: the conversion, then carol, the chief, accepts the role again.
    assert!(accounts(path, None, &["lead"]).status.success());
    let converted = evaluated(path);
    let listed = inka()
        .args(["review", "--policy", "--list", "--path"])
        .arg(path)
        .args(["--as", "carol"])
        .output()
        .expect("inka review runs");
    inka()
        .args(["review", "--policy", "--path"])
        .arg(path)
        .args(["--as", "carol", "role:lead", "--accept"])
        .assert()
        .success();
    let accepted = evaluated(path);

    // Assert: the role is the one part that changed.
    assert!(converted.contains("is not formal"), "{converted}");
    let listed = stdout(&listed);
    assert!(listed.contains("parts that changed: 1\n"), "{listed}");
    assert!(listed.contains("[1/1] role:lead ── changed"), "{listed}");
    assert!(
        listed.contains("+     // alice\n+     id(github:583231)\n"),
        "{listed}"
    );
    assert!(!accepted.contains("is not formal"), "{accepted}");
}

#[test]
fn online_a_github_name_without_a_record_is_converted_and_a_google_name_is_not() {
    // Arrange: GitHub knows alice by the number of her records, and bob;
    // it knows no carol.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let github = GitHub::start(&[
        ("alice", 200, r#"{"login":"alice","id":583231}"#),
        ("bob", 200, r#"{"login":"bob","id":42,"type":"User"}"#),
    ]);

    // Act
    let output = accounts(path, Some(&github.url), &["--online"]);

    // Assert
    assert!(output.status.success(), "{output:?}");
    assert_eq!(stderr(&output), "");
    assert_eq!(
        stdout(&output),
        "role `chief`: `carol` is left: no record is signed under it, and GitHub knows no such \
         login\n\
         role `lead`: `alice` becomes `id(github:583231)`, from a signed record\n\
         role `lead`: `bob` becomes `id(github:42)`, from GitHub\n\
         role `lead`: `dana@example.com` is left: no record is signed under it, and Google gives \
         no number for an address\n\
         wrote `project.inkapolicy`: 2 converted, 2 left\n\
         the version in the file is not formal until `role:lead` is accepted again: run `inka \
         review --policy`\n"
    );
    assert_eq!(
        policy(path),
        format!(
            "role chief {{ carol }}\n\n\
             role lead {{\n    // alice\n    id(github:583231),\n    // bob\n    id(github:42),\n    \
             \"dana@example.com\"\n}}\n\n{RULES}"
        )
    );
    // Each GitHub name is asked once, and the Google name never; a request
    // carries no token and no cookie.
    assert_eq!(
        github.asked(),
        ["GET /users/carol", "GET /users/alice", "GET /users/bob"]
    );
    let headers = github.headers();
    assert!(headers.contains(&"user-agent".to_owned()), "{headers:?}");
    assert!(
        !headers
            .iter()
            .any(|name| name == "authorization" || name == "cookie"),
        "{headers:?}"
    );
}

#[test]
fn a_google_name_is_converted_from_its_record() {
    // Arrange
    let dir = project();
    let path = dir.path();
    accept_signed(
        path,
        "dana@example.com",
        Provider::Google,
        "1234567890",
        "leaf",
    );

    // Act
    let output = accounts(path, None, &["lead"]);

    // Assert
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains(
            "role `lead`: `dana@example.com` becomes `id(google:1234567890)`, from a signed \
             record\n"
        ),
        "{output:?}"
    );
    assert!(
        policy(path).contains("    // dana@example.com\n    id(google:1234567890)\n"),
        "{}",
        policy(path)
    );
}

#[test]
fn a_name_whose_numbers_disagree_is_left_with_both_and_the_others_are_converted() {
    // Arrange: the records hold alice as one account, and GitHub names
    // another under that login now.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let github = GitHub::start(&[
        ("alice", 200, r#"{"id":999}"#),
        ("bob", 200, r#"{"id":42}"#),
    ]);

    // Act
    let output = accounts(path, Some(&github.url), &["lead", "--online"]);

    // Assert: it fails with 1, having converted bob.
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        stdout(&output),
        "role `lead`: `alice` is left: the numbers disagree: the signed records name \
         `id(github:583231)`, and GitHub names `id(github:999)`\n\
         role `lead`: `bob` becomes `id(github:42)`, from GitHub\n\
         role `lead`: `dana@example.com` is left: no record is signed under it, and Google gives \
         no number for an address\n\
         wrote `project.inkapolicy`: 1 converted, 2 left\n\
         the version in the file is not formal until `role:lead` is accepted again: run `inka \
         review --policy`\n"
    );
    assert_eq!(
        stderr(&output),
        "error: the numbers disagree for `alice`: a name that passed to another account is not \
         converted\n"
    );
    assert_eq!(
        policy(path),
        format!(
            "role chief {{ carol }}\n\n\
             role lead {{\n    alice,\n    // bob\n    id(github:42),\n    \"dana@example.com\"\n}}\n\n\
             {RULES}"
        )
    );
}

#[test]
fn two_accounts_in_the_records_under_one_name_leave_it_and_fail() {
    // Arrange: two accounts have signed as alice.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    accept_signed(path, "alice", Provider::GitHub, "999", "root");

    // Act
    let output = accounts(path, None, &["lead"]);

    // Assert: nothing is converted, so nothing is written.
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let said = stdout(&output);
    assert!(
        said.starts_with(
            "role `lead`: `alice` is left: the numbers disagree: the signed records name \
             `id(github:583231)` and `id(github:999)`\n"
        ),
        "{said}"
    );
    assert!(
        said.ends_with("nothing was converted: `project.inkapolicy` is not written\n"),
        "{said}"
    );
    assert_eq!(policy(path), POLICY);
}

#[test]
fn a_role_the_policy_does_not_declare_is_an_error_and_nothing_is_written() {
    // Arrange
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");

    // Act: one role that is declared, and one that is not.
    let output = accounts(path, None, &["lead", "crew"]);

    // Assert
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(stdout(&output), "");
    assert_eq!(
        stderr(&output),
        "error: the policy declares no role `crew`\n"
    );
    assert_eq!(policy(path), POLICY);
}

#[test]
fn only_the_roles_named_are_converted() {
    // Arrange: carol and alice have each signed a record.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    accept_signed(path, "carol", Provider::GitHub, "7", "leaf");

    // Act
    let output = accounts(path, None, &["chief"]);

    // Assert: a role of one member is laid out with its comment.
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        policy(path),
        format!(
            "role chief {{\n    // carol\n    id(github:7)\n}}\n\n\
             role lead {{ alice, bob, \"dana@example.com\" }}\n\n{RULES}"
        )
    );
}

#[test]
fn a_github_that_does_not_answer_fails_the_command_and_nothing_is_written() {
    // Arrange: a port nothing listens on, and a GitHub that limits the
    // rate of requests.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        format!("http://{}", listener.local_addr().expect("an address"))
    };
    let limited = GitHub::start(&[("alice", 403, r#"{"message":"API rate limit exceeded"}"#)]);

    // Act
    let unreachable = accounts(path, Some(&closed), &["lead", "--online"]);
    let refused = accounts(path, Some(&limited.url), &["lead", "--online"]);
    let unset = accounts(path, None, &["lead", "--online"]);

    // Assert
    for output in [&unreachable, &refused, &unset] {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(stdout(output), "");
    }
    let said = stderr(&unreachable);
    assert!(
        said.starts_with(
            "error: GitHub cannot be asked for the account of `alice`: it could not be reached: "
        ) && said.ends_with("; nothing is written\n"),
        "{said}"
    );
    assert_eq!(
        stderr(&refused),
        "error: GitHub cannot be asked for the account of `alice`: it answered with the status \
         403; nothing is written\n"
    );
    // The binary the tests run never reaches the real GitHub.
    assert_eq!(
        stderr(&unset),
        "error: GitHub cannot be asked for the account of `alice`: this build of inka trusts the \
         test issuer, and asks only the GitHub API that INKA_GITHUB_API_URL names; it is not \
         set; nothing is written\n"
    );
    assert_eq!(policy(path), POLICY);
}

#[test]
fn a_project_without_a_policy_is_refused() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"plain\"\nformat = 3\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(dir.path().join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");

    // Act
    let output = accounts(dir.path(), None, &[]);

    // Assert
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(stdout(&output), "");
    assert_eq!(
        stderr(&output),
        "error: the project has no policy: `inka policy accounts` converts the names in the \
         roles of the policy that [policy] names in a project of format 3\n"
    );
}
