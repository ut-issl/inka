//! `inka auth`: log in with GitHub, receive a certificate for the device
//! key from the issuer, and store it; and renewing that certificate when a
//! session starts.
//!
//! The device key is `device_ed25519` in inka's configuration directory
//! ([`device::config_dir`]), made here when it is missing; its private half
//! is written there and nowhere else. The login is GitHub's device flow with
//! the client id of inka's login app, which is public: the user enters a
//! code on GitHub's page, and the binary holds no secret. The access token
//! GitHub gives is used for the requests of the command to the issuer and
//! dropped; the refresh token is never kept. The issuer
//! (`docs/en/design/issuer.md`) answers with the certificate, written to
//! `device_ed25519-cert.pub`. When it answers that the key was stopped, the
//! key and its certificate are removed, and a new key is made and certified
//! under the same login.
//!
//! A certificate is renewed at `POST /renew` with a signature by the device
//! key alone ([`renew_if_due`]), when a session that records starts and
//! fewer than [`RENEW_WITHIN_SECONDS`] of it are left.
//!
//! `inka auth --stop` ([`stop`]) logs in the same way and stops a key
//! certified for the account, so that the issuer certifies it no more: the
//! key of a device that was lost, or of this one. The access token is then
//! held for the two requests of the command, listing the keys and stopping
//! one, and dropped; it is never written.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use inka_core::identity::{Device, Issuers, TRUSTS_TEST_ISSUER};
use inka_core::judge::person;
use inka_core::public_log::LogRow;
use serde::Deserialize;
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{Algorithm, Certificate, LineEnding, PrivateKey};
use zeroize::{Zeroize, Zeroizing};

use crate::check::Outcome;
use crate::device::{self, CERTIFICATE_FILE, Found, KEY_FILE};

/// The issuer every released inka asks for certificates, compiled in.
pub const ISSUER_URL: &str = "https://issuer.inka-project.org";

/// Where GitHub's device flow is, compiled in.
pub const GITHUB_URL: &str = "https://github.com";

/// The client id of inka's GitHub login app, a GitHub App with the device
/// flow on and no permissions. It is public, as the issuer's
/// `wrangler.toml` holds it too.
pub const GITHUB_CLIENT_ID: &str = "Iv23lirQJG9e0Es6oCQU";

/// The variable naming the issuer in a build that trusts the test issuer,
/// and only there: a released inka reads no such variable.
pub const ISSUER_URL_VAR: &str = "INKA_ISSUER_URL";

/// The variable naming GitHub in a build that trusts the test issuer, and
/// only there.
pub const GITHUB_URL_VAR: &str = "INKA_GITHUB_URL";

/// Where GitHub's API is, compiled in: what `inka policy accounts --online`
/// asks for the number of a login name.
pub const GITHUB_API_URL: &str = "https://api.github.com";

/// The variable naming GitHub's API in a build that trusts the test issuer,
/// and only there.
pub const GITHUB_API_URL_VAR: &str = "INKA_GITHUB_API_URL";

/// The file in the configuration directory that remembers the display name
/// `inka auth --display-name` was given.
pub const DISPLAY_NAME_FILE: &str = "display-name";

/// The file in the configuration directory whose lock is held while the
/// certificate is replaced, so that a login and a renewal, or two of either,
/// replace it one at a time. It stays empty.
pub const LOCK_FILE: &str = "device_ed25519-cert.pub.lock";

/// The sshsig namespace of the proof that asks for a certificate.
const REQUEST_NAMESPACE: &str = "certificate-request@inka-project.org";

/// The sshsig namespace of the proof that asks for a renewal.
const RENEWAL_NAMESPACE: &str = "certificate-renewal@inka-project.org";

/// A certificate with fewer seconds than this left is renewed when a session
/// starts: 7 days.
pub const RENEW_WITHIN_SECONDS: u64 = 7 * 86_400;

/// A certificate with fewer seconds than this left that could not be renewed
/// is warned of: 2 days.
pub const WARN_WITHIN_SECONDS: u64 = 2 * 86_400;

/// For how many days after the login the issuer renews a certificate.
pub const LOGIN_DAYS: u64 = 90;

/// How long each request of a renewal may take, so that a session is never
/// held up for long by a network that does not answer.
const RENEWAL_TIMEOUT: Duration = Duration::from_secs(3);

/// How long each request of `inka auth` may take.
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);

/// The longest display name, in characters, as the issuer takes it.
const MAX_DISPLAY_NAME_CHARS: usize = 100;

/// The largest answer read from the issuer or GitHub, in bytes.
const MAX_ANSWER_BYTES: u64 = 64 * 1024;

/// The most read of the issuer's answer to `POST /keys`, which lists up to
/// 1000 keys of under 200 bytes each (`MAX_KEYS_LISTED` in
/// `issuer/core/src/keys.rs`); the two change together.
const MAX_KEYS_ANSWER_BYTES: u64 = 256 * 1024;

/// The most keys the issuer lists for an account, the first certified
/// (`MAX_KEYS_LISTED` in `issuer/core/src/keys.rs`).
const MAX_KEYS_LISTED: usize = 1000;

/// Where the issuer and GitHub are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// The issuer's URL, without a trailing `/`.
    pub issuer: String,
    /// GitHub's URL, without a trailing `/`.
    pub github: String,
}

impl Endpoints {
    /// The endpoints of this build: the compiled-in ones, or, in a build
    /// that trusts the test issuer, those [`ISSUER_URL_VAR`] and
    /// [`GITHUB_URL_VAR`] name, so that a test never reaches the real
    /// issuer or GitHub.
    ///
    /// # Errors
    ///
    /// In a build that trusts the test issuer, says so when a variable is
    /// not set.
    pub fn of_this_build() -> Result<Self, String> {
        Self::of_build(TRUSTS_TEST_ISSUER, &|name| std::env::var(name).ok())
    }

    fn of_build(test: bool, var: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        if !test {
            return Ok(Self {
                issuer: ISSUER_URL.to_owned(),
                github: GITHUB_URL.to_owned(),
            });
        }
        let named = |name: &str| {
            var(name)
                .filter(|value| !value.is_empty())
                .map(|value| value.trim_end_matches('/').to_owned())
                .ok_or_else(|| {
                    format!(
                        "this build of inka trusts the test issuer, and asks only the issuer and \
                         GitHub that {ISSUER_URL_VAR} and {GITHUB_URL_VAR} name; {name} is not set"
                    )
                })
        };
        Ok(Self {
            issuer: named(ISSUER_URL_VAR)?,
            github: named(GITHUB_URL_VAR)?,
        })
    }
}

/// A blocking HTTP client with one timeout for each whole request, which
/// takes a status other than 2xx as an answer.
struct Client {
    agent: ureq::Agent,
}

/// Why a request got no answer to read.
#[derive(Debug)]
enum Failure {
    /// No answer: the network, the timeout, TLS.
    Unreachable(String),
    /// The issuer refused, with its code and message.
    Refused { code: String, message: String },
    /// An answer that is not what was asked for.
    Unexpected(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Unreachable(why) => write!(f, "it could not be reached: {why}"),
            Failure::Refused { message, .. } => write!(f, "it refused: {message}"),
            Failure::Unexpected(why) => write!(f, "{why}"),
        }
    }
}

impl Client {
    fn new(timeout: Duration) -> Self {
        // ring rather than aws-lc-rs: it needs no more than a C compiler on
        // every target inka is released for, and adds no licence beyond ISC.
        // rustls deprecates it for its lack of post-quantum key exchange,
        // which a token that expires within hours and a certificate that is
        // public do not need.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .tls_config(tls)
            .user_agent(concat!("inka/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
    }

    /// The status and the body of the answer to `request`, sent.
    fn answer(
        sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        limit: u64,
    ) -> Result<(u16, Zeroizing<String>), Failure> {
        let mut response = sent.map_err(|error| Failure::Unreachable(error.to_string()))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_string()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        Ok((status, Zeroizing::new(body)))
    }

    /// POSTs `body` as JSON to `url`, reading up to `limit` bytes of the
    /// answer.
    fn post_json(
        &self,
        url: &str,
        body: &serde_json::Value,
        limit: u64,
    ) -> Result<(u16, Zeroizing<String>), Failure> {
        let body = Zeroizing::new(body.to_string());
        Self::answer(
            self.agent
                .post(url)
                .header("Accept", "application/json")
                .content_type("application/json")
                .send(body.as_bytes()),
            limit,
        )
    }

    /// POSTs `form` as a form to `url`, asking for JSON.
    fn post_form(
        &self,
        url: &str,
        form: &[(&str, &str)],
    ) -> Result<(u16, Zeroizing<String>), Failure> {
        Self::answer(
            self.agent
                .post(url)
                .header("Accept", "application/json")
                .send_form(form.iter().copied()),
            MAX_ANSWER_BYTES,
        )
    }

    /// The issuer's answer at `path` to `body`, read as `T`: a refusal is
    /// [`Failure::Refused`].
    fn issuer<T: serde::de::DeserializeOwned>(
        &self,
        endpoints: &Endpoints,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<T, Failure> {
        #[derive(Deserialize)]
        struct Refusal {
            error: String,
            message: String,
        }
        let limit = if path == "/keys" {
            MAX_KEYS_ANSWER_BYTES
        } else {
            MAX_ANSWER_BYTES
        };
        let (status, text) = self.post_json(&format!("{}{path}", endpoints.issuer), body, limit)?;
        if status == 200 {
            return serde_json::from_str(&text).map_err(|_| {
                Failure::Unexpected(format!("the issuer's answer to {path} cannot be read"))
            });
        }
        match serde_json::from_str::<Refusal>(&text) {
            Ok(refusal) => Err(Failure::Refused {
                code: refusal.error,
                message: refusal.message,
            }),
            Err(_) => Err(Failure::Unexpected(format!(
                "the issuer answered {path} with the status {status}"
            ))),
        }
    }

    /// GETs `url`, asking for JSON.
    fn get(&self, url: &str) -> Result<(u16, Zeroizing<String>), Failure> {
        Self::answer(
            self.agent
                .get(url)
                .header("Accept", "application/json")
                .call(),
            MAX_ANSWER_BYTES,
        )
    }

    /// A new challenge from the issuer.
    fn challenge(&self, endpoints: &Endpoints) -> Result<String, Failure> {
        #[derive(Deserialize)]
        struct Challenge {
            challenge: String,
        }
        let answer: Challenge = self.issuer(endpoints, "/challenge", &serde_json::json!({}))?;
        Ok(answer.challenge)
    }
}

/// The certificate line of the issuer's answer.
#[derive(Deserialize)]
struct Issued {
    certificate: String,
}

/// Why the issuer gave no certificate.
#[derive(Debug)]
enum NoCertificate {
    /// The key was stopped by the owner of its account.
    KeyStopped,
    /// Anything else, as said.
    Other(String),
}

impl NoCertificate {
    fn message(self) -> String {
        match self {
            NoCertificate::KeyStopped => {
                "the issuer gave no certificate: the key was stopped".to_owned()
            }
            NoCertificate::Other(message) => message,
        }
    }
}

/// Clears the access token in the request `body` from memory.
fn clear_token(body: &mut serde_json::Value) {
    if let Some(serde_json::Value::String(token)) = body
        .get_mut("login")
        .and_then(|login| login.get_mut("access_token"))
    {
        token.zeroize();
    }
}

/// The sshsig blob `sig`, in base64 on one line, as the issuer reads it.
fn blob(sig: &ssh_key::SshSig) -> Result<String, String> {
    sig.encode_vec()
        .map(|bytes| Base64::encode_string(&bytes))
        .map_err(|error| format!("the signature cannot be written: {error}"))
}

/// How many rows of the public log are asked for in one page: few enough
/// that a page stays well under [`MAX_ANSWER_BYTES`].
const LOG_PAGE_ROWS: u64 = 100;

/// Every row of the issuer's public log, from the first, read page by page
/// as `GET /log` gives them.
///
/// # Errors
///
/// Says why the log could not be read: the issuer did not answer, answered
/// with another status than 200, or with what is not a page of the log.
pub fn public_log(endpoints: &Endpoints) -> Result<Vec<LogRow>, String> {
    #[derive(Deserialize)]
    struct Page {
        rows: Vec<LogRow>,
        next_after: Option<u64>,
    }
    let client = Client::new(AUTH_TIMEOUT);
    let mut rows = Vec::new();
    let mut after = 0;
    loop {
        let url = format!(
            "{}/log?after={after}&limit={LOG_PAGE_ROWS}",
            endpoints.issuer
        );
        let (status, text) = client.get(&url).map_err(|failure| failure.to_string())?;
        if status != 200 {
            return Err(format!("the issuer answered /log with the status {status}"));
        }
        let page: Page = serde_json::from_str(&text)
            .map_err(|_| "the issuer's answer to /log cannot be read".to_owned())?;
        rows.extend(page.rows);
        match page.next_after {
            // A page that does not move on would be asked for forever.
            Some(next) if next > after => after = next,
            Some(_) => return Err("the issuer's pages of /log do not move on".to_owned()),
            None => return Ok(rows),
        }
    }
}

/// GitHub's API for this build, without a trailing `/`: the compiled-in
/// one, or, in a build that trusts the test issuer, the one
/// [`GITHUB_API_URL_VAR`] names, so that a test never reaches the real
/// GitHub.
///
/// # Errors
///
/// In a build that trusts the test issuer, says so when the variable is not
/// set.
pub fn github_api_of_this_build() -> Result<String, String> {
    github_api_of_build(TRUSTS_TEST_ISSUER, &|name| std::env::var(name).ok())
}

fn github_api_of_build(test: bool, var: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    if !test {
        return Ok(GITHUB_API_URL.to_owned());
    }
    var(GITHUB_API_URL_VAR)
        .filter(|value| !value.is_empty())
        .map(|value| value.trim_end_matches('/').to_owned())
        .ok_or_else(|| {
            format!(
                "this build of inka trusts the test issuer, and asks only the GitHub API that \
                 {GITHUB_API_URL_VAR} names; it is not set"
            )
        })
}

/// The number of the GitHub account that holds the login name `login` now,
/// as `GET /users/<login>` of the API at `api` gives it without a token;
/// `None` when GitHub knows no such login. The request carries the name and
/// nothing about who asks.
///
/// # Errors
///
/// Says why there is no answer to read: GitHub did not answer, answered
/// with another status than 200 or 404, as when it limits the rate of
/// requests, or with what is not an account.
pub fn github_account(api: &str, login: &str) -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    struct User {
        id: u64,
    }
    let client = Client::new(AUTH_TIMEOUT);
    let (status, text) = client
        .get(&format!("{api}/users/{login}"))
        .map_err(|failure| failure.to_string())?;
    match status {
        200 => serde_json::from_str::<User>(&text)
            .map(|user| Some(user.id.to_string()))
            .map_err(|_| "its answer cannot be read".to_owned()),
        404 => Ok(None),
        _ => Err(format!("it answered with the status {status}")),
    }
}

/// The login name of the GitHub account of the number `number` now, as
/// `GET /user/<number>` of the API at `api` gives it without a token;
/// `None` when GitHub knows no such account. The request carries the number
/// and nothing about who asks.
///
/// # Errors
///
/// As [`github_account`].
pub fn github_name_of(api: &str, number: &str) -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    struct User {
        login: String,
    }
    let client = Client::new(AUTH_TIMEOUT);
    let (status, text) = client
        .get(&format!("{api}/user/{number}"))
        .map_err(|failure| failure.to_string())?;
    match status {
        200 => serde_json::from_str::<User>(&text)
            .map(|user| Some(user.login))
            .map_err(|_| "its answer cannot be read".to_owned()),
        404 => Ok(None),
        _ => Err(format!("it answered with the status {status}")),
    }
}

/// Unix seconds now.
#[must_use]
pub fn now() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_second()).unwrap_or(0)
}

/// A Unix time as RFC 3339, `2027-01-12T09:00:00Z`.
fn instant(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map_or_else(|| seconds.to_string(), |instant| instant.to_string())
}

/// The display name `given`, trimmed, when it is one the issuer takes: 1 to
/// 100 characters with no control character.
fn display_name(given: &str) -> Option<&str> {
    let name = given.trim();
    let count = name.chars().count();
    ((1..=MAX_DISPLAY_NAME_CHARS).contains(&count) && !name.chars().any(char::is_control))
        .then_some(name)
}

/// The provider of the account `inka auth` logs in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// GitHub: its device flow, from inka to GitHub.
    GitHub,
    /// Google: its device flow, through the issuer, which holds the client
    /// secret Google requires.
    Google,
}

impl Provider {
    /// The provider's spelling in what the issuer is sent.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
            Provider::Google => "google",
        }
    }
}

/// What `inka auth` was asked.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    /// `--provider`.
    pub provider: Provider,
    /// `--display-name`.
    pub display_name: Option<&'a str>,
    /// Where the issuer and GitHub are.
    pub endpoints: &'a Endpoints,
}

/// Runs `inka auth` in the configuration directory `dir`: the code to enter
/// and what was made go to `err`, and who the device now records as, with
/// the certificate's validity, to `out`.
///
/// # Errors
///
/// Returns an I/O error only when `out` or `err` cannot be written; every
/// other failure is said on `err`, and the outcome is [`Outcome::Failed`].
pub fn run(
    dir: Option<&Path>,
    request: &Request<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<Outcome> {
    match authenticate(dir, request, err) {
        Ok(device) => {
            let signer = device.signer();
            writeln!(
                out,
                "this device records as {}",
                person(signer.reviewer(), Some(signer.display_name()))
            )?;
            writeln!(
                out,
                "the certificate is valid until {}",
                instant(device.certificate().valid_before())
            )?;
            Ok(Outcome::Ok)
        }
        Err(message) => {
            writeln!(err, "error: {message}")?;
            Ok(Outcome::Failed)
        }
    }
}

fn authenticate(
    dir: Option<&Path>,
    request: &Request<'_>,
    err: &mut impl Write,
) -> Result<Device, String> {
    let dir = dir.ok_or_else(|| {
        format!(
            "inka's configuration directory cannot be told; set {}",
            device::CONFIG_DIR_VAR
        )
    })?;
    let given = match request.display_name {
        Some(given) => Some(display_name(given).ok_or_else(|| {
            format!(
                "--display-name is not 1 to {MAX_DISPLAY_NAME_CHARS} characters without a \
                 control character"
            )
        })?),
        None => None,
    };
    // A name given replaces the one remembered, which is then not read.
    let remembered = match given {
        Some(_) => None,
        None => remembered_display_name(dir)?,
    };
    let display_name = given.or(remembered.as_deref());

    std::fs::create_dir_all(dir)
        .map_err(|error| format!("{} cannot be created: {error}", dir.display()))?;
    let mut key = device_key(dir, err)?;

    let client = Client::new(AUTH_TIMEOUT);
    let line = {
        let login = Login {
            provider: request.provider,
            token: log_in(&client, request.endpoints, request.provider, err)?,
        };
        match certificate(&client, request.endpoints, &key, &login, display_name) {
            Ok(line) => line,
            // A stopped key is certified no more: it gives way to a new
            // one, certified under the same login.
            Err(NoCertificate::KeyStopped) => {
                key = replace_stopped_key(dir, &key, err)?;
                certificate(&client, request.endpoints, &key, &login, display_name)
                    .map_err(NoCertificate::message)?
            }
            Err(NoCertificate::Other(message)) => return Err(message),
        }
        // The token is cleared from memory here.
    };
    let certificate = Certificate::from_openssh(line.trim())
        .map_err(|error| format!("the issuer's certificate cannot be read: {error}"))?;
    let device = Device::new(key, certificate, Issuers::shipped(), now())
        .map_err(|error| format!("the issuer's certificate cannot sign here: {error}"))?;
    {
        let _lock = lock(dir)?;
        write_certificate(dir, &line)?;
    }
    // The certificate is written: the device records under it from now on,
    // so a display name that cannot be remembered is warned of, and the
    // login still succeeds.
    if let Some(given) = given {
        let path = dir.join(DISPLAY_NAME_FILE);
        if let Err(error) = std::fs::write(&path, format!("{given}\n")) {
            let _ = writeln!(
                err,
                "warning: the display name could not be remembered in {}: {error}; the \
                 certificate has it, and a later `inka auth` needs --display-name again",
                path.display()
            );
        }
    }
    Ok(device)
}

/// Removes the stopped key `old` and its certificate from `dir`, says so on
/// `err`, and makes a new key in its place.
fn replace_stopped_key(
    dir: &Path,
    old: &PrivateKey,
    err: &mut impl Write,
) -> Result<PrivateKey, String> {
    let fingerprint = old.fingerprint(ssh_key::HashAlg::Sha256);
    if remove_device_of(dir, &fingerprint.to_string())? {
        let _ = writeln!(
            err,
            "inka auth: the key {fingerprint} on this device was stopped; it is removed with its \
             certificate"
        );
    } else {
        let _ = writeln!(
            err,
            "inka auth: the key {fingerprint} was stopped; another `inka auth` has already put a \
             new key in its place"
        );
    }
    device_key(dir, err)
}

/// Removes the device key of the fingerprint `fingerprint` and its
/// certificate from `dir`, under the [`lock`]: when the key there is another
/// by then, made meanwhile by another `inka auth`, nothing is removed.
/// Whether the key was removed.
fn remove_device_of(dir: &Path, fingerprint: &str) -> Result<bool, String> {
    let _lock = lock(dir)?;
    if device_fingerprint(dir).is_some_and(|now| now == fingerprint) {
        remove_device(dir)?;
        return Ok(true);
    }
    Ok(false)
}

/// Removes the device key and its certificate from `dir`, either of which
/// may be missing. The caller holds the [`lock`].
fn remove_device(dir: &Path) -> Result<(), String> {
    for name in [CERTIFICATE_FILE, KEY_FILE] {
        let path = dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{} cannot be removed: {error}", path.display())),
        }
    }
    Ok(())
}

/// The display name remembered in `dir`, when there is one.
fn remembered_display_name(dir: &Path) -> Result<Option<String>, String> {
    let path = dir.join(DISPLAY_NAME_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => display_name(&text)
            .map(|name| Some(name.to_owned()))
            .ok_or_else(|| {
                format!(
                    "{} is not a display name of 1 to {MAX_DISPLAY_NAME_CHARS} characters without \
                 a control character; give another with --display-name, or delete the file",
                    path.display()
                )
            }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
    }
}

/// The device key in `dir`, made when it is missing.
fn device_key(dir: &Path, err: &mut impl Write) -> Result<PrivateKey, String> {
    let path = dir.join(KEY_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let text = Zeroizing::new(text);
            if let Some(reason) = device::exposed(&path) {
                return Err(reason);
            }
            let key = PrivateKey::from_openssh(text.as_str()).map_err(|error| {
                format!("{} is not an OpenSSH private key: {error}", path.display())
            })?;
            if key.is_encrypted() {
                return Err(format!(
                    "{} is protected by a passphrase, which inka does not ask for",
                    path.display()
                ));
            }
            if key.algorithm() != Algorithm::Ed25519 {
                return Err(format!("{} is not an ed25519 key", path.display()));
            }
            Ok(key)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let key = make_key(&path)?;
            let _ = writeln!(err, "inka auth: made the device key {}", path.display());
            Ok(key)
        }
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
    }
}

/// Makes an ed25519 key without a passphrase and writes it to `path`, which
/// must not exist, readable and writable by its owner alone on Unix.
fn make_key(path: &Path) -> Result<PrivateKey, String> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed)
        .map_err(|error| format!("no random value to make a key: {error}"))?;
    let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&seed));
    seed.zeroize();
    key.set_comment("inka device key");
    let text = key
        .to_openssh(LineEnding::LF)
        .map_err(|error| format!("the key cannot be written: {error}"))?;
    let cannot = |error: io::Error| format!("{} cannot be written: {error}", path.display());
    let staged = Staged::write(path, text.as_bytes()).map_err(cannot)?;
    // Published without replacing a key that appeared meanwhile: a hard
    // link fails when the name is taken. Where the file system has no hard
    // links, a rename after a check is what is left.
    match std::fs::hard_link(&staged.path, path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "{} was made by another inka meanwhile; run `inka auth` again",
                path.display()
            ));
        }
        Err(_) if !path.exists() => {
            std::fs::rename(&staged.path, path).map_err(cannot)?;
        }
        Err(error) => return Err(cannot(error)),
    }
    Ok(key)
}

/// A file written in full under a name of its own beside the one it is
/// staged for, readable and writable by its owner alone on Unix; removed
/// when dropped, unless it was renamed.
struct Staged {
    path: std::path::PathBuf,
}

impl Staged {
    /// Writes `contents` to a new file beside `path`, named for it and
    /// for this write alone.
    fn write(path: &Path, contents: &[u8]) -> io::Result<Self> {
        let dir = path.parent().unwrap_or(Path::new("."));
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let mut attempts = 0;
        loop {
            let mut random = [0; 8];
            getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
            let suffix = format!("{:016x}", u64::from_le_bytes(random));
            let staged = Self {
                path: dir.join(format!(".{name}.{suffix}.staged")),
            };
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&staged.path) {
                Ok(mut file) => {
                    file.write_all(contents)?;
                    file.sync_all()?;
                    return Ok(staged);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempts < 8 => {
                    attempts += 1;
                }
                Err(error) => {
                    // Nothing of this write is there to remove.
                    std::mem::forget(staged);
                    return Err(error);
                }
            }
        }
    }

    /// Renames the file to `path`, replacing what is there.
    fn rename_to(self, path: &Path) -> io::Result<()> {
        std::fs::rename(&self.path, path)?;
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Holds the lock of [`LOCK_FILE`] in `dir` until the file returned is
/// dropped.
fn lock(dir: &Path) -> Result<std::fs::File, String> {
    let path = dir.join(LOCK_FILE);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|error| format!("{} cannot be opened: {error}", path.display()))?;
    file.lock()
        .map_err(|error| format!("{} cannot be locked: {error}", path.display()))?;
    Ok(file)
}

/// Writes the certificate `line` to `dir`, replacing the one there at once.
/// The caller holds the [`lock`].
fn write_certificate(dir: &Path, line: &str) -> Result<(), String> {
    let path = dir.join(CERTIFICATE_FILE);
    Staged::write(&path, format!("{}\n", line.trim()).as_bytes())
        .and_then(|staged| staged.rename_to(&path))
        .map_err(|error| format!("{} cannot be written: {error}", path.display()))
}

/// The answer of GitHub's device flow that starts a login, with GitHub's
/// names.
#[derive(Deserialize)]
#[allow(clippy::struct_field_names)]
struct DeviceCode {
    #[serde(deserialize_with = "secret")]
    device_code: Zeroizing<String>,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    #[serde(default = "five")]
    interval: u64,
}

fn five() -> u64 {
    5
}

/// A string that is cleared from memory when it is dropped.
fn secret<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Zeroizing<String>, D::Error> {
    String::deserialize(deserializer).map(Zeroizing::new)
}

fn some_secret<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Zeroizing<String>>, D::Error> {
    secret(deserializer).map(Some)
}

/// An answer of GitHub's device flow while it is polled: the token, or why
/// there is none yet. Its refresh token is not read.
#[derive(Deserialize)]
struct Polled {
    #[serde(default, deserialize_with = "some_secret")]
    access_token: Option<Zeroizing<String>>,
    error: Option<String>,
    interval: Option<u64>,
}

/// A login: the provider and its access token, held in memory for as long
/// as the command needs it, and cleared when it is dropped.
struct Login {
    provider: Provider,
    token: Zeroizing<String>,
}

impl Login {
    /// The `login` of a request to the issuer.
    fn json(&self) -> serde_json::Value {
        serde_json::json!({"provider": self.provider.name(), "access_token": self.token.as_str()})
    }
}

/// Logs in with `provider`'s device flow: shows the code and the page on
/// `err`, and polls until the user has entered it. The access token.
fn log_in(
    client: &Client,
    endpoints: &Endpoints,
    provider: Provider,
    err: &mut impl Write,
) -> Result<Zeroizing<String>, String> {
    match provider {
        Provider::GitHub => github_login(client, endpoints, err),
        Provider::Google => google_login(client, endpoints, err),
    }
}

/// The start of Google's device flow, as the issuer passes it on.
#[derive(Deserialize)]
struct GoogleDevice {
    #[serde(deserialize_with = "secret")]
    device_code: Zeroizing<String>,
    user_code: String,
    verification_url: String,
    expires_in: u64,
    #[serde(default = "five")]
    interval: u64,
}

/// The access token of Google's device flow, as the issuer passes it on.
#[derive(Deserialize)]
struct GoogleToken {
    #[serde(deserialize_with = "secret")]
    access_token: Zeroizing<String>,
}

/// Logs in with Google's device flow, through the issuer: shows the code and
/// the page on `err`, and polls the issuer until the user has entered it.
/// The access token.
fn google_login(
    client: &Client,
    endpoints: &Endpoints,
    err: &mut impl Write,
) -> Result<Zeroizing<String>, String> {
    let issuer = |failure: Failure| match failure {
        Failure::Refused { code, .. } if code == "unavailable" => {
            "the issuer does not offer login with Google yet; log in with GitHub".to_owned()
        }
        other => format!("the issuer: {other}"),
    };
    let code: GoogleDevice = client
        .issuer(endpoints, "/google/device", &serde_json::json!({}))
        .map_err(issuer)?;
    writeln!(
        err,
        "inka auth: open {} and enter the code {}",
        code.verification_url, code.user_code
    )
    .and_then(|()| writeln!(err, "inka auth: waiting for the login on Google…"))
    .and_then(|()| err.flush())
    .map_err(|error| format!("the code to enter cannot be shown: {error}"))?;

    let deadline = Instant::now() + Duration::from_secs(code.expires_in);
    let mut interval = code.interval;
    loop {
        std::thread::sleep(Duration::from_secs(interval));
        if Instant::now() >= deadline {
            return Err(
                "the code expired before the login; run `inka auth --provider google` again"
                    .to_owned(),
            );
        }
        let body = serde_json::json!({"device_code": code.device_code.as_str()});
        match client.issuer::<GoogleToken>(endpoints, "/google/token", &body) {
            Ok(token) => return Ok(token.access_token),
            Err(Failure::Refused { code, message }) => match code.as_str() {
                "authorization_pending" => {}
                "slow_down" => interval += 5,
                "expired_token" => {
                    return Err("the code expired before the login; run \
                                `inka auth --provider google` again"
                        .to_owned());
                }
                "access_denied" => return Err("the login was cancelled on Google".to_owned()),
                _ => return Err(issuer(Failure::Refused { code, message })),
            },
            Err(other) => return Err(issuer(other)),
        }
    }
}

/// Logs in with GitHub's device flow: shows the code and the page on `err`,
/// and polls until the user has entered it. The access token.
fn github_login(
    client: &Client,
    endpoints: &Endpoints,
    err: &mut impl Write,
) -> Result<Zeroizing<String>, String> {
    let github = |failure: Failure| format!("GitHub: {failure}");
    let (status, text) = client
        .post_form(
            &format!("{}/login/device/code", endpoints.github),
            &[("client_id", GITHUB_CLIENT_ID)],
        )
        .map_err(github)?;
    if status != 200 {
        return Err(format!("GitHub did not start a login: the status {status}"));
    }
    let code: DeviceCode = serde_json::from_str(&text)
        .map_err(|_| "GitHub's answer to starting a login cannot be read".to_owned())?;
    // A user who does not see the code cannot log in: then nothing waits.
    writeln!(
        err,
        "inka auth: open {} and enter the code {}",
        code.verification_uri, code.user_code
    )
    .and_then(|()| writeln!(err, "inka auth: waiting for the login on GitHub…"))
    .and_then(|()| err.flush())
    .map_err(|error| format!("the code to enter cannot be shown: {error}"))?;

    let deadline = Instant::now() + Duration::from_secs(code.expires_in);
    let mut interval = code.interval;
    loop {
        std::thread::sleep(Duration::from_secs(interval));
        if Instant::now() >= deadline {
            return Err("the code expired before the login; run `inka auth` again".to_owned());
        }
        let (status, text) = client
            .post_form(
                &format!("{}/login/oauth/access_token", endpoints.github),
                &[
                    ("client_id", GITHUB_CLIENT_ID),
                    ("device_code", code.device_code.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ],
            )
            .map_err(github)?;
        if status != 200 {
            return Err(format!(
                "GitHub did not finish the login: the status {status}"
            ));
        }
        let polled: Polled = serde_json::from_str(&text)
            .map_err(|_| "GitHub's answer to the login cannot be read".to_owned())?;
        drop(text);
        if let Some(token) = polled.access_token {
            return Ok(token);
        }
        match polled.error.as_deref() {
            Some("authorization_pending") => {}
            Some("slow_down") => interval = polled.interval.unwrap_or(interval + 5),
            Some("expired_token") => {
                return Err("the code expired before the login; run `inka auth` again".to_owned());
            }
            Some("access_denied") => return Err("the login was cancelled on GitHub".to_owned()),
            Some(other) => return Err(format!("GitHub refused the login: {other}")),
            None => return Err("GitHub's answer to the login has no token".to_owned()),
        }
    }
}

/// Asks the issuer for a certificate of `key`, with `login` and the display
/// name `display_name`. The certificate line.
fn certificate(
    client: &Client,
    endpoints: &Endpoints,
    key: &PrivateKey,
    login: &Login,
    display_name: Option<&str>,
) -> Result<String, NoCertificate> {
    let refused = |failure: Failure| match failure {
        Failure::Refused { code, .. } if code == "key_stopped" => NoCertificate::KeyStopped,
        other => NoCertificate::Other(format!("the issuer gave no certificate: {other}")),
    };
    let challenge = client.challenge(endpoints).map_err(refused)?;
    let sig = key
        .sign(
            REQUEST_NAMESPACE,
            ssh_key::HashAlg::Sha512,
            challenge.as_bytes(),
        )
        .map_err(|error| NoCertificate::Other(format!("the device key cannot sign: {error}")))?;
    let public_key = key.public_key().to_openssh().map_err(|error| {
        NoCertificate::Other(format!("the device key cannot be written: {error}"))
    })?;
    let mut body = serde_json::json!({
        "public_key": public_key,
        "challenge": challenge,
        "signature": blob(&sig).map_err(NoCertificate::Other)?,
        "login": login.json(),
    });
    if let Some(display_name) = display_name {
        body["display_name"] = serde_json::Value::from(display_name);
    }
    let issued: Result<Issued, Failure> = client.issuer(endpoints, "/certificate", &body);
    // The body holds the token: it is cleared before anything else.
    clear_token(&mut body);
    Ok(issued.map_err(refused)?.certificate)
}

/// Where `inka auth --stop` asks its questions and reads the answers.
pub trait Prompt {
    /// Whether questions can be asked: the input is a terminal.
    fn interactive(&self) -> bool;

    /// Asks `question` and reads one line of answer, without its line end;
    /// `None` at the end of the input.
    ///
    /// # Errors
    ///
    /// Returns the error of writing the question or reading the answer.
    fn ask(&mut self, question: &str) -> io::Result<Option<String>>;
}

/// The terminal of the process: questions on standard error, answers from
/// standard input.
pub struct Terminal;

impl Prompt for Terminal {
    fn interactive(&self) -> bool {
        io::stdin().is_terminal()
    }

    fn ask(&mut self, question: &str) -> io::Result<Option<String>> {
        let mut err = io::stderr();
        write!(err, "{question}")?;
        err.flush()?;
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line)? == 0 {
            return Ok(None);
        }
        Ok(Some(line.trim_end_matches(['\r', '\n']).to_owned()))
    }
}

/// What `inka auth --stop` was asked.
#[derive(Debug, Clone)]
pub struct StopRequest<'a> {
    /// `--provider`: the provider of the account whose key is stopped.
    pub provider: Provider,
    /// The fingerprint given to `--stop`, or `None` to choose from the list.
    pub fingerprint: Option<&'a str>,
    /// `--yes`: stop without asking to confirm.
    pub yes: bool,
    /// Where the issuer and GitHub are.
    pub endpoints: &'a Endpoints,
}

/// A key certified for the account, as the issuer lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct CertifiedKey {
    key_fingerprint: String,
    first_certified: String,
    last_certified: String,
    stopped: Option<String>,
}

/// The issuer's answer to `POST /keys`.
#[derive(Deserialize)]
struct Keys {
    keys: Vec<CertifiedKey>,
}

/// The issuer's answer to `POST /stop`.
#[derive(Deserialize)]
struct Stopped {
    row: StopRow,
}

/// The row of the public log that stopped the key.
#[derive(Deserialize)]
struct StopRow {
    seq: u64,
    date: String,
}

/// Whether `text` is an OpenSSH SHA-256 fingerprint: `SHA256:` and 43
/// characters of base64 without padding.
fn is_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:").is_some_and(|digest| {
        digest.len() == 43
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
    })
}

/// Runs `inka auth --stop` in the configuration directory `dir`: logs in
/// with GitHub, and stops the key `request` names, or the one chosen from
/// the keys of the account, once it is confirmed on `prompt`. The list and
/// what was stopped go to `out`; the code to enter, the questions and what
/// was removed, to `err`.
///
/// A key stopped is certified no more, and that cannot be undone. When it is
/// the key of this device, the key and its certificate are removed from
/// `dir`, so that the device signs nothing until `inka auth` makes a new
/// key.
///
/// # Errors
///
/// Returns an I/O error only when `out` or `err` cannot be written; every
/// other failure is said on `err`, and the outcome is [`Outcome::Failed`].
pub fn stop(
    dir: Option<&Path>,
    request: &StopRequest<'_>,
    prompt: &mut impl Prompt,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<Outcome> {
    match stop_key(dir, request, prompt, out, err) {
        Ok(()) => Ok(Outcome::Ok),
        Err(message) => {
            writeln!(err, "error: {message}")?;
            Ok(Outcome::Failed)
        }
    }
}

fn stop_key(
    dir: Option<&Path>,
    request: &StopRequest<'_>,
    prompt: &mut impl Prompt,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<(), String> {
    let written = |error: io::Error| format!("the output cannot be written: {error}");
    if let Some(fingerprint) = request.fingerprint
        && !is_fingerprint(fingerprint)
    {
        return Err(format!(
            "`{fingerprint}` is not a key fingerprint: `SHA256:` and 43 characters of base64, as \
             `inka auth --stop` lists them"
        ));
    }
    // Nothing is asked of GitHub or the issuer that could not be finished.
    if !prompt.interactive() {
        if request.fingerprint.is_none() {
            return Err(
                "--stop without a fingerprint asks which key to stop, and the input is not a \
                 terminal; give the fingerprint, as `--stop SHA256:…`, with --yes"
                    .to_owned(),
            );
        }
        if !request.yes {
            return Err(
                "stopping a key asks to confirm it, and the input is not a terminal; add --yes"
                    .to_owned(),
            );
        }
    }
    let this_device = dir.and_then(device_fingerprint);

    let client = Client::new(AUTH_TIMEOUT);
    let login = Login {
        provider: request.provider,
        token: log_in(&client, request.endpoints, request.provider, err)?,
    };
    let issuer = |failure: Failure| format!("the issuer: {failure}");
    let fingerprint = if let Some(fingerprint) = request.fingerprint {
        fingerprint.to_owned()
    } else {
        let mut body = serde_json::json!({"login": login.json()});
        let listed: Result<Keys, Failure> = client.issuer(request.endpoints, "/keys", &body);
        clear_token(&mut body);
        let keys = listed.map_err(issuer)?.keys;
        let Some(chosen) = choose(&keys, this_device.as_deref(), prompt, out)? else {
            return writeln!(out, "nothing was stopped").map_err(written);
        };
        chosen
    };
    if !request.yes && !confirmed(&fingerprint, this_device.as_deref(), prompt)? {
        return writeln!(out, "nothing was stopped").map_err(written);
    }

    let mut body = serde_json::json!({
        "login": login.json(),
        "key_fingerprint": fingerprint,
    });
    let stopped: Result<Stopped, Failure> = client.issuer(request.endpoints, "/stop", &body);
    clear_token(&mut body);
    drop(login);
    let stopped = stopped.map_err(|failure| match failure {
        Failure::Refused { code, .. } if code == "unknown_key" => format!(
            "no key {fingerprint} was certified for the account you logged in with; \
             `inka auth --stop` lists those that were"
        ),
        other => issuer(other),
    })?;
    // The key of this device is removed before anything is said, so that a
    // stop the issuer has made leaves no key here that still signs.
    let removed = if let (Some(dir), Some(this)) = (dir, this_device.as_deref())
        && this == fingerprint
    {
        remove_device_of(dir, this)?
    } else {
        false
    };
    writeln!(
        out,
        "stopped the key {fingerprint} on {}: the issuer certifies it no more, and its stop is \
         row {} of the public log",
        stopped.row.date, stopped.row.seq
    )
    .map_err(written)?;

    if removed {
        writeln!(
            err,
            "inka auth: the key of this device and its certificate are removed; it signs nothing \
             until `inka auth` makes a new key"
        )
        .map_err(written)?;
    }
    Ok(())
}

/// The fingerprint of the device key in `dir`, when there is one that reads.
fn device_fingerprint(dir: &Path) -> Option<String> {
    let text = Zeroizing::new(std::fs::read_to_string(dir.join(KEY_FILE)).ok()?);
    let key = PrivateKey::from_openssh(text.as_str()).ok()?;
    Some(key.fingerprint(ssh_key::HashAlg::Sha256).to_string())
}

/// Lists `keys` on `out`, numbered, and asks on `prompt` which to stop: one
/// not stopped yet. `None` when there is none, or none is chosen.
fn choose(
    keys: &[CertifiedKey],
    this_device: Option<&str>,
    prompt: &mut impl Prompt,
    out: &mut impl Write,
) -> Result<Option<String>, String> {
    let written = |error: io::Error| format!("the output cannot be written: {error}");
    if keys.is_empty() {
        writeln!(out, "no key is certified for this account").map_err(written)?;
        return Ok(None);
    }
    writeln!(out, "the keys certified for this account:").map_err(written)?;
    for (index, key) in keys.iter().enumerate() {
        let mut line = format!(
            "  {}. {}  certified {} to {}",
            index + 1,
            key.key_fingerprint,
            key.first_certified,
            key.last_certified
        );
        if this_device == Some(key.key_fingerprint.as_str()) {
            line.push_str(", this device");
        }
        if let Some(stopped) = &key.stopped {
            line = format!("{line}, stopped {stopped}");
        }
        writeln!(out, "{line}").map_err(written)?;
    }
    if keys.len() >= MAX_KEYS_LISTED {
        writeln!(
            out,
            "only the first {MAX_KEYS_LISTED} keys certified are listed; stop another with \
             `inka auth --stop SHA256:…`"
        )
        .map_err(written)?;
    }
    out.flush().map_err(written)?;
    if keys.iter().all(|key| key.stopped.is_some()) {
        writeln!(out, "every key of this account is stopped already").map_err(written)?;
        return Ok(None);
    }
    loop {
        let answer = prompt
            .ask("the number of the key to stop (nothing to stop none): ")
            .map_err(|error| format!("the answer cannot be read: {error}"))?;
        let Some(answer) = answer else {
            return Ok(None);
        };
        let answer = answer.trim();
        if answer.is_empty() {
            return Ok(None);
        }
        let chosen = answer
            .parse::<usize>()
            .ok()
            .and_then(|number| number.checked_sub(1))
            .and_then(|index| keys.get(index));
        match chosen {
            Some(key) if key.stopped.is_none() => return Ok(Some(key.key_fingerprint.clone())),
            Some(_) => {
                writeln!(out, "that key is stopped already").map_err(written)?;
            }
            None => {
                writeln!(out, "give a number from 1 to {}", keys.len()).map_err(written)?;
            }
        }
    }
}

/// Asks on `prompt` to confirm the stop of `fingerprint`: `y` stops it.
fn confirmed(
    fingerprint: &str,
    this_device: Option<&str>,
    prompt: &mut impl Prompt,
) -> Result<bool, String> {
    let which = if this_device == Some(fingerprint) {
        "the key of this device"
    } else {
        "the key"
    };
    let answer = prompt
        .ask(&format!(
            "stop {which} {fingerprint}? It is certified no more, and this cannot be undone. \
             Type y to stop it: "
        ))
        .map_err(|error| format!("the answer cannot be read: {error}"))?;
    Ok(answer.is_some_and(|answer| answer.trim().eq_ignore_ascii_case("y")))
}

/// What became of a renewal.
#[derive(Debug)]
enum Renewal {
    /// A new certificate, which `device` signs under.
    Renewed(Box<Device>),
    /// The login is too old: only `inka auth` gets a new certificate.
    LoginTooOld,
    /// The certificate does not say when the login was, so the issuer does
    /// not renew it: only `inka auth` gets a new certificate.
    NoLoginDay,
    /// Another inka replaced the certificate meanwhile: the one on the
    /// device is read again.
    Superseded,
    /// The owner of the account stopped the key: it signs no more.
    KeyStopped,
    /// It failed, as said.
    Failed(String),
}

/// What `found` becomes when a session that records starts at `now`, in the
/// configuration directory `dir`: a valid certificate with fewer than
/// [`RENEW_WITHIN_SECONDS`] left is renewed at `endpoints` first, and the
/// renewed one is written and used.
///
/// Nothing is asked when the certificate's login is [`LOGIN_DAYS`] days old
/// or more, or when the certificate does not say when it was; each is said,
/// with that `inka auth` gets a new one. A renewal that fails, offline
/// say, is passed over in silence and the certificate on the device used,
/// unless fewer than [`WARN_WITHIN_SECONDS`] are left; then it is warned of.
/// Warnings go to `warnings`.
///
/// `clock` gives the time in Unix seconds; it is read again after a renewal
/// that failed, since the network may have taken the last seconds of the
/// certificate.
pub fn renew_if_due(
    dir: Option<&Path>,
    found: Found,
    endpoints: Result<Endpoints, String>,
    clock: &dyn Fn() -> u64,
    warnings: &mut Vec<String>,
) -> Found {
    let now = clock();
    let (Some(dir), Found::Valid(device)) = (dir, &found) else {
        return found;
    };
    let valid_before = device.certificate().valid_before();
    let left = valid_before.saturating_sub(now);
    if left >= RENEW_WITHIN_SECONDS {
        return found;
    }
    let expires = instant(valid_before);
    let again = auth_command(device);
    let renewal = match device.logged_in().and_then(day_start) {
        None => Renewal::NoLoginDay,
        Some(start) if now >= start.saturating_add(LOGIN_DAYS * 86_400) => Renewal::LoginTooOld,
        Some(_) => match endpoints {
            Ok(endpoints) => renew(dir, device, &endpoints, now),
            Err(why) => Renewal::Failed(why),
        },
    };
    match renewal {
        Renewal::Renewed(device) => Found::Valid(device),
        Renewal::LoginTooOld => {
            warnings.push(format!(
                "warning: the login of the certificate on this device is {LOGIN_DAYS} days old \
                 or more, so it is not renewed, and it expires at {expires}; run {again} to log \
                 in again"
            ));
            found
        }
        Renewal::NoLoginDay => {
            warnings.push(format!(
                "warning: the certificate on this device does not say when you logged in, so it \
                 is not renewed, and it expires at {expires}; run {again} to log in again"
            ));
            found
        }
        Renewal::Superseded => device::find(dir, Issuers::shipped(), clock()),
        // The certificate is still valid offline, but what the key signs
        // now would fail the online check of a shared branch: it is not used.
        Renewal::KeyStopped => Found::Unusable(
            "its key was stopped by the owner of the account, and is certified no more".to_owned(),
        ),
        Renewal::Failed(why) => {
            // The certificate is used only if it is still valid after the
            // wait; otherwise the session says why, as for any expired one.
            // The same reading decides whether to warn.
            let after = clock();
            if let Err(error) =
                device.with_certificate(device.certificate().clone(), Issuers::shipped(), after)
            {
                return Found::Unusable(error.to_string());
            }
            if valid_before.saturating_sub(after) < WARN_WITHIN_SECONDS {
                warnings.push(format!(
                    "warning: the certificate on this device expires at {expires}, and it could \
                     not be renewed: {why}; {again} gets a new one"
                ));
            }
            found
        }
    }
}

/// The command that logs in again with the provider of `device`'s
/// certificate, so that the device goes on recording as the same reviewer.
fn auth_command(device: &Device) -> &'static str {
    match device.signer().provider() {
        inka_core::identity::Provider::GitHub => "`inka auth`",
        inka_core::identity::Provider::Google => "`inka auth --provider google`",
    }
}

/// The Unix time of the start of the UTC day `day`, an RFC 3339
/// `full-date`.
fn day_start(day: &str) -> Option<u64> {
    let day: jiff::civil::Date = day.parse().ok()?;
    let start: jiff::Timestamp = format!("{day}T00:00:00Z").parse().ok()?;
    u64::try_from(start.as_second()).ok()
}

/// Renews `device`'s certificate at the issuer of `endpoints`, and writes
/// the new one to `dir`.
fn renew(dir: &Path, device: &Device, endpoints: &Endpoints, now: u64) -> Renewal {
    let client = Client::new(RENEWAL_TIMEOUT);
    let refused = |failure: Failure| match failure {
        Failure::Refused { code, .. } if code == "login_expired" => Renewal::LoginTooOld,
        Failure::Refused { code, .. } if code == "key_stopped" => Renewal::KeyStopped,
        other => Renewal::Failed(format!("the issuer: {other}")),
    };
    let challenge = match client.challenge(endpoints) {
        Ok(challenge) => challenge,
        Err(failure) => return refused(failure),
    };
    let signed = device
        .prove(RENEWAL_NAMESPACE, challenge.as_bytes())
        .map_err(|error| error.to_string())
        .and_then(|sig| blob(&sig));
    let signature = match signed {
        Ok(signature) => signature,
        Err(why) => return Renewal::Failed(why),
    };
    let current = match device.certificate().to_openssh() {
        Ok(line) => line,
        Err(error) => return Renewal::Failed(error.to_string()),
    };
    let body = serde_json::json!({
        "certificate": strip_comment(&current),
        "challenge": challenge,
        "signature": signature,
    });
    let issued: Issued = match client.issuer(endpoints, "/renew", &body) {
        Ok(issued) => issued,
        Err(failure) => return refused(failure),
    };
    let renewed = Certificate::from_openssh(issued.certificate.trim())
        .map_err(|error| format!("the issuer's certificate cannot be read: {error}"))
        .and_then(|certificate| {
            device
                .with_certificate(certificate, Issuers::shipped(), now)
                .map_err(|error| format!("the issuer's certificate cannot sign here: {error}"))
        });
    let renewed = match renewed {
        Ok(renewed) => renewed,
        Err(why) => return Renewal::Failed(why),
    };
    // Written only if the certificate on the device is still the one sent:
    // a login that finished meanwhile is newer, and is kept.
    let _lock = match lock(dir) {
        Ok(lock) => lock,
        Err(why) => return Renewal::Failed(why),
    };
    let on_disk = std::fs::read_to_string(dir.join(CERTIFICATE_FILE)).unwrap_or_default();
    if strip_comment(&on_disk) != strip_comment(&current) {
        return Renewal::Superseded;
    }
    match write_certificate(dir, &issued.certificate) {
        Ok(()) => Renewal::Renewed(Box::new(renewed)),
        Err(why) => Renewal::Failed(why),
    }
}

/// `line` without the comment after its algorithm and base64.
fn strip_comment(line: &str) -> String {
    line.split_ascii_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device in a new configuration directory whose certificate, from the
    /// test issuer, is valid up to `valid_before`, for a login 10 days
    /// before it.
    fn device_until(valid_before: u64) -> (tempfile::TempDir, Found) {
        use inka_core::identity::test_issuer::{self, Grant};
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let key = test_issuer::device_key(9);
        let mut builder = Grant {
            reviewer: "iwata",
            provider: inka_core::identity::Provider::GitHub,
            account: "1001",
            display_name: "Iwata",
            valid_after: 0,
            valid_before,
        }
        .builder(key.public_key());
        builder
            .extension(
                inka_core::identity::LOGGED_IN_EXTENSION,
                instant(valid_before - 10 * 86_400)[..10].to_owned(),
            )
            .expect("an extension");
        let certificate = builder.sign(&test_issuer::current()).expect("signs");
        let device = Device::new(
            key,
            certificate,
            Issuers::shipped(),
            valid_before - 3 * 86_400,
        )
        .expect("the device signs");
        (dir, Found::Valid(Box::new(device)))
    }

    #[test]
    fn whether_a_failed_renewal_is_warned_of_is_decided_by_the_clock_read_after_it() {
        // 2033-05-18T03:33:20Z.
        let valid_before = 2_000_000_000;
        // Two days and a second are left as it starts, and two days less a
        // second once the renewal has failed.
        let readings = [
            valid_before - WARN_WITHIN_SECONDS - 1,
            valid_before - WARN_WITHIN_SECONDS + 1,
        ];
        let read = std::cell::Cell::new(0);
        let clock = || {
            let reading = readings[read.get().min(1)];
            read.set(read.get() + 1);
            reading
        };
        let (dir, found) = device_until(valid_before);
        let mut warnings = Vec::new();

        let after = renew_if_due(
            Some(dir.path()),
            found,
            Err("offline".to_owned()),
            &clock,
            &mut warnings,
        );

        assert!(matches!(after, Found::Valid(_)));
        assert_eq!(
            warnings,
            [
                "warning: the certificate on this device expires at 2033-05-18T03:33:20Z, and it \
                 could not be renewed: offline; `inka auth` gets a new one"
            ]
        );

        // Read so both times, more than two days are left: nothing is said.
        let (dir, found) = device_until(valid_before);
        let mut warnings = Vec::new();
        let early = || valid_before - WARN_WITHIN_SECONDS - 10;
        renew_if_due(
            Some(dir.path()),
            found,
            Err("offline".to_owned()),
            &early,
            &mut warnings,
        );
        assert_eq!(warnings, Vec::<String>::new());
    }

    #[test]
    fn a_released_build_asks_only_the_compiled_in_issuer_and_github() {
        let set = |name: &str| Some(format!("http://127.0.0.1:1/{name}"));
        assert_eq!(
            Endpoints::of_build(false, &set),
            Ok(Endpoints {
                issuer: "https://issuer.inka-project.org".to_owned(),
                github: "https://github.com".to_owned(),
            })
        );
    }

    #[test]
    fn a_build_that_trusts_the_test_issuer_asks_only_what_the_variables_name() {
        let set = |name: &str| Some(format!("http://127.0.0.1:1/{name}/"));
        assert_eq!(
            Endpoints::of_build(true, &set),
            Ok(Endpoints {
                issuer: "http://127.0.0.1:1/INKA_ISSUER_URL".to_owned(),
                github: "http://127.0.0.1:1/INKA_GITHUB_URL".to_owned(),
            })
        );
        let unset = Endpoints::of_build(true, &|_| None).expect_err("nothing to ask");
        assert!(unset.contains("INKA_ISSUER_URL is not set"), "{unset}");
        // The same holds for GitHub's API.
        assert_eq!(
            github_api_of_build(false, &|_| Some("http://127.0.0.1:1".to_owned())),
            Ok(GITHUB_API_URL.to_owned())
        );
        assert_eq!(
            github_api_of_build(true, &|_| Some("http://127.0.0.1:1/".to_owned())),
            Ok("http://127.0.0.1:1".to_owned())
        );
        let unset = github_api_of_build(true, &|_| None).expect_err("no variable");
        assert!(
            unset.contains("INKA_GITHUB_API_URL names; it is not set"),
            "{unset}"
        );
    }

    #[test]
    fn a_display_name_is_what_the_issuer_takes() {
        assert_eq!(display_name(" Iwata Taro \n"), Some("Iwata Taro"));
        assert_eq!(
            display_name(&"字".repeat(100)),
            Some("字".repeat(100).as_str())
        );
        for refused in ["", " ", "a\tb", &"x".repeat(101)] {
            assert_eq!(display_name(refused), None, "{refused:?}");
        }
    }

    #[test]
    fn a_day_of_login_starts_at_midnight_utc() {
        assert_eq!(day_start("2026-12-13"), Some(1_797_120_000));
        for refused in ["", "2026-12-13T00:00:00Z", "2026-02-30", "13 December 2026"] {
            assert_eq!(day_start(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_staged_file_is_its_own_and_is_removed_unless_renamed() {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let path = dir.path().join("device_ed25519-cert.pub");
        let one = Staged::write(&path, b"one\n").expect("staged");
        let two = Staged::write(&path, b"two\n").expect("staged");
        assert_ne!(one.path, two.path);
        drop(one);
        two.rename_to(&path).expect("renamed");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "two\n");
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .expect("the directory")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(left, [std::ffi::OsString::from("device_ed25519-cert.pub")]);
    }

    #[test]
    fn a_key_is_made_whole_or_not_at_all_and_never_over_another() {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let path = dir.path().join(KEY_FILE);
        let key = make_key(&path).expect("a key");
        let read = PrivateKey::from_openssh(std::fs::read_to_string(&path).expect("read"))
            .expect("a whole key");
        assert_eq!(read.public_key(), key.public_key());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("there")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let again = make_key(&path).expect_err("a key is there");
        assert!(
            again.contains("was made by another inka meanwhile"),
            "{again}"
        );
        let after = PrivateKey::from_openssh(std::fs::read_to_string(&path).expect("read"))
            .expect("a whole key");
        assert_eq!(after.public_key(), key.public_key());
        assert_eq!(
            std::fs::read_dir(dir.path())
                .expect("the directory")
                .count(),
            1
        );
    }

    /// Answers given in turn, with the questions asked kept.
    struct Scripted {
        answers: std::collections::VecDeque<&'static str>,
        asked: Vec<String>,
        interactive: bool,
    }

    impl Scripted {
        fn new(answers: &[&'static str]) -> Self {
            Self {
                answers: answers.iter().copied().collect(),
                asked: Vec::new(),
                interactive: true,
            }
        }
    }

    impl Prompt for Scripted {
        fn interactive(&self) -> bool {
            self.interactive
        }

        fn ask(&mut self, question: &str) -> io::Result<Option<String>> {
            self.asked.push(question.to_owned());
            Ok(self.answers.pop_front().map(str::to_owned))
        }
    }

    const ONE: &str = "SHA256:111111111111111111111111111111111111111111a";
    const TWO: &str = "SHA256:222222222222222222222222222222222222222222b";
    const THREE: &str = "SHA256:333333333333333333333333333333333333333333c";

    fn keys() -> Vec<CertifiedKey> {
        let key = |fingerprint: &str, stopped: Option<&str>| CertifiedKey {
            key_fingerprint: fingerprint.to_owned(),
            first_certified: "2026-11-01".to_owned(),
            last_certified: "2026-12-01".to_owned(),
            stopped: stopped.map(str::to_owned),
        };
        vec![
            key(ONE, None),
            key(TWO, Some("2026-12-02")),
            key(THREE, None),
        ]
    }

    #[test]
    fn the_keys_are_listed_and_one_not_stopped_is_chosen_by_its_number() {
        let mut prompt = Scripted::new(&["7", "2", "x", " 3 "]);
        let mut out = Vec::new();
        let chosen = choose(&keys(), Some(THREE), &mut prompt, &mut out).expect("chosen");
        assert_eq!(chosen.as_deref(), Some(THREE));
        assert_eq!(
            String::from_utf8(out).expect("UTF-8"),
            format!(
                "the keys certified for this account:\n\
                 \x20 1. {ONE}  certified 2026-11-01 to 2026-12-01\n\
                 \x20 2. {TWO}  certified 2026-11-01 to 2026-12-01, stopped 2026-12-02\n\
                 \x20 3. {THREE}  certified 2026-11-01 to 2026-12-01, this device\n\
                 give a number from 1 to 3\n\
                 that key is stopped already\n\
                 give a number from 1 to 3\n"
            )
        );
        assert_eq!(prompt.asked.len(), 4);
    }

    #[test]
    fn nothing_is_chosen_for_an_empty_answer_the_end_of_input_or_no_key_left() {
        for answers in [&[""][..], &[][..]] {
            let mut prompt = Scripted::new(answers);
            let chosen = choose(&keys(), None, &mut prompt, &mut Vec::new()).expect("asked");
            assert_eq!(chosen, None);
        }
        let mut prompt = Scripted::new(&["1"]);
        let mut out = Vec::new();
        let none = choose(&[], None, &mut prompt, &mut out).expect("nothing to choose");
        assert_eq!(none, None);
        assert_eq!(out, b"no key is certified for this account\n");
        let stopped: Vec<_> = keys().into_iter().skip(1).take(1).collect();
        let mut out = Vec::new();
        let none = choose(&stopped, None, &mut prompt, &mut out).expect("nothing to choose");
        assert_eq!(none, None);
        assert!(
            String::from_utf8(out)
                .expect("UTF-8")
                .ends_with("every key of this account is stopped already\n")
        );
        assert_eq!(prompt.asked.len(), 0);
    }

    #[test]
    fn a_list_at_the_cap_says_that_others_are_stopped_by_name() {
        let full: Vec<_> = (0..MAX_KEYS_LISTED)
            .map(|index| CertifiedKey {
                key_fingerprint: format!("SHA256:{index}"),
                first_certified: "2026-12-01".to_owned(),
                last_certified: "2026-12-01".to_owned(),
                stopped: None,
            })
            .collect();
        let mut prompt = Scripted::new(&[""]);
        let mut out = Vec::new();
        choose(&full, None, &mut prompt, &mut out).expect("asked");
        let listed = String::from_utf8(out).expect("UTF-8");
        assert!(listed.contains("only the first 1000 keys certified are listed"));
        let mut out = Vec::new();
        choose(&full[..2], None, &mut Scripted::new(&[""]), &mut out).expect("asked");
        assert!(
            !String::from_utf8(out)
                .expect("UTF-8")
                .contains("only the first")
        );
    }

    #[test]
    fn only_y_confirms_a_stop_and_the_question_names_this_device() {
        for (answer, stops) in [("y", true), ("Y", true), ("yes", false), ("", false)] {
            let mut prompt = Scripted::new(&[answer]);
            assert_eq!(
                confirmed(ONE, Some(ONE), &mut prompt).expect("asked"),
                stops,
                "{answer:?}"
            );
            assert_eq!(
                prompt.asked,
                [format!(
                    "stop the key of this device {ONE}? It is certified no more, and this cannot \
                     be undone. Type y to stop it: "
                )]
            );
        }
        let mut prompt = Scripted::new(&[]);
        assert!(!confirmed(ONE, None, &mut prompt).expect("asked"));
        assert!(prompt.asked[0].starts_with(&format!("stop the key {ONE}?")));
    }

    #[test]
    fn without_a_terminal_a_stop_needs_the_fingerprint_and_yes_and_asks_nothing() {
        let endpoints = Endpoints {
            issuer: "http://127.0.0.1:1".to_owned(),
            github: "http://127.0.0.1:1".to_owned(),
        };
        for (fingerprint, yes, said) in [
            (None, true, "--stop without a fingerprint"),
            (Some(ONE), false, "add --yes"),
            (Some("SHA256:short"), true, "is not a key fingerprint"),
        ] {
            let mut prompt = Scripted::new(&[]);
            prompt.interactive = false;
            let mut err = Vec::new();
            let outcome = stop(
                None,
                &StopRequest {
                    provider: Provider::GitHub,
                    fingerprint,
                    yes,
                    endpoints: &endpoints,
                },
                &mut prompt,
                &mut Vec::new(),
                &mut err,
            )
            .expect("written");
            assert!(matches!(outcome, Outcome::Failed));
            let err = String::from_utf8(err).expect("UTF-8");
            assert!(err.contains(said), "{err}");
            assert_eq!(prompt.asked.len(), 0);
        }
    }

    /// Serves `answers` in turn on a port of this machine, one request each,
    /// as the login provider and the issuer: each answer for the path it
    /// names. The requests, path and body, come back through the handle.
    fn serve(
        answers: Vec<(&'static str, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        serve_with_status(
            answers
                .into_iter()
                .map(|(path, answer)| (path, 200, answer))
                .collect(),
        )
    }

    /// As [`serve`], each answer with its HTTP status.
    fn serve_with_status(
        answers: Vec<(&'static str, u16, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        use std::io::{BufRead, BufReader, Read};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let handle = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (path, status, answer) in answers {
                let (stream, _) = listener.accept().expect("a request");
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).expect("a request line");
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).expect("a header");
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().expect("a length");
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).expect("the body");
                let requested = line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                assert_eq!(requested, path, "the requests come in this order");
                asked.push((requested, String::from_utf8(body).expect("UTF-8")));
                let mut stream = reader.into_inner();
                write!(
                    stream,
                    "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                )
                .expect("the answer");
            }
            asked
        });
        (url, handle)
    }

    #[test]
    fn a_public_log_that_cannot_be_read_whole_is_an_error() {
        let first = "/issuer/log?after=0&limit=100";
        let cases = [
            (
                vec![(first, 503, "{}".to_owned())],
                "the issuer answered /log with the status 503",
            ),
            (
                vec![(first, 200, r#"{"rows": 3}"#.to_owned())],
                "the issuer's answer to /log cannot be read",
            ),
            // A page that does not move on is not asked for again: the
            // stand-in answers one request only.
            (
                vec![(first, 200, r#"{"rows":[],"next_after":0}"#.to_owned())],
                "the issuer's pages of /log do not move on",
            ),
        ];
        for (answers, said) in cases {
            let (url, server) = serve_with_status(answers);
            let endpoints = Endpoints {
                issuer: format!("{url}/issuer"),
                github: format!("{url}/github"),
            };

            let read = public_log(&endpoints);

            assert_eq!(read.err().as_deref(), Some(said));
            assert_eq!(server.join().expect("the server").len(), 1);
        }
    }

    #[test]
    fn a_key_chosen_from_the_list_and_confirmed_is_stopped_and_removed_from_here() {
        use inka_core::identity::test_issuer;
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let key = test_issuer::device_key(9);
        let mine = key.fingerprint(ssh_key::HashAlg::Sha256).to_string();
        std::fs::write(
            dir.path().join(KEY_FILE),
            key.to_openssh(ssh_key::LineEnding::LF)
                .expect("a key")
                .as_bytes(),
        )
        .expect("the key writes");
        std::fs::write(dir.path().join(CERTIFICATE_FILE), "a certificate\n")
            .expect("the certificate writes");
        let token = "ghu_TheTokenOfThisLogin0001";
        let listed = serde_json::json!({"keys": [
            {"key_fingerprint": ONE, "first_certified": "2026-11-01",
             "last_certified": "2026-12-01", "stopped": null},
            {"key_fingerprint": mine, "first_certified": "2026-11-02",
             "last_certified": "2026-12-02", "stopped": null},
        ]});
        let (url, server) = serve(vec![
            (
                "/github/login/device/code",
                serde_json::json!({"device_code": "dc", "user_code": "WDJB-MJHT",
                    "verification_uri": "https://github.com/login/device",
                    "expires_in": 900, "interval": 0})
                .to_string(),
            ),
            (
                "/github/login/oauth/access_token",
                serde_json::json!({"access_token": token, "token_type": "bearer"}).to_string(),
            ),
            ("/issuer/keys", listed.to_string()),
            (
                "/issuer/stop",
                serde_json::json!({"row": {"seq": 9, "kind": "stop", "certificate_hash": null,
                    "key_fingerprint": mine, "date": "2026-12-14", "previous_hash": "00"}})
                .to_string(),
            ),
        ]);
        let endpoints = Endpoints {
            issuer: format!("{url}/issuer"),
            github: format!("{url}/github"),
        };
        let mut prompt = Scripted::new(&["2", "y"]);
        let (mut out, mut err) = (Vec::new(), Vec::new());

        let outcome = stop(
            Some(dir.path()),
            &StopRequest {
                provider: Provider::GitHub,
                fingerprint: None,
                yes: false,
                endpoints: &endpoints,
            },
            &mut prompt,
            &mut out,
            &mut err,
        )
        .expect("written");

        assert!(
            matches!(outcome, Outcome::Ok),
            "{}",
            String::from_utf8_lossy(&err)
        );
        let asked = server.join().expect("the server");
        let body = |index: usize| -> serde_json::Value {
            serde_json::from_str(&asked[index].1).expect("JSON")
        };
        // The list and the stop each carry the token of the one login.
        assert_eq!(body(2)["login"]["access_token"], token);
        assert_eq!(body(3)["login"]["access_token"], token);
        assert_eq!(body(3)["key_fingerprint"], mine.as_str());
        assert_eq!(prompt.asked.len(), 2);
        assert!(prompt.asked[1].contains("the key of this device"));
        assert!(!dir.path().join(KEY_FILE).exists());
        assert!(!dir.path().join(CERTIFICATE_FILE).exists());
        let out = String::from_utf8(out).expect("UTF-8");
        assert!(out.ends_with(&format!(
            "stopped the key {mine} on 2026-12-14: the issuer certifies it no more, and its stop \
             is row 9 of the public log\n"
        )));
    }

    #[test]
    fn a_key_made_meanwhile_is_not_removed_for_the_one_stopped() {
        use inka_core::identity::test_issuer;
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let newer = test_issuer::device_key(10);
        std::fs::write(
            dir.path().join(KEY_FILE),
            newer
                .to_openssh(ssh_key::LineEnding::LF)
                .expect("a key")
                .as_bytes(),
        )
        .expect("the key writes");
        let stopped = test_issuer::device_key(9)
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string();
        let removed = remove_device_of(dir.path(), &stopped).expect("removed or kept");
        assert!(!removed);
        assert!(dir.path().join(KEY_FILE).exists());
        let newer = newer.fingerprint(ssh_key::HashAlg::Sha256).to_string();
        assert!(remove_device_of(dir.path(), &newer).expect("removed"));
        assert!(!dir.path().join(KEY_FILE).exists());
    }

    #[test]
    fn a_comment_is_left_out_of_the_certificate_sent() {
        assert_eq!(strip_comment("ssh-x AAAA me@laptop\n"), "ssh-x AAAA");
        assert_eq!(strip_comment("ssh-x AAAA"), "ssh-x AAAA");
    }
}
