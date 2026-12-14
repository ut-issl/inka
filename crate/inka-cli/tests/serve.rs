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

    // Arrange: a project of format 2 with a defeater no record registers,
    // and a port something else is listening on.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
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

    // The same server on a free port registers it.
    let server = Server::start_with(dir.path(), &["--as", "alice"]);
    assert!(
        server
            .startup
            .contains("inka serve: registered fiat:doubt from source"),
        "{}",
        server.startup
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
}

#[test]
fn a_recording_server_names_the_record_file_the_reviewer_has() {
    // Arrange: a project of format 2 in which `alice` has a record file.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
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

/// A project of format 2 with a defeater no record registers.
fn with_a_defeater() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n[values]\nfiles = []\n",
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

    // Act: started under the certificate's name, it registers the defeater.
    let server = Server::start_configured(dir.path(), config.path(), &["--as", "iwata"]);

    // Assert: the hold it wrote is signed by the device, and verifies.
    assert!(
        server
            .startup
            .contains("inka serve: registered fiat:doubt from source"),
        "{}",
        server.startup
    );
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
    let record = inka_core::record::v2::Record::from_line(text.trim_end())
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

    // Assert: it says it records, as whom, and that it signs; and it
    // registers the defeater under a signed hold.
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
    let record = inka_core::record::v2::Record::from_line(text.trim_end())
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
    std::fs::remove_dir_all(dir.path().join("records")).expect("the records are removed");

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
