//! `POST /renew`: a certificate the issuer issued, renewed with a signature
//! by its key alone, while the login it was issued after is less than 90
//! days old — GitHub played by a stand-in that must not be asked, the store
//! on SQLite with the tables and the SQL of D1.

mod support;

use inka_issuer::Store;
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, BACKDATE_SECONDS, Context, DISPLAY_NAME_EXTENSION, Error, GitHubApp, Holder,
    Issuer, IssuerKey, IssuerKeys, LOGGED_IN_EXTENSION, Limited, LogRow, RENEWAL_NAMESPACE,
    REQUEST_NAMESPACE, RenewalKeys, Route, Secrets, Slot, VALIDITY_SECONDS, Whole, certificate,
};
use serde_json::{Value, json};
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{Certificate, HashAlg, PrivateKey};
use support::{CLIENT_ID, CLIENT_SECRET, MockGitHub, MockLimiter, SqliteStore, block_on};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;
/// 2026-12-13T00:00:00Z, the start of the UTC day of [`NOW`].
const TODAY: u64 = 1_797_120_000;
const DAY: u64 = 86_400;

const LOGIN: &str = "octo-reviewer";
const ACCOUNT: u64 = 98_765_432;
const PROFILE_NAME: &str = "Octo Reviewer";

fn current_key() -> IssuerKey {
    IssuerKey::from_seed([0x71; 32])
}

fn next_key() -> IssuerKey {
    IssuerKey::from_seed([0x72; 32])
}

fn issuer() -> Issuer {
    Issuer::new(
        IssuerKeys::new(Slot::A, current_key(), Some(next_key())),
        AccountKey::from_bytes(&[0x73; 32]),
        GitHubApp::new(CLIENT_ID, CLIENT_SECRET).expect("the app"),
    )
}

fn device(seed: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
}

/// GitHub, which a renewal must not ask: every request it gets is kept.
fn github() -> MockGitHub {
    MockGitHub::user(LOGIN, ACCOUNT, Some(PROFILE_NAME))
}

fn call(
    store: &SqliteStore,
    github: &MockGitHub,
    limiter: &MockLimiter,
    route: Route,
    body: &[u8],
    now: u64,
    random: u8,
) -> Result<Value, Error> {
    let context = Context {
        store,
        http: github,
        limiter,
        clock: &move || now,
        random: [random; 32],
    };
    block_on(handle(
        route,
        &mut Whole::new(body),
        || Ok(issuer()),
        &context,
    ))
    .map(|body| serde_json::from_str(&body).expect("JSON"))
}

/// A new challenge at `now`. Its random bytes are drawn from a counter, so
/// that a challenge a refused request left unused is not handed out again.
fn challenge(store: &SqliteStore, now: u64) -> String {
    static DRAWN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    let random = DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let answer = call(
        store,
        &github(),
        &MockLimiter::allowing(),
        Route::Challenge,
        b"",
        now,
        random,
    )
    .expect("a challenge");
    answer["challenge"]
        .as_str()
        .expect("a challenge")
        .to_owned()
}

fn sign(key: &PrivateKey, namespace: &str, message: &str) -> String {
    let sig = key
        .sign(namespace, HashAlg::Sha512, message.as_bytes())
        .expect("a signature");
    Base64::encode_string(&sig.encode_vec().expect("a blob"))
}

fn line(certificate: &Certificate) -> String {
    certificate::line(certificate).expect("a line")
}

/// The certificate the issuer gives `key` after a login at `now`.
fn issue(store: &SqliteStore, key: &PrivateKey, now: u64) -> Certificate {
    let challenge = challenge(store, now);
    let body = json!({
        "public_key": key.public_key().to_openssh().expect("a line"),
        "challenge": challenge,
        "signature": sign(key, REQUEST_NAMESPACE, &challenge),
        "login": {"provider": "github", "access_token": "gho_test"},
    });
    let answer = call(
        store,
        &github(),
        &MockLimiter::allowing(),
        Route::Certificate,
        &serde_json::to_vec(&body).expect("a body"),
        now,
        2,
    )
    .expect("a certificate");
    Certificate::from_openssh(answer["certificate"].as_str().expect("a line"))
        .expect("a certificate")
}

/// The body of `POST /renew` of `certificate`, signed by `key` under
/// `namespace` over `challenge`.
fn body(certificate: &str, key: &PrivateKey, namespace: &str, challenge: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "certificate": certificate,
        "challenge": challenge,
        "signature": sign(key, namespace, challenge),
    }))
    .expect("a body")
}

/// Asks at `now` to renew `certificate` with the key `key`, as GitHub
/// `github` stands by.
fn renew_with(
    store: &SqliteStore,
    github: &MockGitHub,
    certificate: &Certificate,
    key: &PrivateKey,
    now: u64,
) -> Result<Certificate, Error> {
    let challenge = challenge(store, now);
    let body = body(&line(certificate), key, RENEWAL_NAMESPACE, &challenge);
    let answer = call(
        store,
        github,
        &MockLimiter::allowing(),
        Route::Renewal,
        &body,
        now,
        4,
    )?;
    Ok(
        Certificate::from_openssh(answer["certificate"].as_str().expect("a line"))
            .expect("a certificate"),
    )
}

fn renew(
    store: &SqliteStore,
    certificate: &Certificate,
    key: &PrivateKey,
    now: u64,
) -> Result<Certificate, Error> {
    let github = github();
    let renewed = renew_with(store, &github, certificate, key, now);
    assert_eq!(github.requests.borrow().len(), 0, "GitHub is not asked");
    renewed
}

fn extension<'a>(certificate: &'a Certificate, name: &str) -> Option<&'a str> {
    certificate.extensions().get(name).map(String::as_str)
}

/// A certificate of `key` signed with `issuer` as the issuer would sign it,
/// for a login on `logged_in`, issued at `now`, and logged in `store` when
/// `log` is set.
fn made(
    store: &SqliteStore,
    issuer: &IssuerKey,
    key: &PrivateKey,
    logged_in: Option<&str>,
    now: u64,
    log: bool,
) -> Certificate {
    let device = key.public_key();
    let certificate = if let Some(logged_in) = logged_in {
        issuer
            .issue(
                device,
                &Holder {
                    key_id: &format!("github:{ACCOUNT}"),
                    reviewer: LOGIN,
                    display_name: PROFILE_NAME,
                    logged_in,
                },
                now,
                [5; 32],
            )
            .expect("a certificate")
    } else {
        // As the issuer issued them before the day of the login was written.
        let mut builder = ssh_key::certificate::Builder::new(
            [5; 32],
            device.key_data().clone(),
            now - BACKDATE_SECONDS,
            now + VALIDITY_SECONDS,
        )
        .expect("a builder");
        builder
            .cert_type(ssh_key::certificate::CertType::User)
            .and_then(|builder| builder.key_id(format!("github:{ACCOUNT}")))
            .and_then(|builder| builder.valid_principal(LOGIN))
            .and_then(|builder| builder.extension(DISPLAY_NAME_EXTENSION, PROFILE_NAME))
            .expect("the fields");
        let private = PrivateKey::from(Ed25519Keypair::from_seed(&[0x71; 32]));
        assert_eq!(private.public_key(), current_key().public_key());
        builder.sign(&private).expect("a certificate")
    };
    if log {
        let hash = certificate::hash(&line(&certificate)).expect("a hash");
        let last = block_on(inka_issuer::Store::last_row(store)).expect("the log");
        let row = inka_issuer::LogRow::next(
            last.as_ref(),
            hash,
            key.fingerprint(HashAlg::Sha256).to_string(),
            now,
        );
        assert!(block_on(inka_issuer::Store::append(store, &row, "account")).expect("a row"));
    }
    certificate
}

#[test]
fn a_certificate_is_renewed_with_what_it_states_and_a_new_validity() {
    let store = SqliteStore::new();
    let key = device(1);
    let old = issue(&store, &key, NOW);
    let later = NOW + 25 * DAY;

    let renewed = renew(&store, &old, &key, later).expect("a renewal");

    assert_eq!(renewed.public_key(), key.public_key().key_data());
    assert_eq!(renewed.valid_principals(), [LOGIN]);
    assert_eq!(renewed.key_id(), format!("github:{ACCOUNT}"));
    assert_eq!(
        extension(&renewed, DISPLAY_NAME_EXTENSION),
        Some(PROFILE_NAME)
    );
    assert_eq!(extension(&renewed, LOGGED_IN_EXTENSION), Some("2026-12-13"));
    assert_eq!(renewed.extensions().len(), 2);
    assert!(renewed.critical_options().is_empty());
    assert_eq!(renewed.valid_after(), later - BACKDATE_SECONDS);
    assert_eq!(renewed.valid_before(), later + VALIDITY_SECONDS);
    assert_ne!(line(&renewed), line(&old));
    let issuer = current_key().public_key().fingerprint(HashAlg::Sha256);
    renewed
        .validate_at(later, [&issuer])
        .expect("the renewal verifies under the current key");

    // Logged as an issue is, on its own day; the account was stored at
    // the issue, and nothing new is stored; the challenge is used.
    let log = store.table("log");
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[1][2],
        certificate::hash(&line(&renewed)).expect("a hash")
    );
    assert_eq!(log[1][3], key.fingerprint(HashAlg::Sha256).to_string());
    assert_eq!(log[1][4], "2027-01-07");
    assert_eq!(store.table("accounts").len(), 1);
    assert_eq!(store.table("challenges").len(), 0);
}

#[test]
fn renewals_carry_the_login_and_stop_90_days_after_its_day() {
    let store = SqliteStore::new();
    let key = device(1);
    let mut certificate = issue(&store, &key, NOW);
    for days in [29, 58, 87] {
        certificate = renew(&store, &certificate, &key, NOW + days * DAY).expect("a renewal");
        assert_eq!(
            extension(&certificate, LOGGED_IN_EXTENSION),
            Some("2026-12-13")
        );
    }
    // The last second of the 90th UTC day from the day of the login, and
    // the first after it.
    let limit = TODAY + 90 * DAY;
    renew(&store, &certificate, &key, limit - 1).expect("a renewal on the last day");
    assert_eq!(
        renew(&store, &certificate, &key, limit).map(|_| ()),
        Err(Error::LoginExpired)
    );
}

#[test]
fn a_certificate_that_does_not_say_when_the_login_was_is_not_renewed() {
    let store = SqliteStore::new();
    let key = device(1);
    for logged_in in [None, Some("13 December 2026"), Some("2026-02-30")] {
        let certificate = made(&store, &current_key(), &key, logged_in, NOW, true);
        let refused = renew(&store, &certificate, &key, NOW + DAY);
        assert_eq!(
            refused.map(|_| ()),
            Err(Error::LoginExpired),
            "{logged_in:?}"
        );
    }
    // The error says to log in again.
    assert!(Error::LoginExpired.body().contains("log in again"));
    assert_eq!(Error::LoginExpired.status(), 403);
    assert_eq!(Error::LoginExpired.code(), "login_expired");
}

#[test]
fn an_expired_certificate_is_not_renewed() {
    let store = SqliteStore::new();
    let key = device(1);
    let certificate = issue(&store, &key, NOW);
    let expiry = certificate.valid_before();
    renew(&store, &certificate, &key, expiry - 1).expect("a renewal in its last second");
    match renew(&store, &certificate, &key, expiry) {
        Err(Error::Certificate(message)) => assert!(message.contains("expired"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_certificate_under_a_key_not_renewed_for_is_not_renewed() {
    let store = SqliteStore::new();
    let key = device(1);
    for issuer in [next_key(), IssuerKey::from_seed([0x74; 32])] {
        let today = log_day(NOW);
        let certificate = made(&store, &issuer, &key, Some(&today), NOW, true);
        match renew(&store, &certificate, &key, NOW + DAY) {
            Err(Error::Certificate(message)) => {
                assert!(message.contains("current key"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
}

/// Renews `certificate` at `now` with the issuer `issuer`, as the Worker
/// answers `POST /renew`.
fn renew_under(
    store: &SqliteStore,
    issuer: &Issuer,
    certificate: &Certificate,
    key: &PrivateKey,
    now: u64,
) -> Result<Certificate, Error> {
    let challenge = challenge(store, now);
    let body = body(&line(certificate), key, RENEWAL_NAMESPACE, &challenge);
    let github = github();
    let limiter = MockLimiter::allowing();
    let context = Context {
        store,
        http: &github,
        limiter: &limiter,
        clock: &move || now,
        random: [4; 32],
    };
    let answer = block_on(handle(
        Route::Renewal,
        &mut Whole::new(body),
        || Ok(issuer.clone()),
        &context,
    ))?;
    let answer: Value = serde_json::from_str(&answer).expect("JSON");
    Ok(
        Certificate::from_openssh(answer["certificate"].as_str().expect("a line"))
            .expect("a certificate"),
    )
}

/// The issuer after `promote` made the next key current: the key it
/// replaced is listed as renewable, as the workflow lists it.
fn promoted(not_renewable: &[&IssuerKey]) -> Issuer {
    Issuer::new(
        IssuerKeys::new(Slot::B, next_key(), Some(current_key())),
        AccountKey::from_bytes(&[0x73; 32]),
        GitHubApp::new(CLIENT_ID, CLIENT_SECRET).expect("the app"),
    )
    .with_renewal_keys(RenewalKeys::new(
        &[current_key().public_key().clone()],
        &not_renewable
            .iter()
            .map(|key| key.public_key().clone())
            .collect::<Vec<_>>(),
    ))
}

#[test]
fn after_a_planned_switch_a_certificate_of_the_replaced_key_is_renewed_under_the_new_one() {
    // Arrange: issued under the key then current, which `promote` replaced.
    let store = SqliteStore::new();
    let key = device(1);
    let old = issue(&store, &key, NOW);

    // Act
    let renewed =
        renew_under(&store, &promoted(&[]), &old, &key, NOW + 20 * DAY).expect("a renewal");

    // Assert: signed with the new current key, for the same login.
    let new = next_key().public_key().fingerprint(HashAlg::Sha256);
    renewed
        .validate_at(NOW + 20 * DAY, [&new])
        .expect("the renewal verifies under the new current key");
    assert_eq!(extension(&renewed, LOGGED_IN_EXTENSION), Some("2026-12-13"));
    assert_eq!(renewed.valid_principals(), [LOGIN]);
    // And a certificate of the new key renews as ever.
    renew_under(&store, &promoted(&[]), &renewed, &key, NOW + 40 * DAY)
        .expect("a renewal of a renewal");
}

#[test]
fn after_an_emergency_switch_no_certificate_of_the_replaced_key_is_renewed() {
    let store = SqliteStore::new();
    let key = device(1);
    let old = issue(&store, &key, NOW);

    // The replaced key is not renewable, even when it is still listed as
    // renewable, as after a `promote` and then an `emergency`.
    let refused = renew_under(&store, &promoted(&[&current_key()]), &old, &key, NOW + DAY);
    assert!(matches!(refused, Err(Error::Certificate(_))), "{refused:?}");

    // Not even as the current key: the list of keys never renewed for wins.
    let emergency =
        issuer().with_renewal_keys(RenewalKeys::new(&[], &[current_key().public_key().clone()]));
    let refused = renew_under(&store, &emergency, &old, &key, NOW + DAY);
    assert!(matches!(refused, Err(Error::Certificate(_))), "{refused:?}");
    assert_eq!(store.table("log").len(), 1, "nothing is issued");
}

#[test]
fn the_keys_renewed_for_come_from_the_secrets_and_are_public() {
    let renewable = format!(
        "# promoted on 2027-03-01\n\n{} old@issuer\n",
        current_key().public_key_line()
    );
    let not_renewable = format!("{}\n", IssuerKey::from_seed([0x74; 32]).public_key_line());
    let read = RenewalKeys::from_secrets(Some(&renewable), Some(&not_renewable)).expect("lists");
    assert_eq!(read.renewable(), [current_key().public_key().clone()]);
    assert_eq!(
        RenewalKeys::from_secrets(None, None),
        Ok(RenewalKeys::default())
    );
    let rsa = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQC0";
    assert!(RenewalKeys::from_secrets(Some(rsa), None).is_err());
    assert!(RenewalKeys::from_secrets(None, Some("not a key")).is_err());

    let pem = |seed: u8| {
        let mut der = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        der.extend_from_slice(&[seed; 32]);
        let label = "PRIVATE KEY";
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            Base64::encode_string(&der)
        )
    };
    let (a, b) = (pem(0x71), pem(0x72));
    let secrets = |renewable, unrenewable| Secrets {
        issuer_key_slot: "b",
        issuer_key_a: Some(&a),
        issuer_key_b: Some(&b),
        account_hmac_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        github_client_id: CLIENT_ID,
        github_client_secret: CLIENT_SECRET,
        google_client_id: None,
        google_client_secret: None,
        github_web_client_id: None,
        github_web_client_secret: None,
        app_origin: None,
        renewable_issuer_keys: renewable,
        unrenewable_issuer_keys: unrenewable,
    };
    let issuer =
        Issuer::from_secrets(&secrets(Some(&renewable), Some(&not_renewable))).expect("an issuer");
    let shown = serde_json::to_value(issuer.key_response()).expect("JSON");
    assert_eq!(shown["renewable"], json!([current_key().public_key_line()]));
    assert_eq!(
        shown["not_renewable"],
        json!([IssuerKey::from_seed([0x74; 32]).public_key_line()])
    );
    // A list that cannot be read fails the issuer, as any secret does.
    let error = Issuer::from_secrets(&secrets(Some("garbage"), None)).expect_err("refused");
    assert_eq!(error.status(), 500);
}

fn log_day(now: u64) -> String {
    inka_issuer::log::utc_day(now)
}

#[test]
fn a_certificate_missing_from_the_public_log_is_not_renewed() {
    let store = SqliteStore::new();
    let key = device(1);
    let today = log_day(NOW);
    let certificate = made(&store, &current_key(), &key, Some(&today), NOW, false);
    match renew(&store, &certificate, &key, NOW + DAY) {
        Err(Error::Certificate(message)) => assert!(message.contains("public log"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.table("log").len(), 0);
}

#[test]
fn a_stopped_key_is_not_renewed() {
    let store = SqliteStore::new();
    let key = device(1);
    let certificate = issue(&store, &key, NOW);
    let last = block_on(store.last_row()).expect("the log reads");
    let stop = LogRow::stop(
        last.as_ref(),
        key.fingerprint(HashAlg::Sha256).to_string(),
        NOW,
    );
    assert!(block_on(store.append_stop(&stop)).expect("the stop appends"));
    assert_eq!(
        renew(&store, &certificate, &key, NOW + DAY).map(|_| ()),
        Err(Error::KeyStopped)
    );
    assert_eq!(store.table("log").len(), 2);
}

#[test]
fn a_bad_signature_renews_nothing_and_leaves_the_challenge_unused() {
    let store = SqliteStore::new();
    let key = device(1);
    let certificate = issue(&store, &key, NOW);
    let now = NOW + DAY;
    let challenge = challenge(&store, now);
    let other_challenge = "ab".repeat(32);
    for (body, said) in [
        (
            body(
                &line(&certificate),
                &device(2),
                RENEWAL_NAMESPACE,
                &challenge,
            ),
            "another key",
        ),
        (
            body(&line(&certificate), &key, REQUEST_NAMESPACE, &challenge),
            "namespace",
        ),
        (
            {
                let mut body: Value = serde_json::from_slice(&body(
                    &line(&certificate),
                    &key,
                    RENEWAL_NAMESPACE,
                    &other_challenge,
                ))
                .expect("JSON");
                body["challenge"] = json!(challenge);
                serde_json::to_vec(&body).expect("a body")
            },
            "does not match",
        ),
    ] {
        let refused = call(
            &store,
            &github(),
            &MockLimiter::allowing(),
            Route::Renewal,
            &body,
            now,
            4,
        );
        match refused {
            Err(Error::Signature(message)) => assert!(message.contains(said), "{message}"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        store.table("challenges").len(),
        1,
        "the challenge is unused"
    );
    assert_eq!(store.table("log").len(), 1);
}

#[test]
fn a_challenge_renews_once() {
    let store = SqliteStore::new();
    let key = device(1);
    let certificate = issue(&store, &key, NOW);
    let now = NOW + DAY;
    let challenge = challenge(&store, now);
    let body = body(&line(&certificate), &key, RENEWAL_NAMESPACE, &challenge);
    let limiter = MockLimiter::allowing();
    call(&store, &github(), &limiter, Route::Renewal, &body, now, 4).expect("a renewal");
    assert_eq!(
        call(&store, &github(), &limiter, Route::Renewal, &body, now, 5),
        Err(Error::Challenge)
    );
    let unknown = body_with_challenge(&certificate, &key, &"cd".repeat(32));
    assert_eq!(
        call(
            &store,
            &github(),
            &limiter,
            Route::Renewal,
            &unknown,
            now,
            5
        ),
        Err(Error::Challenge)
    );
}

fn body_with_challenge(certificate: &Certificate, key: &PrivateKey, challenge: &str) -> Vec<u8> {
    body(&line(certificate), key, RENEWAL_NAMESPACE, challenge)
}

#[test]
fn renewals_are_rate_limited_before_the_body_is_read() {
    let store = SqliteStore::new();
    let key = device(1);
    let certificate = issue(&store, &key, NOW);
    let challenge = challenge(&store, NOW);
    let limiter = MockLimiter::allowing();
    limiter.allow.set(false);
    let body = body_with_challenge(&certificate, &key, &challenge);
    assert_eq!(
        call(&store, &github(), &limiter, Route::Renewal, &body, NOW, 4),
        Err(Error::RateLimited)
    );
    assert_eq!(*limiter.asked.borrow(), [Limited::Renewal]);
    assert_eq!(store.table("challenges").len(), 1);
    assert_eq!(store.table("log").len(), 1);
}

#[test]
fn a_body_that_is_not_a_renewal_request_is_refused_without_quoting_it() {
    let store = SqliteStore::new();
    for body in [
        &b"gho_secret"[..],
        br#"{"certificate":"c","challenge":"c","signature":"s","gho_secret":1}"#,
    ] {
        let refused = call(
            &store,
            &github(),
            &MockLimiter::allowing(),
            Route::Renewal,
            body,
            NOW,
            4,
        );
        match refused {
            Err(error @ Error::BadRequest(_)) => {
                assert!(!error.body().contains("gho_secret"), "{}", error.body());
            }
            other => panic!("{other:?}"),
        }
    }
    let unreadable = serde_json::to_vec(&json!({
        "certificate": "ssh-ed25519-cert-v01@openssh.com AAAA",
        "challenge": "ab".repeat(32),
        "signature": "s",
    }))
    .expect("a body");
    assert!(matches!(
        call(
            &store,
            &github(),
            &MockLimiter::allowing(),
            Route::Renewal,
            &unreadable,
            NOW,
            4
        ),
        Err(Error::Certificate(_))
    ));
}
