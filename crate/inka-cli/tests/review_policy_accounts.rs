//! Subprocess tests for who each `id(...)` of a role is, as `inka review
//! --policy` shows it (`docs/en/design/cli.md` → Reviewing the policy): the
//! names the signed records carry for the account, the name GitHub gives
//! with `--online`, and a comment beside the member that names someone
//! else. GitHub is a stand-in on a port of this machine: the binary the
//! tests run trusts the test issuer, and asks only the API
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

/// `carol` is the chief, who accepts the parts of the policy, and the
/// leads are named by name.
const FIRST: &str = "role chief { carol }\nrole lead { alice, bob }\n\n";

/// The leads by account: `alice`'s under her name, `bob`'s under a comment
/// that says `erin`, one no record is signed by, and one of Google.
const BY_ACCOUNT: &str = "role chief { carol }\n\nrole lead {\n    // alice\n    \
     id(github:583231),\n    // the second lead\n    // erin\n    id(github:42),\n    \
     // gina\n    id(github:9),\n    id(google:7)\n}\n\n";

const RULES: &str = "accept policy {\n    require: role(chief)\n}\n\n\
     accept * #power {\n    require: role(lead)\n}\n";

/// A project of format 3 with `ARGUMENT` under `FIRST`, formal as a first
/// version, whose leaf `alice` and `bob` accepted signed, and whose policy
/// in the file then names the leads by account.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let path = dir.path();
    fs::write(
        path.join("inka.toml"),
        "[project]\nname = \"who\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::create_dir(path.join("argument")).expect("the argument directory creates");
    fs::write(path.join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    write(path, FIRST);
    common::found_policy(path, "founder");
    accept_signed(path, "alice", "583231");
    accept_signed(path, "bob", "42");
    write(path, BY_ACCOUNT);
    dir
}

fn write(dir: &Path, roles: &str) {
    fs::write(dir.join("project.inkapolicy"), format!("{roles}{RULES}"))
        .expect("the policy writes");
}

/// `reviewer` accepts the leaf, signed on a device whose certificate names
/// the GitHub account `account`.
fn accept_signed(dir: &Path, reviewer: &str, account: &str) {
    let config = common::device_of(reviewer, Provider::GitHub, account, 0, u64::MAX);
    inka()
        .env("INKA_CONFIG_DIR", config.path())
        .args(["review", "--path"])
        .arg(dir)
        .args(["leaf", "--accept"])
        .assert()
        .success();
}

/// Runs `inka review --policy --path <dir> --as carol` with `args`,
/// GitHub's API being at `api` when one is given.
fn review(dir: &Path, api: Option<&str>, args: &[&str]) -> Output {
    let mut command = inka();
    command
        .args(["review", "--policy", "--path"])
        .arg(dir)
        .args(["--as", "carol"]);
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

/// The lines of `said` that say who an account is.
fn members(said: &str) -> Vec<&str> {
    said.lines()
        .filter(|line| line.starts_with("id("))
        .collect()
}

/// The records of the store of `dir`, every file in one text.
fn records(dir: &Path) -> String {
    let mut files: Vec<_> = fs::read_dir(dir.join("records"))
        .expect("the store lists")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    files.sort();
    files
        .iter()
        .map(|file| fs::read_to_string(file).expect("the records read"))
        .collect()
}

/// GitHub's `GET /user/<number>`, on a port of this machine, until the test
/// ends: the status and the body set for a number, and 404 for any other.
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
            .map(|&(number, status, body)| (format!("/user/{number}"), (status, body.to_owned())))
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
fn an_account_other_than_the_name_in_its_comment_is_shown_as_a_mismatch() {
    // Arrange
    let dir = project();
    let before = records(dir.path());

    // Act: without the network, the list alone and with `--verbose`.
    let listed = review(dir.path(), None, &["--list"]);
    let verbose = review(dir.path(), None, &["--list", "--verbose"]);

    // Assert: the members come in the order of the canonical text, as the
    // difference above them has them. The account that signed as `alice`
    // is shown plainly; the one whose comment says `erin` signed as `bob`.
    for output in [&listed, &verbose] {
        assert!(output.status.success(), "{output:?}");
        let said = stdout(output);
        assert!(said.contains("role:lead"), "{said}");
        assert_eq!(
            members(&said),
            [
                "id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`",
                "id(github:583231): `alice`, from a signed record",
                "id(github:9): nothing is known of this account: no record is signed by it; \
                 `--online` asks GitHub",
                "id(google:7): nothing is known of this account: no record is signed by it, and \
                 its provider is not asked",
            ],
            "{said}"
        );
    }
    assert_eq!(records(dir.path()), before);
}

#[test]
fn online_github_is_asked_who_each_of_its_accounts_is() {
    // Arrange: GitHub knows the three accounts under the names of the
    // records and of the comment, and then the second under the name of
    // the comment, and none of the others.
    let dir = project();
    let github = GitHub::start(&[
        ("583231", 200, r#"{"login":"alice","id":583231}"#),
        ("42", 200, r#"{"login":"bob","id":42}"#),
        ("9", 200, r#"{"login":"Gina","id":9}"#),
    ]);
    let renamed = GitHub::start(&[("42", 200, r#"{"login":"erin","id":42}"#)]);

    // Act
    let known = review(dir.path(), Some(&github.url), &["--list", "--online"]);
    let other = review(dir.path(), Some(&renamed.url), &["--list", "--online"]);

    // Assert: each GitHub account is asked once, without a token, and the
    // Google one is not.
    assert!(known.status.success(), "{known:?}");
    assert_eq!(
        members(&stdout(&known)),
        [
            "id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`, \
             and GitHub names `bob`",
            "id(github:583231): `alice`, from a signed record; `alice`, from GitHub",
            "id(github:9): `Gina`, from GitHub",
            "id(google:7): nothing is known of this account: no record is signed by it, and \
             its provider is not asked",
        ]
    );
    assert_eq!(
        github.asked(),
        ["GET /user/42", "GET /user/583231", "GET /user/9"]
    );
    assert!(!github.headers().contains(&"authorization".to_owned()));
    // The account that signed as `bob` holds the name `erin` now: the
    // comment gives one of its names. An account GitHub does not know is
    // known by its records, or not at all.
    assert!(other.status.success(), "{other:?}");
    assert_eq!(
        members(&stdout(&other)),
        [
            "id(github:42): `bob`, from a signed record; `erin`, from GitHub",
            "id(github:583231): `alice`, from a signed record; GitHub knows no such account",
            "id(github:9): nothing is known of this account: no record is signed by it, and \
             GitHub knows no such account",
            "id(google:7): nothing is known of this account: no record is signed by it, and \
             its provider is not asked",
        ]
    );
}

#[test]
fn a_github_that_does_not_answer_fails_the_command_and_nothing_is_shown() {
    // Arrange: a port nothing listens on, and a GitHub that limits the
    // rate of requests.
    let dir = project();
    let before = records(dir.path());
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        format!("http://{}", listener.local_addr().expect("an address"))
    };
    let limited = GitHub::start(&[("42", 403, r#"{"message":"API rate limit exceeded"}"#)]);

    // Act
    let unreachable = review(dir.path(), Some(&closed), &["--list", "--online"]);
    let refused = review(dir.path(), Some(&limited.url), &["--list", "--online"]);
    let unset = review(dir.path(), None, &["--list", "--online"]);

    // Assert
    for output in [&unreachable, &refused, &unset] {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(stdout(output), "");
    }
    let said = stderr(&unreachable);
    assert!(
        said.starts_with(
            "error: GitHub cannot be asked who `id(github:42)` is: it could not be reached: "
        ) && said.ends_with("; nothing is recorded\n"),
        "{said}"
    );
    assert_eq!(
        stderr(&refused),
        "error: GitHub cannot be asked who `id(github:42)` is: it answered with the status \
         403; nothing is recorded\n"
    );
    // The binary the tests run never reaches the real GitHub.
    assert_eq!(
        stderr(&unset),
        "error: GitHub cannot be asked who `id(github:42)` is: this build of inka trusts \
         the test issuer, and asks only the GitHub API that INKA_GITHUB_API_URL names; it is \
         not set; nothing is recorded\n"
    );
    assert_eq!(records(dir.path()), before);
}

#[test]
fn online_is_refused_without_policy_and_with_a_decision() {
    // Arrange
    let dir = project();
    let before = records(dir.path());

    // Act
    let nodes = inka()
        .args(["review", "--list", "--online", "--path"])
        .arg(dir.path())
        .args(["--as", "carol"])
        .output()
        .expect("inka runs");
    let single = review(dir.path(), None, &["role:lead", "--accept", "--online"]);

    // Assert: the command line is refused, and nothing is recorded.
    assert_eq!(nodes.status.code(), Some(2), "{nodes:?}");
    let said = stderr(&nodes);
    assert!(
        said.contains("--online") && said.contains("--policy"),
        "{said}"
    );
    assert_eq!(single.status.code(), Some(2), "{single:?}");
    assert!(stderr(&single).contains("--online"), "{single:?}");
    assert_eq!(records(dir.path()), before);
}
