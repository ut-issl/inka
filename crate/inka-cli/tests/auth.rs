//! `inka auth`, and renewing its certificate as a session starts, against a
//! stand-in for GitHub and the issuer: a local HTTP server that runs the
//! device flow and issues certificates under the test issuer key, which the
//! binary the tests run trusts. Neither the real issuer nor GitHub is asked.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command as Process, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use assert_cmd::Command;
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{LOGGED_IN_EXTENSION, Provider};
use inka_core::record::v2::Record;
use predicates::prelude::*;
use serde_json::{Value, json};
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::encoding::{Decode, Decoder};
use ssh_key::{Certificate, PrivateKey, PublicKey, SshSig};

mod common;
use common::owner_only;

const DAY: u64 = 86_400;
const CLIENT_ID: &str = "Iv23lirQJG9e0Es6oCQU";
const TOKEN: &str = "ghu_TestAccessTokenNeverKept0001";
const REFRESH_TOKEN: &str = "ghr_TestRefreshTokenNeverKept0001";
const USER_CODE: &str = "WDJB-MJHT";
const LOGIN: &str = "octo-reviewer";
const ACCOUNT: &str = "4242";
const PROFILE_NAME: &str = "Octo Reviewer";
const GOOGLE_TOKEN: &str = "ya29.TestGoogleTokenNeverKept0001";
const GOOGLE_USER_CODE: &str = "GQVQ-JKEC";
const GOOGLE_EMAIL: &str = "iwata.taro@example.com";
/// A Google account id: 21 digits.
const GOOGLE_ACCOUNT: &str = "109876543210987654321";

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

fn day(seconds: u64) -> String {
    let seconds = i64::try_from(seconds).expect("a time");
    jiff::Timestamp::from_second(seconds)
        .expect("a time")
        .strftime("%Y-%m-%d")
        .to_string()
}

/// What the stand-in was asked, and how it answers.
#[derive(Default)]
struct State {
    /// Each request: its path and its body.
    requests: Vec<(String, String)>,
    /// When each request came, in the order of `requests`.
    times: Vec<std::time::Instant>,
    /// What the polls answer first, in order, before the pending ones and
    /// the token.
    polls: std::collections::VecDeque<Value>,
    /// How many polls answer `authorization_pending` before the token.
    pending: usize,
    /// An answer `POST /issuer/renew` gives instead of a certificate.
    renewal_refused: Option<(u16, Value)>,
    /// Challenges handed out.
    challenges: usize,
    /// How long `POST /issuer/challenge` waits before it answers 503
    /// instead of a challenge.
    challenge_stalls: Option<std::time::Duration>,
    /// A certificate line written to this file as `POST /issuer/renew`
    /// is answered, as a login that finishes meanwhile writes one.
    login_meanwhile: Option<(std::path::PathBuf, String)>,
    /// The fingerprints of the keys certified for the account, which
    /// `POST /issuer/stop` stops.
    account_keys: Vec<String>,
    /// The fingerprints of the keys stopped, which get no certificate.
    stopped: BTreeSet<String>,
    /// What `POST /issuer/google/token` answers first, in order, before the
    /// token.
    google_polls: std::collections::VecDeque<(u16, Value)>,
    /// What `POST /issuer/google/device` answers instead of a code.
    google_unavailable: bool,
}

/// GitHub under `/github` and the issuer under `/issuer`, on a port of this
/// machine, until the test ends.
struct Stand {
    url: String,
    state: Arc<Mutex<State>>,
}

impl Stand {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let state = Arc::new(Mutex::new(State {
            pending: 1,
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                answer(stream, &shared);
            }
        });
        Self { url, state }
    }

    fn issuer(&self) -> String {
        format!("{}/issuer", self.url)
    }

    fn github(&self) -> String {
        format!("{}/github", self.url)
    }

    /// The paths asked, in order.
    fn paths(&self) -> Vec<String> {
        let state = self.state.lock().expect("the state");
        state
            .requests
            .iter()
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// The bodies of the requests to `path`.
    fn bodies(&self, path: &str) -> Vec<String> {
        let state = self.state.lock().expect("the state");
        state
            .requests
            .iter()
            .filter(|(asked, _)| asked == path)
            .map(|(_, body)| body.clone())
            .collect()
    }
}

/// Reads one request from `stream` and answers it.
fn answer(stream: TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let body = String::from_utf8(body).unwrap_or_default();
    let (status, answer) = route(&path, &body, state);
    let answer = answer.to_string();
    let mut stream = reader.into_inner();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{answer}",
        answer.len()
    );
}

fn route(path: &str, body: &str, state: &Mutex<State>) -> (u16, Value) {
    let mut state = state.lock().expect("the state");
    state.requests.push((path.to_owned(), body.to_owned()));
    state.times.push(std::time::Instant::now());
    match path {
        "/github/login/device/code" | "/github/login/oauth/access_token" => {
            github(path, body, &mut state)
        }
        "/issuer/challenge" => {
            if let Some(stall) = state.challenge_stalls {
                drop(state);
                std::thread::sleep(stall);
                return (503, json!({"error": "internal", "message": "down"}));
            }
            state.challenges += 1;
            (
                200,
                json!({"challenge": format!("{:064x}", state.challenges), "expires_at": now() + 300}),
            )
        }
        "/issuer/certificate" => {
            let request: Value = serde_json::from_str(body).expect("JSON");
            if request["login"]["provider"] == "google" {
                return google_certificate(&request, &state);
            }
            if request["login"]["access_token"] != TOKEN {
                return (
                    401,
                    json!({"error": "login_refused", "message": "not the token"}),
                );
            }
            let key = PublicKey::from_openssh(request["public_key"].as_str().expect("a key"))
                .expect("a key");
            check_proof(&key, &request, "certificate-request@inka-project.org");
            if state.stopped.contains(&fingerprint_of(&key)) {
                return (403, json!({"error": "key_stopped", "message": "stopped"}));
            }
            let display_name = request["display_name"].as_str().unwrap_or(PROFILE_NAME);
            (
                200,
                json!({"certificate": issue(&key, display_name, &day(now()), now())}),
            )
        }
        "/issuer/renew" => {
            if let Some((status, refusal)) = state.renewal_refused.clone() {
                return (status, refusal);
            }
            if let Some((path, line)) = state.login_meanwhile.take() {
                std::fs::write(path, format!("{line}\n")).expect("the newer certificate writes");
            }
            let request: Value = serde_json::from_str(body).expect("JSON");
            let old = Certificate::from_openssh(request["certificate"].as_str().expect("a line"))
                .expect("a certificate");
            let key = PublicKey::new(old.public_key().clone(), "");
            check_proof(&key, &request, "certificate-renewal@inka-project.org");
            if state.stopped.contains(&fingerprint_of(&key)) {
                return (403, json!({"error": "key_stopped", "message": "stopped"}));
            }
            let display_name = old
                .extensions()
                .get("display-name@inka-project.org")
                .expect("a display name");
            let logged_in = old
                .extensions()
                .get(LOGGED_IN_EXTENSION)
                .expect("a day of login");
            (
                200,
                json!({"certificate": issue(&key, display_name, logged_in, now())}),
            )
        }
        "/issuer/keys" | "/issuer/stop" => account(path, body, &mut state),
        "/issuer/google/device" | "/issuer/google/token" => google(path, body, &mut state),
        _ => (404, json!({"error": "not_found", "message": "not found"})),
    }
}

/// GitHub's device flow: starting a login, and polling it.
fn github(path: &str, body: &str, state: &mut State) -> (u16, Value) {
    match path {
        "/github/login/device/code" => {
            assert!(body.contains(&format!("client_id={CLIENT_ID}")), "{body}");
            (
                200,
                json!({
                    "device_code": "the-device-code",
                    "user_code": USER_CODE,
                    "verification_uri": "https://github.com/login/device",
                    "expires_in": 900,
                    "interval": 0,
                }),
            )
        }
        "/github/login/oauth/access_token" => {
            assert!(body.contains("device_code=the-device-code"), "{body}");
            if let Some(answer) = state.polls.pop_front() {
                return (200, answer);
            }
            if state.pending > 0 {
                state.pending -= 1;
                return (200, json!({"error": "authorization_pending"}));
            }
            (
                200,
                json!({
                    "access_token": TOKEN,
                    "token_type": "bearer",
                    "scope": "",
                    "expires_in": 28_800,
                    "refresh_token": REFRESH_TOKEN,
                    "refresh_token_expires_in": 15_811_200,
                }),
            )
        }
        _ => unreachable!("{path} is not a route of the device flow"),
    }
}

/// The issuer's part of Google's device flow: starting a login, and
/// polling it.
fn google(path: &str, body: &str, state: &mut State) -> (u16, Value) {
    match path {
        "/issuer/google/device" => {
            if state.google_unavailable {
                return (
                    503,
                    json!({"error": "unavailable", "message": "login with Google is not set up"}),
                );
            }
            (
                200,
                json!({
                    "device_code": "the-google-device-code",
                    "user_code": GOOGLE_USER_CODE,
                    "verification_url": "https://www.google.com/device",
                    "expires_in": 1800,
                    "interval": 0,
                }),
            )
        }
        "/issuer/google/token" => {
            let request: Value = serde_json::from_str(body).expect("JSON");
            assert_eq!(request, json!({"device_code": "the-google-device-code"}));
            if let Some(answer) = state.google_polls.pop_front() {
                return answer;
            }
            (200, json!({"access_token": GOOGLE_TOKEN}))
        }
        _ => unreachable!("{path} is not a route of Google's device flow"),
    }
}

/// A certificate for a Google login, as the issuer gives one: the address
/// is the reviewer, the account id is Google's.
fn google_certificate(request: &Value, state: &State) -> (u16, Value) {
    if request["login"]["access_token"] != GOOGLE_TOKEN {
        return (
            401,
            json!({"error": "login_refused", "message": "not the token"}),
        );
    }
    let key =
        PublicKey::from_openssh(request["public_key"].as_str().expect("a key")).expect("a key");
    check_proof(&key, request, "certificate-request@inka-project.org");
    if state.stopped.contains(&fingerprint_of(&key)) {
        return (403, json!({"error": "key_stopped", "message": "stopped"}));
    }
    let display_name = request["display_name"].as_str().unwrap_or(GOOGLE_EMAIL);
    let at = now();
    let mut builder = Grant {
        reviewer: GOOGLE_EMAIL,
        provider: Provider::Google,
        account: GOOGLE_ACCOUNT,
        display_name,
        valid_after: at - 300,
        valid_before: at + 30 * DAY,
    }
    .builder(&key);
    builder
        .extension(LOGGED_IN_EXTENSION, day(at))
        .expect("an extension");
    let certificate = builder.sign(&test_issuer::current()).expect("signs");
    (
        200,
        json!({"certificate": certificate.to_openssh().expect("a line")}),
    )
}

/// `POST /issuer/keys` and `POST /issuer/stop`, for the account of the
/// token.
fn account(path: &str, body: &str, state: &mut State) -> (u16, Value) {
    match path {
        "/issuer/keys" => {
            let request: Value = serde_json::from_str(body).expect("JSON");
            assert_login(&request);
            let keys: Vec<Value> = state
                .account_keys
                .iter()
                .map(|key| {
                    json!({
                        "key_fingerprint": key,
                        "first_certified": "2026-11-01",
                        "last_certified": "2026-12-01",
                        "stopped": state.stopped.contains(key).then_some("2026-12-02"),
                    })
                })
                .collect();
            (200, json!({ "keys": keys }))
        }
        "/issuer/stop" => {
            let request: Value = serde_json::from_str(body).expect("JSON");
            assert_login(&request);
            let key = request["key_fingerprint"]
                .as_str()
                .expect("a fingerprint")
                .to_owned();
            if !state.account_keys.contains(&key) {
                return (
                    404,
                    json!({"error": "unknown_key", "message": "not of the account"}),
                );
            }
            state.stopped.insert(key.clone());
            (
                200,
                json!({"row": {
                    "seq": 17,
                    "kind": "stop",
                    "certificate_hash": null,
                    "key_fingerprint": key,
                    "date": day(now()),
                    "previous_hash": "00",
                }}),
            )
        }
        _ => unreachable!("{path} is not a route of the account"),
    }
}

/// Asserts that the request's `login` is the GitHub token or the Google
/// one, each with its provider.
fn assert_login(request: &Value) {
    let login = &request["login"];
    assert!(
        *login == json!({"provider": "github", "access_token": TOKEN})
            || *login == json!({"provider": "google", "access_token": GOOGLE_TOKEN}),
        "{login}"
    );
}

/// The SHA-256 fingerprint of `key`, as the issuer names keys.
fn fingerprint_of(key: &PublicKey) -> String {
    key.fingerprint(ssh_key::HashAlg::Sha256).to_string()
}

/// Asserts that the request's `signature` is an sshsig by `key` over its
/// `challenge`, under `namespace`.
fn check_proof(key: &PublicKey, request: &Value, namespace: &str) {
    let bytes =
        Base64::decode_vec(request["signature"].as_str().expect("a signature")).expect("base64");
    let mut decoder = Decoder::from_bytes(&bytes).expect("a blob");
    let sig = SshSig::decode(&mut decoder).expect("an sshsig");
    assert_eq!(sig.namespace(), namespace);
    key.verify(
        namespace,
        request["challenge"]
            .as_str()
            .expect("a challenge")
            .as_bytes(),
        &sig,
    )
    .expect("the proof verifies");
}

/// The certificate the stand-in issues to `key`, as the issuer does, under
/// the current test issuer key: a line without a comment.
fn issue(key: &PublicKey, display_name: &str, logged_in: &str, at: u64) -> String {
    certificate(key, display_name, Some(logged_in), at - 300, at + 30 * DAY)
        .to_openssh()
        .expect("a line")
}

fn certificate(
    key: &PublicKey,
    display_name: &str,
    logged_in: Option<&str>,
    valid_after: u64,
    valid_before: u64,
) -> Certificate {
    certificate_of(
        Provider::GitHub,
        key,
        display_name,
        logged_in,
        valid_after,
        valid_before,
    )
}

/// [`certificate`] for an account of `provider`: the GitHub account of
/// [`LOGIN`], or the Google account of [`GOOGLE_EMAIL`].
fn certificate_of(
    provider: Provider,
    key: &PublicKey,
    display_name: &str,
    logged_in: Option<&str>,
    valid_after: u64,
    valid_before: u64,
) -> Certificate {
    let (reviewer, account) = match provider {
        Provider::GitHub => (LOGIN, ACCOUNT),
        Provider::Google => (GOOGLE_EMAIL, GOOGLE_ACCOUNT),
    };
    let mut builder = Grant {
        reviewer,
        provider,
        account,
        display_name,
        valid_after,
        valid_before,
    }
    .builder(key);
    if let Some(logged_in) = logged_in {
        builder
            .extension(LOGGED_IN_EXTENSION, logged_in)
            .expect("an extension");
    }
    builder.sign(&test_issuer::current()).expect("signs")
}

/// A device in a new configuration directory: the test device key, and its
/// certificate valid until `valid_before`, for a login on `logged_in`.
fn device(valid_before: u64, logged_in: Option<&str>) -> tempfile::TempDir {
    device_of(Provider::GitHub, valid_before, logged_in)
}

/// [`device`] with a certificate for an account of `provider`.
fn device_of(provider: Provider, valid_before: u64, logged_in: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let key = test_issuer::device_key(7);
    let key_file = dir.path().join("device_ed25519");
    std::fs::write(
        &key_file,
        key.to_openssh(ssh_key::LineEnding::LF)
            .expect("the key writes")
            .as_bytes(),
    )
    .expect("the key file writes");
    owner_only(&key_file);
    let certificate = certificate_of(
        provider,
        key.public_key(),
        PROFILE_NAME,
        logged_in,
        now() - 25 * DAY,
        valid_before,
    );
    std::fs::write(
        dir.path().join("device_ed25519-cert.pub"),
        format!("{}\n", certificate.to_openssh().expect("a line")),
    )
    .expect("the certificate writes");
    dir
}

/// The certificate in the configuration directory `config`.
fn certificate_in(config: &Path) -> Certificate {
    let line = std::fs::read_to_string(config.join("device_ed25519-cert.pub"))
        .expect("a certificate file");
    Certificate::from_openssh(line.trim()).expect("a certificate")
}

/// A project of format 2 with the nodes `leaf` and `other`.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"auth\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \"M0\"\n\n\
         [values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    std::fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    std::fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        \
         other\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat other {\n    ```\n    also taken as given\n    ```\n}\n",
    )
    .expect("the argument writes");
    dir
}

/// `inka` with `config` as its configuration directory, asking `issuer`
/// and `github`, with no proxy in the way.
fn inka(config: &Path, issuer: &str, github: &str) -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    command
        .env("INKA_CONFIG_DIR", config)
        .env("INKA_ISSUER_URL", issuer)
        .env("INKA_GITHUB_URL", github)
        .env("NO_COLOR", "1");
    for proxy in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env_remove(proxy);
    }
    command
}

fn on(stand: &Stand, config: &Path) -> Command {
    inka(config, &stand.issuer(), &stand.github())
}

/// A URL where nothing answers: a port that was free a moment ago.
fn offline() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    drop(listener);
    url
}

/// The one record of `reviewer` in `project`, verified as `inka eval`
/// verifies it.
fn record_of(project: &Path, reviewer: &str) -> Record {
    let text = std::fs::read_to_string(project.join(format!("records/{reviewer}.jsonl")))
        .expect("the record is written");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1, "{text}");
    Record::from_line(lines[0])
        .expect("the line reads")
        .verified(&test_issuer::issuers())
        .expect("the line verifies")
}

/// Asserts that no request carried the private key `key`, that the token
/// went to the issuer in one request and is kept nowhere, and that `config`
/// holds the key and its certificate alone.
fn nothing_secret_left(stand: &Stand, config: &Path, key: &PrivateKey) {
    let private = key.to_openssh(ssh_key::LineEnding::LF).expect("the key");
    let private_body: String = private
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    for (path, body) in &stand.state.lock().expect("the state").requests {
        assert!(!body.contains("PRIVATE"), "{path}: {body}");
        assert!(!body.contains(&private_body), "{path}: {body}");
    }
    assert_eq!(
        stand.paths(),
        [
            "/github/login/device/code",
            "/github/login/oauth/access_token",
            "/github/login/oauth/access_token",
            "/issuer/challenge",
            "/issuer/certificate",
        ]
    );
    // The access token went in the certificate request alone, once, and the
    // refresh token nowhere.
    let carrying: Vec<String> = stand
        .state
        .lock()
        .expect("the state")
        .requests
        .iter()
        .filter(|(_, body)| body.contains(TOKEN))
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(carrying, ["/issuer/certificate"]);
    for (path, body) in &stand.state.lock().expect("the state").requests {
        assert!(!body.contains(REFRESH_TOKEN), "{path}: {body}");
    }
    let files: BTreeSet<String> = std::fs::read_dir(config)
        .expect("the directory")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        files,
        BTreeSet::from([
            "device_ed25519".to_owned(),
            "device_ed25519-cert.pub".to_owned(),
            "device_ed25519-cert.pub.lock".to_owned(),
        ])
    );
    for file in &files {
        let text = std::fs::read_to_string(config.join(file)).expect("a file");
        assert!(
            !text.contains(TOKEN) && !text.contains(REFRESH_TOKEN),
            "{file}"
        );
    }
}

#[test]
fn auth_makes_a_key_gets_a_certificate_and_review_then_signs_as_the_account() {
    // Arrange: a device with no configuration directory yet.
    let stand = Stand::start();
    let home = tempfile::tempdir().expect("a temp dir creates");
    let config = home.path().join("inka");

    // Act
    let auth = on(&stand, &config).arg("auth").assert().success();

    // Assert: the key is made and kept on the device alone, the code is
    // shown, and the device records as the account.
    let stderr = String::from_utf8(auth.get_output().stderr.clone()).expect("UTF-8");
    assert!(
        stderr.contains(&format!(
            "inka auth: made the device key {}",
            config.join("device_ed25519").display()
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "inka auth: open https://github.com/login/device and enter the code {USER_CODE}"
        )),
        "{stderr}"
    );
    let certificate = certificate_in(&config);
    let stdout = String::from_utf8(auth.get_output().stdout.clone()).expect("UTF-8");
    let until =
        jiff::Timestamp::from_second(i64::try_from(certificate.valid_before()).expect("a time"))
            .expect("a time");
    assert_eq!(
        stdout,
        format!(
            "this device records as ✓ Octo Reviewer <octo-reviewer>\n\
             the certificate is valid until {until}\n"
        )
    );
    let key = PrivateKey::from_openssh(
        std::fs::read_to_string(config.join("device_ed25519")).expect("the key file"),
    )
    .expect("an OpenSSH key");
    assert!(!key.is_encrypted());
    assert_eq!(key.algorithm(), ssh_key::Algorithm::Ed25519);
    assert_eq!(certificate.public_key(), key.public_key().key_data());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(config.join("device_ed25519"))
            .expect("the key file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    nothing_secret_left(&stand, &config, &key);

    // Act: a review on the device.
    let project = project();
    on(&stand, &config)
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr("");

    // Assert: signed as the account, under the certificate.
    let record = record_of(project.path(), LOGIN);
    let signer = record.signer().expect("a signed record");
    assert_eq!(signer.reviewer(), LOGIN);
    assert_eq!(signer.account(), ACCOUNT);
    assert_eq!(signer.display_name(), PROFILE_NAME);
}

#[test]
fn auth_keeps_a_key_the_device_has() {
    let stand = Stand::start();
    let config = device(now() + 20 * DAY, Some(&day(now())));
    let before = std::fs::read_to_string(config.path().join("device_ed25519")).expect("a key");

    on(&stand, config.path())
        .arg("auth")
        .assert()
        .success()
        .stderr(predicate::str::contains("made the device key").not());

    let after = std::fs::read_to_string(config.path().join("device_ed25519")).expect("a key");
    assert_eq!(before, after);
    assert_eq!(
        certificate_in(config.path()).public_key(),
        test_issuer::device_key(7).public_key().key_data()
    );
}

#[test]
fn a_display_name_given_to_auth_is_shown_with_the_reviewer_and_remembered() {
    let stand = Stand::start();
    let config = tempfile::tempdir().expect("a temp dir creates");

    // Act
    on(&stand, config.path())
        .args(["auth", "--display-name", " Iwata Taro "])
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "this device records as ✓ Iwata Taro <octo-reviewer>\n",
        ));

    // Assert: asked for, remembered, and shown with the reviewer name on
    // what the device then records.
    let asked: Value = serde_json::from_str(&stand.bodies("/issuer/certificate")[0]).expect("JSON");
    assert_eq!(asked["display_name"], "Iwata Taro");
    assert_eq!(
        std::fs::read_to_string(config.path().join("display-name")).expect("remembered"),
        "Iwata Taro\n"
    );
    let project = project();
    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--hold", "--comment", "not shown yet"])
        .assert()
        .success();
    inka(config.path(), &stand.issuer(), &stand.github())
        .arg("eval")
        .arg(project.path())
        .assert()
        .stdout(predicate::str::contains(
            "on hold by ✓ Iwata Taro <octo-reviewer> on the command line",
        ));

    // A later login without the flag asks for the remembered name.
    stand.state.lock().expect("the state").pending = 0;
    on(&stand, config.path())
        .arg("auth")
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "this device records as ✓ Iwata Taro <octo-reviewer>\n",
        ));
    let asked: Value = serde_json::from_str(&stand.bodies("/issuer/certificate")[1]).expect("JSON");
    assert_eq!(asked["display_name"], "Iwata Taro");
}

#[test]
fn without_a_display_name_the_profile_name_is_asked_for() {
    let stand = Stand::start();
    let config = tempfile::tempdir().expect("a temp dir creates");
    on(&stand, config.path()).arg("auth").assert().success();
    let asked: Value = serde_json::from_str(&stand.bodies("/issuer/certificate")[0]).expect("JSON");
    assert!(asked.get("display_name").is_none(), "{asked}");
    assert!(!config.path().join("display-name").exists());
}

#[test]
fn a_display_name_the_issuer_would_refuse_is_refused_before_anything_is_asked() {
    let stand = Stand::start();
    let config = tempfile::tempdir().expect("a temp dir creates");
    on(&stand, config.path())
        .args(["auth", "--display-name", "a\nb"])
        .assert()
        .failure()
        .stderr("error: --display-name is not 1 to 100 characters without a control character\n");
    assert_eq!(stand.paths(), Vec::<String>::new());
    assert!(!config.path().join("device_ed25519").exists());
}

#[test]
fn a_certificate_near_its_expiry_is_renewed_when_a_review_starts_without_a_prompt() {
    // Arrange: 3 days left, logged in 40 days ago.
    let stand = Stand::start();
    let logged_in = day(now() - 40 * DAY);
    let config = device(now() + 3 * DAY, Some(&logged_in));
    let project = project();

    // Act: nothing on standard input.
    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .write_stdin("")
        .assert()
        .success()
        .stderr("");

    // Assert: renewed without GitHub, for the same login, and the record is
    // signed under the new certificate.
    assert_eq!(stand.paths(), ["/issuer/challenge", "/issuer/renew"]);
    let renewed = certificate_in(config.path());
    assert!(renewed.valid_before() > now() + 29 * DAY);
    assert_eq!(
        renewed.extensions().get(LOGGED_IN_EXTENSION),
        Some(&logged_in)
    );
    let record = record_of(project.path(), LOGIN);
    assert_eq!(
        record.signature().expect("a signature").cert,
        renewed.to_openssh().expect("a line")
    );
}

#[test]
fn a_certificate_near_its_expiry_is_renewed_when_a_recording_server_starts() {
    let stand = Stand::start();
    let config = device(now() + 5 * DAY, Some(&day(now() - DAY)));
    let project = project();

    let mut server = Process::new(env!("CARGO_BIN_EXE_inka"))
        .env("INKA_CONFIG_DIR", config.path())
        .env("INKA_ISSUER_URL", stand.issuer())
        .env("INKA_GITHUB_URL", stand.github())
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .arg("serve")
        .arg(project.path())
        .args(["--port", "0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the server starts");
    let stderr = server.stderr.take().expect("stderr");
    let mut startup = String::new();
    for line in BufReader::new(stderr).lines() {
        let line = line.expect("a line");
        startup.push_str(&line);
        startup.push('\n');
        if line.starts_with("inka serve: http://") {
            break;
        }
    }
    let _ = server.kill();
    let _ = server.wait();

    assert!(
        startup.contains("recording decisions as `octo-reviewer`"),
        "{startup}"
    );
    assert!(
        !startup.contains("certificate on this device expires"),
        "{startup}"
    );
    assert!(!startup.contains("inka auth"), "{startup}");
    assert_eq!(stand.paths(), ["/issuer/challenge", "/issuer/renew"]);
    assert!(certificate_in(config.path()).valid_before() > now() + 29 * DAY);
}

#[test]
fn with_a_valid_certificate_and_no_network_a_record_is_still_signed() {
    let project = project();
    let away = offline();
    for days_left in [20, 5] {
        let config = device(now() + days_left * DAY, Some(&day(now() - DAY)));
        let before = certificate_in(config.path());

        // Silent: more than 2 days are left.
        inka(config.path(), &away, &away)
            .args(["review", "--path"])
            .arg(project.path())
            .args(["leaf", "--accept"])
            .assert()
            .success()
            .stderr("");

        assert_eq!(certificate_in(config.path()), before);
        let record = record_of(project.path(), LOGIN);
        assert_eq!(
            record.signature().expect("a signature").cert,
            before.to_openssh().expect("a line")
        );
        std::fs::remove_dir_all(project.path().join("records")).expect("the records go");
    }
}

#[test]
fn with_less_than_two_days_left_a_renewal_that_fails_is_warned_of_and_the_record_signed() {
    let project = project();
    let away = offline();
    let config = device(now() + DAY, Some(&day(now() - DAY)));

    inka(config.path(), &away, &away)
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr(
            predicate::str::starts_with("warning: the certificate on this device expires at ")
                .and(predicate::str::contains(
                    "and it could not be renewed: the issuer: it could not be reached: ",
                ))
                .and(predicate::str::ends_with("; `inka auth` gets a new one\n")),
        );
    assert!(record_of(project.path(), LOGIN).signer().is_some());
}

#[test]
fn a_login_90_days_old_is_not_renewed_and_auth_is_asked_for() {
    let stand = Stand::start();
    let project = project();
    // Logged in 95 days ago, by the certificate: the issuer is not asked.
    let config = device(now() + 3 * DAY, Some(&day(now() - 95 * DAY)));

    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr(
            predicate::str::starts_with(
                "warning: the login of the certificate on this device is 90 days old or more, \
                 so it is not renewed, and it expires at ",
            )
            .and(predicate::str::ends_with(
                "; run `inka auth` to log in again\n",
            )),
        );
    assert_eq!(stand.paths(), Vec::<String>::new());
    assert!(record_of(project.path(), LOGIN).signer().is_some());
}

#[test]
fn a_certificate_that_does_not_say_when_the_login_was_is_not_renewed_and_says_so() {
    let stand = Stand::start();
    let project = project();
    for logged_in in [None, Some("13 December 2026")] {
        let config = device(now() + 3 * DAY, logged_in);
        let review = on(&stand, config.path())
            .args(["review", "--path"])
            .arg(project.path())
            .args(["leaf", "--accept"])
            .assert()
            .success();
        let stderr = String::from_utf8(review.get_output().stderr.clone()).expect("UTF-8");
        assert!(
            stderr.starts_with(
                "warning: the certificate on this device does not say when you logged in, so it \
                 is not renewed, and it expires at "
            ),
            "{stderr}"
        );
        assert!(
            stderr.ends_with("; run `inka auth` to log in again\n"),
            "{stderr}"
        );
        assert!(!stderr.contains("90 days"), "{stderr}");
        std::fs::remove_dir_all(project.path().join("records")).expect("the records go");
    }
    assert_eq!(stand.paths(), Vec::<String>::new());
}

#[test]
fn when_the_issuer_says_the_login_is_too_old_auth_is_asked_for() {
    let stand = Stand::start();
    stand.state.lock().expect("the state").renewal_refused = Some((
        403,
        json!({"error": "login_expired", "message": "log in again"}),
    ));
    let project = project();
    let config = device(now() + 3 * DAY, Some(&day(now() - DAY)));

    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr(predicate::str::contains("run `inka auth` to log in again"));
    assert_eq!(stand.paths(), ["/issuer/challenge", "/issuer/renew"]);
}

#[test]
fn the_warnings_of_a_google_certificate_name_the_google_login() {
    let project = project();
    let again = "`inka auth --provider google`";
    // Logged in 95 days ago, and with no day of login: not renewed.
    for logged_in in [Some(day(now() - 95 * DAY)), None] {
        let stand = Stand::start();
        let config = device_of(Provider::Google, now() + 3 * DAY, logged_in.as_deref());
        let review = on(&stand, config.path())
            .args(["review", "--path"])
            .arg(project.path())
            .args(["leaf", "--accept"])
            .assert()
            .success();
        let stderr = String::from_utf8(review.get_output().stderr.clone()).expect("UTF-8");
        assert!(
            stderr.ends_with(&format!("; run {again} to log in again\n")),
            "{stderr}"
        );
        assert_eq!(stand.paths(), Vec::<String>::new());
        std::fs::remove_dir_all(project.path().join("records")).expect("the records go");
    }
    // A renewal that fails with less than two days left.
    let away = offline();
    let config = device_of(Provider::Google, now() + DAY, Some(&day(now() - DAY)));
    inka(config.path(), &away, &away)
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr(predicate::str::ends_with(format!(
            "; {again} gets a new one\n"
        )));
}

#[test]
fn a_certificate_near_its_expiry_is_renewed_when_signing_holds_again_starts() {
    let stand = Stand::start();
    let project = project();
    let config = device(now() + 3 * DAY, Some(&day(now() - DAY)));

    // Without a terminal it asks nothing and stops, after the renewal.
    on(&stand, config.path())
        .args(["review", "--sign-holds", "--path"])
        .arg(project.path())
        .write_stdin("")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("standard input is not a terminal"));

    assert_eq!(stand.paths(), ["/issuer/challenge", "/issuer/renew"]);
    assert!(certificate_in(config.path()).valid_before() > now() + 29 * DAY);
}

#[test]
fn a_renewal_does_not_overwrite_a_login_that_finished_meanwhile() {
    let stand = Stand::start();
    let project = project();
    let config = device(now() + 3 * DAY, Some(&day(now() - DAY)));
    let newer = issue(
        test_issuer::device_key(7).public_key(),
        "Logged In Meanwhile",
        &day(now()),
        now(),
    );
    stand.state.lock().expect("the state").login_meanwhile =
        Some((config.path().join("device_ed25519-cert.pub"), newer.clone()));

    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr("");

    // The newer certificate is kept, and the session signs under it.
    assert_eq!(stand.paths(), ["/issuer/challenge", "/issuer/renew"]);
    assert_eq!(
        certificate_in(config.path()).to_openssh().expect("a line"),
        newer
    );
    let record = record_of(project.path(), LOGIN);
    assert_eq!(record.signature().expect("a signature").cert, newer);
    assert_eq!(
        record.signer().expect("signed").display_name(),
        "Logged In Meanwhile"
    );
}

#[test]
fn a_certificate_that_expires_while_its_renewal_fails_is_not_used() {
    let stand = Stand::start();
    stand.state.lock().expect("the state").challenge_stalls =
        Some(std::time::Duration::from_millis(2_500));
    let project = project();
    // Two seconds left, which the stalled issuer outlasts.
    let config = device(now() + 2, Some(&day(now() - DAY)));

    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept", "--as", LOGIN])
        .assert()
        .success()
        .stderr(
            predicate::str::starts_with(
                "warning: the certificate on this device cannot sign: the certificate expired at ",
            )
            .and(predicate::str::contains(
                "records are written unsigned, under --as",
            )),
        );
    let text = std::fs::read_to_string(project.path().join(format!("records/{LOGIN}.jsonl")))
        .expect("the record is written");
    let record = Record::from_line(text.trim_end()).expect("the line reads");
    assert!(record.signature().is_none(), "{text}");
}

#[test]
fn a_display_name_that_cannot_be_remembered_is_warned_of_and_the_login_stands() {
    let stand = Stand::start();
    let config = tempfile::tempdir().expect("a temp dir creates");
    // A directory where the file would go: it cannot be written.
    std::fs::create_dir(config.path().join("display-name")).expect("a directory");

    on(&stand, config.path())
        .args(["auth", "--display-name", "Iwata Taro"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "this device records as ✓ Iwata Taro <octo-reviewer>\n",
        ))
        .stderr(predicate::str::contains(
            "warning: the display name could not be remembered in ",
        ));
    assert!(config.path().join("device_ed25519-cert.pub").exists());
}

#[test]
fn slow_down_lengthens_the_interval_and_the_login_goes_on() {
    let stand = Stand::start();
    {
        let mut state = stand.state.lock().expect("the state");
        state.pending = 0;
        state
            .polls
            .push_back(json!({"error": "slow_down", "interval": 1}));
    }
    let config = tempfile::tempdir().expect("a temp dir creates");

    on(&stand, config.path()).arg("auth").assert().success();

    assert_eq!(
        stand.paths(),
        [
            "/github/login/device/code",
            "/github/login/oauth/access_token",
            "/github/login/oauth/access_token",
            "/issuer/challenge",
            "/issuer/certificate",
        ]
    );
    // The first poll at once, at GitHub's interval of 0; the next one
    // second later, at the interval slow_down gave.
    let times = stand.state.lock().expect("the state").times.clone();
    assert!(
        times[2] - times[1] >= std::time::Duration::from_secs(1),
        "{:?}",
        times[2] - times[1]
    );
}

#[test]
fn a_code_that_expires_or_a_login_cancelled_stops_and_asks_the_issuer_nothing() {
    for (error, message) in [
        (
            "expired_token",
            "error: the code expired before the login; run `inka auth` again\n",
        ),
        (
            "access_denied",
            "error: the login was cancelled on GitHub\n",
        ),
    ] {
        let stand = Stand::start();
        {
            let mut state = stand.state.lock().expect("the state");
            state.pending = 0;
            state.polls.push_back(json!({"error": error}));
        }
        let config = tempfile::tempdir().expect("a temp dir creates");

        on(&stand, config.path())
            .arg("auth")
            .assert()
            .code(1)
            .stdout("")
            .stderr(predicate::str::ends_with(message));

        assert_eq!(
            stand.paths(),
            [
                "/github/login/device/code",
                "/github/login/oauth/access_token",
            ],
            "{error}"
        );
        assert!(!config.path().join("device_ed25519-cert.pub").exists());
    }
}

/// The fingerprint of the device key of [`device`].
fn device_fingerprint() -> String {
    fingerprint_of(test_issuer::device_key(7).public_key())
}

/// A fingerprint of a key of another device of the account.
fn lost_fingerprint() -> String {
    fingerprint_of(test_issuer::device_key(8).public_key())
}

#[test]
fn a_key_named_with_yes_is_stopped_with_the_login_alone_and_this_device_is_untouched() {
    let stand = Stand::start();
    let lost = lost_fingerprint();
    stand.state.lock().expect("the state").account_keys = vec![device_fingerprint(), lost.clone()];
    let config = device(now() + 20 * DAY, Some(&day(now() - DAY)));
    let before = certificate_in(config.path());

    let stopped = on(&stand, config.path())
        .args(["auth", "--stop", &lost, "--yes"])
        .assert()
        .success();

    assert_eq!(
        String::from_utf8(stopped.get_output().stdout.clone()).expect("UTF-8"),
        format!(
            "stopped the key {lost} on {}: the issuer certifies it no more, and its stop is row \
             17 of the public log\n",
            day(now())
        )
    );
    assert!(
        stand
            .state
            .lock()
            .expect("the state")
            .stopped
            .contains(&lost)
    );
    // No list is asked for and no certificate: the login, then the stop.
    assert_eq!(
        stand.paths(),
        [
            "/github/login/device/code",
            "/github/login/oauth/access_token",
            "/github/login/oauth/access_token",
            "/issuer/stop",
        ]
    );
    assert_eq!(certificate_in(config.path()), before);
    assert!(config.path().join("device_ed25519").exists());
}

#[test]
fn stopping_the_key_of_this_device_removes_it_and_its_certificate() {
    let stand = Stand::start();
    let mine = device_fingerprint();
    stand.state.lock().expect("the state").account_keys = vec![mine.clone()];
    let config = device(now() + 20 * DAY, Some(&day(now() - DAY)));

    let stopped = on(&stand, config.path())
        .args(["auth", "--stop", &mine, "--yes"])
        .assert()
        .success();

    let stderr = String::from_utf8(stopped.get_output().stderr.clone()).expect("UTF-8");
    assert!(
        stderr.contains(
            "inka auth: the key of this device and its certificate are removed; it signs nothing \
             until `inka auth` makes a new key"
        ),
        "{stderr}"
    );
    assert!(!config.path().join("device_ed25519").exists());
    assert!(!config.path().join("device_ed25519-cert.pub").exists());
}

#[test]
fn a_key_not_of_the_account_is_not_stopped_and_says_so() {
    let stand = Stand::start();
    stand.state.lock().expect("the state").account_keys = vec![device_fingerprint()];
    let config = device(now() + 20 * DAY, Some(&day(now() - DAY)));
    let lost = lost_fingerprint();

    on(&stand, config.path())
        .args(["auth", "--stop", &lost, "--yes"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(format!(
            "error: no key {lost} was certified for the account you logged in with"
        )));
    assert!(stand.state.lock().expect("the state").stopped.is_empty());
    assert!(config.path().join("device_ed25519-cert.pub").exists());
}

#[test]
fn without_a_terminal_a_stop_asks_nothing_of_github_or_the_issuer_unless_named_with_yes() {
    let stand = Stand::start();
    let config = device(now() + 20 * DAY, Some(&day(now() - DAY)));
    let lost = lost_fingerprint();
    for args in [
        vec!["auth", "--stop"],
        vec!["auth", "--stop", "--yes"],
        vec!["auth", "--stop", lost.as_str()],
    ] {
        on(&stand, config.path())
            .args(&args)
            .write_stdin("y\n")
            .assert()
            .failure()
            .stdout("")
            .stderr(predicate::str::contains("the input is not a terminal"));
    }
    assert_eq!(stand.paths(), Vec::<String>::new());
    // --yes means nothing without --stop, nor --display-name with it.
    on(&stand, config.path())
        .args(["auth", "--yes"])
        .assert()
        .code(2);
    on(&stand, config.path())
        .args(["auth", "--stop", &lost, "--display-name", "X"])
        .assert()
        .code(2);
}

#[test]
fn auth_on_a_device_whose_key_was_stopped_makes_a_new_key_under_the_same_login() {
    let stand = Stand::start();
    let old = device_fingerprint();
    stand
        .state
        .lock()
        .expect("the state")
        .stopped
        .insert(old.clone());
    let config = device(now() + 20 * DAY, Some(&day(now() - DAY)));

    let auth = on(&stand, config.path()).arg("auth").assert().success();

    let stderr = String::from_utf8(auth.get_output().stderr.clone()).expect("UTF-8");
    assert!(
        stderr.contains(&format!(
            "inka auth: the key {old} on this device was stopped; it is removed with its \
             certificate"
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains("inka auth: made the device key"),
        "{stderr}"
    );
    let key = PrivateKey::from_openssh(
        std::fs::read_to_string(config.path().join("device_ed25519")).expect("a new key"),
    )
    .expect("a key");
    let new = fingerprint_of(key.public_key());
    assert_ne!(new, old);
    let certificate = certificate_in(config.path());
    assert_eq!(
        fingerprint_of(&PublicKey::new(certificate.public_key().clone(), "")),
        new
    );
    // One login: the second certificate request carries the same token.
    assert_eq!(
        stand.paths(),
        [
            "/github/login/device/code",
            "/github/login/oauth/access_token",
            "/github/login/oauth/access_token",
            "/issuer/challenge",
            "/issuer/certificate",
            "/issuer/challenge",
            "/issuer/certificate",
        ]
    );
}

#[test]
fn a_certificate_whose_key_was_stopped_is_not_used_once_its_renewal_says_so() {
    let stand = Stand::start();
    stand
        .state
        .lock()
        .expect("the state")
        .stopped
        .insert(device_fingerprint());
    let project = project();
    let config = device(now() + 5 * DAY, Some(&day(now() - DAY)));

    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept", "--as", LOGIN])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "warning: the certificate on this device cannot sign: its key was stopped by the \
             owner of the account, and is certified no more",
        ));
    let text = std::fs::read_to_string(project.path().join(format!("records/{LOGIN}.jsonl")))
        .expect("the record is written");
    assert!(!text.contains("\"sig\":\""), "{text}");
}

#[test]
fn a_certificate_far_from_its_expiry_is_not_renewed() {
    let stand = Stand::start();
    let project = project();
    let config = device(now() + 8 * DAY, Some(&day(now() - DAY)));
    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr("");
    assert_eq!(stand.paths(), Vec::<String>::new());
}

#[test]
fn auth_with_google_logs_in_through_the_issuer_and_review_signs_as_the_address() {
    let stand = Stand::start();
    stand
        .state
        .lock()
        .expect("the state")
        .google_polls
        .push_back((
            400,
            json!({"error": "authorization_pending", "message": "not yet"}),
        ));
    let config = tempfile::tempdir().expect("a temp dir creates");

    let auth = on(&stand, config.path())
        .args(["auth", "--provider", "google"])
        .assert()
        .success();

    let stderr = String::from_utf8(auth.get_output().stderr.clone()).expect("UTF-8");
    assert!(
        stderr.contains(&format!(
            "inka auth: open https://www.google.com/device and enter the code {GOOGLE_USER_CODE}"
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains("inka auth: waiting for the login on Google…"),
        "{stderr}"
    );
    let stdout = String::from_utf8(auth.get_output().stdout.clone()).expect("UTF-8");
    assert!(
        stdout.starts_with(&format!(
            "this device records as ✓ {GOOGLE_EMAIL} <{GOOGLE_EMAIL}>\n"
        )),
        "{stdout}"
    );
    // Google is asked through the issuer alone; GitHub is not asked, and the
    // token goes in the certificate request once, with its provider.
    assert_eq!(
        stand.paths(),
        [
            "/issuer/google/device",
            "/issuer/google/token",
            "/issuer/google/token",
            "/issuer/challenge",
            "/issuer/certificate",
        ]
    );
    let requests = stand.state.lock().expect("the state").requests.clone();
    let carrying: Vec<&str> = requests
        .iter()
        .filter(|(_, body)| body.contains(GOOGLE_TOKEN))
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(carrying, ["/issuer/certificate"]);
    for entry in std::fs::read_dir(config.path()).expect("the directory") {
        let text = std::fs::read_to_string(entry.expect("an entry").path()).unwrap_or_default();
        assert!(!text.contains(GOOGLE_TOKEN));
    }

    let project = project();
    on(&stand, config.path())
        .args(["review", "--path"])
        .arg(project.path())
        .args(["leaf", "--accept"])
        .assert()
        .success()
        .stderr("");
    let record = record_of(project.path(), GOOGLE_EMAIL);
    let signer = record.signer().expect("a signed record");
    assert_eq!(signer.reviewer(), GOOGLE_EMAIL);
    assert_eq!(signer.provider(), Provider::Google);
    assert_eq!(signer.account(), GOOGLE_ACCOUNT);
}

#[test]
fn a_google_login_the_issuer_cannot_offer_or_that_is_cancelled_stops_with_the_reason() {
    for (setup, message) in [
        (
            None,
            "error: the issuer does not offer login with Google yet; log in with GitHub\n",
        ),
        (
            Some((403, json!({"error": "access_denied", "message": "refused"}))),
            "error: the login was cancelled on Google\n",
        ),
        (
            Some((400, json!({"error": "expired_token", "message": "expired"}))),
            "error: the code expired before the login; run `inka auth --provider google` again\n",
        ),
    ] {
        let stand = Stand::start();
        {
            let mut state = stand.state.lock().expect("the state");
            match setup.clone() {
                None => state.google_unavailable = true,
                Some(answer) => state.google_polls.push_back(answer),
            }
        }
        let config = tempfile::tempdir().expect("a temp dir creates");

        on(&stand, config.path())
            .args(["auth", "--provider", "google"])
            .assert()
            .code(1)
            .stdout("")
            .stderr(predicate::str::ends_with(message));

        assert!(
            !stand
                .paths()
                .iter()
                .any(|path| path == "/issuer/certificate"),
            "{message}"
        );
        assert!(!config.path().join("device_ed25519-cert.pub").exists());
    }
}

#[test]
fn slow_down_from_google_lengthens_the_interval() {
    let stand = Stand::start();
    stand
        .state
        .lock()
        .expect("the state")
        .google_polls
        .push_back((400, json!({"error": "slow_down", "message": "slower"})));
    let config = tempfile::tempdir().expect("a temp dir creates");

    on(&stand, config.path())
        .args(["auth", "--provider", "google"])
        .assert()
        .success();

    let times = stand.state.lock().expect("the state").times.clone();
    // The device code, then two polls: the second 5 seconds after the first.
    assert!(
        times[2] - times[1] >= std::time::Duration::from_secs(5),
        "{:?}",
        times[2] - times[1]
    );
}

#[test]
fn a_key_of_a_google_account_is_stopped_with_a_google_login() {
    let stand = Stand::start();
    let lost = lost_fingerprint();
    stand
        .state
        .lock()
        .expect("the state")
        .account_keys
        .push(lost.clone());
    let config = tempfile::tempdir().expect("a temp dir creates");

    on(&stand, config.path())
        .args(["auth", "--provider", "google", "--stop", &lost, "--yes"])
        .assert()
        .success();

    assert_eq!(
        stand.paths(),
        [
            "/issuer/google/device",
            "/issuer/google/token",
            "/issuer/stop",
        ]
    );
    let stop: Value =
        serde_json::from_str(&stand.bodies("/issuer/stop")[0]).expect("the stop's JSON");
    assert_eq!(
        stop["login"],
        json!({"provider": "google", "access_token": GOOGLE_TOKEN})
    );
}
