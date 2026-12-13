//! `inka auth`: log in with GitHub, receive a certificate for the device
//! key from the issuer, and store it; and renewing that certificate when a
//! session starts.
//!
//! The device key is `device_ed25519` in inka's configuration directory
//! ([`device::config_dir`]), made here when it is missing; its private half
//! is written there and nowhere else. The login is GitHub's device flow with
//! the client id of inka's login app, which is public: the user enters a
//! code on GitHub's page, and the binary holds no secret. The access token
//! GitHub gives is used for one request to the issuer and dropped; the
//! refresh token is never kept. The issuer (`docs/en/design/issuer.md`)
//! answers with the certificate, written to `device_ed25519-cert.pub`.
//!
//! A certificate is renewed at `POST /renew` with a signature by the device
//! key alone ([`renew_if_due`]), when a session that records starts and
//! fewer than [`RENEW_WITHIN_SECONDS`] of it are left.

use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use inka_core::identity::{Device, Issuers, TRUSTS_TEST_ISSUER};
use inka_core::judge::person;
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
    ) -> Result<(u16, Zeroizing<String>), Failure> {
        let mut response = sent.map_err(|error| Failure::Unreachable(error.to_string()))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER_BYTES)
            .read_to_string()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        Ok((status, Zeroizing::new(body)))
    }

    /// POSTs `body` as JSON to `url`.
    fn post_json(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<(u16, Zeroizing<String>), Failure> {
        let body = Zeroizing::new(body.to_string());
        Self::answer(
            self.agent
                .post(url)
                .header("Accept", "application/json")
                .content_type("application/json")
                .send(body.as_bytes()),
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
        let (status, text) = self.post_json(&format!("{}{path}", endpoints.issuer), body)?;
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

/// The sshsig blob `sig`, in base64 on one line, as the issuer reads it.
fn blob(sig: &ssh_key::SshSig) -> Result<String, String> {
    sig.encode_vec()
        .map(|bytes| Base64::encode_string(&bytes))
        .map_err(|error| format!("the signature cannot be written: {error}"))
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

/// What `inka auth` was asked.
#[derive(Debug, Clone)]
pub struct Request<'a> {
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
    let key = device_key(dir, err)?;

    let client = Client::new(AUTH_TIMEOUT);
    let line = {
        let token = github_login(&client, request.endpoints, err)?;
        certificate(&client, request.endpoints, &key, &token, display_name)?
        // The token is cleared from memory here, used once.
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

/// Asks the issuer for a certificate of `key`, with the GitHub access token
/// `token` and the display name `display_name`. The certificate line.
fn certificate(
    client: &Client,
    endpoints: &Endpoints,
    key: &PrivateKey,
    token: &str,
    display_name: Option<&str>,
) -> Result<String, String> {
    let refused = |failure: Failure| format!("the issuer gave no certificate: {failure}");
    let challenge = client.challenge(endpoints).map_err(refused)?;
    let sig = key
        .sign(
            REQUEST_NAMESPACE,
            ssh_key::HashAlg::Sha512,
            challenge.as_bytes(),
        )
        .map_err(|error| format!("the device key cannot sign: {error}"))?;
    let public_key = key
        .public_key()
        .to_openssh()
        .map_err(|error| format!("the device key cannot be written: {error}"))?;
    let mut body = serde_json::json!({
        "public_key": public_key,
        "challenge": challenge,
        "signature": blob(&sig)?,
        "login": {"provider": "github", "access_token": token},
    });
    if let Some(display_name) = display_name {
        body["display_name"] = serde_json::Value::from(display_name);
    }
    let issued: Result<Issued, Failure> = client.issuer(endpoints, "/certificate", &body);
    // The body holds the token: it is cleared before anything else.
    if let Some(serde_json::Value::String(token)) = body
        .get_mut("login")
        .and_then(|login| login.get_mut("access_token"))
    {
        token.zeroize();
    }
    Ok(issued.map_err(refused)?.certificate)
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
                 or more, so it is not renewed, and it expires at {expires}; run `inka auth` to \
                 log in again"
            ));
            found
        }
        Renewal::NoLoginDay => {
            warnings.push(format!(
                "warning: the certificate on this device does not say when you logged in, so it \
                 is not renewed, and it expires at {expires}; run `inka auth` to log in again"
            ));
            found
        }
        Renewal::Superseded => device::find(dir, Issuers::shipped(), clock()),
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
                     not be renewed: {why}; `inka auth` gets a new one"
                ));
            }
            found
        }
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

    #[test]
    fn a_comment_is_left_out_of_the_certificate_sent() {
        assert_eq!(strip_comment("ssh-x AAAA me@laptop\n"), "ssh-x AAAA");
        assert_eq!(strip_comment("ssh-x AAAA"), "ssh-x AAAA");
    }
}
