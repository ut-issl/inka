//! A login from the application opened directly in a browser:
//! `POST /github/web/token` and `POST /github/web/refresh`, which exchange
//! the code of a redirect and a refresh token of inka's review app through
//! the issuer, and a certificate asked for with a token of that app — GitHub
//! played by a stand-in, the store on SQLite with the tables and the SQL of
//! D1.

// The stand-in answers at once, as the trait allows, so its `async fn`
// awaits nothing.
#![allow(clippy::unused_async_trait_impl)]

mod support;

use std::cell::RefCell;

use inka_issuer::provider::{GITHUB_TOKEN_URL, HttpError};
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, Context, Error, GitHubApp, Http, HttpRequest, HttpResponse, Issuer, IssuerKey,
    IssuerKeys, Limited, REQUEST_NAMESPACE, Route, Secrets, Slot, WebApp, Whole,
};
use serde_json::{Value, json};
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{HashAlg, PrivateKey};
use support::{MockLimiter, Requested, SqliteStore, block_on, token_check};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;

/// The client id of the review app in the tests.
const WEB_CLIENT_ID: &str = "Iv23liInkaReviewTest";
/// Its client secret.
const WEB_CLIENT_SECRET: &str = "test-review-secret-never-stored";
/// The origin of the application opened directly.
const ORIGIN: &str = "https://app.inka-project.org";
/// A PKCE code verifier: 43 characters.
const VERIFIER: &str = "abcdefghijklmnopqrstuvwxyz0123456789-._~ABC";
/// A user token of the review app.
const WEB_TOKEN: &str = "ghu_reviewapp0000000000000000000000";

static RANDOM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn without_web() -> Issuer {
    Issuer::new(
        IssuerKeys::new(Slot::A, IssuerKey::from_seed([0x61; 32]), None),
        AccountKey::from_bytes(&[0x62; 32]),
        GitHubApp::new(support::CLIENT_ID, support::CLIENT_SECRET).expect("the app"),
    )
}

fn issuer() -> Issuer {
    let app = GitHubApp::new(WEB_CLIENT_ID, WEB_CLIENT_SECRET).expect("the review app");
    without_web().with_github_web(WebApp::new(app, ORIGIN).expect("the origin"))
}

/// A stand-in for GitHub: the token endpoint answers `tokens`, the check of a
/// token answers `check`, `GET /user` answers `user`, and every request is
/// kept.
struct MockGitHub {
    tokens: (u16, String),
    check: (u16, String),
    user: (u16, String),
    requests: RefCell<Vec<Requested>>,
}

impl MockGitHub {
    fn new() -> Self {
        Self {
            tokens: (200, tokens("ghu_new", "ghr_new")),
            check: (200, token_check(WEB_CLIENT_ID, "iwata", 4242)),
            user: (
                200,
                json!({"login": "iwata", "id": 4242, "name": "Iwata Taro"}).to_string(),
            ),
            requests: RefCell::new(Vec::new()),
        }
    }

    fn giving(mut self, status: u16, body: impl Into<String>) -> Self {
        self.tokens = (status, body.into());
        self
    }

    fn checking(mut self, status: u16, body: impl Into<String>) -> Self {
        self.check = (status, body.into());
        self
    }

    fn requests_to(&self, url: &str) -> Vec<Requested> {
        self.requests
            .borrow()
            .iter()
            .filter(|request| request.url == url)
            .cloned()
            .collect()
    }
}

impl Http for MockGitHub {
    async fn send(&self, request: HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        self.requests.borrow_mut().push(Requested {
            method: request.method.to_owned(),
            url: request.url.to_owned(),
            headers: request
                .headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: request.body.map(str::to_owned),
        });
        let (status, body) = match (request.method, request.url) {
            ("POST", GITHUB_TOKEN_URL) => self.tokens.clone(),
            ("POST", url) if url.ends_with("/token") => self.check.clone(),
            ("GET", url) if url.ends_with("/user") => self.user.clone(),
            _ => (404, String::new()),
        };
        Ok(HttpResponse { status, body })
    }
}

/// GitHub's answer giving the tokens `access` and `refresh`.
fn tokens(access: &str, refresh: &str) -> String {
    json!({
        "access_token": access,
        "expires_in": 28_800,
        "refresh_token": refresh,
        "refresh_token_expires_in": 15_811_200,
        "token_type": "bearer",
        "scope": "",
    })
    .to_string()
}

fn call_with(
    issuer: impl FnOnce() -> Result<Issuer, Error>,
    store: &SqliteStore,
    github: &MockGitHub,
    limiter: &MockLimiter,
    route: Route,
    body: &Value,
) -> Result<Value, Error> {
    let context = Context {
        store,
        http: github,
        limiter,
        clock: &|| NOW,
        random: [RANDOM.fetch_add(1, std::sync::atomic::Ordering::Relaxed); 32],
    };
    let body = serde_json::to_vec(body).unwrap();
    block_on(handle(route, &mut Whole::new(body), issuer, &context))
        .map(|body| serde_json::from_str(&body).expect("JSON"))
}

fn call(
    store: &SqliteStore,
    github: &MockGitHub,
    route: Route,
    body: &Value,
) -> Result<Value, Error> {
    call_with(
        || Ok(issuer()),
        store,
        github,
        &MockLimiter::allowing(),
        route,
        body,
    )
}

/// The form fields of `body`, decoded.
fn fields(body: &str) -> Vec<(String, String)> {
    let decode = |text: &str| {
        let mut bytes = Vec::new();
        let mut rest = text.as_bytes();
        while let Some((&byte, tail)) = rest.split_first() {
            if byte == b'%' && tail.len() >= 2 {
                let hex = std::str::from_utf8(&tail[..2]).unwrap();
                bytes.push(u8::from_str_radix(hex, 16).unwrap());
                rest = &tail[2..];
            } else {
                bytes.push(byte);
                rest = tail;
            }
        }
        String::from_utf8(bytes).unwrap()
    };
    body.split('&')
        .map(|pair| {
            let (name, value) = pair.split_once('=').expect("a pair");
            (decode(name), decode(value))
        })
        .collect()
}

#[test]
fn the_code_of_a_redirect_is_exchanged_and_nothing_is_kept() {
    let store = SqliteStore::new();
    let github = MockGitHub::new();
    let answer = call(
        &store,
        &github,
        Route::GitHubWebToken,
        &json!({"code": "a1b2c3", "code_verifier": VERIFIER}),
    )
    .expect("the tokens");
    assert_eq!(
        answer,
        json!({
            "access_token": "ghu_new",
            "expires_in": 28_800,
            "refresh_token": "ghr_new",
            "refresh_token_expires_in": 15_811_200,
        })
    );
    let asked = github.requests_to(GITHUB_TOKEN_URL);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].header("Accept"), Some("application/json"));
    assert_eq!(
        fields(asked[0].body.as_deref().expect("a form")),
        [
            ("client_id", WEB_CLIENT_ID),
            ("client_secret", WEB_CLIENT_SECRET),
            ("code", "a1b2c3"),
            ("code_verifier", VERIFIER),
            ("redirect_uri", "https://app.inka-project.org/auth/callback"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
    // Nothing of the login is stored: no challenge, no row, no account.
    for (table, rows) in store.dump() {
        assert!(rows.is_empty(), "{table} holds {rows:?}");
    }
}

#[test]
fn a_refresh_token_is_exchanged_for_new_tokens() {
    let store = SqliteStore::new();
    let github = MockGitHub::new().giving(200, tokens("ghu_next", "ghr_next"));
    let answer = call(
        &store,
        &github,
        Route::GitHubWebRefresh,
        &json!({"refresh_token": "ghr_old"}),
    )
    .expect("the tokens");
    assert_eq!(answer["access_token"], "ghu_next");
    assert_eq!(answer["refresh_token"], "ghr_next");
    let asked = github.requests_to(GITHUB_TOKEN_URL);
    assert_eq!(
        fields(asked[0].body.as_deref().expect("a form")),
        [
            ("client_id", WEB_CLIENT_ID),
            ("client_secret", WEB_CLIENT_SECRET),
            ("grant_type", "refresh_token"),
            ("refresh_token", "ghr_old"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
}

#[test]
fn a_code_or_refresh_token_github_does_not_take_is_refused() {
    let store = SqliteStore::new();
    for error in [
        "bad_verification_code",
        "bad_refresh_token",
        "redirect_uri_mismatch",
    ] {
        let github = MockGitHub::new().giving(200, json!({"error": error}).to_string());
        assert_eq!(
            call(
                &store,
                &github,
                Route::GitHubWebRefresh,
                &json!({"refresh_token": "ghr_old"}),
            ),
            Err(Error::LoginRefused),
            "{error}"
        );
    }
    // An error GitHub has no other word for is GitHub's, not the user's.
    let github = MockGitHub::new().giving(
        200,
        json!({"error": "incorrect_client_credentials"}).to_string(),
    );
    assert!(matches!(
        call(
            &store,
            &github,
            Route::GitHubWebToken,
            &json!({"code": "c", "code_verifier": VERIFIER})
        ),
        Err(Error::Provider(_))
    ));
    // Tokens that do not expire mean the app is set up wrong.
    let github = MockGitHub::new().giving(
        200,
        json!({"access_token": "ghu_x", "token_type": "bearer"}).to_string(),
    );
    assert!(matches!(
        call(
            &store,
            &github,
            Route::GitHubWebToken,
            &json!({"code": "c", "code_verifier": VERIFIER})
        ),
        Err(Error::Provider(_))
    ));
    let github = MockGitHub::new().giving(502, "");
    assert!(matches!(
        call(
            &store,
            &github,
            Route::GitHubWebToken,
            &json!({"code": "c", "code_verifier": VERIFIER})
        ),
        Err(Error::Provider(_))
    ));
}

#[test]
fn a_request_that_is_not_one_is_refused_before_github_is_asked() {
    let store = SqliteStore::new();
    let github = MockGitHub::new();
    for body in [
        json!({"code": "c", "code_verifier": "short"}),
        json!({"code": "c d", "code_verifier": VERIFIER}),
        json!({"code": "c"}),
        json!({"code": "c", "code_verifier": VERIFIER, "redirect_uri": "https://evil.example/"}),
    ] {
        assert!(
            matches!(
                call(&store, &github, Route::GitHubWebToken, &body),
                Err(Error::BadRequest(_))
            ),
            "{body}"
        );
    }
    assert!(matches!(
        call(
            &store,
            &github,
            Route::GitHubWebRefresh,
            &json!({"refresh_token": ""})
        ),
        Err(Error::BadRequest(_))
    ));
    assert!(github.requests.borrow().is_empty());
}

#[test]
fn without_the_review_app_a_login_from_the_browser_is_unavailable() {
    let store = SqliteStore::new();
    let github = MockGitHub::new();
    let limiter = MockLimiter::allowing();
    let unavailable = Err(Error::Unavailable("login with GitHub from the browser"));
    assert_eq!(
        call_with(
            || Ok(without_web()),
            &store,
            &github,
            &limiter,
            Route::GitHubWebToken,
            &json!({"code": "c", "code_verifier": VERIFIER}),
        ),
        unavailable
    );
    assert_eq!(
        call_with(
            || Ok(without_web()),
            &store,
            &github,
            &limiter,
            Route::GitHubWebRefresh,
            &json!({"refresh_token": "ghr"}),
        ),
        unavailable
    );
    assert!(github.requests.borrow().is_empty());
    assert_eq!(without_web().app_origin(), None);
    assert_eq!(issuer().app_origin(), Some(ORIGIN));
}

#[test]
fn the_exchanges_are_held_to_their_rate_limit_before_the_body_is_read() {
    let store = SqliteStore::new();
    let github = MockGitHub::new();
    let limiter = MockLimiter::allowing();
    limiter.allow.set(false);
    for route in [Route::GitHubWebToken, Route::GitHubWebRefresh] {
        assert_eq!(
            call_with(
                || Ok(issuer()),
                &store,
                &github,
                &limiter,
                route,
                &json!({})
            ),
            Err(Error::RateLimited)
        );
    }
    assert_eq!(
        *limiter.asked.borrow(),
        [Limited::GitHubWeb, Limited::GitHubWeb]
    );
}

fn device(seed: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
}

/// The answer to asking for a certificate for `key` with `login`.
fn certify(
    store: &SqliteStore,
    github: &MockGitHub,
    key: &PrivateKey,
    login: &Value,
) -> Result<Value, Error> {
    let challenge = call(store, github, Route::Challenge, &json!({}))?["challenge"]
        .as_str()
        .expect("a challenge")
        .to_owned();
    let sig = key
        .sign(REQUEST_NAMESPACE, HashAlg::Sha512, challenge.as_bytes())
        .expect("a signature");
    call(
        store,
        github,
        Route::Certificate,
        &json!({
            "public_key": key.public_key().to_openssh().expect("a line"),
            "challenge": challenge,
            "signature": Base64::encode_string(&sig.encode_vec().expect("a blob")),
            "login": login,
        }),
    )
}

#[test]
fn a_token_of_the_review_app_certifies_a_key_for_the_github_account() {
    let store = SqliteStore::new();
    let github = MockGitHub::new();
    let key = device(0x31);
    let answer = certify(
        &store,
        &github,
        &key,
        &json!({"provider": "github-web", "access_token": WEB_TOKEN}),
    )
    .expect("a certificate");
    let certificate = ssh_key::Certificate::from_openssh(answer["certificate"].as_str().unwrap())
        .expect("a certificate");
    // The same account, under the same key id, as a login of `inka auth`.
    assert_eq!(certificate.key_id(), "github:4242");
    assert_eq!(certificate.valid_principals(), ["iwata"]);
    // The token was checked as one of the review app.
    let checked = github.requests_to(&format!(
        "https://api.github.com/applications/{WEB_CLIENT_ID}/token"
    ));
    assert_eq!(checked.len(), 1);
}

#[test]
fn a_token_of_another_app_is_not_taken_as_one_of_the_review_app() {
    let store = SqliteStore::new();
    // GitHub says the token is the login app's, not the review app's.
    let github = MockGitHub::new().checking(200, token_check(support::CLIENT_ID, "iwata", 4242));
    assert_eq!(
        certify(
            &store,
            &github,
            &device(0x32),
            &json!({"provider": "github-web", "access_token": WEB_TOKEN}),
        ),
        Err(Error::LoginRefused)
    );
    // Without the review app, its tokens certify nothing.
    let github = MockGitHub::new();
    let limiter = MockLimiter::allowing();
    let challenge =
        call(&store, &github, Route::Challenge, &json!({})).expect("a challenge")["challenge"]
            .as_str()
            .unwrap()
            .to_owned();
    let key = device(0x33);
    let sig = key
        .sign(REQUEST_NAMESPACE, HashAlg::Sha512, challenge.as_bytes())
        .unwrap();
    assert_eq!(
        call_with(
            || Ok(without_web()),
            &store,
            &github,
            &limiter,
            Route::Certificate,
            &json!({
                "public_key": key.public_key().to_openssh().unwrap(),
                "challenge": challenge,
                "signature": Base64::encode_string(&sig.encode_vec().unwrap()),
                "login": {"provider": "github-web", "access_token": WEB_TOKEN},
            }),
        ),
        Err(Error::Unavailable("login with GitHub from the browser"))
    );
}

fn secrets<'a>(
    id: Option<&'a str>,
    secret: Option<&'a str>,
    origin: Option<&'a str>,
    key: &'a str,
) -> Secrets<'a> {
    Secrets {
        issuer_key_slot: "a",
        issuer_key_a: Some(key),
        issuer_key_b: None,
        account_hmac_key: "6262626262626262626262626262626262626262626262626262626262626262",
        github_client_id: support::CLIENT_ID,
        github_client_secret: support::CLIENT_SECRET,
        google_client_id: None,
        google_client_secret: None,
        github_web_client_id: id,
        github_web_client_secret: secret,
        app_origin: origin,
        renewable_issuer_keys: None,
        unrenewable_issuer_keys: None,
    }
}

/// The issuer key of `seed` as the Worker's secret holds it, PKCS #8 PEM,
/// made here so that no key is written in the tests.
fn pem(seed: u8) -> String {
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(&[seed; 32]);
    let label = "PRIVATE KEY";
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        Base64::encode_string(&der)
    )
}

#[test]
fn the_review_app_is_set_up_only_with_its_id_its_secret_and_an_https_origin() {
    let key = pem(0x61);
    let origin = |id, secret, origin| {
        Issuer::from_secrets(&secrets(id, secret, origin, &key))
            .expect("an issuer")
            .app_origin()
            .map(str::to_owned)
    };
    assert_eq!(
        origin(Some(WEB_CLIENT_ID), Some(WEB_CLIENT_SECRET), Some(ORIGIN)),
        Some(ORIGIN.to_owned())
    );
    assert_eq!(origin(None, Some(WEB_CLIENT_SECRET), Some(ORIGIN)), None);
    assert_eq!(origin(Some(WEB_CLIENT_ID), None, Some(ORIGIN)), None);
    assert_eq!(
        origin(Some(WEB_CLIENT_ID), Some(WEB_CLIENT_SECRET), None),
        None
    );
    for bad in [
        "http://app.inka-project.org",
        "https://app.inka-project.org/",
        "https://",
        "app.inka-project.org",
    ] {
        assert_eq!(
            origin(Some(WEB_CLIENT_ID), Some(WEB_CLIENT_SECRET), Some(bad)),
            None,
            "{bad}"
        );
    }
}
