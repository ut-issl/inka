//! `POST /keys` and `POST /stop`: the owner of an account lists the keys
//! certified for it and stops one, with a login alone — GitHub played by a
//! stand-in, the store on SQLite with the tables and the SQL of D1.

mod support;

use inka_issuer::log::chained;
use inka_issuer::service::handle;
use inka_issuer::{
    AccountKey, Context, Error, GitHubApp, Issuer, IssuerKey, IssuerKeys, Kind, Limited, LogRow,
    REQUEST_NAMESPACE, Route, Slot, Whole,
};
use serde_json::{Value, json};
use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{HashAlg, PrivateKey};
use support::{MockGitHub, MockLimiter, SqliteStore, block_on};

/// 2026-12-13T09:00:00Z.
const NOW: u64 = 1_797_152_400;
const DAY: u64 = 86_400;

const TOKEN: &str = "gho_TestTokenThatMustNotBeStored0001";

static RANDOM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn issuer() -> Issuer {
    Issuer::new(
        IssuerKeys::new(Slot::A, IssuerKey::from_seed([0x51; 32]), None),
        AccountKey::from_bytes(&[0x52; 32]),
        GitHubApp::new(support::CLIENT_ID, support::CLIENT_SECRET).expect("the app"),
    )
}

fn device(seed: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
}

fn fingerprint(key: &PrivateKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// GitHub knowing the token as one of the account number `id`.
fn account(id: u64) -> MockGitHub {
    MockGitHub::user(&format!("user-{id}"), id, None)
}

/// Answers `route` with `body` at `now`, as the Worker does, under
/// `limiter`.
fn call_limited(
    store: &SqliteStore,
    github: &MockGitHub,
    limiter: &MockLimiter,
    route: Route,
    body: &[u8],
    now: u64,
) -> Result<Value, Error> {
    let context = Context {
        store,
        http: github,
        limiter,
        clock: &move || now,
        // Each call its own, so that no challenge is handed out twice.
        random: [RANDOM.fetch_add(1, std::sync::atomic::Ordering::Relaxed); 32],
    };
    block_on(handle(
        route,
        &mut Whole::new(body),
        || Ok(issuer()),
        &context,
    ))
    .map(|body| serde_json::from_str(&body).expect("JSON"))
}

fn call(
    store: &SqliteStore,
    github: &MockGitHub,
    route: Route,
    body: &[u8],
    now: u64,
) -> Result<Value, Error> {
    call_limited(store, github, &MockLimiter::allowing(), route, body, now)
}

/// A certificate for `key`, asked for with the login `github` confirms.
fn certify(
    store: &SqliteStore,
    github: &MockGitHub,
    key: &PrivateKey,
    now: u64,
) -> Result<(), Error> {
    let challenge = call(store, github, Route::Challenge, b"", now)?["challenge"]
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
        "login": {"provider": "github", "access_token": TOKEN},
    });
    call(
        store,
        github,
        Route::Certificate,
        &serde_json::to_vec(&body).unwrap(),
        now,
    )
    .map(|_| ())
}

fn keys(store: &SqliteStore, github: &MockGitHub, now: u64) -> Result<Value, Error> {
    let body = json!({"login": {"provider": "github", "access_token": TOKEN}});
    call(
        store,
        github,
        Route::Keys,
        &serde_json::to_vec(&body).unwrap(),
        now,
    )
}

fn stop(store: &SqliteStore, github: &MockGitHub, key: &str, now: u64) -> Result<Value, Error> {
    let body = json!({
        "login": {"provider": "github", "access_token": TOKEN},
        "key_fingerprint": key,
    });
    call(
        store,
        github,
        Route::Stop,
        &serde_json::to_vec(&body).unwrap(),
        now,
    )
}

fn log(store: &SqliteStore) -> Vec<LogRow> {
    let page = call(
        store,
        &account(1),
        Route::Log {
            after: 0,
            limit: 100,
        },
        b"",
        NOW,
    )
    .expect("the log");
    serde_json::from_value(page["rows"].clone()).expect("rows")
}

#[test]
fn the_keys_of_the_account_that_logged_in_are_listed_and_no_other() {
    let store = SqliteStore::new();
    let (mine, theirs) = (account(1), account(2));
    certify(&store, &mine, &device(1), NOW).expect("a certificate");
    certify(&store, &mine, &device(1), NOW + 2 * DAY).expect("a certificate");
    certify(&store, &theirs, &device(2), NOW).expect("a certificate");
    certify(&store, &mine, &device(3), NOW + DAY).expect("a certificate");

    assert_eq!(
        keys(&store, &mine, NOW + 3 * DAY).expect("the keys"),
        json!({"keys": [
            {
                "key_fingerprint": fingerprint(&device(1)),
                "first_certified": "2026-12-13",
                "last_certified": "2026-12-15",
                "stopped": null,
            },
            {
                "key_fingerprint": fingerprint(&device(3)),
                "first_certified": "2026-12-14",
                "last_certified": "2026-12-14",
                "stopped": null,
            },
        ]})
    );
    assert_eq!(
        keys(&store, &account(3), NOW).expect("the keys"),
        json!({"keys": []})
    );
}

#[test]
fn a_stop_is_logged_in_the_chain_and_the_key_is_certified_no_more() {
    let store = SqliteStore::new();
    let github = account(1);
    let key = device(1);
    certify(&store, &github, &key, NOW).expect("a certificate");
    certify(&store, &github, &device(2), NOW).expect("a certificate");

    let answer = stop(&store, &github, &fingerprint(&key), NOW + DAY).expect("stopped");
    let row: LogRow = serde_json::from_value(answer["row"].clone()).expect("a row");
    assert_eq!(row.kind, Kind::Stop);
    assert_eq!(row.certificate_hash, None);
    assert_eq!(row.key_fingerprint, fingerprint(&key));
    assert_eq!(row.date, "2026-12-14");
    let rows = log(&store);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2], row);
    assert!(chained(None, &rows));

    // Neither a certificate nor a renewal is given to it any more.
    assert_eq!(
        certify(&store, &github, &key, NOW + 2 * DAY),
        Err(Error::KeyStopped)
    );
    // The other key of the account is not stopped.
    certify(&store, &github, &device(2), NOW + 2 * DAY).expect("a certificate");
    assert_eq!(log(&store).len(), 4);

    // The list says when it was stopped.
    let listed = keys(&store, &github, NOW + 3 * DAY).expect("the keys");
    let stopped = |key: &PrivateKey| {
        listed["keys"]
            .as_array()
            .expect("keys")
            .iter()
            .find(|listed| listed["key_fingerprint"] == json!(fingerprint(key)))
            .map(|listed| listed["stopped"].clone())
    };
    assert_eq!(stopped(&key), Some(json!("2026-12-14")));
    assert_eq!(stopped(&device(2)), Some(Value::Null));
}

#[test]
fn a_key_stopped_again_answers_its_first_stop_and_logs_nothing() {
    let store = SqliteStore::new();
    let github = account(1);
    let key = fingerprint(&device(1));
    certify(&store, &github, &device(1), NOW).expect("a certificate");
    let first = stop(&store, &github, &key, NOW + DAY).expect("stopped");
    let again = stop(&store, &github, &key, NOW + 2 * DAY).expect("stopped already");
    assert_eq!(first, again);
    assert_eq!(log(&store).len(), 2);
}

#[test]
fn a_key_of_another_account_or_of_none_cannot_be_stopped_and_answers_alike() {
    let store = SqliteStore::new();
    certify(&store, &account(2), &device(2), NOW).expect("a certificate");
    certify(&store, &account(1), &device(1), NOW).expect("a certificate");

    let theirs = stop(&store, &account(1), &fingerprint(&device(2)), NOW);
    let nobodys = stop(&store, &account(1), &fingerprint(&device(9)), NOW);
    assert_eq!(theirs, Err(Error::UnknownKey));
    assert_eq!(nobodys, Err(Error::UnknownKey));
    assert_eq!(Error::UnknownKey.status(), 404);
    assert_eq!(log(&store).len(), 2);
    // The key of the other account is still certified.
    certify(&store, &account(2), &device(2), NOW + DAY).expect("a certificate");
}

#[test]
fn a_login_github_does_not_confirm_lists_and_stops_nothing() {
    let store = SqliteStore::new();
    certify(&store, &account(1), &device(1), NOW).expect("a certificate");
    let refused = account(1).checking(404, "{}");
    assert_eq!(keys(&store, &refused, NOW), Err(Error::LoginRefused));
    assert_eq!(
        stop(&store, &refused, &fingerprint(&device(1)), NOW),
        Err(Error::LoginRefused)
    );
    assert_eq!(log(&store).len(), 1);
}

#[test]
fn a_stop_that_another_row_beat_to_the_end_of_the_log_is_tried_again() {
    let store = SqliteStore::new();
    let github = account(1);
    certify(&store, &github, &device(1), NOW).expect("a certificate");
    store.lose_next_append.set(true);
    stop(&store, &github, &fingerprint(&device(1)), NOW).expect("stopped");
    let rows = log(&store);
    assert_eq!(rows.len(), 2);
    assert!(chained(None, &rows));
}

#[test]
fn both_routes_are_rate_limited_before_the_body_is_read() {
    let store = SqliteStore::new();
    let limiter = MockLimiter::allowing();
    limiter.allow.set(false);
    for route in [Route::Keys, Route::Stop] {
        assert_eq!(
            call_limited(&store, &account(1), &limiter, route, b"not json", NOW),
            Err(Error::RateLimited)
        );
    }
    assert_eq!(*limiter.asked.borrow(), [Limited::Keys, Limited::Stop]);
}

#[test]
fn a_stop_of_what_is_not_a_fingerprint_is_refused_before_github_is_asked() {
    let store = SqliteStore::new();
    let github = account(1);
    assert!(matches!(
        stop(&store, &github, "SHA256:short", NOW),
        Err(Error::BadRequest(_))
    ));
    assert_eq!(github.requests.borrow().len(), 0);
}

#[test]
fn the_migrated_log_keeps_the_rows_and_hashes_it_had() {
    // A log made by the first migration alone, with two certificates, is
    // read the same after the second: kind `certificate`, and a chain that
    // still holds.
    let connection = rusqlite::Connection::open_in_memory().expect("a database");
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../migrations");
    let first = std::fs::read_to_string(format!("{directory}/0001_create_tables.sql"))
        .expect("the first migration");
    connection.execute_batch(&first).expect("it applies");
    let one = LogRow::next(None, "a".repeat(64), fingerprint(&device(1)), NOW);
    let two = LogRow::next(Some(&one), "b".repeat(64), fingerprint(&device(2)), NOW);
    for row in [&one, &two] {
        connection
            .execute(
                "INSERT INTO log VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    i64::try_from(row.seq).unwrap(),
                    row.certificate_hash,
                    row.key_fingerprint,
                    row.date,
                    row.previous_hash
                ],
            )
            .expect("a row");
    }
    let second = std::fs::read_to_string(format!("{directory}/0002_log_stops.sql"))
        .expect("the second migration");
    connection.execute_batch(&second).expect("it applies");

    let kinds: Vec<String> = connection
        .prepare("SELECT kind FROM log ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(kinds, ["certificate", "certificate"]);
    assert!(chained(None, &[one, two]));
    // Still append-only, and a stop with a hash or a certificate without
    // one is refused.
    assert!(connection.execute("DELETE FROM log", []).is_err());
    assert!(
        connection
            .execute(
                "INSERT INTO log VALUES (3, 'stop', 'cc', 'SHA256:x', '2026-12-13', 'p')",
                [],
            )
            .is_err()
    );
    assert!(
        connection
            .execute(
                "INSERT INTO log VALUES (3, 'certificate', NULL, 'SHA256:x', '2026-12-13', 'p')",
                [],
            )
            .is_err()
    );
}

#[test]
fn the_worker_deployed_before_the_migration_still_appends_its_certificates() {
    // The deploy applies the migration first: until the new Worker replaces
    // it, the old one appends with its own SQL, which names no kind.
    let store = SqliteStore::new();
    let three = LogRow::next(None, "c".repeat(64), fingerprint(&device(3)), NOW);
    let appended = store
        .connection
        .borrow()
        .execute(
            "INSERT INTO log (seq, certificate_hash, key_fingerprint, date, previous_hash) \
             SELECT ?1, ?2, ?3, ?4, ?5 \
             WHERE (SELECT COALESCE(MAX(seq), 0) FROM log) = ?1 - 1",
            rusqlite::params![
                i64::try_from(three.seq).unwrap(),
                three.certificate_hash,
                three.key_fingerprint,
                three.date,
                three.previous_hash
            ],
        )
        .expect("the old append runs");
    assert_eq!(appended, 1);
    assert_eq!(log(&store), [three]);
}

#[test]
fn the_append_of_the_worker_deployed_before_cannot_log_a_certificate_after_a_stop() {
    // A request of the old Worker that checked the key before the stop
    // committed appends with its own SQL, which looks only at the sequence:
    // the log itself refuses the certificate of a stopped key.
    let store = SqliteStore::new();
    let github = account(1);
    certify(&store, &github, &device(1), NOW).expect("a certificate");
    stop(&store, &github, &fingerprint(&device(1)), NOW).expect("stopped");
    let before = log(&store);
    let old_append = |row: &LogRow| {
        store.connection.borrow().execute(
            "INSERT INTO log (seq, certificate_hash, key_fingerprint, date, previous_hash) \
             SELECT ?1, ?2, ?3, ?4, ?5 \
             WHERE (SELECT COALESCE(MAX(seq), 0) FROM log) = ?1 - 1",
            rusqlite::params![
                i64::try_from(row.seq).unwrap(),
                row.certificate_hash,
                row.key_fingerprint,
                row.date,
                row.previous_hash
            ],
        )
    };
    let late = LogRow::next(before.last(), "d".repeat(64), fingerprint(&device(1)), NOW);
    assert!(old_append(&late).is_err());
    assert_eq!(log(&store), before);

    // Another key still gets its certificate logged by the same SQL.
    let other = LogRow::next(before.last(), "e".repeat(64), fingerprint(&device(2)), NOW);
    assert_eq!(old_append(&other).expect("appended"), 1);
}

#[test]
fn a_certificate_whose_key_is_stopped_after_the_first_check_is_not_logged() {
    // The stop comes in between the check of the request and the append of
    // its certificate: the append itself refuses the key.
    let store = SqliteStore::new();
    let github = account(1);
    certify(&store, &github, &device(1), NOW).expect("a certificate");
    let key = fingerprint(&device(1));
    store.stop_before_next_append.replace(Some(key.clone()));
    assert_eq!(
        certify(&store, &github, &device(1), NOW + DAY),
        Err(Error::KeyStopped)
    );
    let rows = log(&store);
    assert_eq!(
        rows.iter().map(|row| row.kind).collect::<Vec<_>>(),
        [Kind::Certificate, Kind::Stop]
    );
    assert!(chained(None, &rows));
}

#[test]
fn a_stop_that_another_stop_beat_answers_that_one_and_logs_nothing() {
    // Another request stops the key between this one's look and its append.
    let store = SqliteStore::new();
    let github = account(1);
    certify(&store, &github, &device(1), NOW).expect("a certificate");
    let key = fingerprint(&device(1));
    store.stop_before_next_append.replace(Some(key.clone()));
    let answer = stop(&store, &github, &key, NOW + DAY).expect("stopped");
    let rows = log(&store);
    assert_eq!(rows.len(), 2);
    assert_eq!(answer["row"]["seq"], 2);
    // Nor can a second stop of a key be written by any other way.
    let again = LogRow::stop(rows.last(), key, NOW + 2 * DAY);
    assert!(!block_on(inka_issuer::Store::append_stop(&store, &again)).expect("it runs"));
    assert_eq!(log(&store).len(), 2);
}

#[test]
fn the_keys_are_summed_up_over_the_whole_log() {
    // More rows of a key than a page of the log: the days and the stop are
    // still those of all its rows.
    let store = SqliteStore::new();
    let github = account(1);
    certify(&store, &github, &device(1), NOW).expect("a certificate");
    let key = fingerprint(&device(1));
    let account_value = store.table("accounts")[0][1].clone();
    let mut last = log(&store).pop();
    for day in 1..1005 {
        let hash = format!("{day:064x}");
        let row = LogRow::next(last.as_ref(), hash, key.clone(), NOW + day * DAY);
        assert!(
            block_on(inka_issuer::Store::append(&store, &row, &account_value)).expect("it runs")
        );
        last = Some(row);
    }
    stop(&store, &github, &key, NOW + 1005 * DAY).expect("stopped");
    let listed = keys(&store, &github, NOW + 1006 * DAY).expect("the keys");
    let key_entry = &listed["keys"][0];
    assert_eq!(key_entry["first_certified"], "2026-12-13");
    assert_eq!(key_entry["last_certified"], "2029-09-12");
    assert_eq!(key_entry["stopped"], "2029-09-13");
    // Stopping it again answers that stop, and logs nothing.
    let again = stop(&store, &github, &key, NOW + 1007 * DAY).expect("stopped");
    assert_eq!(again["row"]["seq"], 1006);
}
