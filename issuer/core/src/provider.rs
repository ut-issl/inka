//! Confirming a login with the provider.
//!
//! GitHub is the one provider so far. Google (#470) comes in as another
//! variant of [`Login`] and of [`Provider`], with its own `confirm` arm: the
//! rest of the issuer sees only the [`Account`] a login confirms.

use serde::Deserialize;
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

/// A provider of accounts that the issuer confirms a login with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    GitHub,
}

impl Provider {
    /// The provider's spelling in a certificate's key id.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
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

/// The login a certificate is asked for with: the provider and what proves
/// the login to it. In JSON, `{"provider": "github", "access_token": "…"}`.
#[derive(Clone, Deserialize)]
#[serde(tag = "provider", deny_unknown_fields)]
pub enum Login {
    /// A GitHub access token, as the device flow of inka's login app gives
    /// it.
    #[serde(rename = "github")]
    GitHub { access_token: String },
}

/// The token is left out.
impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Login::GitHub { .. } => f.write_str("Login::GitHub { .. }"),
        }
    }
}

/// An account whose login the provider confirmed. It lives only while the
/// request is answered: none of it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub provider: Provider,
    /// The account's unchanging number at the provider.
    pub number: u64,
    /// The account's name: the GitHub login. It is the reviewer name.
    pub name: String,
    /// The profile name, when the account has one.
    pub profile_name: Option<String>,
}

impl Account {
    /// The certificate's key id, `<provider>:<account number>`.
    #[must_use]
    pub fn key_id(&self) -> String {
        format!("{}:{}", self.provider.name(), self.number)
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
/// # Errors
///
/// Returns [`Error::LoginRefused`] when the provider does not take the
/// token as one of inka's app, and [`Error::Provider`] when it cannot be
/// asked or answers what cannot be read.
pub async fn confirm(http: &impl Http, login: &Login, app: &GitHubApp) -> Result<Account, Error> {
    match login {
        Login::GitHub { access_token } => github_account(http, access_token, app).await,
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
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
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
        number: user.id,
        name: user.login,
        profile_name: user.name,
    })
}

#[cfg(test)]
mod tests {
    use super::{GitHubApp, GitHubAppError};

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
}
