//! A login with Google: `POST /google/device` and `POST /google/token`, the
//! device flow the issuer goes through for inka with the client secret, and
//! the certificate, the keys and the stop of a Google account — Google
//! played by a stand-in, the store on SQLite with the tables and the SQL of
//! D1.

mod support;

use inka_issuer::provider::{GOOGLE_DEVICE_URL, GOOGLE_TOKEN_URL, GOOGLE_TOKENINFO_URL};
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, Context, Error, GitHubApp, GoogleApp, Issuer, IssuerKey, IssuerKeys, Limited,
    REQUEST_NAMESPACE, Route, Secrets, Slot, Whole, certificate,
};
use serde_json::{Value, json};
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{HashAlg, PrivateKey};
use support::{
    Endless, GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET, GOOGLE_TOKEN, MockGoogle, MockLimiter,
    SqliteStore, block_on,
};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;

/// A Google account id: 21 digits, more than a `u64` holds.
const SUB: &str = "109876543210987654321";
const EMAIL: &str = "iwata.taro@example.com";

static RANDOM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn without_google() -> Issuer {
    Issuer::new(
        IssuerKeys::new(Slot::A, IssuerKey::from_seed([0x61; 32]), None),
        AccountKey::from_bytes(&[0x62; 32]),
        GitHubApp::new(support::CLIENT_ID, support::CLIENT_SECRET).expect("the app"),
    )
}

fn issuer() -> Issuer {
    without_google()
        .with_google(GoogleApp::new(GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET).expect("the client"))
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

fn device(seed: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
}

fn call_with(
    issuer: impl FnOnce() -> Result<Issuer, Error>,
    store: &SqliteStore,
    google: &MockGoogle,
    limiter: &MockLimiter,
    route: Route,
    body: &[u8],
) -> Result<Value, Error> {
    let context = Context {
        store,
        http: google,
        limiter,
        clock: &|| NOW,
        random: [RANDOM.fetch_add(1, std::sync::atomic::Ordering::Relaxed); 32],
    };
    block_on(handle(route, &mut Whole::new(body), issuer, &context))
        .map(|body| serde_json::from_str(&body).expect("JSON"))
}

fn call(
    store: &SqliteStore,
    google: &MockGoogle,
    route: Route,
    body: &Value,
) -> Result<Value, Error> {
    call_with(
        || Ok(issuer()),
        store,
        google,
        &MockLimiter::allowing(),
        route,
        &serde_json::to_vec(body).unwrap(),
    )
}

fn login() -> Value {
    json!({"provider": "google", "access_token": GOOGLE_TOKEN})
}

/// A certificate for `key`, asked for with the Google login `google`
/// confirms.
fn certify(
    store: &SqliteStore,
    google: &MockGoogle,
    key: &PrivateKey,
) -> Result<ssh_key::Certificate, Error> {
    let challenge = call(store, google, Route::Challenge, &json!({}))?["challenge"]
        .as_str()
        .expect("a challenge")
        .to_owned();
    let sig = key
        .sign(REQUEST_NAMESPACE, HashAlg::Sha512, challenge.as_bytes())
        .expect("a signature");
    let body = json!({
        "public_key": key.public_key().to_openssh().expect("a line"),
        "challenge": challenge,
        "signature": Base64::encode_string(&sig.encode_vec().expect("a blob")),
        "login": login(),
    });
    let answer = call(store, google, Route::Certificate, &body)?;
    Ok(
        ssh_key::Certificate::from_openssh(answer["certificate"].as_str().expect("a line"))
            .expect("a certificate"),
    )
}

/// The form fields of `body`, decoded.
fn fields(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .map(|pair| {
            let (name, value) = pair.split_once('=').expect("a pair");
            let decode = |text: &str| {
                let mut bytes = Vec::new();
                let mut rest = text.as_bytes();
                while let Some((&byte, tail)) = rest.split_first() {
                    if byte == b'%' {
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
            (decode(name), decode(value))
        })
        .collect()
}

#[test]
fn a_device_flow_starts_at_google_with_the_client_id_alone() {
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);

    let started = call(&store, &google, Route::GoogleDevice, &json!({})).expect("started");

    assert_eq!(
        started,
        json!({
            "device_code": "AH-1Ng-device-code",
            "user_code": "GQVQ-JKEC",
            "verification_url": "https://www.google.com/device",
            "expires_in": 1800,
            "interval": 5,
        })
    );
    let asked = google.requests_to(GOOGLE_DEVICE_URL);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        fields(asked[0].body.as_deref().unwrap()),
        [
            ("client_id".to_owned(), GOOGLE_CLIENT_ID.to_owned()),
            ("scope".to_owned(), "openid email".to_owned()),
        ]
    );
    // Nothing is stored for a login that has not happened.
    assert_eq!(store.table("log").len(), 0);
}

#[test]
fn polling_passes_on_what_google_says_and_the_access_token_alone() {
    let store = SqliteStore::new();
    let answer = |status: u16, error: &str| (status, json!({ "error": error }).to_string());
    let google = MockGoogle::account(SUB, EMAIL, true).polled(vec![
        answer(428, "authorization_pending"),
        answer(403, "slow_down"),
        answer(403, "access_denied"),
        answer(400, "expired_token"),
        answer(400, "invalid_grant"),
        (500, "<html>".to_owned()),
        (
            200,
            json!({
                "access_token": GOOGLE_TOKEN,
                "id_token": "eyJ.id.token",
                "refresh_token": "1//refresh-token",
                "expires_in": 3599,
            })
            .to_string(),
        ),
    ]);
    let poll = || {
        call(
            &store,
            &google,
            Route::GoogleToken,
            &json!({"device_code": "AH-1Ng-device-code"}),
        )
    };

    for (expected, code, status) in [
        (Error::LoginPending, "authorization_pending", 400),
        (Error::SlowDown, "slow_down", 400),
        (Error::LoginDenied, "access_denied", 403),
        (Error::LoginCodeExpired, "expired_token", 400),
        (Error::LoginCodeExpired, "expired_token", 400),
    ] {
        let error = poll().expect_err("not yet");
        assert_eq!(error, expected);
        assert_eq!(error.code(), code);
        assert_eq!(error.status(), status);
    }
    assert!(matches!(poll(), Err(Error::Provider(_))));
    // Only the access token is passed on: the ID token and the refresh
    // token stay at Google's answer.
    assert_eq!(
        poll().expect("a token"),
        json!({"access_token": GOOGLE_TOKEN})
    );

    // Each poll sends the client secret to Google, and nothing else does.
    let polls = google.requests_to(GOOGLE_TOKEN_URL);
    assert_eq!(polls.len(), 7);
    assert_eq!(
        fields(polls[0].body.as_deref().unwrap()),
        [
            ("client_id".to_owned(), GOOGLE_CLIENT_ID.to_owned()),
            ("client_secret".to_owned(), GOOGLE_CLIENT_SECRET.to_owned()),
            ("device_code".to_owned(), "AH-1Ng-device-code".to_owned()),
            (
                "grant_type".to_owned(),
                "urn:ietf:params:oauth:grant-type:device_code".to_owned()
            ),
        ]
    );
    assert_eq!(store.table("log").len(), 0);
}

#[test]
fn a_poll_without_a_device_code_is_refused_before_google_is_asked() {
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);
    for body in [
        json!({}),
        json!({"device_code": ""}),
        json!({"device_code": "a b"}),
    ] {
        let error = call(&store, &google, Route::GoogleToken, &body).expect_err("refused");
        assert_eq!(error.status(), 400, "{body}");
    }
    assert_eq!(google.requests.borrow().len(), 0);
}

#[test]
fn a_google_login_gets_a_certificate_for_its_address_and_account_id() {
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);
    let key = device(1);

    let certificate = certify(&store, &google, &key).expect("a certificate");

    assert_eq!(certificate.valid_principals(), [EMAIL]);
    assert_eq!(certificate.key_id(), format!("google:{SUB}"));
    // With no display name given, the address is shown: the scopes asked
    // for give no profile name.
    assert_eq!(
        certificate
            .extensions()
            .get(inka_issuer::DISPLAY_NAME_EXTENSION)
            .map(String::as_str),
        Some(EMAIL)
    );
    assert_eq!(
        certificate
            .extensions()
            .get(inka_issuer::LOGGED_IN_EXTENSION)
            .map(String::as_str),
        Some("2026-12-13")
    );

    // The token was checked with tokeninfo, in the body and not the URL.
    let checks = google.requests_to(GOOGLE_TOKENINFO_URL);
    assert_eq!(checks.len(), 1);
    assert_eq!(
        fields(checks[0].body.as_deref().unwrap()),
        [("access_token".to_owned(), GOOGLE_TOKEN.to_owned())]
    );

    // The log has the certificate, and the account is kept transformed.
    let line = certificate::line(&certificate).unwrap();
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let log = store.table("log");
    assert_eq!(log.len(), 1);
    assert_eq!(log[0][2], certificate::hash(&line).unwrap());
    let transformed = AccountKey::from_bytes(&[0x62; 32]).transform(&format!("google:{SUB}"));
    assert_eq!(store.table("accounts"), [[fingerprint, transformed]]);
    for (_, rows) in store.dump() {
        for value in rows.iter().flatten() {
            for excluded in [EMAIL, SUB, GOOGLE_TOKEN, GOOGLE_CLIENT_SECRET, "google"] {
                assert!(!value.contains(excluded), "{value} holds {excluded}");
            }
        }
    }
}

#[test]
fn a_certificate_verifies_in_inka_as_a_google_reviewer() {
    use inka_core::identity::{Issuers, Provider};
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);
    let key = device(2);
    let certificate = certify(&store, &google, &key).expect("a certificate");

    let issuers = Issuers::new(vec![issuer().keys().current().public_key().clone()]);
    let device = inka_core::identity::Device::new(key, certificate, &issuers, NOW)
        .expect("inka signs with it");
    assert_eq!(device.signer().reviewer(), EMAIL);
    assert_eq!(device.signer().provider(), Provider::Google);
    assert_eq!(device.signer().account(), SUB);
}

#[test]
fn a_login_google_does_not_vouch_for_gets_no_certificate() {
    let info = |aud: &str, azp: Option<&str>, sub: &str, email: &str, verified: Value| {
        let mut info = json!({
            "aud": aud, "sub": sub, "email": email, "email_verified": verified,
        });
        if let Some(azp) = azp {
            info["azp"] = Value::from(azp);
        }
        (200, info.to_string())
    };
    for ((status, body), expected) in [
        (
            info(GOOGLE_CLIENT_ID, None, SUB, EMAIL, json!("false")),
            Error::EmailNotVerified,
        ),
        (
            info(GOOGLE_CLIENT_ID, None, SUB, EMAIL, json!(null)),
            Error::EmailNotVerified,
        ),
        (
            info(
                "another-app.apps.googleusercontent.com",
                None,
                SUB,
                EMAIL,
                json!("true"),
            ),
            Error::LoginRefused,
        ),
        (
            info(
                GOOGLE_CLIENT_ID,
                Some("another-app.apps.googleusercontent.com"),
                SUB,
                EMAIL,
                json!("true"),
            ),
            Error::LoginRefused,
        ),
        (
            (400, json!({"error": "invalid_token"}).to_string()),
            Error::LoginRefused,
        ),
    ] {
        let store = SqliteStore::new();
        let google = MockGoogle::account(SUB, EMAIL, true).informing(status, body);
        assert_eq!(
            certify(&store, &google, &device(3)).map(|_| ()),
            Err(expected)
        );
        assert_eq!(store.table("log").len(), 0);
    }

    // A verified address that inka cannot take as a reviewer name.
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, "iwata'taro@example.com", true);
    let error = certify(&store, &google, &device(3)).expect_err("refused");
    assert_eq!(error.code(), "reviewer_name");
    // An account id that is not digits.
    let google = MockGoogle::account("abc", EMAIL, true);
    assert!(matches!(
        certify(&store, &google, &device(3)),
        Err(Error::Provider(_))
    ));
    // A verified address given as JSON `true` is taken.
    let google = MockGoogle::account(SUB, EMAIL, true).informing(
        200,
        info(
            GOOGLE_CLIENT_ID,
            Some(GOOGLE_CLIENT_ID),
            SUB,
            EMAIL,
            json!(true),
        )
        .1,
    );
    assert!(certify(&store, &google, &device(3)).is_ok());
}

#[test]
fn the_owner_of_a_google_account_lists_and_stops_its_keys_and_no_one_else_does() {
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);
    let key = device(4);
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    certify(&store, &google, &key).expect("a certificate");

    let listed = call(&store, &google, Route::Keys, &json!({"login": login()})).expect("listed");
    assert_eq!(listed["keys"][0]["key_fingerprint"], json!(fingerprint));

    // Another Google account sees none of it, and cannot stop it.
    let other = MockGoogle::account("1", "someone@example.com", true);
    let listed = call(&store, &other, Route::Keys, &json!({"login": login()})).expect("listed");
    assert_eq!(listed["keys"], json!([]));
    let stop = json!({"login": login(), "key_fingerprint": fingerprint});
    assert_eq!(
        call(&store, &other, Route::Stop, &stop).map(|_| ()),
        Err(Error::UnknownKey)
    );

    // Its owner can, and then it is certified no more.
    call(&store, &google, Route::Stop, &stop).expect("stopped");
    assert_eq!(
        certify(&store, &google, &key).map(|_| ()),
        Err(Error::KeyStopped)
    );
}

#[test]
fn an_issuer_without_a_google_client_says_so_and_still_serves_github() {
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);
    let limiter = MockLimiter::allowing();
    let unavailable = Error::Unavailable("login with Google");
    for (route, body) in [
        (Route::GoogleDevice, json!({})),
        (
            Route::GoogleToken,
            json!({"device_code": "AH-1Ng-device-code"}),
        ),
        (Route::Keys, json!({"login": login()})),
    ] {
        let error = call_with(
            || Ok(without_google()),
            &store,
            &google,
            &limiter,
            route,
            &serde_json::to_vec(&body).unwrap(),
        )
        .expect_err("not set up");
        assert_eq!(error, unavailable);
        assert_eq!(error.status(), 503);
        assert_eq!(error.code(), "unavailable");
    }
    assert_eq!(google.requests.borrow().len(), 0);

    // The settings of the Worker: a Google client is there only when its
    // id and secret are both set and read; the rest is the same either way.
    let pem = pem(0x61);
    let secrets = |id, secret| Secrets {
        issuer_key_slot: "a",
        issuer_key_a: Some(&pem),
        issuer_key_b: None,
        account_hmac_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        github_client_id: support::CLIENT_ID,
        github_client_secret: support::CLIENT_SECRET,
        google_client_id: id,
        google_client_secret: secret,
        github_web_client_id: None,
        github_web_client_secret: None,
        app_origin: None,
        renewable_issuer_keys: None,
        unrenewable_issuer_keys: None,
    };
    let started = |secrets: Secrets<'_>| {
        let issuer = Issuer::from_secrets(&secrets).expect("an issuer");
        call_with(
            || Ok(issuer),
            &store,
            &google,
            &limiter,
            Route::GoogleDevice,
            b"",
        )
    };
    assert!(started(secrets(Some(GOOGLE_CLIENT_ID), Some(GOOGLE_CLIENT_SECRET))).is_ok());
    for (id, secret) in [
        (None, Some(GOOGLE_CLIENT_SECRET)),
        (Some(GOOGLE_CLIENT_ID), None),
        (Some("not/an/id"), Some(GOOGLE_CLIENT_SECRET)),
        (Some(GOOGLE_CLIENT_ID), Some(" ")),
    ] {
        assert_eq!(started(secrets(id, secret)), Err(unavailable.clone()));
    }
}

#[test]
fn the_google_routes_are_limited_before_anything_is_read() {
    let store = SqliteStore::new();
    let google = MockGoogle::account(SUB, EMAIL, true);
    let limiter = MockLimiter::allowing();
    limiter.allow.set(false);
    for (route, limited) in [
        (Route::GoogleDevice, Limited::GoogleDevice),
        (Route::GoogleToken, Limited::GoogleToken),
    ] {
        let mut body = Endless::new(1024);
        let context = Context {
            store: &store,
            http: &google,
            limiter: &limiter,
            clock: &|| NOW,
            random: [0; 32],
        };
        let answer = block_on(handle(route, &mut body, || Ok(issuer()), &context));
        assert_eq!(answer, Err(Error::RateLimited));
        assert_eq!(body.read.get(), 0);
        assert_eq!(limiter.asked.borrow().last(), Some(&limited));
    }
    assert_eq!(google.requests.borrow().len(), 0);

    // A poll body past the limit is refused once the limit is passed.
    limiter.allow.set(true);
    let mut body = Endless::new(1024);
    let context = Context {
        store: &store,
        http: &google,
        limiter: &limiter,
        clock: &|| NOW,
        random: [0; 32],
    };
    let answer = block_on(handle(
        Route::GoogleToken,
        &mut body,
        || Ok(issuer()),
        &context,
    ));
    assert_eq!(answer, Err(Error::TooLarge));
}
