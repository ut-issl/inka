//! The issuer end to end, apart from Cloudflare: a certificate asked for
//! with a challenge, signed by a device key, for a login GitHub confirms —
//! GitHub played by a stand-in, the store on SQLite with the tables and the
//! SQL of D1.

mod support;

use inka_issuer::log::{GENESIS, chained};
use inka_issuer::provider::GITHUB_USER_URL;
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, Error, Issuer, IssuerKey, LogRow, REQUEST_NAMESPACE, Route, VALIDITY_SECONDS,
    certificate,
};
use serde_json::{Value, json};
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{Certificate, HashAlg, PrivateKey};
use support::{MockGitHub, SqliteStore, block_on};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;

const TOKEN: &str = "gho_TestTokenThatMustNotBeStored0001";
const LOGIN: &str = "octo-reviewer";
const ACCOUNT: u64 = 98_765_432;
const PROFILE_NAME: &str = "Octo Reviewer";

fn issuer() -> Issuer {
    Issuer::new(
        IssuerKey::from_seed([0x51; 32]),
        AccountKey::from_bytes(&[0x52; 32]),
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
    block_on(handle(
        route,
        body,
        || Ok(issuer()),
        store,
        github,
        now,
        [random; 32],
    ))
    .map(|body| serde_json::from_str(&body).expect("JSON"))
}

fn challenge(store: &SqliteStore, now: u64, random: u8) -> String {
    let github = MockGitHub::answering(500, "");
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
    assert_eq!(certificate.extensions().len(), 1);
    assert!(certificate.critical_options().is_empty());
    assert_eq!(certificate.valid_after(), NOW);
    assert_eq!(certificate.valid_before(), NOW + VALIDITY_SECONDS);
    assert_eq!(certificate.comment(), "");
    let issuer_fingerprint = issuer().key().public_key().fingerprint(HashAlg::Sha256);
    certificate
        .validate_at(NOW, [&issuer_fingerprint])
        .expect("the certificate verifies under the issuer's key");
}

#[test]
fn github_is_asked_with_the_token_as_its_api_wants() {
    let store = SqliteStore::new();
    let github = octocat();
    ask(&store, &github, &device(1), None, NOW).expect("a certificate");

    let requests = github.requests.borrow();
    let [(url, headers)] = requests.as_slice() else {
        panic!("one request: {requests:?}");
    };
    assert_eq!(url, GITHUB_USER_URL);
    let header = |name: &str| {
        headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(
        header("Authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(header("Accept"), Some("application/vnd.github+json"));
    assert!(header("User-Agent").is_some_and(|agent| !agent.is_empty()));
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
            MockGitHub::answering(401, r#"{"message":"Bad credentials"}"#),
            401,
        ),
        (MockGitHub::answering(500, ""), 502),
        (
            MockGitHub::answering(403, r#"{"message":"rate limited"}"#),
            502,
        ),
        (MockGitHub::answering(200, r#"{"login": "x"}"#), 502),
    ] {
        let store = SqliteStore::new();
        let error = ask(&store, &github, &device(1), None, NOW).expect_err("no certificate");
        assert_eq!(error.status(), status, "{error:?}");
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

    // An expired challenge is deleted the next time one is handed out.
    challenge(&store, NOW + 301, 7);
    assert_eq!(store.table("challenges").len(), 1);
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
        assert_eq!(Some(row.certificate_hash.clone()), certificate::hash(line));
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

    // The log: the sequence number, the certificate hash, the fingerprint,
    // the day and the previous hash.
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let line = certificate::line(&certificate).unwrap();
    let log = store.table("log");
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[0],
        [
            "1".to_owned(),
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
fn the_issuer_key_is_public() {
    let store = SqliteStore::new();
    let answer = call(&store, &octocat(), Route::IssuerKey, b"", NOW, 9).expect("the key");
    assert_eq!(
        answer["public_key"],
        json!(issuer().key().public_key_line())
    );
}

#[test]
fn secrets_that_cannot_be_read_fail_without_saying_what_is_in_them() {
    let error = Issuer::from_secrets("secret-key-material", "c2VjcmV0").expect_err("refused");
    assert_eq!(error.status(), 500);
    assert!(!error.body().contains("secret"));
}
