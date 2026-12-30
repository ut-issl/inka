//! End-to-end tests for `inka serve`: a real process, a real socket, real
//! HTTP.
//!
//! The unit tests in the command drive the router directly; what they cannot
//! show is that the binary binds, reads the right project, and answers a
//! browser. That is the closing condition of the server, so it is tested
//! against both fixture projects here.
//!
//! Requests are written by hand over TCP rather than through an HTTP client:
//! the server exists to answer plain `GET`s, and a dependency to prove it would
//! be a dependency shipped forever for one test.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde_json::Value;

mod common;
use common::{device, local_fixture, valid_device, workspace_fixture};

/// The version of this inka, which the core of a page of its bundle is
/// built from, and which such a page states with what it has written.
const THIS_INKA: &str = env!("CARGO_PKG_VERSION");

/// A running `inka serve`, stopped when the test drops it.
struct Server {
    process: Child,
    address: String,
    /// What the server wrote to stderr before it reported its address.
    startup: String,
}

impl Server {
    /// Starts the server on an operating-system-chosen port and waits until it
    /// reports the address it bound.
    fn start(fixture: &str) -> Self {
        Self::start_in(&workspace_fixture(fixture))
    }

    /// As [`Server::start`], on any project directory.
    fn start_in(project: &Path) -> Self {
        Self::start_with(project, &[])
    }

    /// As [`Server::start_in`], with extra arguments.
    fn start_with(project: &Path, arguments: &[&str]) -> Self {
        Self::start_configured(
            project,
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device")),
            arguments,
        )
    }

    /// As [`Server::start_with`], with `config` as inka's configuration
    /// directory.
    fn start_configured(project: &Path, config: &Path, arguments: &[&str]) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_inka"))
            .env("INKA_CONFIG_DIR", config)
            .arg("serve")
            .arg(project)
            .args(["--port", "0"])
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the inka binary should start");

        let stderr = process.stderr.take().expect("stderr should be piped");
        let mut lines = BufReader::new(stderr).lines();
        let mut startup = String::new();
        let address = loop {
            let line = lines
                .next()
                .expect("the server should report its address")
                .expect("stderr should be readable");
            if let Some(url) = line.strip_prefix("inka serve: http://") {
                break url.to_owned();
            }
            startup.push_str(&line);
            startup.push('\n');
        };

        Self {
            process,
            address,
            startup,
        }
    }

    /// Sends one request and returns the raw response.
    fn request(&self, method: &str, path: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).expect("the server should accept");
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.address
        )
        .expect("the request should send");

        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("the response should read");
        response
    }

    /// The status line and the body of a response, split apart.
    fn get(&self, path: &str) -> (String, String) {
        let response = self.request("GET", path);
        let (head, body) = response
            .split_once("\r\n\r\n")
            .expect("a response has a header section");
        let status = head.lines().next().unwrap_or_default().to_owned();
        (status, body.to_owned())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    /// Sends one request as a page of this server sends it — addressed to
    /// the server, from its own origin, with `token` when given, computing
    /// with the core of this inka — and returns the status code and the
    /// body.
    fn send(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String) {
        self.send_from_core(method, path, token, Some(THIS_INKA), body)
    }

    /// As [`Server::send`], from a page that states `core` as the version
    /// of inka its core is built from, or states none.
    fn send_from_core(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        core: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).expect("the server should accept");
        let body = body.unwrap_or_default();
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
}

/// What a page of a recording server does, with the native core in the
/// place of the core built as Wasm, which answers the same bytes: it reads
/// the session and the snapshot, computes, has the server sign what it wrote
/// when the server signs, and has it written on the snapshot's state.
struct PageOf<'a> {
    server: &'a Server,
    approver: String,
    token: String,
    certificate: Option<String>,
    /// The version of inka the page says its core is built from; `None`
    /// for a page that says none, as a bundle from before the server asked.
    core: Option<String>,
}

impl<'a> PageOf<'a> {
    fn open(server: &'a Server) -> Self {
        let (code, body) = server.send("GET", "/api/session", None, None);
        assert_eq!(code, 200, "{body}");
        let session: Value = serde_json::from_str(&body).expect("the session should be JSON");
        let reviewer = &session["reviewer"];
        Self {
            server,
            approver: reviewer["approver"]
                .as_str()
                .expect("a recording server")
                .to_owned(),
            token: reviewer["token"].as_str().expect("a token").to_owned(),
            certificate: reviewer["certificate"].as_str().map(str::to_owned),
            core: Some(THIS_INKA.to_owned()),
        }
    }

    /// The page, computing with a core that says it is of `core`, or says
    /// nothing.
    fn with_core(mut self, core: Option<&str>) -> Self {
        self.core = core.map(str::to_owned);
        self
    }

    /// The files of the project and the state they were read in.
    fn snapshot(&self) -> (inka_core::files::Files, Value) {
        use ssh_key::encoding::base64::{Base64, Encoding as _};
        let (code, body) = self.server.send("GET", "/api/files", None, None);
        assert_eq!(code, 200, "{body}");
        let snapshot: Value = serde_json::from_str(&body).expect("the snapshot should be JSON");
        let files = snapshot["files"]
            .as_object()
            .expect("a snapshot holds the files")
            .iter()
            .map(|(path, content)| {
                (
                    path.clone(),
                    Base64::decode_vec(content.as_str().expect("base64")).expect("base64"),
                )
            })
            .collect();
        (files, snapshot["state"].clone())
    }

    /// The device of a session that signs, holding its certificate alone.
    fn device(&self) -> Option<inka_core::identity::Device> {
        self.certificate.as_deref().map(|certificate| {
            let issuers = inka_core::identity::Issuers::shipped();
            inka_core::identity::Device::certified(
                inka_core::identity::certificate_of(certificate, issuers)
                    .expect("the certificate holds"),
                issuers,
                u64::try_from(jiff::Timestamp::now().as_second()).expect("after 1970"),
            )
            .expect("the certificate is valid now")
        })
    }

    /// Signs what was appended to each record file of `writes` when the
    /// session signs, writes `writes` on `state`, and returns the status.
    fn write(
        &self,
        files: &inka_core::files::Files,
        state: &Value,
        writes: &inka_core::files::Files,
    ) -> u16 {
        use ssh_key::encoding::base64::{Base64, Encoding as _};
        let mut writes = writes.clone();
        if self.certificate.is_some() {
            for (path, content) in writes.clone() {
                // The record files, as the page has them signed: not the
                // stored views, nor the version of the policy a record on a
                // part stores.
                let is_record_file = path.starts_with("records/")
                    && !path.starts_with("records/views/")
                    && std::path::Path::new(&path)
                        .extension()
                        .is_some_and(|extension| extension == "jsonl");
                if !is_record_file {
                    continue;
                }
                let before = files.get(&path).cloned().unwrap_or_default();
                let appended: Vec<&str> = std::str::from_utf8(&content[before.len()..])
                    .expect("UTF-8")
                    .lines()
                    .collect();
                let (code, body) = self.server.send_from_core(
                    "POST",
                    "/api/sign",
                    Some(&self.token),
                    self.core.as_deref(),
                    Some(&serde_json::json!({ "records": appended }).to_string()),
                );
                if code == 403 {
                    return code;
                }
                assert_eq!(code, 200, "{body}");
                let signed: Value = serde_json::from_str(&body).expect("JSON");
                let mut content = before;
                for line in signed["records"].as_array().expect("records") {
                    content.extend_from_slice(line.as_str().expect("a line").as_bytes());
                    content.push(b'\n');
                }
                writes.insert(path, content);
            }
        }
        // The records appended to a record file go as the lines appended;
        // every other file whole, as the page sends them.
        let mut encoded = serde_json::Map::new();
        let mut append: Vec<String> = Vec::new();
        for (path, content) in &writes {
            let is_record_file = path.starts_with("records/")
                && !path.starts_with("records/views/")
                && std::path::Path::new(path)
                    .extension()
                    .is_some_and(|extension| extension == "jsonl");
            if is_record_file {
                let before = files.get(path).cloned().unwrap_or_default();
                append.extend(
                    std::str::from_utf8(&content[before.len()..])
                        .expect("UTF-8")
                        .lines()
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned),
                );
            } else {
                encoded.insert(path.clone(), Base64::encode_string(content).into());
            }
        }
        let (code, _) = self.server.send_from_core(
            "POST",
            "/api/write",
            Some(&self.token),
            self.core.as_deref(),
            Some(
                &serde_json::json!({"state": state, "files": encoded, "append": append})
                    .to_string(),
            ),
        );
        code
    }

    /// Starts the session, as the page does before its first page: again
    /// while the start says there is more, once what it wrote is written.
    /// The holds it placed.
    fn start(&self) -> Vec<inka_core::files::StartedHold> {
        let mut holds = Vec::new();
        loop {
            let (files, state) = self.snapshot();
            let started = inka_core::files::start(
                &files,
                &self.approver,
                &now(),
                inka_core::identity::Issuers::shipped(),
                self.device().as_ref(),
            )
            .expect("the files are inside the project");
            assert_eq!(started.failed, None);
            if !started.writes.is_empty() {
                assert_eq!(self.write(&files, &state, &started.writes), 200);
            }
            holds.extend(started.holds);
            if !started.more {
                return holds;
            }
        }
    }

    /// Makes the decision `request` asks for and has what it wrote written;
    /// the response.
    fn decide(&self, request: &str) -> Value {
        let (files, state) = self.snapshot();
        let decided = inka_core::files::decide(
            &files,
            &self.approver,
            serde_json::from_str(request).expect("a request"),
            now(),
            inka_core::identity::Issuers::shipped(),
            self.device().as_ref(),
        )
        .expect("the files are inside the project");
        let response = serde_json::to_value(&decided.response).expect("JSON");
        if !decided.writes.is_empty() {
            assert_eq!(self.write(&files, &state, &decided.writes), 200);
        }
        response
    }

    /// Makes the decision on a part of the policy `decision` is, on the
    /// version in the file, replacing what `replaced` states, and has what
    /// it wrote — the record, drafted for the key when the session signs,
    /// and the version of the policy — signed and written; the response.
    fn decide_on_part(&self, replaced: &Value, decision: &Value) -> Value {
        let (files, state) = self.snapshot();
        let page = serde_json::to_value(
            inka_core::files::policy_page(
                &files,
                None,
                inka_core::identity::Issuers::shipped(),
                None,
            )
            .expect("the files are inside the project"),
        )
        .expect("JSON");
        let request = serde_json::json!({
            "version": page["proposal"]["version"],
            "replaced": replaced,
            "decision": decision,
        });
        let decided = inka_core::files::decide_on_part_in(
            &files,
            &self.approver,
            serde_json::from_value(request).expect("a request"),
            now(),
            inka_core::identity::Issuers::shipped(),
            self.device().as_ref(),
            inka_core::record::node::Frontend::Serve,
        )
        .expect("the files are inside the project");
        let response = serde_json::to_value(&decided.response).expect("JSON");
        if !decided.writes.is_empty() {
            assert_eq!(self.write(&files, &state, &decided.writes), 200);
        }
        response
    }

    /// The page of the session.
    fn page(&self) -> Value {
        let (files, _) = self.snapshot();
        let signer = self.certificate.as_deref().map(|certificate| {
            inka_core::identity::certified_signer(
                certificate,
                inka_core::identity::Issuers::shipped(),
            )
            .expect("the certificate holds")
        });
        let reviewing = match &signer {
            Some(signer) => inka_core::counting::Reviewing::signed(signer),
            None => inka_core::counting::Reviewing::unsigned(&self.approver),
        };
        serde_json::to_value(
            inka_core::files::page(
                &files,
                Some(reviewing),
                inka_core::identity::Issuers::shipped(),
                &inka_core::queue::QueueChoice::default(),
            )
            .expect("the files are inside the project"),
        )
        .expect("a page is JSON")
    }
}

/// The instant of a decision, as a page stamps it.
fn now() -> inka_core::record::Timestamp {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
        .parse()
        .expect("a timestamp")
}

/// The page a browser computes from the files a server hands over, with the
/// core, as the bundle does with the core built as Wasm.
fn page(server: &Server) -> Value {
    let (status, body) = server.get("/api/files");
    assert!(status.contains("200 OK"), "{status}");
    let snapshot: Value = serde_json::from_str(&body).expect("the snapshot should be JSON");
    let files = snapshot["files"]
        .as_object()
        .expect("a snapshot holds the files")
        .iter()
        .map(|(path, content)| {
            use ssh_key::encoding::base64::{Base64, Encoding as _};
            (
                path.clone(),
                Base64::decode_vec(content.as_str().expect("base64")).expect("base64"),
            )
        })
        .collect();
    serde_json::to_value(
        inka_core::files::page(
            &files,
            None,
            inka_core::identity::Issuers::shipped(),
            &inka_core::queue::QueueChoice::default(),
        )
        .expect("the files are inside the project"),
    )
    .expect("a page is JSON")
}

fn node_ids(page: &Value) -> Vec<&str> {
    page["nodes"]
        .as_array()
        .expect("a page lists its nodes")
        .iter()
        .map(|node| node["id"].as_str().expect("a node has an id"))
        .collect()
}

#[test]
fn serves_the_aocs_argument_to_a_browser() {
    // Arrange
    let server = Server::start("aocs");

    // Act
    let page = page(&server);

    // Assert: the whole argument, evaluated, as the viewer expects to read it.
    assert_eq!(page["kind"], "argument");
    assert_eq!(node_ids(&page).len(), 17);
    assert!(node_ids(&page).contains(&"aocs_ok"));
    assert_eq!(page["total"], 17);
}

#[test]
fn serves_the_dogfood_argument_to_a_browser() {
    let server = Server::start("dogfood");

    let page = page(&server);

    assert_eq!(page["kind"], "argument");
    assert!(node_ids(&page).contains(&"inka_ok"));
    assert_eq!(page["roots"][0], "inka_ok");
}

#[test]
fn declares_the_files_as_json() {
    let server = Server::start("aocs");

    let response = server.request("GET", "/api/files");

    assert!(response.contains("content-type: application/json"));
}

#[test]
fn refuses_a_request_that_would_write() {
    // Read-only is a property of the surface, not a convention: nothing in the
    // server accepts a method that could change anything.
    let server = Server::start("aocs");

    let response = server.request("POST", "/api/files");

    assert!(response.contains("405 Method Not Allowed"), "{response}");
}

#[test]
fn serves_the_viewer_or_says_how_to_get_one() {
    // The bundle is embedded at build time when `web-dist/` exists (CI builds
    // the Rust crates without it), so either answer is the right one as long
    // as the server never leaves a visitor with a blank page.
    let server = Server::start("aocs");

    let (status, body) = server.get("/");

    if status.contains("200 OK") {
        assert!(body.to_ascii_lowercase().contains("<html"), "{body}");
    } else {
        assert!(status.contains("503 Service Unavailable"), "{status}");
        assert!(body.contains("npm run build"), "{body}");
    }
}

#[test]
fn a_project_that_fails_the_check_is_served_as_its_findings() {
    // Arrange & Act: a fixture `inka check` rejects. The server comes up and
    // says so on the page, because the page is where the fix will be seen.
    let server = Server::start_in(&local_fixture("no-objective"));
    let page = page(&server);

    // Assert
    assert_eq!(page["kind"], "rejected");
    assert!(
        page["findings"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("no objective block found")),
        "{page}"
    );
}

#[test]
fn a_project_that_fails_the_check_is_reported_to_the_operator_at_startup() {
    let server = Server::start_in(&local_fixture("no-objective"));

    assert!(
        server.startup.contains("no objective block found"),
        "{}",
        server.startup
    );
}

#[test]
fn a_recording_server_refuses_to_listen_beyond_loopback() {
    let output = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .arg("serve")
        .arg(workspace_fixture("aocs"))
        .args(["--port", "0", "--host", "0.0.0.0", "--as", "iwata"])
        .output()
        .expect("the inka binary should run");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("loopback"), "{stderr}");
    assert!(!stderr.contains("inka serve: http://"), "{stderr}");
}

#[test]
fn a_recording_server_that_cannot_listen_registers_no_defeater() {
    use std::time::{Duration, Instant};

    // Arrange: a project with a defeater no record registers,
    // and a port something else is listening on.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    std::fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    std::fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n",
    )
    .expect("the argument writes");
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").expect("a port binds");
    let port = occupied
        .local_addr()
        .expect("an address")
        .port()
        .to_string();

    // Act: a recording server is started on that port.
    let mut process = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .arg("serve")
        .arg(dir.path())
        .args(["--host", "127.0.0.1", "--port", &port, "--as", "alice"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the inka binary should start");
    let started = Instant::now();
    let status = loop {
        if let Some(status) = process.try_wait().expect("the process is asked") {
            break status;
        }
        if started.elapsed() > Duration::from_secs(30) {
            let _ = process.kill();
            let _ = process.wait();
            panic!("the server kept running on a port that was taken");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    process
        .stderr
        .take()
        .expect("stderr should be piped")
        .read_to_string(&mut stderr)
        .expect("stderr should be readable");

    // Assert: it fails, having opened no session, and has written nothing:
    // the defeater is left for the session that does start to register.
    assert!(!status.success(), "{stderr}");
    assert!(!stderr.contains("inka serve: http://"), "{stderr}");
    assert!(!stderr.contains("registered"), "{stderr}");
    assert!(!dir.path().join("records").exists(), "{stderr}");
    drop(occupied);

    // The same server on a free port starts, and its page registers it.
    let server = Server::start_with(dir.path(), &["--as", "alice"]);
    assert!(!server.startup.contains("registered"), "{}", server.startup);
    let holds = PageOf::open(&server).start();
    assert_eq!(
        holds,
        [inka_core::files::StartedHold {
            covering: false,
            target: "fiat:doubt".to_owned(),
        }]
    );
    assert!(dir.path().join("records/alice.jsonl").is_file());
}

#[test]
fn a_recording_server_says_who_it_records_as() {
    // Nothing is decided here, so the fixture is not written to.
    let server = Server::start_with(&workspace_fixture("aocs"), &["--as", "iwata"]);

    // The file is the approver's name, folded to lower case.
    assert!(
        server
            .startup
            .contains("inka serve: recording decisions as `iwata` in records/iwata.jsonl\n"),
        "{}",
        server.startup
    );
    let (status, body) = server.get("/api/session");
    assert!(status.contains("200 OK"), "{status}");
    let session: Value = serde_json::from_str(&body).expect("the session should be JSON");
    assert_eq!(session["reviewer"]["approver"], "iwata");
    // And which inka it is, for a page to compare its core with.
    assert_eq!(session["inka_version"], THIS_INKA);
}

#[test]
fn a_recording_server_names_the_record_file_the_reviewer_has() {
    // Arrange: a project in which `alice` has a record file.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    std::fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    std::fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    )
    .expect("the argument writes");
    let recorded = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .args(["review", "--path"])
        .arg(dir.path())
        .args(["--as", "alice", "leaf", "--accept"])
        .output()
        .expect("the inka binary should run");
    assert!(recorded.status.success());
    assert!(dir.path().join("records/alice.jsonl").is_file());

    // Act: the server is started for the same reviewer, named with a
    // capital.
    let server = Server::start_with(dir.path(), &["--as", "Alice"]);

    // Assert: the reviewer as named, and the file their records go to,
    // which is the one they have. A project of another name has none.
    assert!(
        server
            .startup
            .contains("inka serve: recording decisions as `Alice` in records/alice.jsonl\n"),
        "{}",
        server.startup
    );
    drop(server);
    let server = Server::start_with(dir.path(), &["--as", "Bob"]);
    assert!(
        server
            .startup
            .contains("inka serve: recording decisions as `Bob` in records/Bob.jsonl\n"),
        "{}",
        server.startup
    );
}

#[test]
fn an_assets_directory_that_is_not_there_is_reported() {
    let output = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .arg("serve")
        .arg(workspace_fixture("aocs"))
        .args(["--port", "0", "--assets", "definitely/not/a/bundle"])
        .output()
        .expect("the inka binary should run");

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("definitely/not/a/bundle"),
        "the operator should learn which path was wrong"
    );
}

/// A project with a defeater no record registers.
fn with_a_defeater() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    std::fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    std::fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n",
    )
    .expect("the argument writes");
    dir
}

#[test]
fn a_recording_server_on_a_device_with_a_certificate_signs_what_it_records() {
    // Arrange
    let dir = with_a_defeater();
    let config = valid_device("iwata");

    // Act: started under the certificate's name, its page registers the
    // defeater, which the server signs.
    let server = Server::start_configured(dir.path(), config.path(), &["--as", "iwata"]);
    let holds = PageOf::open(&server).start();

    // Assert: the hold written is signed by the device, and verifies.
    assert_eq!(holds.len(), 1, "{holds:?}");
    assert!(
        server.startup.contains(
            "inka serve: recording decisions as `iwata` in records/iwata.jsonl, signed with the \
             certificate on this device\n"
        ),
        "{}",
        server.startup
    );
    let text = std::fs::read_to_string(dir.path().join("records/iwata.jsonl"))
        .expect("the hold is written");
    let record = serde_json::from_str::<inka_core::record::node::Record>(text.trim_end())
        .expect("the line reads")
        .verified(&inka_core::identity::test_issuer::issuers())
        .expect("the line verifies");
    assert_eq!(
        record.signer().map(inka_core::identity::Signer::reviewer),
        Some("iwata")
    );
}

#[test]
fn a_recording_server_cannot_record_under_another_name_than_the_certificate_s() {
    let dir = with_a_defeater();
    let config = valid_device("iwata");

    let output = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env("INKA_CONFIG_DIR", config.path())
        .arg("serve")
        .arg(dir.path())
        .args(["--port", "0", "--as", "sato"])
        .output()
        .expect("the inka binary should run");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert_eq!(
        stderr,
        "error: the certificate on this device is for `iwata`; `--as sato` cannot record under \
         another name\n"
    );
    assert!(!dir.path().join("records").exists());
}

#[test]
fn a_server_started_without_as_records_as_the_reviewer_of_a_valid_certificate() {
    // Arrange
    let dir = with_a_defeater();
    let config = valid_device("iwata");

    // Act
    let server = Server::start_configured(dir.path(), config.path(), &[]);

    // Assert: it says it records, as whom, and that it signs; and its page
    // registers the defeater under a hold the server signs.
    assert!(
        server.startup.contains(
            "inka serve: recording decisions as `iwata` in records/iwata.jsonl, signed with the \
             certificate on this device\n"
        ),
        "{}",
        server.startup
    );
    PageOf::open(&server).start();
    let text = std::fs::read_to_string(dir.path().join("records/iwata.jsonl"))
        .expect("the hold is written");
    let record = serde_json::from_str::<inka_core::record::node::Record>(text.trim_end())
        .expect("the line reads")
        .verified(&inka_core::identity::test_issuer::issuers())
        .expect("the line verifies");
    assert!(record.signer().is_some());
    let (status, body) = server.get("/api/session");
    assert!(status.contains("200 OK"), "{status}");
    let session: Value = serde_json::from_str(&body).expect("the session should be JSON");
    assert_eq!(session["reviewer"]["approver"], "iwata");
}

#[test]
fn a_server_started_without_as_and_an_unusable_certificate_is_read_only_and_says_why() {
    // Arrange: a certificate that expired long ago.
    let dir = with_a_defeater();
    let config = device("iwata", 0, 1);

    // Act
    let server = Server::start_configured(dir.path(), config.path(), &[]);

    // Assert: warned of, read-only, and nothing written.
    assert!(
        server.startup.starts_with(
            "warning: the certificate on this device cannot sign: the certificate expired at \
             1970-01-01T00:00:01Z; the server is read-only; `inka auth` gets a new certificate\n"
        ),
        "{}",
        server.startup
    );
    assert!(
        !server.startup.contains("recording decisions"),
        "{}",
        server.startup
    );
    assert!(!dir.path().join("records").exists());
}

#[test]
fn a_server_beyond_loopback_without_as_stays_read_only_whatever_the_device_holds() {
    let dir = with_a_defeater();
    let config = valid_device("iwata");

    let server = Server::start_configured(dir.path(), config.path(), &["--host", "127.0.0.1"]);
    assert!(
        server.startup.contains("recording decisions"),
        "{}",
        server.startup
    );
    drop(server);
    assert!(
        !dir.path().join("records").exists(),
        "a recording server leaves the start of a session to its page"
    );

    let server = Server::start_configured(dir.path(), config.path(), &["--host", "0.0.0.0"]);
    assert!(
        server.startup.contains(
            "inka serve: read-only: a server that listens beyond this machine does not record, \
             even with the certificate on this device\n"
        ),
        "{}",
        server.startup
    );
    assert!(
        !server.startup.contains("recording decisions"),
        "{}",
        server.startup
    );
    assert!(
        !server.startup.contains("warning: the certificate"),
        "{}",
        server.startup
    );
    assert!(!dir.path().join("records").exists());
}

#[test]
fn a_server_beyond_loopback_without_a_certificate_file_says_nothing_of_one() {
    let dir = with_a_defeater();
    let config = tempfile::tempdir().expect("a temp dir creates");

    let server = Server::start_configured(dir.path(), config.path(), &["--host", "0.0.0.0"]);

    assert!(
        !server.startup.contains("certificate"),
        "{}",
        server.startup
    );
    assert!(
        !server.startup.contains("recording decisions"),
        "{}",
        server.startup
    );
}

/// The records of `approver` in `dir`, but for what differs between two
/// sessions that made the same decisions at other instants in other front
/// ends: the instant, the front end, and the identifiers of holds, which
/// follow from the instant.
fn records_apart_from_instants(dir: &Path, approver: &str) -> Vec<Value> {
    std::fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
        .expect("the records read")
        .lines()
        .map(|line| {
            let mut record: Value = serde_json::from_str(line).expect("a record");
            record["timestamp"] = Value::Null;
            record["frontend"] = Value::Null;
            record["re"] = Value::Null;
            record
        })
        .collect()
}

/// The identifier of the record a decision recorded, from its response.
fn recorded(response: &Value) -> String {
    assert_eq!(response["outcome"], "recorded", "{response}");
    response["records"][0]
        .as_str()
        .expect("an identifier")
        .to_owned()
}

#[test]
fn a_session_in_the_terminal_and_under_serve_writes_the_same_records() {
    // Arrange: two copies of one project. On one, each operation of a review
    // that `inka review` takes on the command line is made by the binary; on
    // the other, by a page of `inka serve`, which computes with the core and
    // has the server write.
    let terminal = with_a_defeater();
    let served = with_a_defeater();
    let review = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_inka"))
            .env(
                "INKA_CONFIG_DIR",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
            )
            .arg("review")
            .arg("--path")
            .arg(terminal.path())
            .args(["--as", "iwata"])
            .args(arguments)
            .output()
            .expect("the inka binary runs");
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let serving = Server::start_with(served.path(), &["--as", "iwata"]);
    let page = PageOf::open(&serving);
    let hash = |name: &str| {
        let page = page.page();
        page["nodes"]
            .as_array()
            .expect("the nodes")
            .iter()
            .find(|node| node["id"] == name)
            .and_then(|node| node["view_hash"].as_str())
            .expect("a node with a hash")
            .to_owned()
    };

    // Act: the start of a session, an acceptance, a hold, an abstention on
    // the hold and its release, in both.
    page.start();
    let leaf = hash("leaf");
    recorded(&page.decide(&format!(
        r#"{{"target":"leaf","view_hash":"{leaf}","side":"pro","decision":{{"label":"accept","comment":"given"}}}}"#
    )));
    let root = hash("root");
    let held = recorded(&page.decide(&format!(
        r#"{{"target":"root","view_hash":"{root}","side":"pro","decision":{{"label":"hold","comment":"not yet"}}}}"#
    )));
    recorded(&page.decide(&format!(
        r#"{{"target":null,"view_hash":null,"decision":{{"label":"abstain","comment":"not mine","hold":"{held}"}}}}"#
    )));
    recorded(&page.decide(&format!(
        r#"{{"target":null,"view_hash":null,"decision":{{"label":"release","comment":"now it is","hold":"{held}"}}}}"#
    )));

    review(&["leaf", "--accept", "--comment", "given"]);
    review(&["root", "--hold", "--comment", "not yet"]);
    let hold_id = {
        let text = std::fs::read_to_string(terminal.path().join("records/iwata.jsonl"))
            .expect("the records read");
        let line = text.lines().last().expect("the hold");
        serde_json::from_str::<inka_core::record::node::Record>(line)
            .expect("a record")
            .id()
            .to_string()
    };
    assert_eq!(
        records_apart_from_instants(terminal.path(), "iwata")
            .last()
            .expect("the hold")["label"],
        "hold"
    );
    review(&["--abstain", "--on", &hold_id, "--comment", "not mine"]);
    review(&["--release", &hold_id, "--comment", "now it is"]);

    // Assert: the same records, but for the instants, the front ends and the
    // identifiers that follow from the instants. The page also started the
    // session, which a decision given on the command line does not: its
    // registration of the defeater is left out of the comparison.
    let through_serve: Vec<Value> = records_apart_from_instants(served.path(), "iwata")
        .into_iter()
        .filter(|record| record["comment"] != "registered from source")
        .collect();
    let through_terminal = records_apart_from_instants(terminal.path(), "iwata");
    let labels = |records: &[Value]| {
        records
            .iter()
            .map(|record| record["label"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(&through_serve),
        labels(&through_terminal),
        "{through_serve:#?}\n{through_terminal:#?}"
    );
    assert_eq!(through_serve, through_terminal);
}

/// Every file of `dir` but the lock, with its bytes: what a refused write
/// must leave as it was.
fn everything_in(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, found);
            } else {
                let bytes = std::fs::read(&path).expect("the file reads");
                found.push((path.display().to_string(), bytes));
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, &mut found);
    found.sort();
    found
}

#[test]
fn a_page_whose_core_is_of_another_version_appends_no_record() {
    // Arrange: a project whose defeater no record registers, so that the
    // start of a session writes a hold; and pages whose cores are not the
    // server's — an older one, a newer one, one that differs in its
    // pre-release tag only, and one that says nothing, as a bundle from
    // before the server asked.
    let dir = with_a_defeater();
    let server = Server::start_with(dir.path(), &["--as", "iwata"]);
    let before = everything_in(dir.path());
    let pre_release = format!("{THIS_INKA}-rc.1");
    let others = [Some("0.0.1"), Some("999.0.0"), Some(&*pre_release), None];

    for core in others {
        // Act: the page decides with its core — here the native one, in the
        // place of whatever that core would decide — and asks for the write.
        let page = PageOf::open(&server).with_core(core);
        let (files, state) = page.snapshot();
        let started = inka_core::files::start(
            &files,
            "iwata",
            &now(),
            inka_core::identity::Issuers::shipped(),
            None,
        )
        .expect("the files are inside the project");
        assert!(!started.writes.is_empty(), "the start writes a hold");
        let written = page.write(&files, &state, &started.writes);

        // Assert: refused, and the project is byte for byte what it was.
        assert_eq!(written, 403, "{core:?}");
        assert_eq!(everything_in(dir.path()), before, "{core:?}");
        // Refused for the core: the token is the session's own, and the
        // answer is not the one a request from elsewhere gets.
        let (code, answer) = server.send_from_core(
            "POST",
            "/api/write",
            Some(&page.token),
            core,
            Some(r#"{"state":{"files":{},"directories":{}}}"#),
        );
        let refusal: Value = serde_json::from_str(&answer).expect("the refusal is JSON");
        assert_eq!(code, 403, "{core:?}");
        assert_eq!(refusal["refused"], "core_version", "{core:?}");
    }

    // The refusal says both versions and what to do, as data and as a
    // sentence.
    let token = PageOf::open(&server).token;
    let (code, body) = server.send_from_core(
        "POST",
        "/api/write",
        Some(&token),
        Some("0.0.1"),
        Some(r#"{"state":{"files":{},"directories":{}}}"#),
    );
    assert_eq!(code, 403);
    let refusal: Value = serde_json::from_str(&body).expect("the refusal is JSON");
    assert_eq!(refusal["refused"], "core_version");
    assert_eq!(refusal["core"], "0.0.1");
    assert_eq!(refusal["server"], THIS_INKA);
    assert_eq!(
        refusal["message"],
        format!(
            "this page computes with the core of inka 0.0.1, and this server is inka {THIS_INKA}: \
             a recording server writes only what a page computing with the core of its own \
             version decided; nothing was written. Load the page again from this server, or \
             record with inka 0.0.1"
        )
    );

    // Reading is as it was: a page of another core is still handed the
    // session and the files.
    for path in ["/api/session", "/api/files"] {
        let (code, body) = server.send_from_core("GET", path, None, Some("0.0.1"), None);
        assert_eq!(code, 200, "{path}: {body}");
    }

    // And the page of the server's own core records.
    let holds = PageOf::open(&server).start();
    assert_eq!(holds.len(), 1, "{holds:?}");
    assert_eq!(
        records_apart_from_instants(dir.path(), "iwata").len(),
        1,
        "the hold is written"
    );
}

#[test]
fn a_page_whose_core_is_of_another_version_has_no_record_signed() {
    // Arrange: a server that signs, and the record its page drafts for the
    // key on the device.
    let dir = with_a_defeater();
    let config = valid_device("iwata");
    let server = Server::start_configured(dir.path(), config.path(), &["--as", "iwata"]);
    let before = everything_in(dir.path());
    let page = PageOf::open(&server);
    let (files, _) = page.snapshot();
    let started = inka_core::files::start(
        &files,
        "iwata",
        &now(),
        inka_core::identity::Issuers::shipped(),
        page.device().as_ref(),
    )
    .expect("the files are inside the project");
    let drafted = String::from_utf8(started.writes["records/iwata.jsonl"].clone()).expect("UTF-8");
    let body = serde_json::json!({ "records": drafted.lines().collect::<Vec<_>>() }).to_string();

    for core in [Some("0.0.1"), None] {
        // Act
        let (code, answer) =
            server.send_from_core("POST", "/api/sign", Some(&page.token), core, Some(&body));

        // Assert: refused with no signature in the answer, and nothing
        // written.
        assert_eq!(code, 403, "{core:?}: {answer}");
        let refusal: Value = serde_json::from_str(&answer).expect("the refusal is JSON");
        assert_eq!(refusal["refused"], "core_version", "{core:?}");
        assert_eq!(refusal.get("records"), None, "{core:?}");
        assert_eq!(everything_in(dir.path()), before, "{core:?}");
    }
    let (code, answer) =
        server.send_from_core("POST", "/api/sign", Some(&page.token), None, Some(&body));
    let refusal: Value = serde_json::from_str(&answer).expect("the refusal is JSON");
    assert_eq!(code, 403);
    assert_eq!(refusal["core"], Value::Null);
    assert_eq!(
        refusal["message"],
        format!(
            "this page does not say which version of inka its core is of, and this server is \
             inka {THIS_INKA}: a recording server writes only what a page computing with the \
             core of its own version decided; nothing was written. Load the page again from \
             this server"
        )
    );

    // The same records from the page of the server's own core are signed.
    let (code, answer) = server.send("POST", "/api/sign", Some(&page.token), Some(&body));
    assert_eq!(code, 200, "{answer}");
}

/// A project whose policy, formal as a first version, keeps only signed
/// acceptances of its parts, and whose file holds a change of it: the role
/// `lead` added, which changes the parts `role:lead` and `list`. With the
/// version the change replaces.
fn with_a_policy_changed_under_signed_only() -> (tempfile::TempDir, String) {
    let policy = "role chief { iwata }\n\naccept policy {\n    require: role(chief)\n    \
                  only: signed\n}\n";
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"parts\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    std::fs::write(dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
    std::fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    std::fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    )
    .expect("the argument writes");
    common::found_policy(dir.path(), "founder");
    let base = inka_core::argument::load_argument(dir.path())
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
        .policy_canonical
        .expect("a policy")
        .version
        .to_string();
    std::fs::write(
        dir.path().join("project.inkapolicy"),
        policy.replace(
            "role chief { iwata }\n",
            "role chief { iwata }\nrole lead { alice }\n",
        ),
    )
    .expect("the policy writes");
    (dir, base)
}

/// The report of `inka eval --json` for the project at `dir`. The command
/// may exit with 1, as it does while a node lacks an acceptance: what is
/// held is that it wrote its report.
fn eval(dir: &Path) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .args(["eval", "--json"])
        .arg(dir)
        .output()
        .expect("inka eval runs");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|failure| {
        panic!(
            "inka eval --json prints its report ({failure}): {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// Whether the report `report` of `inka eval --json` says that the version
/// of the policy in the file is not formal. The report is held to being
/// one: an evaluation that failed has no verdict to read this from.
fn policy_not_formal(report: &Value) -> bool {
    assert!(
        report.get("nodes").is_some_and(Value::is_array),
        "a report of an evaluation: {report}"
    );
    report.get("policy_not_formal").is_some()
}

/// Records each label on a part through `page`, replacing `base`: a hold,
/// an abstain on it, its release, an abstain on a part, and an accept of
/// each part that changed.
fn record_each_label_on_a_part(page: &PageOf<'_>, base: &str) {
    let replaced = serde_json::json!({"kind": "version", "version": base});
    let record = |decision: Value| {
        let response = page.decide_on_part(&replaced, &decision);
        assert_eq!(response["outcome"], "recorded", "{decision}: {response}");
        response["records"][0].as_str().expect("an id").to_owned()
    };
    let hold = record(serde_json::json!(
        {"label": "hold", "part": "list", "comment": "is this every role?"}
    ));
    record(serde_json::json!(
        {"label": "abstain", "hold": hold, "comment": "not mine to release"}
    ));
    record(serde_json::json!({"label": "release", "hold": hold, "comment": "it is"}));
    record(serde_json::json!({"label": "abstain", "part": "role:lead", "comment": null}));
    record(serde_json::json!({"label": "accept", "part": "role:lead", "comment": "read"}));
    record(serde_json::json!({"label": "accept", "part": "list", "comment": "read"}));
}

#[test]
fn a_signing_session_records_each_label_on_a_part_signed_with_its_stored_version() {
    // Arrange: a change of a policy whose parts only signed records accept,
    // served on a device with a valid certificate of the chief.
    let (dir, base) = with_a_policy_changed_under_signed_only();
    let config = valid_device("iwata");
    let before = eval(dir.path());
    let server = Server::start_configured(dir.path(), config.path(), &["--as", "iwata"]);
    let page = PageOf::open(&server);
    assert!(page.certificate.is_some(), "the session signs");

    // Act: the page drafts each record with the certificate, has the server
    // sign it, and writes it with the version of the policy.
    record_each_label_on_a_part(&page, &base);
    let after = eval(dir.path());

    // Assert: every record is there with its label, signed by the device of
    // iwata, and the store reads back with every line verified.
    let loaded = inka_core::records::load(
        &dir.path().join("records"),
        &inka_core::identity::test_issuer::issuers(),
    )
    .expect("the store loads, every line verified");
    let of_iwata: Vec<_> = (loaded.on_parts().iter())
        .filter(|record| record.reviewer() == "iwata")
        .collect();
    let labels: Vec<_> = (of_iwata.iter())
        .map(|record| (record.label().name(), record.part().to_string()))
        .collect();
    assert_eq!(
        labels,
        [
            ("hold", "list".to_owned()),
            ("abstain", "list".to_owned()),
            ("release", "list".to_owned()),
            ("abstain", "role:lead".to_owned()),
            ("accept", "role:lead".to_owned()),
            ("accept", "list".to_owned()),
        ]
    );
    for record in &of_iwata {
        assert_eq!(
            record.signer().map(inka_core::identity::Signer::reviewer),
            Some("iwata"),
            "{record:?}"
        );
        assert_eq!(record.frontend(), inka_core::record::node::Frontend::Serve);
        assert_eq!(record.policy_hash(), Some(base.as_str()));
    }
    let text = std::fs::read_to_string(dir.path().join("records/iwata.jsonl")).expect("the file");
    assert!(!text.contains("\"sig\":\"-\""), "no draft is on the disk");
    // The version in the file is stored beside the records.
    let version = inka_core::argument::load_argument(dir.path())
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
        .policy_canonical
        .expect("a policy")
        .version
        .to_string();
    let stored = dir.path().join(format!(
        "records/policies/{}.inkapolicy",
        version.trim_start_matches("sha256:")
    ));
    assert!(stored.is_file(), "{}", stored.display());
    // `inka eval` counts the signed acceptances under `only: signed`: the
    // version in the file was not accepted before, and is now.
    assert!(policy_not_formal(&before), "{before}");
    assert!(!policy_not_formal(&after), "{after}");
}

#[test]
fn the_same_records_on_a_part_written_unsigned_do_not_count_where_signed_ones_are_asked_for() {
    // Arrange: the same project, served on a device without a certificate.
    let (dir, base) = with_a_policy_changed_under_signed_only();
    let server = Server::start_with(dir.path(), &["--as", "iwata"]);
    let page = PageOf::open(&server);
    assert!(page.certificate.is_none(), "the session records unsigned");

    // Act
    record_each_label_on_a_part(&page, &base);
    let after = eval(dir.path());

    // Assert: what made the acceptances of the signing session count is
    // their signature.
    assert!(policy_not_formal(&after), "{after}");
}

// --- The image of a figure ---------------------------------------------------------

const FIGURE_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 4\">\
     <style>.wheel { fill: teal }</style><rect class=\"wheel\" width=\"4\" height=\"4\"/></svg>";

/// A project whose node `wheels` refers to a figure, the image of which is
/// `figures/wheel layout.svg`; beside it lies an SVG that carries a script,
/// which no figure names.
fn with_a_figure() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let write = |path: &str, content: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("the directory");
        std::fs::write(path, content).expect("the file is written");
    };
    write(
        "inka.toml",
        "[project]\nname = \"figures\"\n\n[values]\nfiles = []\n",
    );
    write(
        "argument/main.inka",
        "objective root {\n    ```\n    The satellite points\n    ```\n    supporters: wheels\n}\n\n\
         fiat wheels {\n    ```\n    The wheels are mounted as in {@layout}\n    ```\n}\n\n\
         figure layout {\n    ```\n    The pyramid layout.\n    ```\n    name: \"Figure 1\"\n    \
         file: \"figures/wheel layout.svg\"\n}\n",
    );
    write("figures/wheel layout.svg", FIGURE_SVG);
    write(
        "figures/scripted.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
    );
    dir
}

/// The header section of a response in lower case, and its body.
fn head_and_body(response: &str) -> (String, &str) {
    let (head, body) = response
        .split_once("\r\n\r\n")
        .expect("a response has a header section");
    (head.to_ascii_lowercase(), body)
}

/// The address of the image of the figure the page of `server` shows on
/// the node `wheels`, as the page asks for it: by the path and the digest
/// its local view holds.
fn figure_address(server: &Server) -> String {
    let page = page(server);
    let wheels = page["nodes"]
        .as_array()
        .expect("a page lists its nodes")
        .iter()
        .find(|node| node["id"] == "wheels")
        .unwrap_or_else(|| panic!("the page has the node: {page}"));
    let figure = &wheels["local"]["items"][0]["figure"];
    let path = figure["path"].as_str().expect("a path");
    let digest = figure["digest"].as_str().expect("a digest");
    assert_eq!(figure["media_type"], "image/svg+xml");
    format!(
        "/api/files/{}?sha256={}",
        path.replace(' ', "%20"),
        digest.strip_prefix("sha256:").expect("a SHA-256")
    )
}

#[test]
fn the_image_of_a_figure_is_served_by_the_digest_of_the_local_view_as_an_image_of_its_kind() {
    // Arrange
    let dir = with_a_figure();
    let server = Server::start_in(dir.path());
    let address = figure_address(&server);

    // Act
    let response = server.request("GET", &address);

    // Assert: the bytes, as an SVG image, to be shown and not saved, under
    // headers that keep it from being read as anything else, from running
    // anything and from loading anything from anywhere.
    let (head, body) = head_and_body(&response);
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    assert_eq!(body, FIGURE_SVG);
    assert!(head.contains("content-type: image/svg+xml"), "{head}");
    assert!(head.contains("x-content-type-options: nosniff"), "{head}");
    assert!(
        head.contains("content-disposition: inline; filename=\"wheel_layout.svg\""),
        "{head}"
    );
    assert!(head.contains("cache-control: no-store"), "{head}");
    assert!(
        head.contains(
            "content-security-policy: default-src 'none'; style-src 'unsafe-inline'; \
             img-src data:; sandbox"
        ),
        "{head}"
    );
}

#[test]
fn the_image_of_a_figure_is_not_served_once_its_bytes_no_longer_have_the_digest() {
    // Arrange: the page was computed, and the file changed after.
    let dir = with_a_figure();
    let server = Server::start_in(dir.path());
    let address = figure_address(&server);
    std::fs::write(
        dir.path().join("figures/wheel layout.svg"),
        FIGURE_SVG.replace("teal", "red"),
    )
    .expect("the image is rewritten");

    // Act
    let response = server.request("GET", &address);

    // Assert: 409 and no bytes, so the page says that the image changed.
    let (head, body) = head_and_body(&response);
    assert!(head.starts_with("http/1.1 409 conflict"), "{head}");
    assert_eq!(body, "");
    // The page read again holds the digest the file has now, and is served it.
    let again = server.request("GET", &figure_address(&server));
    assert!(again.starts_with("HTTP/1.1 200 OK"), "{again}");
    assert!(again.contains("fill: red"), "{again}");
}

#[test]
fn the_image_of_a_figure_is_not_served_by_a_digest_that_is_not_its_own() {
    // Arrange
    let dir = with_a_figure();
    let server = Server::start_in(dir.path());
    let address = figure_address(&server);
    let (path, _) = address.split_once('?').expect("a query");

    // Act
    let response = server.request("GET", &format!("{path}?sha256={}", "0".repeat(64)));

    // Assert
    assert!(response.starts_with("HTTP/1.1 409 Conflict"), "{response}");
}

#[test]
fn an_svg_no_figure_may_show_is_served_as_a_download_and_never_as_an_image() {
    // Arrange
    let dir = with_a_figure();
    let server = Server::start_in(dir.path());

    // Act
    let response = server.request("GET", "/api/files/figures/scripted.svg");

    // Assert
    let (head, _) = head_and_body(&response);
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    assert!(
        head.contains("content-type: application/octet-stream"),
        "{head}"
    );
    assert!(head.contains("content-disposition: attachment"), "{head}");
    assert!(head.contains("x-content-type-options: nosniff"), "{head}");
    assert!(
        head.contains("content-security-policy: default-src 'none'; sandbox"),
        "{head}"
    );
}

#[test]
fn the_page_may_show_an_image_of_its_own_server_and_of_nowhere_else() {
    // Arrange
    let server = Server::start("aocs");

    // Act
    let response = server.request("GET", "/api/session");

    // Assert: the policy of every answer names this server alone for images.
    let (head, _) = head_and_body(&response);
    let policy = head
        .lines()
        .find_map(|line| line.strip_prefix("content-security-policy: "))
        .expect("a policy");
    let images: Vec<&str> = policy
        .split(';')
        .map(str::trim)
        .filter(|directive| directive.starts_with("img-src"))
        .collect();
    assert_eq!(images, ["img-src 'self'"]);
}

/// A project that checks, in a directory whose name carries an escape
/// sequence; `manifest` is written into the `[project]` table.
#[cfg(unix)]
fn project_in_a_directory_with_an_escape(
    manifest: &str,
) -> (tempfile::TempDir, std::path::PathBuf) {
    let scratch = tempfile::tempdir().expect("a temp dir creates");
    let project = scratch.path().join("pro\u{1b}[2Jject");
    std::fs::create_dir_all(project.join("argument")).expect("create the project");
    std::fs::write(
        project.join("inka.toml"),
        format!("[project]\nname = \"demo\"\n{manifest}\n[values]\nfiles = []\n"),
    )
    .expect("write inka.toml");
    std::fs::write(
        project.join("argument/main.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    )
    .expect("write the argument");
    (scratch, project)
}

/// The exit status of an `inka serve` that does not start, and what it
/// wrote to standard error.
fn refused_to_start(project: &Path, arguments: &[&str]) -> (Option<i32>, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_inka"))
        .env(
            "INKA_CONFIG_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
        )
        .arg("serve")
        .arg(project)
        .args(["--port", "0"])
        .args(arguments)
        .output()
        .expect("the inka binary should start");
    (
        output.status.code(),
        String::from_utf8(output.stderr).expect("UTF-8"),
    )
}

#[cfg(unix)]
#[test]
fn a_project_of_another_version_is_refused_with_the_escape_of_its_path_as_a_code_point() {
    // Arrange
    let (_scratch, project) = project_in_a_directory_with_an_escape("inka-version = \"9.9.9\"\n");

    // Act
    let (code, stderr) = refused_to_start(&project, &[]);

    // Assert: refused before listening, as any project of another version.
    assert_eq!(code, Some(1), "{stderr:?}");
    assert!(stderr.starts_with("error: "), "{stderr:?}");
    assert!(
        stderr.contains("pro<U+001B>[2Jject/inka.toml: the project uses inka 9.9.9"),
        "{stderr:?}"
    );
    assert!(!stderr.contains('\u{1b}'), "{stderr:?}");
}

#[test]
fn a_bundle_that_is_not_there_is_named_with_the_escape_of_its_path_as_a_code_point() {
    // Act: no such directory; nothing is made on disk.
    let (code, stderr) =
        refused_to_start(&workspace_fixture("aocs"), &["--assets", "no\u{1b}[2Jdir"]);

    // Assert
    assert_eq!(code, Some(1), "{stderr:?}");
    assert_eq!(stderr, "error: no viewer bundle at `no<U+001B>[2Jdir`\n");
}

#[cfg(unix)]
#[test]
fn what_a_read_only_server_says_at_startup_has_the_escape_of_a_path_as_a_code_point() {
    // Arrange: a record file that does not read, so which defeaters are
    // registered is not known, which is said with the path of the file.
    let (_scratch, project) = project_in_a_directory_with_an_escape("");
    std::fs::create_dir(project.join("records")).expect("create records/");
    std::fs::write(project.join("records/alice.jsonl"), "not a record\n").expect("write a record");

    // Act: the server starts all the same.
    let server = Server::start_in(&project);

    // Assert
    assert!(
        server
            .startup
            .contains("warning: which defeaters are registered is not known: "),
        "{:?}",
        server.startup
    );
    assert!(
        server
            .startup
            .contains("pro<U+001B>[2Jject/records/alice.jsonl:1: "),
        "{:?}",
        server.startup
    );
    assert!(!server.startup.contains('\u{1b}'), "{:?}", server.startup);
}
