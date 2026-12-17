//! Confirming a login with the provider.
//!
//! Two providers: GitHub and Google. Each is a variant of [`Login`] and of
//! [`Provider`], with its own `confirm` arm: the rest of the issuer sees only
//! the [`Account`] a login confirms. The device flow of Google goes through
//! the issuer, which holds the client secret Google requires
//! ([`google_device`], [`google_token`]); that of GitHub goes to GitHub
//! directly, from inka.
//!
//! GitHub has two apps. The login app of `inka auth` has no permission and
//! logs in by a device flow. The review app of the application opened
//! directly in a browser reads and writes the repositories it is installed
//! on, and logs in by a redirect; the code of the redirect, and the refresh
//! token, are exchanged through the issuer, which holds that app's secret
//! ([`github_web_token`], [`github_web_refresh`]). Either app's token
//! confirms the same GitHub account, under the same key id.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use ssh_key::encoding::base64::{Base64, Encoding};

use crate::Error;

/// GitHub's REST API.
pub const GITHUB_API: &str = "https://api.github.com";

/// The `User-Agent` the issuer sends to GitHub, which GitHub requires.
pub const USER_AGENT: &str = "inka-issuer (+https://github.com/ut-issl/inka)";

/// The version of GitHub's REST API the issuer reads.
const GITHUB_API_VERSION: &str = "2022-11-28";

/// An HTTP request the issuer makes.
#[derive(Debug, Clone, Copy)]
pub struct HttpRequest<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a str>,
}

/// An answer of an HTTP request: its status and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// A request that got no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpError;

/// Making an HTTP request: `fetch` in the Worker, a stand-in in the tests.
// The Worker runs on one thread, so the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait Http {
    /// Sends `request`.
    async fn send(&self, request: HttpRequest<'_>) -> Result<HttpResponse, HttpError>;
}

/// GitHub's endpoint that exchanges the code of a redirect, or a refresh
/// token, for tokens of a user.
pub const GITHUB_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";

/// The path of the application opened directly that GitHub redirects to
/// after a login, under the application's origin.
pub const GITHUB_WEB_CALLBACK_PATH: &str = "/auth/callback";

/// Google's endpoint that starts a device flow.
pub const GOOGLE_DEVICE_URL: &str = "https://oauth2.googleapis.com/device/code";

/// Google's endpoint that gives the token of a device flow.
pub const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// Google's endpoint that says whose an access token is, and for which app.
pub const GOOGLE_TOKENINFO_URL: &str = "https://oauth2.googleapis.com/tokeninfo";

/// The scopes a Google login asks for: who the account is, and its email
/// address. Nothing else of the account is asked.
pub const GOOGLE_SCOPE: &str = "openid email";

/// A provider of accounts that the issuer confirms a login with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    GitHub,
    Google,
}

impl Provider {
    /// The provider's spelling in a certificate's key id.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
            Provider::Google => "google",
        }
    }
}

/// inka's GitHub login app: only a token it was given is taken.
#[derive(Clone)]
pub struct GitHubApp {
    client_id: String,
    client_secret: String,
}

/// Why the settings of the GitHub App cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GitHubAppError {
    #[error("the client id is not ASCII letters, digits and `.`")]
    ClientId,
    #[error("the client secret is empty")]
    ClientSecret,
}

impl GitHubApp {
    /// The app of `client_id` (the Worker's variable `GITHUB_CLIENT_ID`)
    /// and `client_secret` (its secret `GITHUB_CLIENT_SECRET`).
    ///
    /// # Errors
    ///
    /// Returns a [`GitHubAppError`] for a client id that cannot be part of a
    /// URL path, or an empty secret.
    pub fn new(client_id: &str, client_secret: &str) -> Result<Self, GitHubAppError> {
        let client_id = client_id.trim();
        if client_id.is_empty()
            || !client_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.')
        {
            return Err(GitHubAppError::ClientId);
        }
        let client_secret = client_secret.trim();
        if client_secret.is_empty() {
            return Err(GitHubAppError::ClientSecret);
        }
        Ok(Self {
            client_id: client_id.to_owned(),
            client_secret: client_secret.to_owned(),
        })
    }

    /// The client id, which is public.
    #[must_use]
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
}

/// The secret is left out.
impl std::fmt::Debug for GitHubApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubApp")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// inka's Google login client, of the type "TVs and Limited Input
/// devices": the issuer holds its secret, which Google requires to finish a
/// device flow, so that no secret is in inka.
#[derive(Clone)]
pub struct GoogleApp {
    client_id: String,
    client_secret: String,
}

/// Why the settings of the Google client cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GoogleAppError {
    #[error("the client id is not ASCII letters, digits, `.`, `-` and `_`")]
    ClientId,
    #[error("the client secret is empty")]
    ClientSecret,
}

impl GoogleApp {
    /// The client of `client_id` (the Worker's variable `GOOGLE_CLIENT_ID`)
    /// and `client_secret` (its secret `GOOGLE_CLIENT_SECRET`).
    ///
    /// # Errors
    ///
    /// Returns a [`GoogleAppError`] for a client id that is not one, or an
    /// empty secret.
    pub fn new(client_id: &str, client_secret: &str) -> Result<Self, GoogleAppError> {
        let client_id = client_id.trim();
        if client_id.is_empty()
            || !client_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        {
            return Err(GoogleAppError::ClientId);
        }
        let client_secret = client_secret.trim();
        if client_secret.is_empty() {
            return Err(GoogleAppError::ClientSecret);
        }
        Ok(Self {
            client_id: client_id.to_owned(),
            client_secret: client_secret.to_owned(),
        })
    }

    /// The client id, which is public.
    #[must_use]
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
}

/// The secret is left out.
impl std::fmt::Debug for GoogleApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoogleApp")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// The login apps of the issuer: GitHub's, and Google's when it is set up.
#[derive(Debug, Clone)]
pub struct Apps {
    pub github: GitHubApp,
    /// `None` when the issuer has no Google client: a Google login is then
    /// refused with [`Error::Unavailable`], and nothing else changes.
    pub google: Option<GoogleApp>,
    /// The review app of the application opened directly in a browser, and
    /// that application's origin, or `None` when either is not set up: a
    /// login from the browser is then refused with [`Error::Unavailable`],
    /// and nothing else changes.
    pub github_web: Option<WebApp>,
}

/// The GitHub app the application opened directly logs in with, and the
/// origin it is served from.
#[derive(Debug, Clone)]
pub struct WebApp {
    pub app: GitHubApp,
    origin: String,
}

/// Why the origin of the application opened directly cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the origin is not `https://` and a host name, with nothing after it")]
pub struct OriginError;

impl WebApp {
    /// The app `app` of the application served from `origin`, such as
    /// `https://app.inka-project.org`.
    ///
    /// # Errors
    ///
    /// Returns [`OriginError`] for an origin that is not `https://` and a
    /// host name of letters, digits, `.` and `-`.
    pub fn new(app: GitHubApp, origin: &str) -> Result<Self, OriginError> {
        let origin = origin.trim();
        let host = origin.strip_prefix("https://").ok_or(OriginError)?;
        if host.is_empty()
            || !host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        {
            return Err(OriginError);
        }
        Ok(Self {
            app,
            origin: origin.to_owned(),
        })
    }

    /// The origin, which pages may call the issuer from.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The URL GitHub redirects to after a login.
    #[must_use]
    pub fn callback(&self) -> String {
        format!("{}{GITHUB_WEB_CALLBACK_PATH}", self.origin)
    }
}

impl Apps {
    /// The review app of the application opened directly.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the issuer has none.
    pub fn github_web(&self) -> Result<&WebApp, Error> {
        self.github_web
            .as_ref()
            .ok_or(Error::Unavailable("login with GitHub from the browser"))
    }

    /// The Google client.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the issuer has no Google client.
    pub fn google(&self) -> Result<&GoogleApp, Error> {
        self.google
            .as_ref()
            .ok_or(Error::Unavailable("login with Google"))
    }
}

/// The login a certificate is asked for with: the provider and what proves
/// the login to it. In JSON, `{"provider": "github", "access_token": "…"}`,
/// `{"provider": "github-web", "access_token": "…"}` or
/// `{"provider": "google", "access_token": "…"}`.
#[derive(Clone, Deserialize)]
#[serde(tag = "provider", deny_unknown_fields)]
pub enum Login {
    /// A GitHub access token, as the device flow of inka's login app gives
    /// it.
    #[serde(rename = "github")]
    GitHub { access_token: String },
    /// A GitHub access token of the review app, as the application opened
    /// directly in a browser has it. It confirms the same account as a
    /// token of the login app: the provider of the certificate is GitHub.
    #[serde(rename = "github-web")]
    GitHubWeb { access_token: String },
    /// A Google access token, as the device flow of inka's Google client
    /// gives it through [`google_token`].
    #[serde(rename = "google")]
    Google { access_token: String },
}

/// The token is left out.
impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Login::GitHub { .. } => f.write_str("Login::GitHub { .. }"),
            Login::GitHubWeb { .. } => f.write_str("Login::GitHubWeb { .. }"),
            Login::Google { .. } => f.write_str("Login::Google { .. }"),
        }
    }
}

/// An account whose login the provider confirmed. It lives only while the
/// request is answered: none of it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub provider: Provider,
    /// The account's unchanging identifier at the provider, in decimal
    /// digits: GitHub's account number, Google's `sub`.
    pub id: String,
    /// The account's name, which is the reviewer name: the GitHub login, or
    /// the verified email address of the Google account.
    pub name: String,
    /// The profile name, when the account has one.
    pub profile_name: Option<String>,
}

impl Account {
    /// The certificate's key id, `<provider>:<account id>`.
    #[must_use]
    pub fn key_id(&self) -> String {
        format!("{}:{}", self.provider.name(), self.id)
    }
}

/// The account `login` is a login to, as the provider confirms it.
///
/// For GitHub, two requests: `POST /applications/{client_id}/token`, with
/// the app's client id and secret, confirms that the token was given to
/// inka's login app and not to another app the user authorised; then
/// `GET /user` with the token gives the login, the number and the profile
/// name, of the same account.
///
/// For Google, one request: Google's `tokeninfo`, over TLS, says which
/// client the token was given to — it must be inka's — and the account's
/// `sub`, its email address and whether Google verified that address, which
/// it must have.
///
/// # Errors
///
/// Returns [`Error::LoginRefused`] when the provider does not take the
/// token as one of inka's app, [`Error::EmailNotVerified`] for a Google
/// account whose address Google has not verified, [`Error::Unavailable`]
/// for Google when the issuer has no Google client, and [`Error::Provider`]
/// when the provider cannot be asked or answers what cannot be read.
pub async fn confirm(http: &impl Http, login: &Login, apps: &Apps) -> Result<Account, Error> {
    match login {
        Login::GitHub { access_token } => github_account(http, access_token, &apps.github).await,
        Login::GitHubWeb { access_token } => {
            github_account(http, access_token, &apps.github_web()?.app).await
        }
        Login::Google { access_token } => google_account(http, access_token, apps.google()?).await,
    }
}

/// Whether `token` can be an access token or a device code: not empty, with
/// no whitespace or control character.
fn is_token(token: &str) -> bool {
    !token.is_empty() && !token.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// `pairs` as `application/x-www-form-urlencoded`.
#[must_use]
pub fn form(pairs: &[(&str, &str)]) -> String {
    let encode = |text: &str| {
        let mut encoded = String::with_capacity(text.len());
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                encoded.push(char::from(byte));
            } else {
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
        encoded
    };
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Posts `body`, a form, to Google's `url`, asking for JSON.
async fn google_post(http: &impl Http, url: &str, body: &str) -> Result<HttpResponse, Error> {
    http.send(HttpRequest {
        method: "POST",
        url,
        headers: &[
            ("Accept", "application/json"),
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("User-Agent", USER_AGENT),
        ],
        body: Some(body),
    })
    .await
    .map_err(|_| Error::Provider("Google could not be reached".to_owned()))
}

/// The start of a Google device flow, as `POST /google/device` answers it:
/// Google's own answer, the device code included, which is what the client
/// polls with. The device code is good for nothing without the client
/// secret, which only the issuer has.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct GoogleDevice {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in: u64,
    #[serde(default = "five")]
    pub interval: u64,
}

fn five() -> u64 {
    5
}

/// Starts a device flow of inka's Google client, asking for
/// [`GOOGLE_SCOPE`].
///
/// # Errors
///
/// Returns [`Error::Provider`] when Google cannot be asked, does not start
/// it, or answers what cannot be read.
pub async fn google_device(http: &impl Http, app: &GoogleApp) -> Result<GoogleDevice, Error> {
    let body = form(&[("client_id", &app.client_id), ("scope", GOOGLE_SCOPE)]);
    let response = google_post(http, GOOGLE_DEVICE_URL, &body).await?;
    if response.status != 200 {
        return Err(Error::Provider(format!(
            "Google did not start a login: the status {}",
            response.status
        )));
    }
    serde_json::from_str(&response.body).map_err(|_| {
        Error::Provider("Google answered the start of a login the issuer cannot read".to_owned())
    })
}

/// The answer to `POST /google/token` once the login is done: the access
/// token alone. Google's ID token and refresh token are not passed on, and
/// not kept.
#[derive(Clone, Serialize)]
pub struct GoogleToken {
    pub access_token: String,
}

/// The token is left out.
impl std::fmt::Debug for GoogleToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GoogleToken { .. }")
    }
}

/// Asks Google, with the client secret, whether the device flow of
/// `device_code` is done.
///
/// # Errors
///
/// Returns, as Google says: [`Error::LoginPending`] while the user has not
/// entered the code, [`Error::SlowDown`] when the client asks too often,
/// [`Error::LoginDenied`] when the user refused, and
/// [`Error::LoginCodeExpired`] when the code expired or is not Google's;
/// [`Error::Provider`] for any other answer, or none.
pub async fn google_token(
    http: &impl Http,
    app: &GoogleApp,
    device_code: &str,
) -> Result<GoogleToken, Error> {
    #[derive(Deserialize)]
    struct Answer {
        access_token: Option<String>,
        error: Option<String>,
    }
    if !is_token(device_code) {
        return Err(Error::BadRequest(
            "`device_code` is not a device code".to_owned(),
        ));
    }
    let body = form(&[
        ("client_id", &app.client_id),
        ("client_secret", &app.client_secret),
        ("device_code", device_code),
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
    ]);
    let response = google_post(http, GOOGLE_TOKEN_URL, &body).await?;
    let answer: Answer = serde_json::from_str(&response.body).map_err(|_| {
        Error::Provider(format!(
            "Google answered a login with the status {} and what the issuer cannot read",
            response.status
        ))
    })?;
    if response.status == 200
        && let Some(access_token) = answer.access_token.filter(|token| is_token(token))
    {
        return Ok(GoogleToken { access_token });
    }
    match answer.error.as_deref() {
        Some("authorization_pending") => Err(Error::LoginPending),
        Some("slow_down") => Err(Error::SlowDown),
        Some("access_denied") => Err(Error::LoginDenied),
        // A device code Google does not know is, for the client, as one
        // that expired.
        Some("expired_token" | "invalid_grant") => Err(Error::LoginCodeExpired),
        _ => Err(Error::Provider(format!(
            "Google answered a login with the status {}",
            response.status
        ))),
    }
}

/// The fields of Google's `tokeninfo` the issuer reads; the others are
/// passed over.
#[derive(Deserialize)]
struct TokenInfo {
    aud: Option<String>,
    azp: Option<String>,
    sub: Option<String>,
    email: Option<String>,
    /// `"true"` in `tokeninfo`; a JSON `true` is taken too.
    email_verified: Option<serde_json::Value>,
}

/// The Google account of `token`, a token of `app`.
async fn google_account(http: &impl Http, token: &str, app: &GoogleApp) -> Result<Account, Error> {
    if !is_token(token) {
        return Err(Error::BadRequest(
            "`login.access_token` is not an access token".to_owned(),
        ));
    }
    // In the body, not the URL, so that the token is in no URL.
    let body = form(&[("access_token", token)]);
    let response = google_post(http, GOOGLE_TOKENINFO_URL, &body).await?;
    match response.status {
        200 => {}
        // Google answers 400 for a token that is not valid or has expired.
        400 | 401 => return Err(Error::LoginRefused),
        status => {
            return Err(Error::Provider(format!(
                "Google answered the token check with the status {status}"
            )));
        }
    }
    let info: TokenInfo = serde_json::from_str(&response.body).map_err(|_| {
        Error::Provider("Google answered a token check the issuer cannot read".to_owned())
    })?;
    // The token must be one given to inka's client, not to another app the
    // user signed in to.
    let ours = |id: Option<&str>| id == Some(app.client_id.as_str());
    if !ours(info.aud.as_deref()) || info.azp.is_some() && !ours(info.azp.as_deref()) {
        return Err(Error::LoginRefused);
    }
    let id = info
        .sub
        .filter(|sub| (1..=255).contains(&sub.len()) && sub.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| {
            Error::Provider("Google answered an account id the issuer cannot read".to_owned())
        })?;
    let verified = match &info.email_verified {
        Some(serde_json::Value::Bool(verified)) => *verified,
        Some(serde_json::Value::String(text)) => text == "true",
        _ => false,
    };
    let Some(email) = info.email.filter(|_| verified) else {
        return Err(Error::EmailNotVerified);
    };
    Ok(Account {
        provider: Provider::Google,
        id,
        name: email,
        profile_name: None,
    })
}

/// The tokens of a user of the review app, as GitHub gives them for the code
/// of a redirect or for a refresh token, and as the issuer passes them on.
/// The issuer keeps none of them.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct WebTokens {
    pub access_token: String,
    /// Seconds until the access token expires.
    pub expires_in: u64,
    pub refresh_token: String,
    /// Seconds until the refresh token expires.
    pub refresh_token_expires_in: u64,
}

/// The tokens are left out.
impl std::fmt::Debug for WebTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebTokens")
            .field("expires_in", &self.expires_in)
            .field("refresh_token_expires_in", &self.refresh_token_expires_in)
            .finish_non_exhaustive()
    }
}

/// Whether `verifier` can be a PKCE code verifier: 43 to 128 characters of
/// letters, digits, `-`, `.`, `_` and `~` (RFC 7636).
fn is_code_verifier(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
}

/// Exchanges the code GitHub redirected the application opened directly
/// with, and the PKCE code verifier the application made the login with,
/// for the tokens of the user. The redirect URL is the application's own:
/// GitHub refuses a code given for another.
///
/// # Errors
///
/// Returns [`Error::BadRequest`] for a code or verifier that is not one,
/// [`Error::LoginRefused`] when GitHub does not take the code, and
/// [`Error::Provider`] when GitHub cannot be asked or answers what cannot be
/// read.
pub async fn github_web_token(
    http: &impl Http,
    web: &WebApp,
    code: &str,
    code_verifier: &str,
) -> Result<WebTokens, Error> {
    if !is_token(code) {
        return Err(Error::BadRequest("`code` is not a code".to_owned()));
    }
    if !is_code_verifier(code_verifier) {
        return Err(Error::BadRequest(
            "`code_verifier` is not a PKCE code verifier".to_owned(),
        ));
    }
    let callback = web.callback();
    let body = form(&[
        ("client_id", &web.app.client_id),
        ("client_secret", &web.app.client_secret),
        ("code", code),
        ("code_verifier", code_verifier),
        ("redirect_uri", &callback),
    ]);
    github_tokens(http, &body).await
}

/// Exchanges a refresh token of the review app for new tokens of the user.
/// GitHub gives a new refresh token each time, and the old one stops
/// working.
///
/// # Errors
///
/// Returns [`Error::BadRequest`] for a refresh token that is not one,
/// [`Error::LoginRefused`] when GitHub does not take it, and
/// [`Error::Provider`] when GitHub cannot be asked or answers what cannot be
/// read.
pub async fn github_web_refresh(
    http: &impl Http,
    web: &WebApp,
    refresh_token: &str,
) -> Result<WebTokens, Error> {
    if !is_token(refresh_token) {
        return Err(Error::BadRequest(
            "`refresh_token` is not a refresh token".to_owned(),
        ));
    }
    let body = form(&[
        ("client_id", &web.app.client_id),
        ("client_secret", &web.app.client_secret),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ]);
    github_tokens(http, &body).await
}

/// Posts `body` to GitHub's token endpoint and reads the tokens it gives.
async fn github_tokens(http: &impl Http, body: &str) -> Result<WebTokens, Error> {
    #[derive(Deserialize)]
    struct Answer {
        access_token: Option<String>,
        expires_in: Option<u64>,
        refresh_token: Option<String>,
        refresh_token_expires_in: Option<u64>,
        error: Option<String>,
    }
    let response = http
        .send(HttpRequest {
            method: "POST",
            url: GITHUB_TOKEN_URL,
            headers: &[
                ("Accept", "application/json"),
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("User-Agent", USER_AGENT),
            ],
            body: Some(body),
        })
        .await
        .map_err(|_| Error::Provider("GitHub could not be reached".to_owned()))?;
    if response.status != 200 {
        return Err(Error::Provider(format!(
            "GitHub answered a login with the status {}",
            response.status
        )));
    }
    // GitHub answers an error with the status 200 and an `error` field.
    let answer: Answer = serde_json::from_str(&response.body).map_err(|_| {
        Error::Provider("GitHub answered a login the issuer cannot read".to_owned())
    })?;
    match answer.error.as_deref() {
        None => {}
        // A code or refresh token GitHub does not take: expired, used, not
        // the app's, or given for another redirect or verifier.
        Some("bad_verification_code" | "bad_refresh_token" | "redirect_uri_mismatch") => {
            return Err(Error::LoginRefused);
        }
        Some(_) => {
            return Err(Error::Provider(
                "GitHub refused the login of the review app".to_owned(),
            ));
        }
    }
    match answer {
        Answer {
            access_token: Some(access_token),
            expires_in: Some(expires_in),
            refresh_token: Some(refresh_token),
            refresh_token_expires_in: Some(refresh_token_expires_in),
            ..
        } if is_token(&access_token) && is_token(&refresh_token) => Ok(WebTokens {
            access_token,
            expires_in,
            refresh_token,
            refresh_token_expires_in,
        }),
        // An app whose user tokens do not expire gives no refresh token:
        // the review app must be set to expire them.
        _ => Err(Error::Provider(
            "GitHub gave the review app no expiring tokens".to_owned(),
        )),
    }
}

/// What the issuer reads of GitHub's answer to checking a token.
#[derive(Deserialize)]
struct TokenCheck {
    app: TokenApp,
    user: Option<TokenUser>,
}

#[derive(Deserialize)]
struct TokenApp {
    client_id: String,
}

#[derive(Deserialize)]
struct TokenUser {
    id: u64,
}

/// The fields of GitHub's user the issuer reads; the others are passed
/// over.
#[derive(Deserialize)]
struct GitHubUser {
    login: String,
    id: u64,
    name: Option<String>,
}

/// The GitHub account of `token`, a token of `app`.
async fn github_account(http: &impl Http, token: &str, app: &GitHubApp) -> Result<Account, Error> {
    if !is_token(token) {
        return Err(Error::BadRequest(
            "`login.access_token` is not an access token".to_owned(),
        ));
    }
    let unreachable = |_| Error::Provider("GitHub could not be reached".to_owned());

    // Whether the token is one of inka's app, and whose.
    let basic = format!(
        "Basic {}",
        Base64::encode_string(format!("{}:{}", app.client_id, app.client_secret).as_bytes())
    );
    let url = format!("{GITHUB_API}/applications/{}/token", app.client_id);
    let body = serde_json::json!({ "access_token": token }).to_string();
    let check = http
        .send(HttpRequest {
            method: "POST",
            url: &url,
            headers: &[
                ("Accept", "application/vnd.github+json"),
                ("Authorization", &basic),
                ("Content-Type", "application/json"),
                ("User-Agent", USER_AGENT),
                ("X-GitHub-Api-Version", GITHUB_API_VERSION),
            ],
            body: Some(&body),
        })
        .await
        .map_err(unreachable)?;
    let checked = match check.status {
        200 => serde_json::from_str::<TokenCheck>(&check.body).map_err(|_| {
            Error::Provider("GitHub answered a token check the issuer cannot read".to_owned())
        })?,
        // GitHub answers 404 for a token that is not the app's or is not
        // valid, and 422 for one it cannot read.
        404 | 422 => return Err(Error::LoginRefused),
        401 | 403 => {
            return Err(Error::Provider(
                "GitHub did not take the issuer's app credentials".to_owned(),
            ));
        }
        status => {
            return Err(Error::Provider(format!(
                "GitHub answered the token check with the status {status}"
            )));
        }
    };
    if checked.app.client_id != app.client_id {
        return Err(Error::LoginRefused);
    }
    let Some(TokenUser { id: checked_id }) = checked.user else {
        return Err(Error::LoginRefused);
    };

    // The account's login and profile name.
    let authorization = format!("Bearer {token}");
    let url = format!("{GITHUB_API}/user");
    let response = http
        .send(HttpRequest {
            method: "GET",
            url: &url,
            headers: &[
                ("Accept", "application/vnd.github+json"),
                ("Authorization", &authorization),
                ("User-Agent", USER_AGENT),
                ("X-GitHub-Api-Version", GITHUB_API_VERSION),
            ],
            body: None,
        })
        .await
        .map_err(unreachable)?;
    match response.status {
        200 => {}
        401 => return Err(Error::LoginRefused),
        status => {
            return Err(Error::Provider(format!(
                "GitHub answered with the status {status}"
            )));
        }
    }
    let user: GitHubUser = serde_json::from_str(&response.body)
        .map_err(|_| Error::Provider("GitHub answered a user the issuer cannot read".to_owned()))?;
    if user.id != checked_id {
        return Err(Error::Provider(
            "GitHub answered two accounts for one token".to_owned(),
        ));
    }
    Ok(Account {
        provider: Provider::GitHub,
        id: user.id.to_string(),
        name: user.login,
        profile_name: user.name,
    })
}

#[cfg(test)]
mod tests {
    use super::{GitHubApp, GitHubAppError, GoogleApp, GoogleAppError, form};

    #[test]
    fn the_app_settings_are_checked_and_the_secret_is_not_shown() {
        let app = GitHubApp::new(" Ov23liAbc.1 ", "hush-hush").expect("an app");
        assert_eq!(app.client_id(), "Ov23liAbc.1");
        assert!(!format!("{app:?}").contains("hush"));
        assert_eq!(
            GitHubApp::new("a/b", "s").map(|_| ()),
            Err(GitHubAppError::ClientId)
        );
        assert_eq!(
            GitHubApp::new("", "s").map(|_| ()),
            Err(GitHubAppError::ClientId)
        );
        assert_eq!(
            GitHubApp::new("abc", " ").map(|_| ()),
            Err(GitHubAppError::ClientSecret)
        );
    }

    #[test]
    fn the_google_client_is_checked_and_its_secret_is_not_shown() {
        let app = GoogleApp::new(" 123-abc_d.apps.googleusercontent.com ", "GOCSPX-hush")
            .expect("a client");
        assert_eq!(app.client_id(), "123-abc_d.apps.googleusercontent.com");
        assert!(!format!("{app:?}").contains("hush"));
        assert_eq!(
            GoogleApp::new("a/b", "s").map(|_| ()),
            Err(GoogleAppError::ClientId)
        );
        assert_eq!(
            GoogleApp::new("", "s").map(|_| ()),
            Err(GoogleAppError::ClientId)
        );
        assert_eq!(
            GoogleApp::new("abc", "").map(|_| ()),
            Err(GoogleAppError::ClientSecret)
        );
    }

    #[test]
    fn a_form_escapes_what_is_not_unreserved() {
        assert_eq!(
            form(&[("a", "x y/z"), ("b~", "4/0Ab-c.d_e~")]),
            "a=x%20y%2Fz&b~=4%2F0Ab-c.d_e~"
        );
    }
}
