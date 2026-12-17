//! The issuer end to end, apart from Cloudflare: a certificate asked for
//! with a challenge, signed by a device key, for a login GitHub confirms —
//! GitHub played by a stand-in, the store on SQLite with the tables and the
//! SQL of D1.

mod support;

use inka_issuer::log::{GENESIS, chained};
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, BACKDATE_SECONDS, Context, Error, GitHubApp, Issuer, IssuerKey, IssuerKeys,
    Limited, LogRow, MAX_BODY_BYTES, REQUEST_NAMESPACE, Route, Secrets, Slot, VALIDITY_SECONDS,
    Whole, certificate,
};
use serde_json::{Value, json};
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{Certificate, HashAlg, PrivateKey};
use support::{
    CLIENT_ID, CLIENT_SECRET, Endless, MockGitHub, MockLimiter, SqliteStore, block_on, token_check,
};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;

const TOKEN: &str = "gho_TestTokenThatMustNotBeStored0001";
const LOGIN: &str = "octo-reviewer";
const ACCOUNT: u64 = 98_765_432;
const PROFILE_NAME: &str = "Octo Reviewer";

fn issuer_key() -> IssuerKey {
    IssuerKey::from_seed([0x51; 32])
}

fn issuer() -> Issuer {
    Issuer::new(
        IssuerKeys::new(Slot::A, issuer_key(), None),
        AccountKey::from_bytes(&[0x52; 32]),
        GitHubApp::new(CLIENT_ID, CLIENT_SECRET).expect("the app"),
    )
}

fn device(seed: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
}

/// Answers `route` with `body` at `now`, as the Worker does.
fn call(
    store: &SqliteStore,
    github: &MockGitHub,
    route: Route,
    body: &[u8],
    now: u64,
    random: u8,
) -> Result<Value, Error> {
    call_limited(
        store,
        github,
        &MockLimiter::allowing(),
        route,
        body,
        now,
        random,
    )
}

/// As [`call`], under the rate limiter `limiter`.
fn call_limited(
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

fn challenge(store: &SqliteStore, now: u64, random: u8) -> String {
    let github = octocat();
    let answer = call(store, &github, Route::Challenge, b"", now, random).expect("a challenge");
    assert_eq!(answer["expires_at"], json!(now + 300));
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

/// The body of `POST /certificate` for `key`, signing `challenge`.
fn request(key: &PrivateKey, challenge: &str, display_name: Option<&str>) -> Vec<u8> {
    let mut body = json!({
        "public_key": key.public_key().to_openssh().expect("a line"),
        "challenge": challenge,
        "signature": sign(key, REQUEST_NAMESPACE, challenge),
        "login": {"provider": "github", "access_token": TOKEN},
    });
    if let Some(display_name) = display_name {
        body["display_name"] = json!(display_name);
    }
    serde_json::to_vec(&body).expect("a body")
}

/// Asks for a certificate for `key` as GitHub's `github` knows the token.
fn ask(
    store: &SqliteStore,
    github: &MockGitHub,
    key: &PrivateKey,
    display_name: Option<&str>,
    now: u64,
) -> Result<Certificate, Error> {
    let challenge = challenge(store, now, 1);
    let body = request(key, &challenge, display_name);
    let answer = call(store, github, Route::Certificate, &body, now, 2)?;
    let line = answer["certificate"].as_str().expect("a certificate line");
    Ok(Certificate::from_openssh(line).expect("an OpenSSH certificate"))
}

fn octocat() -> MockGitHub {
    MockGitHub::user(LOGIN, ACCOUNT, Some(PROFILE_NAME))
}

#[test]
fn a_confirmed_login_gets_a_certificate_of_the_settled_form() {
    let store = SqliteStore::new();
    let github = octocat();
    let key = device(1);

    let certificate = ask(&store, &github, &key, None, NOW).expect("a certificate");

    assert_eq!(certificate.public_key(), key.public_key().key_data());
    assert_eq!(certificate.valid_principals(), [LOGIN]);
    assert_eq!(certificate.key_id(), format!("github:{ACCOUNT}"));
    assert_eq!(
        certificate
            .extensions()
            .get(inka_issuer::DISPLAY_NAME_EXTENSION)
            .map(String::as_str),
        Some(PROFILE_NAME)
    );
    // The UTC day the login was confirmed: NOW is 2026-12-13T09:00:00Z.
    assert_eq!(
        certificate
            .extensions()
            .get(inka_issuer::LOGGED_IN_EXTENSION)
            .map(String::as_str),
        Some("2026-12-13")
    );
    assert_eq!(certificate.extensions().len(), 2);
    assert!(certificate.critical_options().is_empty());
    // Valid from 5 minutes before it was issued, until 30 days after.
    assert_eq!(certificate.valid_after(), NOW - 300);
    assert_eq!(certificate.valid_after(), NOW - BACKDATE_SECONDS);
    assert_eq!(certificate.valid_before(), NOW + 30 * 86_400);
    assert_eq!(certificate.valid_before(), NOW + VALIDITY_SECONDS);
    assert_eq!(certificate.comment(), "");
    let issuer_fingerprint = issuer_key().public_key().fingerprint(HashAlg::Sha256);
    certificate
        .validate_at(NOW, [&issuer_fingerprint])
        .expect("the certificate verifies under the issuer's key");
}

#[test]
fn github_is_asked_whether_the_token_is_one_of_inkas_app_and_then_whose_it_is() {
    let store = SqliteStore::new();
    let github = octocat();
    ask(&store, &github, &device(1), None, NOW).expect("a certificate");

    let requests = github.requests.borrow();
    let [check, user] = requests.as_slice() else {
        panic!("two requests: {requests:?}");
    };
    assert_eq!(check.method, "POST");
    assert_eq!(
        check.url,
        format!("https://api.github.com/applications/{CLIENT_ID}/token")
    );
    let basic = Base64::encode_string(format!("{CLIENT_ID}:{CLIENT_SECRET}").as_bytes());
    assert_eq!(
        check.header("Authorization"),
        Some(format!("Basic {basic}").as_str())
    );
    let body: Value = serde_json::from_str(check.body.as_deref().expect("a body")).unwrap();
    assert_eq!(body, json!({"access_token": TOKEN}));

    assert_eq!(user.method, "GET");
    assert_eq!(user.url, "https://api.github.com/user");
    assert_eq!(
        user.header("Authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(user.body, None);
    for request in [check, user] {
        assert_eq!(
            request.header("Accept"),
            Some("application/vnd.github+json")
        );
        assert!(
            request
                .header("User-Agent")
                .is_some_and(|agent| !agent.is_empty())
        );
    }
}

#[test]
fn a_token_of_another_app_gets_no_certificate() {
    for github in [
        // GitHub does not find the token among those of inka's app.
        octocat().checking(404, r#"{"message":"Not Found"}"#),
        octocat().checking(422, r#"{"message":"Validation Failed"}"#),
        // It answers for another app.
        octocat().checking(200, token_check("Ov23liAnotherApp", LOGIN, ACCOUNT)),
    ] {
        let store = SqliteStore::new();
        let error = ask(&store, &github, &device(1), None, NOW).expect_err("no certificate");
        assert_eq!(error, Error::LoginRefused);
        assert_eq!(error.status(), 401);
        assert_eq!(
            github.requests_to("/user").len(),
            0,
            "GET /user is not asked"
        );
        assert_eq!(store.table("log").len(), 0);
        assert_eq!(store.table("accounts").len(), 0);
    }
}

#[test]
fn the_display_name_is_the_one_given_or_else_the_profile_name_or_else_the_login() {
    let store = SqliteStore::new();
    let display = |certificate: Certificate| {
        certificate.extensions()[inka_issuer::DISPLAY_NAME_EXTENSION].clone()
    };

    let given = ask(&store, &octocat(), &device(1), Some("Octo"), NOW).expect("a certificate");
    assert_eq!(display(given), "Octo");
    let nameless = MockGitHub::user(LOGIN, ACCOUNT, None);
    let login = ask(&store, &nameless, &device(1), None, NOW).expect("a certificate");
    assert_eq!(display(login), LOGIN);
    let refused = ask(&store, &octocat(), &device(1), Some("a\u{7}b"), NOW);
    assert!(matches!(refused, Err(Error::BadRequest(_))), "{refused:?}");
}

#[test]
fn a_login_github_does_not_confirm_gets_no_certificate_and_leaves_no_row() {
    for (github, status) in [
        (
            octocat().answering_user(401, r#"{"message":"Bad credentials"}"#),
            401,
        ),
        (octocat().answering_user(500, ""), 502),
        (
            octocat().answering_user(403, r#"{"message":"rate limited"}"#),
            502,
        ),
        (octocat().answering_user(200, r#"{"login": "x"}"#), 502),
        // The token check and the user disagree on the account.
        (
            octocat().checking(200, token_check(CLIENT_ID, LOGIN, ACCOUNT + 1)),
            502,
        ),
        // GitHub does not take the issuer's own app credentials.
        (octocat().checking(401, ""), 502),
        (octocat().checking(500, ""), 502),
        (octocat().checking(200, "{}"), 502),
    ] {
        let store = SqliteStore::new();
        let error = ask(&store, &github, &device(1), None, NOW).expect_err("no certificate");
        assert_eq!(error.status(), status, "{error:?}");
        assert!(!error.body().contains(CLIENT_SECRET));
        assert_eq!(store.table("log").len(), 0);
        assert_eq!(store.table("accounts").len(), 0);
    }
}

#[test]
fn an_account_name_inka_refuses_as_a_reviewer_gets_no_certificate() {
    let store = SqliteStore::new();
    let github = MockGitHub::user("aux", ACCOUNT, None);
    let error = ask(&store, &github, &device(1), None, NOW).expect_err("no certificate");
    assert!(matches!(error, Error::ReviewerName(_)), "{error:?}");
    assert_eq!(store.table("log").len(), 0);
}

#[test]
fn a_bad_signature_gets_no_certificate_and_github_is_not_asked() {
    let store = SqliteStore::new();
    let github = octocat();
    let key = device(1);
    let challenge = challenge(&store, NOW, 1);

    for signature in [
        sign(&device(2), REQUEST_NAMESPACE, &challenge),
        sign(&key, "record@inka-project.org", &challenge),
        sign(&key, REQUEST_NAMESPACE, "another challenge"),
        "AAAA".to_owned(),
    ] {
        let mut body: Value = serde_json::from_slice(&request(&key, &challenge, None)).unwrap();
        body["signature"] = json!(signature);
        let error = call(
            &store,
            &github,
            Route::Certificate,
            &serde_json::to_vec(&body).unwrap(),
            NOW,
            2,
        )
        .expect_err("no certificate");
        assert!(matches!(error, Error::Signature(_)), "{error:?}");
    }
    assert_eq!(github.requests.borrow().len(), 0);
    assert_eq!(store.table("log").len(), 0);
    // A bad signature does not use up the challenge.
    let body = request(&key, &challenge, None);
    call(&store, &github, Route::Certificate, &body, NOW, 2).expect("a certificate");
}

#[test]
fn a_challenge_is_used_once_and_expires() {
    let store = SqliteStore::new();
    let github = octocat();
    let key = device(1);

    let first = challenge(&store, NOW, 1);
    let body = request(&key, &first, None);
    call(&store, &github, Route::Certificate, &body, NOW, 2).expect("a certificate");
    let again = call(&store, &github, Route::Certificate, &body, NOW, 3);
    assert_eq!(again, Err(Error::Challenge));

    let late = challenge(&store, NOW, 4);
    let body = request(&key, &late, None);
    let expired = call(&store, &github, Route::Certificate, &body, NOW + 300, 5);
    assert_eq!(expired, Err(Error::Challenge));

    let never = "ab".repeat(32);
    let body = request(&key, &never, None);
    let unknown = call(&store, &github, Route::Certificate, &body, NOW, 6);
    assert_eq!(unknown, Err(Error::Challenge));
}

#[test]
fn expired_challenges_are_deleted_when_a_challenge_is_handed_out() {
    let store = SqliteStore::new();
    let first = challenge(&store, NOW, 1);
    let second = challenge(&store, NOW + 100, 2);
    assert_eq!(store.table("challenges").len(), 2);

    // At NOW + 300 the first has expired and the second has not.
    let third = challenge(&store, NOW + 300, 3);
    let values: Vec<String> = store
        .table("challenges")
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    assert!(!values.contains(&first));
    assert!(values.contains(&second));
    assert!(values.contains(&third));

    // Nothing else is kept of a challenge: the value and its expiry.
    assert!(store.table("challenges").iter().all(|row| row.len() == 2));
}

#[test]
fn too_many_requests_from_an_address_get_429_and_change_nothing() {
    let store = SqliteStore::new();
    let github = octocat();
    let limiter = MockLimiter::allowing();
    let key = device(1);
    let challenge = challenge(&store, NOW, 1);
    let body = request(&key, &challenge, None);

    limiter.allow.set(false);
    let refused = call_limited(&store, &github, &limiter, Route::Challenge, b"", NOW, 3);
    assert_eq!(refused, Err(Error::RateLimited));
    assert_eq!(Error::RateLimited.status(), 429);
    assert_eq!(store.table("challenges").len(), 1, "no challenge is stored");
    let refused = call_limited(&store, &github, &limiter, Route::Certificate, &body, NOW, 4);
    assert_eq!(refused, Err(Error::RateLimited));
    assert_eq!(github.requests.borrow().len(), 0, "GitHub is not asked");
    assert_eq!(
        store.table("challenges").len(),
        1,
        "the challenge is not used"
    );

    // Reading the log is not limited.
    let log = Route::Log {
        after: 0,
        limit: 10,
    };
    call_limited(&store, &github, &limiter, log, b"", NOW, 5).expect("the log");
    assert_eq!(
        *limiter.asked.borrow(),
        [Limited::Challenge, Limited::Certificate]
    );

    limiter.allow.set(true);
    call_limited(&store, &github, &limiter, Route::Certificate, &body, NOW, 6)
        .expect("a certificate");
}

#[test]
fn every_certificate_is_logged_in_a_chain_that_shows_a_rewrite() {
    let store = SqliteStore::new();
    let github = octocat();
    let mut lines = Vec::new();
    for (index, seed) in [1, 2, 1].into_iter().enumerate() {
        let now = NOW + 86_400 * index as u64;
        let certificate = ask(&store, &github, &device(seed), None, now).expect("a certificate");
        lines.push(certificate::line(&certificate).expect("a line"));
    }

    let page = call(
        &store,
        &github,
        Route::Log {
            after: 0,
            limit: 100,
        },
        b"",
        NOW,
        9,
    )
    .expect("the log");
    let rows: Vec<LogRow> = serde_json::from_value(page["rows"].clone()).expect("rows");
    assert_eq!(page["next_after"], Value::Null);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].previous_hash, GENESIS);
    assert!(chained(None, &rows));
    for (row, line) in rows.iter().zip(&lines) {
        assert_eq!(row.certificate_hash.clone(), certificate::hash(line));
    }
    assert_eq!(
        rows.iter().map(|row| row.date.as_str()).collect::<Vec<_>>(),
        ["2026-12-13", "2026-12-14", "2026-12-15"]
    );
    let fingerprint = device(1).fingerprint(HashAlg::Sha256).to_string();
    assert_eq!(rows[0].key_fingerprint, fingerprint);

    // A row cannot be changed or deleted.
    let connection = store.connection.borrow();
    assert!(
        connection
            .execute("UPDATE log SET date = '2000-01-01'", [])
            .is_err()
    );
    assert!(connection.execute("DELETE FROM log", []).is_err());
}

#[test]
fn the_log_reads_by_page_by_certificate_and_by_key() {
    let store = SqliteStore::new();
    let github = octocat();
    let mut hashes = Vec::new();
    for (seed, now) in [(1, NOW), (2, NOW + 1), (1, NOW + 2)] {
        let certificate = ask(&store, &github, &device(seed), None, now).expect("a certificate");
        hashes.push(certificate::hash(&certificate::line(&certificate).unwrap()).unwrap());
    }

    let page = call(
        &store,
        &github,
        Route::Log { after: 0, limit: 2 },
        b"",
        NOW,
        9,
    )
    .unwrap();
    assert_eq!(page["rows"].as_array().map(Vec::len), Some(2));
    assert_eq!(page["next_after"], json!(2));
    let page = call(
        &store,
        &github,
        Route::Log { after: 2, limit: 2 },
        b"",
        NOW,
        9,
    )
    .unwrap();
    assert_eq!(page["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(page["next_after"], Value::Null);

    let row = call(
        &store,
        &github,
        Route::LogCertificate(hashes[1].clone()),
        b"",
        NOW,
        9,
    )
    .expect("the row");
    assert_eq!(row["seq"], json!(2));
    let missing = call(
        &store,
        &github,
        Route::LogCertificate("00".repeat(32)),
        b"",
        NOW,
        9,
    );
    assert_eq!(missing, Err(Error::NotFound));

    let fingerprint = device(1).fingerprint(HashAlg::Sha256).to_string();
    let encoded = fingerprint
        .replace('/', "%2F")
        .replace('+', "%2B")
        .replace(':', "%3A");
    let route = Route::parse("GET", &format!("/log/key/{encoded}"), "").expect("a route");
    let rows = call(&store, &github, route, b"", NOW, 9).expect("the rows");
    let seqs: Vec<_> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["seq"].clone())
        .collect();
    assert_eq!(seqs, [json!(1), json!(3)]);
}

#[test]
fn a_row_that_another_beat_to_the_end_of_the_log_is_tried_again() {
    let store = SqliteStore::new();
    store.lose_next_append.set(true);
    ask(&store, &octocat(), &device(1), None, NOW).expect("a certificate");
    assert_eq!(store.table("log").len(), 1);
}

#[test]
fn the_store_holds_the_log_and_the_transformed_account_and_nothing_else() {
    let store = SqliteStore::new();
    let github = octocat();
    let key = device(1);
    let certificate = ask(&store, &github, &key, Some("Shown Name"), NOW).expect("a certificate");
    ask(&store, &github, &key, None, NOW + 60).expect("a certificate");

    let dump = store.dump();
    let tables: Vec<&str> = dump.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(tables, ["accounts", "challenges", "log"]);

    // Both challenges were used, so none is left.
    assert_eq!(store.table("challenges").len(), 0);

    // The log: the sequence number, the kind, the certificate hash, the fingerprint,
    // the day and the previous hash.
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let line = certificate::line(&certificate).unwrap();
    let log = store.table("log");
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[0],
        [
            "1".to_owned(),
            "certificate".to_owned(),
            certificate::hash(&line).unwrap(),
            fingerprint.clone(),
            "2026-12-13".to_owned(),
            GENESIS.to_owned(),
        ]
    );

    // The accounts: the fingerprint and the transformed account, once for
    // the two certificates of the key.
    let transformed = AccountKey::from_bytes(&[0x52; 32]).transform(&format!("github:{ACCOUNT}"));
    assert_eq!(store.table("accounts"), [[fingerprint, transformed]]);

    // Nothing that points at the account or the request is anywhere.
    let account = ACCOUNT.to_string();
    for (table, rows) in &dump {
        for value in rows.iter().flatten() {
            for excluded in [
                TOKEN,
                LOGIN,
                account.as_str(),
                PROFILE_NAME,
                "Shown Name",
                "someone@example.com",
                "github",
                CLIENT_ID,
                CLIENT_SECRET,
                line.as_str(),
            ] {
                assert!(
                    !value.to_lowercase().contains(&excluded.to_lowercase()),
                    "`{excluded}` is in the table {table}: {value}"
                );
            }
        }
    }
}

#[test]
fn the_issuer_keys_are_public_with_their_slots() {
    let store = SqliteStore::new();
    let answer = call(&store, &octocat(), Route::IssuerKey, b"", NOW, 9).expect("the keys");
    assert_eq!(
        answer,
        json!({
            "current": {"slot": "a", "public_key": issuer_key().public_key_line()},
            "next": null,
            "renewable": [],
            "not_renewable": [],
        })
    );
}

/// The PEM `openssl genpkey -algorithm ed25519` writes for `seed`, made here
/// so that no key is kept in the repository.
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

fn secrets<'a>(slot: &'a str, a: Option<&'a str>, b: Option<&'a str>) -> Secrets<'a> {
    Secrets {
        issuer_key_slot: slot,
        issuer_key_a: a,
        issuer_key_b: b,
        account_hmac_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        github_client_id: CLIENT_ID,
        github_client_secret: CLIENT_SECRET,
        google_client_id: None,
        google_client_secret: None,
        github_web_client_id: None,
        github_web_client_secret: None,
        app_origin: None,
        renewable_issuer_keys: None,
        unrenewable_issuer_keys: None,
    }
}

#[test]
fn the_slot_names_the_key_that_signs_and_the_other_is_the_next() {
    let (a, b) = (pem(1), pem(2));
    let public = |seed| IssuerKey::from_seed([seed; 32]).public_key_line();

    let issuer = Issuer::from_secrets(&secrets("a", Some(&a), Some(&b))).expect("an issuer");
    let shown = serde_json::to_value(issuer.key_response()).unwrap();
    assert_eq!(
        shown["current"],
        json!({"slot": "a", "public_key": public(1)})
    );
    assert_eq!(shown["next"], json!({"slot": "b", "public_key": public(2)}));

    // Promoting the next key is naming its slot.
    let issuer = Issuer::from_secrets(&secrets("b", Some(&a), Some(&b))).expect("an issuer");
    assert_eq!(issuer.keys().current().public_key_line(), public(2));
    assert_eq!(
        issuer.keys().next().map(IssuerKey::public_key_line),
        Some(public(1))
    );

    // The next slot may be empty.
    let issuer = Issuer::from_secrets(&secrets("B", None, Some(&b))).expect("an issuer");
    assert_eq!(issuer.keys().slot(), Slot::B);
    assert!(issuer.keys().next().is_none());
}

#[test]
fn secrets_that_cannot_be_read_fail_without_saying_what_is_in_them() {
    let a = pem(1);
    for secrets in [
        secrets("c", Some(&a), None),
        secrets("b", Some(&a), None),
        secrets("a", Some("secret-key-material"), None),
        secrets("a", Some(&a), Some("secret-key-material")),
        Secrets {
            account_hmac_key: "c2VjcmV0",
            ..secrets("a", Some(&a), None)
        },
        Secrets {
            github_client_id: "PLACEHOLDER/secret",
            ..secrets("a", Some(&a), None)
        },
        Secrets {
            github_client_secret: "",
            ..secrets("a", Some(&a), None)
        },
    ] {
        let error = Issuer::from_secrets(&secrets).expect_err("refused");
        assert_eq!(error.status(), 500);
        assert!(!error.body().contains("secret"), "{}", error.body());
    }
}

#[test]
fn a_body_is_read_only_after_the_rate_limit_and_only_up_to_its_limit() {
    let store = SqliteStore::new();
    let github = octocat();
    let limiter = MockLimiter::allowing();
    let context = |limiter| Context {
        store: &store,
        http: &github,
        limiter,
        clock: &|| NOW,
        random: [1; 32],
    };

    // Over the rate limit, nothing of the body is read.
    limiter.allow.set(false);
    let mut body = Endless::new(4096);
    let refused = block_on(handle(
        Route::Certificate,
        &mut body,
        || Ok(issuer()),
        &context(&limiter),
    ));
    assert_eq!(refused, Err(Error::RateLimited));
    assert_eq!(body.read.get(), 0);

    // A body with no end is read only until it is past the limit.
    limiter.allow.set(true);
    let mut body = Endless::new(4096);
    let refused = block_on(handle(
        Route::Certificate,
        &mut body,
        || Ok(issuer()),
        &context(&limiter),
    ));
    assert_eq!(refused, Err(Error::TooLarge));
    assert_eq!(body.read.get(), MAX_BODY_BYTES / 4096 + 1);

    // A body at the limit is read whole, and then found not to be a request.
    let mut whole = Whole::new(vec![b' '; MAX_BODY_BYTES]);
    let refused = block_on(handle(
        Route::Certificate,
        &mut whole,
        || Ok(issuer()),
        &context(&limiter),
    ));
    assert!(matches!(refused, Err(Error::BadRequest(_))), "{refused:?}");

    // Other routes read no body.
    let mut body = Endless::new(4096);
    block_on(handle(
        Route::Challenge,
        &mut body,
        || Ok(issuer()),
        &context(&limiter),
    ))
    .expect("a challenge");
    assert_eq!(body.read.get(), 0);
}

/// A clock that reads `times` in turn, then the last one again, and counts
/// its readings.
struct Steps {
    times: Vec<u64>,
    read: std::cell::Cell<usize>,
}

impl Steps {
    fn new(times: &[u64]) -> Self {
        Self {
            times: times.to_vec(),
            read: std::cell::Cell::new(0),
        }
    }
}

impl inka_issuer::Clock for Steps {
    fn now(&self) -> u64 {
        let read = self.read.get();
        self.read.set(read + 1);
        self.times[read.min(self.times.len() - 1)]
    }
}

/// Asks for a certificate for `key` with `challenge`, under `clock`.
fn ask_at(
    store: &SqliteStore,
    github: &MockGitHub,
    key: &PrivateKey,
    challenge: &str,
    clock: &Steps,
) -> Result<Certificate, Error> {
    let limiter = MockLimiter::allowing();
    let context = Context {
        store,
        http: github,
        limiter: &limiter,
        clock,
        random: [2; 32],
    };
    let body = request(key, challenge, None);
    let answer = block_on(handle(
        Route::Certificate,
        &mut Whole::new(body),
        || Ok(issuer()),
        &context,
    ))?;
    let answer: Value = serde_json::from_str(&answer).expect("JSON");
    Ok(
        Certificate::from_openssh(answer["certificate"].as_str().expect("a line"))
            .expect("a certificate"),
    )
}

#[test]
fn a_challenge_is_held_to_the_time_after_the_body_came_in() {
    let store = SqliteStore::new();
    let github = octocat();
    let challenge = challenge(&store, NOW, 1);
    let expires_at = NOW + 300;

    // The clock is read when the challenge is taken, after the body: one
    // second past the expiry, though the request may have started before.
    let clock = Steps::new(&[expires_at + 1]);
    let late = ask_at(&store, &github, &device(1), &challenge, &clock);
    assert_eq!(late, Err(Error::Challenge));
    assert_eq!(clock.read.get(), 1);
    assert_eq!(github.requests.borrow().len(), 0);
}

#[test]
fn a_certificate_is_issued_and_logged_at_the_time_after_github_answered() {
    let store = SqliteStore::new();
    let github = octocat();
    // The challenge is taken at 23:59:59 UTC; GitHub answers two seconds
    // later, on the next day.
    let before_midnight = 1_797_206_399; // 2026-12-13T23:59:59Z
    let challenge = challenge(&store, before_midnight - 10, 1);
    let after_github = before_midnight + 2;
    let clock = Steps::new(&[before_midnight, after_github]);
    let certificate =
        ask_at(&store, &github, &device(1), &challenge, &clock).expect("a certificate");

    assert_eq!(
        clock.read.get(),
        2,
        "read after the body, then after GitHub"
    );
    assert_eq!(certificate.valid_after(), after_github - BACKDATE_SECONDS);
    assert_eq!(certificate.valid_before(), after_github + VALIDITY_SECONDS);
    let log = store.table("log");
    assert_eq!(log[0][4], "2026-12-14");
    // The login is of the day GitHub confirmed it on, as the log's row.
    assert_eq!(
        certificate
            .extensions()
            .get(inka_issuer::LOGGED_IN_EXTENSION)
            .map(String::as_str),
        Some("2026-12-14")
    );
}
