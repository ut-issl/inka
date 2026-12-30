//! Subprocess tests for `inka policy accounts`, which rewrites the names in
//! the roles of a policy as `id(...)` (`docs/en/design/cli.md` → Converting
//! names to accounts). GitHub is a stand-in on a port of this machine: the
//! binary the tests run trusts the test issuer, and asks only the API
//! `INKA_GITHUB_API_URL` names.
//!
//! The page of a recording `inka serve` offers the same conversion
//! (`POST /api/accounts`): the tests at the end hold the file it writes to
//! the one the command writes.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Output, Stdio};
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

/// A project with `ARGUMENT` under `POLICY`, formal as a first
/// version by unsigned records.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"accounts\"\n\n[values]\nfiles = []\n\n\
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
    let errors = stderr(&output);
    assert!(
        !errors.contains("error:"),
        "inka eval reports and does not fail to read the project: {errors}"
    );
    format!("{}{errors}", stdout(&output))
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
        "[project]\nname = \"plain\"\n\n[values]\nfiles = []\n",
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
         roles of the policy that [policy] names\n"
    );
}

/// A running `inka serve` over a project, stopped when the test drops it.
struct Server {
    process: Child,
    address: String,
}

impl Server {
    /// Starts `inka serve <dir>` with `arguments`, GitHub's API being at
    /// `api` when one is given, and waits for the address it bound.
    fn start(dir: &Path, api: Option<&str>, arguments: &[&str]) -> Self {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_inka"));
        command
            .env(
                "INKA_CONFIG_DIR",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
            )
            .env_remove("INKA_GITHUB_API_URL")
            .arg("serve")
            .arg(dir)
            .args(["--port", "0"])
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(api) = api {
            command.env("INKA_GITHUB_API_URL", api);
        }
        let mut process = command.spawn().expect("the inka binary should start");
        let stderr = process.stderr.take().expect("stderr should be piped");
        let address = BufReader::new(stderr)
            .lines()
            .find_map(|line| {
                line.expect("stderr should be readable")
                    .strip_prefix("inka serve: http://")
                    .map(str::to_owned)
            })
            .expect("the server should report its address");
        Self { process, address }
    }

    /// A server that records as `carol`.
    fn recording(dir: &Path, api: Option<&str>) -> Self {
        Self::start(dir, api, &["--as", "carol"])
    }

    /// Sends one request as a page of this server sends it — addressed to
    /// the server, from its own origin, with `token` when given, computing
    /// with the core of this inka — and
    /// returns the status code and the body.
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: &str) -> (u16, String) {
        self.send_from_core(method, path, token, Some(env!("CARGO_PKG_VERSION")), body)
    }

    /// As [`Server::send`], from a page that states `core` as the version
    /// of inka its core is built from, or states none.
    fn send_from_core(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        core: Option<&str>,
        body: &str,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).expect("the server should accept");
        let token = token.map_or(String::new(), |token| {
            format!("X-Inka-Session: {token}\r\n")
        });
        let core = core.map_or(String::new(), |core| format!("X-Inka-Core: {core}\r\n"));
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\n{token}{core}\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
            address = self.address,
        )
        .expect("the request should send");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("the response should read");
        let (head, body) = response
            .split_once("\r\n\r\n")
            .expect("a response has a header section");
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|status| status.parse().ok())
            .expect("a status code");
        (status, body.to_owned())
    }

    fn json(&self, path: &str) -> serde_json::Value {
        let (code, body) = self.send("GET", path, None, "");
        assert_eq!(code, 200, "{body}");
        serde_json::from_str(&body).expect("JSON")
    }

    /// The token of the session, which a page of this server reads.
    fn token(&self) -> String {
        self.json("/api/session")["reviewer"]["token"]
            .as_str()
            .expect("a recording server")
            .to_owned()
    }

    /// The state of the project as a page reads it now.
    fn state(&self) -> serde_json::Value {
        self.json("/api/files")["state"].clone()
    }

    /// What a page that read the project in `state` sends to convert
    /// `roles`, asking GitHub when `online`; the status and the answer.
    fn convert_on(
        &self,
        state: &serde_json::Value,
        roles: &[&str],
        online: bool,
    ) -> (u16, serde_json::Value) {
        let body = serde_json::json!({ "state": state, "roles": roles, "online": online });
        let (code, answer) = self.send(
            "POST",
            "/api/accounts",
            Some(&self.token()),
            &body.to_string(),
        );
        (
            code,
            serde_json::from_str(&answer).unwrap_or(serde_json::Value::String(answer)),
        )
    }

    /// As [`Server::convert_on`], on the project as it reads now.
    fn convert(&self, roles: &[&str], online: bool) -> (u16, serde_json::Value) {
        self.convert_on(&self.state(), roles, online)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// A copy of the project at `from`, file for file: its records are the
/// same bytes, signatures and instants included.
fn copy_of(from: &Path) -> tempfile::TempDir {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).expect("the directory creates");
        for entry in fs::read_dir(from).expect("the directory lists") {
            let entry = entry.expect("an entry");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("a file type").is_dir() {
                copy(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).expect("the file copies");
            }
        }
    }
    let dir = tempfile::tempdir().expect("a temp dir creates");
    copy(from, dir.path());
    dir
}

/// Every file under the record store of `dir`, with its bytes.
fn store(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).expect("the store lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, found);
            } else {
                let bytes = fs::read(&path).expect("the file reads");
                found.push((path.display().to_string(), bytes));
            }
        }
    }
    let mut found = Vec::new();
    walk(&dir.join("records"), &mut found);
    found.sort();
    found
}

#[test]
fn a_conversion_from_the_page_writes_the_file_the_command_writes_without_the_network() {
    // Arrange: two copies of one project, in which alice has signed a
    // record; no GitHub either could ask.
    let dir = project();
    accept_signed(dir.path(), "alice", Provider::GitHub, "583231", "leaf");
    let copy = copy_of(dir.path());
    let records = store(copy.path());
    let server = Server::recording(copy.path(), None);

    // Act: the command on one, the page on the other, every role.
    let output = accounts(dir.path(), None, &[]);
    let (code, answer) = server.convert(&[], false);

    // Assert: the same bytes, and the data of the lines the command prints.
    assert!(output.status.success(), "{output:?}");
    assert_eq!(code, 200, "{answer}");
    assert_eq!(
        fs::read(copy.path().join("project.inkapolicy")).expect("the policy reads"),
        fs::read(dir.path().join("project.inkapolicy")).expect("the policy reads"),
    );
    assert_eq!(
        policy(copy.path()),
        format!(
            "role chief {{ carol }}\n\n\
             role lead {{\n    // alice\n    id(github:583231),\n    bob,\n    \"dana@example.com\"\n}}\n\n\
             {RULES}"
        )
    );
    assert_eq!(
        answer,
        serde_json::json!({
            "file": "project.inkapolicy",
            "written": true,
            "members": [
                {"role": "chief", "name": "carol", "outcome": {"kind": "no_record"}},
                {"role": "lead", "name": "alice", "outcome":
                    {"kind": "converted", "account": "id(github:583231)", "source": "records"}},
                {"role": "lead", "name": "bob", "outcome": {"kind": "no_record"}},
                {"role": "lead", "name": "dana@example.com", "outcome":
                    {"kind": "no_record_and_not_asked"}},
            ],
            "changed_roles": ["lead"],
        })
    );
    // No record is written, from the page as from the command.
    assert_eq!(store(copy.path()), records);
}

#[test]
fn a_conversion_from_a_page_whose_core_is_of_another_version_writes_nothing() {
    // Arrange: a project the conversion would change, as the test above
    // shows, and a page whose core is not of the server's version, or
    // that says nothing of it.
    let dir = project();
    accept_signed(dir.path(), "alice", Provider::GitHub, "583231", "leaf");
    let before = (policy(dir.path()), store(dir.path()));
    let server = Server::recording(dir.path(), None);
    let body =
        serde_json::json!({ "state": server.state(), "roles": [], "online": false }).to_string();

    for core in [Some("0.0.1"), None] {
        // Act
        let (code, answer) =
            server.send_from_core("POST", "/api/accounts", Some(&server.token()), core, &body);

        // Assert: refused for the core, and neither the policy file nor a
        // record written.
        assert_eq!(code, 403, "{core:?}: {answer}");
        let refusal: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
        assert_eq!(refusal["refused"], "core_version", "{core:?}");
        assert_eq!(
            refusal["server"],
            env!("CARGO_PKG_VERSION"),
            "{core:?}: {refusal}"
        );
        assert_eq!((policy(dir.path()), store(dir.path())), before, "{core:?}");
    }

    // The same request from a page of the server's own core converts.
    let (code, answer) = server.send("POST", "/api/accounts", Some(&server.token()), &body);
    assert_eq!(code, 200, "{answer}");
    assert_ne!(policy(dir.path()), before.0);
}

#[test]
fn a_conversion_from_the_page_that_asks_github_writes_the_file_the_command_writes_online() {
    // Arrange: alice has a record, and GitHub knows alice and bob.
    let dir = project();
    accept_signed(dir.path(), "alice", Provider::GitHub, "583231", "leaf");
    let copy = copy_of(dir.path());
    let records = store(copy.path());
    let users = [
        ("alice", 200, r#"{"id":583231}"#),
        ("bob", 200, r#"{"id":42}"#),
    ];
    let (for_command, for_server) = (GitHub::start(&users), GitHub::start(&users));
    let server = Server::recording(copy.path(), Some(&for_server.url));

    // Act: one role, online, both ways.
    let output = accounts(dir.path(), Some(&for_command.url), &["lead", "--online"]);
    let (code, answer) = server.convert(&["lead"], true);

    // Assert: the same bytes, from the same questions.
    assert!(output.status.success(), "{output:?}");
    assert_eq!(code, 200, "{answer}");
    assert_eq!(
        fs::read(copy.path().join("project.inkapolicy")).expect("the policy reads"),
        fs::read(dir.path().join("project.inkapolicy")).expect("the policy reads"),
    );
    assert_eq!(
        policy(copy.path()),
        format!(
            "role chief {{ carol }}\n\n\
             role lead {{\n    // alice\n    id(github:583231),\n    // bob\n    id(github:42),\n    \
             \"dana@example.com\"\n}}\n\n\
             {RULES}"
        )
    );
    assert_eq!(for_server.asked(), for_command.asked());
    assert_eq!(for_server.asked(), ["GET /users/alice", "GET /users/bob"]);
    assert_eq!(
        answer["members"][1],
        serde_json::json!({"role": "lead", "name": "bob", "outcome":
            {"kind": "converted", "account": "id(github:42)", "source": "provider"}})
    );
    assert_eq!(store(copy.path()), records);
}

#[test]
fn the_page_asks_github_only_when_it_says_so() {
    // Arrange: a GitHub that knows bob, which the server could ask.
    let dir = project();
    let github = GitHub::start(&[("bob", 200, r#"{"id":42}"#)]);
    let server = Server::recording(dir.path(), Some(&github.url));

    // Act: a request that does not say `online`.
    let body = serde_json::json!({ "state": server.state() }).to_string();
    let (code, answer) = server.send("POST", "/api/accounts", Some(&server.token()), &body);

    // Assert: nothing was asked, so nothing is converted or written.
    assert_eq!(code, 200, "{answer}");
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
    assert_eq!(answer["written"], false);
    assert_eq!(answer["changed_roles"], serde_json::json!([]));
    assert_eq!(github.asked(), Vec::<String>::new());
    assert_eq!(policy(dir.path()), POLICY);
}

#[test]
fn a_name_whose_numbers_disagree_is_left_by_the_page_with_both_numbers() {
    // Arrange: the records hold alice as one account, and GitHub names
    // another under that login now.
    let dir = project();
    accept_signed(dir.path(), "alice", Provider::GitHub, "583231", "leaf");
    let copy = copy_of(dir.path());
    let users = [
        ("alice", 200, r#"{"id":999}"#),
        ("bob", 200, r#"{"id":42}"#),
    ];
    let (for_command, for_server) = (GitHub::start(&users), GitHub::start(&users));
    let server = Server::recording(copy.path(), Some(&for_server.url));

    // Act
    let output = accounts(dir.path(), Some(&for_command.url), &["lead", "--online"]);
    let (code, answer) = server.convert(&["lead"], true);

    // Assert: alice is left with both numbers, and bob is converted, into
    // the file the command wrote.
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(code, 200, "{answer}");
    assert_eq!(
        answer["members"][0],
        serde_json::json!({"role": "lead", "name": "alice", "outcome": {
            "kind": "disagree",
            "records": ["id(github:583231)"],
            "provider": "id(github:999)",
        }})
    );
    assert_eq!(answer["written"], true);
    assert_eq!(answer["changed_roles"], serde_json::json!(["lead"]));
    assert_eq!(policy(copy.path()), policy(dir.path()));
    assert_eq!(
        policy(copy.path()),
        format!(
            "role chief {{ carol }}\n\n\
             role lead {{\n    alice,\n    // bob\n    id(github:42),\n    \"dana@example.com\"\n}}\n\n\
             {RULES}"
        )
    );
}

#[test]
fn a_page_that_read_the_policy_before_it_changed_converts_nothing() {
    // Arrange: a page reads the project, and the policy is edited after.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let server = Server::recording(path, None);
    let state = server.state();
    let edited = POLICY.replace("role lead { alice, bob,", "role lead { alice, erin,");
    fs::write(path.join("project.inkapolicy"), &edited).expect("the policy writes");

    // Act
    let (code, answer) = server.convert_on(&state, &[], false);
    let left = policy(path);
    let (again, _) = server.convert(&[], false);

    // Assert: 409, with the file as the edit left it; a page that reads the
    // project again converts.
    assert_eq!(code, 409, "{answer}");
    assert_eq!(
        answer["message"],
        "project.inkapolicy changed after it was read; nothing was written"
    );
    assert_eq!(left, edited);
    assert_eq!(again, 200);
    assert!(policy(path).contains("id(github:583231)"));
    assert!(policy(path).contains("erin"));
}

#[test]
fn a_read_only_server_converts_nothing() {
    // Arrange: a server started without a reviewer, on a device without a
    // certificate.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let server = Server::start(path, None, &[]);
    let body = serde_json::json!({ "state": server.state(), "roles": [], "online": false });

    // Act
    let (code, answer) = server.send(
        "POST",
        "/api/accounts",
        Some("no-such-token"),
        &body.to_string(),
    );

    // Assert: the route is not there to post to. What answers is whatever
    // answers a path the server does not know, the viewer or the note that
    // there is none, and no conversion.
    assert!(
        serde_json::from_str::<serde_json::Value>(&answer).is_err(),
        "{code} {answer}"
    );
    assert_eq!(policy(path), POLICY);
}

#[test]
fn a_conversion_that_does_not_come_from_the_server_s_own_page_is_refused() {
    // Arrange
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let server = Server::recording(path, None);
    let body = serde_json::json!({ "state": server.state(), "roles": [], "online": false });

    // Act: without the token of the session, and with another, from a page
    // that states the core of this inka, as `send` does.
    let without = server.send("POST", "/api/accounts", None, &body.to_string());
    let wrong = server.send("POST", "/api/accounts", Some("guessed"), &body.to_string());

    // Assert: refused for the token, not for the core.
    let not_own_page = "this request does not come from a page this server served for this run";
    assert_eq!(without, (403, not_own_page.to_owned()));
    assert_eq!(wrong, (403, not_own_page.to_owned()));
    assert_eq!(policy(path), POLICY);
}

#[test]
fn a_github_that_does_not_answer_the_server_is_said_and_nothing_is_written() {
    // Arrange: a GitHub that limits the rate of requests.
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let limited = GitHub::start(&[("alice", 403, r#"{"message":"API rate limit exceeded"}"#)]);
    let server = Server::recording(path, Some(&limited.url));

    // Act
    let (code, answer) = server.convert(&["lead"], true);

    // Assert: in the words of the command.
    assert_eq!(code, 502, "{answer}");
    assert_eq!(
        answer["message"],
        "GitHub cannot be asked for the account of `alice`: it answered with the status 403; \
         nothing is written"
    );
    assert_eq!(policy(path), POLICY);
}

#[test]
fn a_role_the_policy_does_not_declare_is_refused_by_the_server() {
    // Arrange
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let server = Server::recording(path, None);

    // Act
    let (code, answer) = server.convert(&["lead", "crew"], false);

    // Assert
    assert_eq!(code, 422, "{answer}");
    assert_eq!(answer["message"], "the policy declares no role `crew`");
    assert_eq!(policy(path), POLICY);
}

#[test]
fn a_role_that_is_refused_is_named_with_the_escape_of_its_name_as_a_code_point() {
    // Arrange
    let dir = project();
    let path = dir.path();
    accept_signed(path, "alice", Provider::GitHub, "583231", "leaf");
    let before = fs::read(path.join("project.inkapolicy")).expect("the policy reads");

    // Act: a role the policy does not declare, named with an escape sequence.
    let output = accounts(path, None, &["lead", "cr\u{1b}[2Jew"]);

    // Assert: refused as any such role, the name read and not run, and
    // nothing written.
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(stdout(&output), "");
    assert_eq!(
        stderr(&output),
        "error: the policy declares no role `cr<U+001B>[2Jew`\n"
    );
    assert_eq!(
        fs::read(path.join("project.inkapolicy")).expect("the policy reads"),
        before
    );
}
