//! inka accepts what the issuer issues: a certificate from `POST
//! /certificate` lets inka-core sign records with the device key, and those
//! records verify under the issuer's public key, as `inka eval` verifies
//! them.

mod support;

use inka_core::graph::Side;
use inka_core::identity::{self, Device, Issuers, Provider, SignatureError};
use inka_core::record::Target;
use inka_core::record::v2::{Frontend, Label, RecordFields, approver_name};
use inka_core::view::Mode;
use inka_issuer::provider::Account;
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, Context, GitHubApp, Issuer, IssuerKey, IssuerKeys, REQUEST_NAMESPACE, Route, Slot,
    Whole, request,
};
use serde_json::json;
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{Certificate, HashAlg, PrivateKey};
use support::{CLIENT_ID, CLIENT_SECRET, MockGitHub, MockLimiter, SqliteStore, block_on};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;

fn issuer_key() -> IssuerKey {
    IssuerKey::from_seed([0x61; 32])
}

/// The certificate the issuer gives the device key `key` for the GitHub
/// user `login`, number `id`, at [`NOW`]: the line it answers with.
fn issue(key: &PrivateKey, login: &str, id: u64, name: Option<&str>) -> String {
    let store = SqliteStore::new();
    let github = MockGitHub::user(login, id, name);
    let limiter = MockLimiter::allowing();
    let issuer = || {
        Ok(Issuer::new(
            IssuerKeys::new(Slot::A, issuer_key(), None),
            AccountKey::from_bytes(&[0x62; 32]),
            GitHubApp::new(CLIENT_ID, CLIENT_SECRET).expect("the app"),
        ))
    };
    let context = |random| Context {
        store: &store,
        http: &github,
        limiter: &limiter,
        clock: &|| NOW,
        random: [random; 32],
    };
    let answer = block_on(handle(
        Route::Challenge,
        &mut Whole::empty(),
        issuer,
        &context(1),
    ))
    .expect("a challenge");
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
    let challenge = answer["challenge"].as_str().expect("a challenge");
    let sig = key
        .sign(REQUEST_NAMESPACE, HashAlg::Sha512, challenge.as_bytes())
        .expect("a signature");
    let body = json!({
        "public_key": key.public_key().to_openssh().expect("a line"),
        "challenge": challenge,
        "signature": Base64::encode_string(&sig.encode_vec().expect("a blob")),
        "login": {"provider": "github", "access_token": "gho_test"},
    });
    let body = serde_json::to_vec(&body).expect("a body");
    let answer = block_on(handle(
        Route::Certificate,
        &mut Whole::new(body),
        issuer,
        &context(2),
    ))
    .expect("a certificate");
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
    answer["certificate"].as_str().expect("a line").to_owned()
}

/// The issuer's key as inka trusts it: read from a line of the form of
/// `crate/inka-core/issuer-keys`.
fn issuers() -> Issuers {
    let file = format!("# The issuer key\n{}\n", issuer_key().public_key_line());
    Issuers::parse(&file).expect("the issuer key line parses as inka-core reads it")
}

fn fields(approver: &str, timestamp: &str) -> RecordFields {
    RecordFields {
        target: Target::new(Mode::Fiat, "mass_margin").expect("a valid target"),
        view_hash: "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
            .parse()
            .expect("a valid digest"),
        side: Side::Pro,
        label: Label::Accept,
        comment: None,
        re: None,
        ancestors: vec![["root".to_owned(), "mass_margin".to_owned()]],
        tags: Vec::new(),
        approver: approver.to_owned(),
        timestamp: timestamp.parse().expect("a valid timestamp"),
        phase: "M3".to_owned(),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    }
}

fn device_key() -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[0x63; 32]))
}

#[test]
fn inka_core_signs_with_an_issued_certificate_and_verifies_the_records() {
    let key = device_key();
    let line = issue(&key, "Octo-Reviewer", 4242, Some("Octo Reviewer"));
    let certificate = Certificate::from_openssh(&line).expect("an OpenSSH certificate");

    let device = Device::new(key, certificate, &issuers(), NOW).expect("inka takes the device");
    let signer = device.signer();
    assert_eq!(signer.provider(), Provider::GitHub);
    assert_eq!(signer.account(), "4242");
    assert_eq!(signer.reviewer(), "Octo-Reviewer");
    assert_eq!(signer.display_name(), "Octo Reviewer");

    // Valid from 5 minutes before the issue, 08:55, up to 30 days after it.
    for timestamp in [
        "2026-12-13T08:55:00Z",
        "2026-12-13T09:00:00Z",
        "2027-01-12T08:59:59Z",
    ] {
        let record = device
            .sign(fields("Octo-Reviewer", timestamp))
            .expect("the record signs");
        let signature = record.signature().expect("a signed record");
        assert_eq!(signature.cert, line, "the record holds the line as issued");
        let verified = identity::verify(&record, &issuers())
            .expect("the record verifies")
            .expect("a signer");
        assert_eq!(&verified, signer);
        record.verified(&issuers()).expect("the record loads");
    }
}

#[test]
fn inka_core_holds_a_record_to_the_validity_the_issuer_gave() {
    let key = device_key();
    let line = issue(&key, "octo", 4242, None);
    let certificate = Certificate::from_openssh(&line).expect("an OpenSSH certificate");
    let device = Device::new(key, certificate, &issuers(), NOW).expect("inka takes the device");
    assert_eq!(device.signer().display_name(), "octo");

    for timestamp in ["2026-12-13T08:54:59Z", "2027-01-12T09:00:00Z"] {
        let record = device
            .sign(fields("octo", timestamp))
            .expect("the record signs");
        assert!(
            matches!(
                identity::verify(&record, &issuers()),
                Err(SignatureError::OutsideValidity { .. })
            ),
            "{timestamp}"
        );
    }
}

#[test]
fn inka_core_refuses_a_certificate_under_another_issuer_key() {
    let key = device_key();
    let line = issue(&key, "octo", 4242, None);
    let certificate = Certificate::from_openssh(&line).expect("an OpenSSH certificate");
    let other = Issuers::new([IssuerKey::from_seed([0x64; 32]).public_key().clone()]);
    assert!(Device::new(key, certificate, &other, NOW).is_err());
}

#[test]
fn the_issuer_refuses_exactly_the_logins_inka_refuses_as_reviewer_names() {
    let mut logins: Vec<String> = [
        "a", "octo", "Octo-Cat", "a-b-c", "x1", "con", "CON", "Prn", "aux", "nul", "com0", "COM9",
        "lpt1", "LPT0", "com10", "comx", "lpt", "conn", "nul0",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    logins.extend(["0".repeat(39), "-a".to_owned(), "a-".to_owned()]);

    for login in logins {
        let account = Account {
            provider: inka_issuer::provider::Provider::GitHub,
            number: 1,
            name: login.clone(),
            profile_name: None,
        };
        assert_eq!(
            request::reviewer_name(&account).is_ok(),
            approver_name(&login).is_ok(),
            "{login}"
        );
    }
}
