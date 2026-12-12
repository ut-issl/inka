//! Confirming a login with the provider.
//!
//! GitHub is the one provider so far. Google (#470) comes in as another
//! variant of [`Login`] and of [`Provider`], with its own `confirm` arm: the
//! rest of the issuer sees only the [`Account`] a login confirms.

use serde::Deserialize;

use crate::Error;

/// The URL of GitHub's `GET /user`.
pub const GITHUB_USER_URL: &str = "https://api.github.com/user";

/// The `User-Agent` the issuer sends to GitHub, which GitHub requires.
pub const USER_AGENT: &str = "inka-issuer (+https://github.com/ut-issl/inka)";

/// An answer of an HTTP request: its status and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// A request that got no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpError;

/// Making an HTTP `GET` request: `fetch` in the Worker, a stand-in in the
/// tests.
// The Worker runs on one thread, so the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait Http {
    /// `GET url` with `headers`.
    async fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, HttpError>;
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

/// The login a certificate is asked for with: the provider and what proves
/// the login to it. In JSON, `{"provider": "github", "access_token": "…"}`.
#[derive(Clone, Deserialize)]
#[serde(tag = "provider", deny_unknown_fields)]
pub enum Login {
    /// A GitHub access token, as the device flow of inka's OAuth App gives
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
/// # Errors
///
/// Returns [`Error::LoginRefused`] when the provider does not take the
/// token, and [`Error::Provider`] when it cannot be asked or answers what
/// cannot be read.
pub async fn confirm(http: &impl Http, login: &Login) -> Result<Account, Error> {
    match login {
        Login::GitHub { access_token } => github_user(http, access_token).await,
    }
}

/// The fields of GitHub's user the issuer reads; the others are passed
/// over.
#[derive(Deserialize)]
struct GitHubUser {
    login: String,
    id: u64,
    name: Option<String>,
}

/// The GitHub account of `token`, from `GET /user`.
async fn github_user(http: &impl Http, token: &str) -> Result<Account, Error> {
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::BadRequest(
            "`login.access_token` is not an access token".to_owned(),
        ));
    }
    let authorization = format!("Bearer {token}");
    let headers = [
        ("Accept", "application/vnd.github+json"),
        ("Authorization", authorization.as_str()),
        ("User-Agent", USER_AGENT),
        ("X-GitHub-Api-Version", "2022-11-28"),
    ];
    let response = http
        .get(GITHUB_USER_URL, &headers)
        .await
        .map_err(|HttpError| Error::Provider("GitHub could not be reached".to_owned()))?;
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
    Ok(Account {
        provider: Provider::GitHub,
        number: user.id,
        name: user.login,
        profile_name: user.name,
    })
}
