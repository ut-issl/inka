//! `inka eval --since <commit> --online`: the signed records added since a
//! commit, held to the issuer's public log and to the clock, against a
//! stand-in for the issuer that serves `GET /log` from rows a test sets.
//! The real issuer is never asked: the binary the tests run trusts the test
//! issuer, and asks only the issuer `INKA_ISSUER_URL` names.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use assert_cmd::Command;
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Provider, sign};
use inka_core::public_log::{GENESIS, Kind, LogRow, certificate_hash};
use inka_core::record::v2::{Record, RecordFields};
use serde_json::json;
use ssh_key::HashAlg;

use common::with_native_separators;

const DAY: u64 = 86_400;

/// The variables of the environment that point git at a repository or at a
/// configuration, which a test must not inherit.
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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

fn instant(seconds: u64) -> String {
    jiff::Timestamp::from_second(i64::try_from(seconds).expect("a time"))
        .expect("a time")
        .to_string()
}

/// The issuer's `GET /log`, on a port of this machine, until the test ends.
struct Issuer {
    url: String,
    rows: Arc<Mutex<Vec<LogRow>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Issuer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let rows = Arc::new(Mutex::new(Vec::new()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (served, heard) = (Arc::clone(&rows), Arc::clone(&asked));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                answer(stream, &served, &heard);
            }
        });
        Self { url, rows, asked }
    }

    /// Appends a row for the certificate of `record` to the log.
    fn log_certificate(&self, record: &Record) {
        let signature = record.signature().expect("signed");
        self.append(certificate_hash(&signature.cert), &signature.key_id);
    }

    /// Appends a stop of the key that signed `record` to the log.
    fn log_stop(&self, record: &Record) {
        self.append(None, &record.signature().expect("signed").key_id);
    }

    fn append(&self, certificate_hash: Option<String>, key_fingerprint: &str) {
        let mut rows = self.rows.lock().expect("the rows");
        let previous = rows.last();
        let row = LogRow {
            seq: previous.map_or(1, |row| row.seq + 1),
            kind: Some(if certificate_hash.is_some() {
                Kind::Certificate
            } else {
                Kind::Stop
            }),
            certificate_hash,
            key_fingerprint: key_fingerprint.to_owned(),
            date: "2026-12-20".to_owned(),
            previous_hash: previous.map_or_else(|| GENESIS.to_owned(), LogRow::hash),
        };
        rows.push(row);
    }

    /// The paths asked, in order.
    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("the requests").clone()
    }
}

/// Answers one request: `GET /log?after=<n>&limit=<m>` with the rows after
/// `n`, `m` at most, and `next_after` when the page is full.
fn answer(stream: TcpStream, rows: &Mutex<Vec<LogRow>>, asked: &Mutex<Vec<String>>) {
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
            Ok(_) => {}
        }
    }
    let path = first
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    asked.lock().expect("the requests").push(path.clone());
    let query = path
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or_default();
    let number = |name: &str| -> u64 {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    };
    let (after, limit) = (number("after"), number("limit"));
    let body = if path.starts_with("/log?") {
        let rows = rows.lock().expect("the rows");
        let page: Vec<&LogRow> = rows
            .iter()
            .filter(|row| row.seq > after)
            .take(usize::try_from(limit).expect("a limit"))
            .collect();
        let next_after = (u64::try_from(page.len()).expect("a length") == limit)
            .then(|| page.last().map(|row| row.seq))
            .flatten();
        let page: Vec<_> = page
            .iter()
            .map(|row| {
                json!({
                    "seq": row.seq,
                    "kind": match row.kind {
                        Some(Kind::Stop) => "stop",
                        _ => "certificate",
                    },
                    "certificate_hash": row.certificate_hash,
                    "key_fingerprint": row.key_fingerprint,
                    "date": row.date,
                    "previous_hash": row.previous_hash,
                })
            })
            .collect();
        json!({ "rows": page, "next_after": next_after }).to_string()
    } else {
        json!({ "error": "not_found", "message": "no such route" }).to_string()
    };
    let status = if path.starts_with("/log?") {
        "200 OK"
    } else {
        "404 Not Found"
    };
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A temporary directory with a git repository holding a project, and what
/// keeps the machine's configuration away from it.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    /// A repository whose first commit is a project where `leaf` and
    /// `other` are taken as given.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let sandbox = Self { dir };
        for name in ["home", "hooks", "template", "repo"] {
            fs::create_dir(sandbox.root().join(name)).expect("a directory creates");
        }
        fs::write(sandbox.root().join("gitconfig"), "").expect("the configuration writes");
        let template = format!("--template={}", sandbox.root().join("template").display());
        sandbox.git(&["init", "--quiet", &template, "."]);
        let project = sandbox.project();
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
        sandbox
    }

    fn root(&self) -> PathBuf {
        self.dir.path().to_owned()
    }

    fn project(&self) -> PathBuf {
        self.root().join("repo/argued")
    }

    fn environment(&self) -> Vec<(&'static str, PathBuf)> {
        let root = self.root();
        vec![
            ("HOME", root.join("home")),
            ("XDG_CONFIG_HOME", root.join("home")),
            ("GIT_CONFIG_GLOBAL", root.join("gitconfig")),
            ("GIT_CONFIG_SYSTEM", root.join("gitconfig")),
            ("GIT_CONFIG_NOSYSTEM", PathBuf::from("1")),
            ("GIT_CEILING_DIRECTORIES", root),
        ]
    }

    fn git(&self, arguments: &[&str]) -> String {
        let hooks = format!("core.hooksPath={}", self.root().join("hooks").display());
        let mut command = Process::new("git");
        command.current_dir(self.root().join("repo"));
        for name in INHERITED {
            command.env_remove(name);
        }
        command
            .envs(self.environment())
            .env("GIT_AUTHOR_NAME", "A Reviewer")
            .env("GIT_AUTHOR_EMAIL", "reviewer@example.invalid")
            .env("GIT_COMMITTER_NAME", "A Reviewer")
            .env("GIT_COMMITTER_EMAIL", "reviewer@example.invalid")
            .args(["-c", "user.name=A Reviewer"])
            .args(["-c", "user.email=reviewer@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["-c", "core.autocrlf=false"])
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

    /// Commits everything, and returns the short id of the commit.
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "--short", "HEAD"])
    }

    /// A fresh `inka` command in the project, asking the issuer at `issuer`.
    fn inka(&self, issuer: &str) -> Command {
        let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
        command.current_dir(self.project());
        command.env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        );
        for name in INHERITED {
            command.env_remove(name);
        }
        command
            .envs(self.environment())
            .env("INKA_ISSUER_URL", issuer)
            .env("INKA_GITHUB_URL", format!("{issuer}/github"));
        command
    }

    /// Records an unsigned accept of `id` by `approver`, and returns it.
    fn accept(&self, approver: &str, id: &str) -> Record {
        self.inka("http://127.0.0.1:1")
            .args(["review", "--as", approver, id, "--accept"])
            .assert()
            .success();
        let lines = self.lines(approver);
        Record::from_line(lines.last().expect("a line")).expect("a record")
    }

    fn records(&self, approver: &str) -> PathBuf {
        self.project().join(format!("records/{approver}.jsonl"))
    }

    fn lines(&self, approver: &str) -> Vec<String> {
        fs::read_to_string(self.records(approver))
            .expect("the file reads")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Replaces the last line of `approver`'s records with `record`.
    fn replace_last(&self, approver: &str, record: &Record) {
        let mut lines = self.lines(approver);
        let last = lines.last_mut().expect("a line");
        *last = serde_json::to_string(record).expect("JSON");
        fs::write(self.records(approver), format!("{}\n", lines.join("\n")))
            .expect("the file writes");
    }

    /// An accept of `id` by `approver`, signed with device key `device`
    /// at `at` under a certificate valid from `valid_after` to
    /// `valid_before`, in place of the unsigned one recorded.
    fn signed_accept(
        &self,
        approver: &str,
        id: &str,
        device: u8,
        at: u64,
        (valid_after, valid_before): (u64, u64),
    ) -> Record {
        let unsigned = self.accept(approver, id);
        let key = test_issuer::device_key(device);
        let certificate = Grant {
            reviewer: approver,
            provider: Provider::GitHub,
            account: "1001",
            display_name: approver,
            valid_after,
            valid_before,
        }
        .issue(key.public_key(), &test_issuer::current());
        let fields = RecordFields {
            target: unsigned.target().clone(),
            view_hash: unsigned.view_hash(),
            side: unsigned.side(),
            label: unsigned.label(),
            comment: unsigned.comment().map(str::to_owned),
            re: unsigned.re(),
            ancestors: unsigned.ancestors().to_vec(),
            tags: unsigned.tags().to_vec(),
            approver: unsigned.approver().to_owned(),
            timestamp: instant(at).parse().expect("a timestamp"),
            phase: unsigned
                .phase()
                .expect("a record v2 names its phase")
                .to_owned(),
            until: unsigned.until().map(str::to_owned),
            policy_hash: unsigned.policy_hash().map(str::to_owned),
            frontend: unsigned.frontend(),
            signature: None,
        };
        let record = sign(fields, &key, &certificate).expect("the fields make a record");
        self.replace_last(approver, &record);
        record
    }

    /// `inka eval . --since <since>` with `more`, asking the issuer at
    /// `issuer`.
    fn evaluated(&self, issuer: &str, since: &str, more: &[&str]) -> Evaluated {
        let output = self
            .inka(issuer)
            .args(["eval", ".", "--since", since])
            .args(more)
            .output()
            .expect("inka runs");
        Evaluated {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("UTF-8"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Evaluated {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Evaluated {
    /// Whether the evaluation ran to its report and said nothing else:
    /// whatever was checked online passed.
    fn completed(&self) -> bool {
        self.stdout.starts_with("established ") && self.stderr.is_empty()
    }

    /// Asserts that the evaluation stopped on exactly `errors`, each a line
    /// written with `/`, and printed no report.
    fn stopped_on(&self, errors: &[String]) {
        let errors: Vec<String> = errors
            .iter()
            .map(|error| format!("error: {}\n", with_native_separators(error)))
            .collect();
        let errors = errors.concat();
        assert_eq!(self.stderr, errors);
        assert_eq!(self.stdout, "");
        assert_eq!(self.code, Some(1));
    }
}

/// A sandbox whose first commit is the project with no record, and the
/// short id of that commit.
fn based() -> (Sandbox, String) {
    let sandbox = Sandbox::new();
    let base = sandbox.commit("the project");
    (sandbox, base)
}

/// A certificate valid from a day ago for a day.
fn current() -> (u64, u64) {
    (now() - DAY, now() + DAY)
}

fn key_id(record: &Record) -> String {
    record.signature().expect("signed").key_id.clone()
}

#[test]
fn records_in_the_log_and_valid_now_pass_with_the_report_of_since() {
    // Arrange: a signed record the issuer logged, and an unsigned one.
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    let signed = sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());
    issuer.log_certificate(&signed);
    sandbox.accept("bob", "other");
    sandbox.commit("two records");

    // Act
    let online = sandbox.evaluated(&issuer.url, &base, &["--online"]);
    let offline = sandbox.evaluated(&issuer.url, &base, &[]);

    // Assert: the output and exit code are those of --since alone, and the
    // log was read.
    assert_eq!(online, offline);
    assert!(online.completed(), "{online:?}");
    assert_eq!(issuer.asked(), vec!["/log?after=0&limit=100".to_owned()]);
    let json = sandbox.evaluated(&issuer.url, &base, &["--online", "--json"]);
    assert_eq!(json, sandbox.evaluated(&issuer.url, &base, &["--json"]));
}

#[test]
fn an_expired_certificate_with_a_past_timestamp_fails_though_eval_accepts_it() {
    // Arrange: signed 20 days ago under a certificate that ended 10 days
    // ago, which the issuer logged.
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    let ended = now() - 10 * DAY;
    let signed = sandbox.signed_accept(
        "alice",
        "leaf",
        1,
        now() - 20 * DAY,
        (now() - 40 * DAY, ended),
    );
    issuer.log_certificate(&signed);
    sandbox.accept("alice", "other");
    sandbox.commit("records");
    let offline = sandbox.evaluated(&issuer.url, &base, &[]);
    assert!(offline.completed(), "{offline:?}");

    // Act / Assert
    sandbox
        .evaluated(&issuer.url, &base, &["--online"])
        .stopped_on(&[format!(
            "records/alice.jsonl:1: the certificate expired at {}; the change adds a record \
             under a certificate that has expired: rewrite the unmerged branch so that it no \
             longer adds this record, then record the judgement again under a current \
             certificate",
            instant(ended)
        )]);
}

#[test]
fn a_certificate_not_in_the_log_fails() {
    // Arrange: a certificate the issuer never logged, as one made with a
    // leaked issuer key is not, beside one it logged.
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    let logged = sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());
    issuer.log_certificate(&logged);
    sandbox.signed_accept("bob", "other", 2, now() - 60, current());
    sandbox.commit("records");

    // Act / Assert
    sandbox
        .evaluated(&issuer.url, &base, &["--online"])
        .stopped_on(&[
            "records/bob.jsonl:1: the certificate is not in the public log of the issuer"
                .to_owned(),
        ]);
}

#[test]
fn a_record_signed_by_a_stopped_key_fails() {
    // Arrange: the key was certified, and then stopped.
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    let signed = sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());
    issuer.log_certificate(&signed);
    issuer.log_stop(&signed);
    sandbox.commit("a record");

    // Act / Assert
    sandbox
        .evaluated(&issuer.url, &base, &["--online"])
        .stopped_on(&[format!(
            "records/alice.jsonl:1: the key {} was stopped on 2026-12-20",
            key_id(&signed)
        )]);
}

#[test]
fn only_what_was_added_since_the_commit_is_checked_and_without_it_nothing_is_asked() {
    // Arrange: a signed record before the range, which the issuer never
    // logged, and only an unsigned one in the range; no issuer listens.
    let (sandbox, _) = based();
    sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());
    let base = sandbox.commit("a signed record");
    sandbox.accept("bob", "other");
    sandbox.commit("an unsigned record");
    let nowhere = "http://127.0.0.1:1";

    // Act / Assert: nothing is asked, so nothing fails.
    let online = sandbox.evaluated(nowhere, &base, &["--online"]);
    assert_eq!(online, sandbox.evaluated(nowhere, &base, &[]));
    assert!(online.completed(), "{online:?}");
}

#[test]
fn a_record_file_renamed_into_the_store_is_checked() {
    // Arrange: before the range, a record signed under a certificate that
    // has expired sits outside the store; the range renames its file into
    // the store whole, so no commit of the range wrote its line.
    let issuer = Issuer::start();
    let (sandbox, _) = based();
    let ended = now() - 10 * DAY;
    let signed = sandbox.signed_accept(
        "alice",
        "leaf",
        1,
        now() - 20 * DAY,
        (now() - 40 * DAY, ended),
    );
    issuer.log_certificate(&signed);
    let project = sandbox.project();
    fs::create_dir_all(project.join("kept")).expect("the directory is made");
    fs::rename(sandbox.records("alice"), project.join("kept/alice.jsonl"))
        .expect("the file moves out");
    let base = sandbox.commit("a record outside the store");
    sandbox.git(&[
        "mv",
        "argued/kept/alice.jsonl",
        "argued/records/alice.jsonl",
    ]);
    sandbox.commit("the record moved into the store");

    // Act / Assert
    sandbox
        .evaluated(&issuer.url, &base, &["--online"])
        .stopped_on(&[format!(
            "records/alice.jsonl:1: the certificate expired at {}; the change adds a record \
             under a certificate that has expired: rewrite the unmerged branch so that it no \
             longer adds this record, then record the judgement again under a current \
             certificate",
            instant(ended)
        )]);
}

#[test]
fn a_signed_line_in_the_working_tree_alone_is_checked_too() {
    // Arrange: committed nothing after the base.
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());

    // Act / Assert
    sandbox
        .evaluated(&issuer.url, &base, &["--online"])
        .stopped_on(&[
            "records/alice.jsonl:1: the certificate is not in the public log of the issuer"
                .to_owned(),
        ]);
}

#[test]
fn a_log_of_several_pages_is_read_whole() {
    // Arrange: the record's certificate is the last of 150 rows.
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    let signed = sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());
    for n in 0..149_u8 {
        issuer.append(
            Some(format!("{n:02x}").repeat(32)),
            &test_issuer::device_key(n)
                .public_key()
                .fingerprint(HashAlg::Sha256)
                .to_string(),
        );
    }
    issuer.log_certificate(&signed);
    sandbox.commit("a record");

    // Act
    let online = sandbox.evaluated(&issuer.url, &base, &["--online"]);

    // Assert
    assert!(online.completed(), "{online:?}");
    assert_eq!(
        issuer.asked(),
        vec![
            "/log?after=0&limit=100".to_owned(),
            "/log?after=100&limit=100".to_owned(),
        ]
    );
}

#[test]
fn an_issuer_that_does_not_answer_or_a_broken_chain_fails() {
    // Arrange
    let issuer = Issuer::start();
    let (sandbox, base) = based();
    let signed = sandbox.signed_accept("alice", "leaf", 1, now() - 60, current());
    issuer.log_certificate(&signed);
    issuer.log_certificate(&signed);
    sandbox.commit("a record");

    // Act / Assert: no issuer at the address.
    let down = sandbox.evaluated("http://127.0.0.1:1", &base, &["--online"]);
    assert_eq!((down.code, down.stdout.as_str()), (Some(1), ""), "{down:?}");
    assert!(
        down.stderr.starts_with(&format!(
            "error: the records added since `{base}` cannot be checked online: the public log of \
             the issuer cannot be read: it could not be reached: "
        )),
        "{}",
        down.stderr
    );

    // Act / Assert: a row is rewritten, which breaks the chain after it.
    issuer.rows.lock().expect("the rows")[0].date = "2026-12-21".to_owned();
    sandbox
        .evaluated(&issuer.url, &base, &["--online"])
        .stopped_on(&[format!(
            "the records added since `{base}` cannot be checked online: the public log of the \
             issuer is not one chain: row 2 does not follow the row before it"
        )]);
}

#[test]
fn online_needs_since() {
    let sandbox = Sandbox::new();
    sandbox
        .inka("http://127.0.0.1:1")
        .args(["eval", ".", "--online"])
        .assert()
        .code(2)
        .stdout("");
}

/// A certificate of `reviewer` for device key `device`, valid now, with the
/// key it certifies.
fn certified(reviewer: &str, device: u8) -> (ssh_key::PrivateKey, ssh_key::Certificate) {
    let key = test_issuer::device_key(device);
    let (valid_after, valid_before) = current();
    let certificate = Grant {
        reviewer,
        provider: Provider::GitHub,
        account: "1001",
        display_name: reviewer,
        valid_after,
        valid_before,
    }
    .issue(key.public_key(), &test_issuer::current());
    (key, certificate)
}

/// The line of a record v3 by `reviewer`, signed with `key` under
/// `certificate` a minute ago: on the node `fiat:<on>`, or, when `on` is the
/// name of a part of the policy, on that part.
fn line_v3(
    reviewer: &str,
    on: &str,
    (key, certificate): &(ssh_key::PrivateKey, ssh_key::Certificate),
) -> String {
    use inka_core::record::v2::{Frontend, Label};
    use inka_core::record::v3::{NodeFields, Part, PartFields};

    let view_hash = "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
        .parse()
        .expect("a hash");
    let timestamp = instant(now() - 60).parse().expect("a timestamp");
    if let Ok(part) = on.parse::<Part>() {
        let fields = PartFields {
            part,
            view_hash,
            label: Label::Accept,
            comment: None,
            re: None,
            reviewer: reviewer.to_owned(),
            timestamp,
            phase: Some("M0".to_owned()),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        };
        let record = sign(fields, key, certificate).expect("the fields make a record");
        return serde_json::to_string(&record).expect("JSON");
    }
    let fields = NodeFields {
        target: format!("fiat:{on}").parse().expect("a target"),
        view_hash,
        side: inka_core::graph::Side::Pro,
        label: Label::Accept,
        comment: None,
        re: None,
        ancestors: Vec::new(),
        tags: Vec::new(),
        reviewer: reviewer.to_owned(),
        timestamp,
        phase: Some("M0".to_owned()),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    };
    let record = sign(fields, key, certificate).expect("the fields make a record");
    serde_json::to_string(&record).expect("JSON")
}

#[test]
fn in_a_project_of_format_3_the_records_added_on_nodes_and_on_parts_are_checked() {
    // Arrange: a project of format 3. Before the range, alice has a record
    // on a node and one on a part under a certificate the issuer never
    // logged. The range adds, under that certificate, a record on a node;
    // under certificates the issuer logged, a record on a part and one on a
    // node; and a record on a part under another certificate it never
    // logged.
    let issuer = Issuer::start();
    let sandbox = Sandbox::new();
    let project = sandbox.project();
    fs::write(
        project.join("inka.toml"),
        "[project]\nname = \"argued\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        project.join("project.inkapolicy"),
        "phases { M0, M1 }\ncurrent M0\n",
    )
    .expect("the policy writes");
    fs::create_dir(project.join("records")).expect("the store creates");
    let never_logged = certified("alice", 1);
    let logged = certified("alice", 2);
    let bob_s = certified("bob", 3);
    let bob_s_never_logged = certified("bob", 4);
    for (_, certificate) in [&logged, &bob_s] {
        let line = certificate.to_openssh().expect("a certificate line");
        issuer.append(
            certificate_hash(&line),
            &certificate
                .public_key()
                .fingerprint(HashAlg::Sha256)
                .to_string(),
        );
    }
    let before = [
        line_v3("alice", "leaf", &never_logged),
        line_v3("alice", "phases", &never_logged),
    ];
    fs::write(sandbox.records("alice"), format!("{}\n", before.join("\n")))
        .expect("the records write");
    let base = sandbox.commit("a project of format 3 with two signed records");
    let added = [
        line_v3("alice", "current", &logged),
        line_v3("alice", "other", &never_logged),
    ];
    fs::write(
        sandbox.records("alice"),
        format!("{}\n{}\n", before.join("\n"), added.join("\n")),
    )
    .expect("the records write");
    fs::write(
        sandbox.records("bob"),
        format!(
            "{}\n{}\n",
            line_v3("bob", "leaf", &bob_s),
            line_v3("bob", "list", &bob_s_never_logged)
        ),
    )
    .expect("the records write");
    sandbox.commit("four more");

    // Act
    let offline = sandbox.evaluated(&issuer.url, &base, &[]);
    let online = sandbox.evaluated(&issuer.url, &base, &["--online"]);

    // Assert: offline the evaluation reports. Online it stops on the two
    // records added under a certificate that is not in the log, one on a
    // node and one on a part; the lines from before the range, under the
    // same certificate as one of them, are not checked.
    assert!(offline.stdout.starts_with("established "), "{offline:?}");
    let errors: Vec<&str> = online
        .stderr
        .lines()
        .filter(|line| line.starts_with("error: "))
        .collect();
    assert_eq!(
        errors,
        [
            with_native_separators(
                "error: records/alice.jsonl:4: the certificate is not in the public log of the \
                 issuer"
            ),
            with_native_separators(
                "error: records/bob.jsonl:2: the certificate is not in the public log of the \
                 issuer"
            ),
        ]
    );
    assert_eq!(online.stdout, "");
    assert_eq!(online.code, Some(1));
    assert_eq!(issuer.asked(), vec!["/log?after=0&limit=100".to_owned()]);
}
