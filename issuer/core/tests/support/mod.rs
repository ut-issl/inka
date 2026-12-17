//! What the tests of the issuer share: the store on SQLite, with the tables
//! of `issuer/migrations` and the SQL the Worker runs on D1, and a stand-in
//! for GitHub and one for the rate limiter.

// Each test file uses a part of what is here.
#![allow(dead_code)]
// The store and the stand-in answer at once, as the traits allow, so their
// `async fn`s await nothing.
#![allow(clippy::unused_async_trait_impl)]

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use inka_issuer::body::BodyError;
use inka_issuer::store::{StoreError, sql};
use inka_issuer::{
    CertifiedKey, Chunks, Http, HttpRequest, HttpResponse, Kind, Limited, LogRow, MAX_KEYS_LISTED,
    RateLimiter, Store,
};
use rusqlite::{Connection, OptionalExtension, params};

/// Runs `future`, which finishes without waiting on anything: every store
/// and stand-in here answers at once.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("a test future waited"),
    }
}

/// The issuer's store on an SQLite database in memory, made by the
/// migrations the Worker's D1 database is made by.
pub struct SqliteStore {
    pub connection: RefCell<Connection>,
    /// When set, the next append finds another row came in first, as when
    /// two certificates are issued at once.
    pub lose_next_append: Cell<bool>,
    /// When set, a stop of this key fingerprint comes in just before the
    /// next append, as when its owner stops it meanwhile.
    pub stop_before_next_append: RefCell<Option<String>>,
}

impl SqliteStore {
    pub fn new() -> Self {
        let connection = Connection::open_in_memory().expect("an SQLite database");
        let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../migrations");
        let mut migrations: Vec<_> = std::fs::read_dir(directory)
            .expect("the migrations")
            .map(|entry| entry.expect("a migration").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
            .collect();
        migrations.sort();
        assert_ne!(migrations.len(), 0, "no migration");
        for migration in migrations {
            let sql = std::fs::read_to_string(&migration).expect("a migration reads");
            connection
                .execute_batch(&sql)
                .unwrap_or_else(|error| panic!("{}: {error}", migration.display()));
        }
        Self {
            connection: RefCell::new(connection),
            lose_next_append: Cell::new(false),
            stop_before_next_append: RefCell::new(None),
        }
    }

    /// Every table the store holds, with every value in it as text, the
    /// tables of SQLite itself apart.
    pub fn dump(&self) -> Vec<(String, Vec<Vec<String>>)> {
        let connection = self.connection.borrow();
        let mut statement = connection
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .expect("the tables");
        let tables: Vec<String> = statement
            .query_map([], |row| row.get(0))
            .expect("the tables")
            .map(|name| name.expect("a name"))
            .collect();
        tables
            .into_iter()
            .map(|table| {
                let mut statement = connection
                    .prepare(&format!("SELECT * FROM {table}"))
                    .expect("a table reads");
                let columns = statement.column_count();
                let rows = statement
                    .query_map([], |row| {
                        (0..columns)
                            .map(|index| {
                                let value: rusqlite::types::Value = row.get(index)?;
                                Ok(match value {
                                    rusqlite::types::Value::Null => "NULL".to_owned(),
                                    rusqlite::types::Value::Integer(n) => n.to_string(),
                                    rusqlite::types::Value::Real(n) => n.to_string(),
                                    rusqlite::types::Value::Text(text) => text,
                                    rusqlite::types::Value::Blob(blob) => format!("{blob:?}"),
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .expect("rows")
                    .map(|row| row.expect("a row"))
                    .collect();
                (table, rows)
            })
            .collect()
    }

    /// The rows of `table`.
    pub fn table(&self, table: &str) -> Vec<Vec<String>> {
        self.dump()
            .into_iter()
            .find(|(name, _)| name == table)
            .map(|(_, rows)| rows)
            .unwrap_or_default()
    }
}

fn i(n: u64) -> i64 {
    i64::try_from(n).expect("a number SQLite holds")
}

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LogRow> {
    Ok(LogRow {
        seq: u64::try_from(row.get::<_, i64>(0)?).expect("a positive number"),
        kind: match row.get::<_, String>(1)?.as_str() {
            "certificate" => Kind::Certificate,
            "stop" => Kind::Stop,
            other => panic!("a kind of row: {other}"),
        },
        certificate_hash: row.get(2)?,
        key_fingerprint: row.get(3)?,
        date: row.get(4)?,
        previous_hash: row.get(5)?,
    })
}

impl SqliteStore {
    /// Appends the stop [`Self::stop_before_next_append`] names, when it
    /// names one, after the last row.
    fn stop_meanwhile(&self) -> Result<(), StoreError> {
        let Some(key) = self.stop_before_next_append.take() else {
            return Ok(());
        };
        let connection = self.connection.borrow();
        let last = connection
            .query_row(sql::LAST_ROW, [], row)
            .optional()
            .map_err(|_| StoreError)?;
        let stop = LogRow::stop(last.as_ref(), key, 1_797_152_400);
        assert_eq!(
            append_row(&connection, &stop)?,
            1,
            "the stop meanwhile appends"
        );
        Ok(())
    }
}

/// Runs [`sql::APPEND_ROW`] for `log_row` on `connection`: the rows it
/// changed.
fn append_row(connection: &Connection, log_row: &LogRow) -> Result<usize, StoreError> {
    let kind = match log_row.kind {
        Kind::Certificate => "certificate",
        Kind::Stop => "stop",
    };
    connection
        .execute(
            sql::APPEND_ROW,
            params![
                i(log_row.seq),
                kind,
                log_row.certificate_hash,
                log_row.key_fingerprint,
                log_row.date,
                log_row.previous_hash
            ],
        )
        .map_err(|_| StoreError)
}

impl Store for SqliteStore {
    async fn put_challenge(
        &self,
        challenge: &str,
        expires_at: u64,
        now: u64,
    ) -> Result<(), StoreError> {
        let connection = self.connection.borrow();
        connection
            .execute(sql::PURGE_CHALLENGES, params![i(now)])
            .map_err(|_| StoreError)?;
        connection
            .execute(sql::PUT_CHALLENGE, params![challenge, i(expires_at)])
            .map_err(|_| StoreError)?;
        Ok(())
    }

    async fn take_challenge(&self, challenge: &str, now: u64) -> Result<bool, StoreError> {
        let changed = self
            .connection
            .borrow()
            .execute(sql::TAKE_CHALLENGE, params![challenge, i(now)])
            .map_err(|_| StoreError)?;
        Ok(changed == 1)
    }

    async fn last_row(&self) -> Result<Option<LogRow>, StoreError> {
        self.connection
            .borrow()
            .query_row(sql::LAST_ROW, [], row)
            .optional()
            .map_err(|_| StoreError)
    }

    async fn append(&self, log_row: &LogRow, account: &str) -> Result<bool, StoreError> {
        if self.lose_next_append.replace(false) {
            return Ok(false);
        }
        self.stop_meanwhile()?;
        let mut connection = self.connection.borrow_mut();
        let transaction = connection.transaction().map_err(|_| StoreError)?;
        let appended = append_row(&transaction, log_row)?;
        transaction
            .execute(
                sql::PUT_ACCOUNT,
                params![
                    log_row.key_fingerprint,
                    account,
                    i(log_row.seq),
                    log_row.certificate_hash
                ],
            )
            .map_err(|_| StoreError)?;
        transaction.commit().map_err(|_| StoreError)?;
        Ok(appended == 1)
    }

    async fn append_stop(&self, log_row: &LogRow) -> Result<bool, StoreError> {
        if self.lose_next_append.replace(false) {
            return Ok(false);
        }
        self.stop_meanwhile()?;
        Ok(append_row(&self.connection.borrow(), log_row)? == 1)
    }

    async fn rows_after(&self, after: u64, limit: u32) -> Result<Vec<LogRow>, StoreError> {
        let connection = self.connection.borrow();
        let mut statement = connection
            .prepare(sql::ROWS_AFTER)
            .map_err(|_| StoreError)?;
        statement
            .query_map(params![i(after), limit], row)
            .map_err(|_| StoreError)?
            .collect::<Result<_, _>>()
            .map_err(|_| StoreError)
    }

    async fn row_of_certificate(&self, hash: &str) -> Result<Option<LogRow>, StoreError> {
        self.connection
            .borrow()
            .query_row(sql::ROW_OF_CERTIFICATE, params![hash], row)
            .optional()
            .map_err(|_| StoreError)
    }

    async fn rows_of_key(&self, fingerprint: &str) -> Result<Vec<LogRow>, StoreError> {
        let connection = self.connection.borrow();
        let mut statement = connection
            .prepare(sql::ROWS_OF_KEY)
            .map_err(|_| StoreError)?;
        statement
            .query_map(params![fingerprint], row)
            .map_err(|_| StoreError)?
            .collect::<Result<_, _>>()
            .map_err(|_| StoreError)
    }

    async fn stop_of_key(&self, fingerprint: &str) -> Result<Option<LogRow>, StoreError> {
        self.connection
            .borrow()
            .query_row(sql::STOP_OF_KEY, params![fingerprint], row)
            .optional()
            .map_err(|_| StoreError)
    }

    async fn key_of_account(&self, account: &str, fingerprint: &str) -> Result<bool, StoreError> {
        self.connection
            .borrow()
            .query_row(sql::KEY_OF_ACCOUNT, params![account, fingerprint], |_| {
                Ok(())
            })
            .optional()
            .map(|row| row.is_some())
            .map_err(|_| StoreError)
    }

    async fn keys_of_account(&self, account: &str) -> Result<Vec<CertifiedKey>, StoreError> {
        let connection = self.connection.borrow();
        let mut statement = connection
            .prepare(sql::KEYS_OF_ACCOUNT)
            .map_err(|_| StoreError)?;
        statement
            .query_map(params![account, MAX_KEYS_LISTED], |row| {
                Ok(CertifiedKey {
                    key_fingerprint: row.get(0)?,
                    first_certified: row.get(1)?,
                    last_certified: row.get(2)?,
                    stopped: row.get(3)?,
                })
            })
            .map_err(|_| StoreError)?
            .collect::<Result<_, _>>()
            .map_err(|_| StoreError)
    }

    async fn key_stopped(&self, fingerprint: &str) -> Result<bool, StoreError> {
        self.connection
            .borrow()
            .query_row(sql::KEY_STOPPED, params![fingerprint], |_| Ok(()))
            .optional()
            .map(|row| row.is_some())
            .map_err(|_| StoreError)
    }
}

/// The client id of inka's OAuth App in the tests.
pub const CLIENT_ID: &str = "Ov23liInkaTestApp";

/// Its client secret.
pub const CLIENT_SECRET: &str = "test-client-secret-never-stored";

/// A request the stand-in got.
#[derive(Debug, Clone)]
pub struct Requested {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl Requested {
    /// The value of the header `name`.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A stand-in for GitHub: `POST /applications/{client_id}/token` answers
/// `check`, `GET /user` answers `user`, and every request is kept.
pub struct MockGitHub {
    pub check: (u16, String),
    pub user: (u16, String),
    pub requests: RefCell<Vec<Requested>>,
}

impl MockGitHub {
    /// GitHub knowing the token as one of inka's app, of the user `login`,
    /// number `id`, with the profile name `name`.
    pub fn user(login: &str, id: u64, name: Option<&str>) -> Self {
        Self {
            check: (200, token_check(CLIENT_ID, login, id)),
            user: (
                200,
                serde_json::json!({
                    "login": login,
                    "id": id,
                    "name": name,
                    "email": "someone@example.com",
                    "type": "User",
                })
                .to_string(),
            ),
            requests: RefCell::new(Vec::new()),
        }
    }

    /// As [`MockGitHub::user`], with the token check answering `status` and
    /// `body`.
    pub fn checking(mut self, status: u16, body: impl Into<String>) -> Self {
        self.check = (status, body.into());
        self
    }

    /// As [`MockGitHub::user`], with `GET /user` answering `status` and
    /// `body`.
    pub fn answering_user(mut self, status: u16, body: impl Into<String>) -> Self {
        self.user = (status, body.into());
        self
    }

    /// The requests made to the path ending in `suffix`.
    pub fn requests_to(&self, suffix: &str) -> Vec<Requested> {
        self.requests
            .borrow()
            .iter()
            .filter(|request| request.url.ends_with(suffix))
            .cloned()
            .collect()
    }
}

/// GitHub's answer to checking a token of the app `client_id`, of the user
/// `login`, number `id`.
pub fn token_check(client_id: &str, login: &str, id: u64) -> String {
    serde_json::json!({
        "id": 1,
        "token": "gho_echoed",
        "app": {"client_id": client_id, "name": "inka", "url": "https://github.com/ut-issl/inka"},
        "scopes": [],
        "user": {"login": login, "id": id},
    })
    .to_string()
}

impl Http for MockGitHub {
    async fn send(
        &self,
        request: HttpRequest<'_>,
    ) -> Result<HttpResponse, inka_issuer::provider::HttpError> {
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
            ("POST", url) if url.ends_with("/token") => self.check.clone(),
            ("GET", url) if url.ends_with("/user") => self.user.clone(),
            _ => (404, String::new()),
        };
        Ok(HttpResponse { status, body })
    }
}

/// A stand-in for the rate limiter: it allows while `allow` is set, and
/// keeps what it was asked.
pub struct MockLimiter {
    pub allow: Cell<bool>,
    pub asked: RefCell<Vec<Limited>>,
}

impl MockLimiter {
    pub fn allowing() -> Self {
        Self {
            allow: Cell::new(true),
            asked: RefCell::new(Vec::new()),
        }
    }
}

impl RateLimiter for MockLimiter {
    async fn allow(&self, route: Limited) -> bool {
        self.asked.borrow_mut().push(route);
        self.allow.get()
    }
}

/// A body with no end, given in chunks of `size` bytes, that counts the
/// chunks read.
pub struct Endless {
    pub size: usize,
    pub read: Cell<usize>,
}

impl Endless {
    pub fn new(size: usize) -> Self {
        Self {
            size,
            read: Cell::new(0),
        }
    }
}

impl Chunks for Endless {
    async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, BodyError> {
        self.read.set(self.read.get() + 1);
        Ok(Some(vec![b'a'; self.size]))
    }
}

/// The client id of inka's Google client in the tests.
pub const GOOGLE_CLIENT_ID: &str = "123456-inkatest.apps.googleusercontent.com";

/// Its client secret.
pub const GOOGLE_CLIENT_SECRET: &str = "GOCSPX-test-secret-never-stored";

/// A stand-in for Google: its device endpoint answers `device`, its token
/// endpoint answers the first of `tokens` that is left (the last one again
/// once they run out), and `tokeninfo` answers `info`. Every request is
/// kept.
pub struct MockGoogle {
    pub device: (u16, String),
    pub tokens: RefCell<Vec<(u16, String)>>,
    pub info: (u16, String),
    pub requests: RefCell<Vec<Requested>>,
}

impl MockGoogle {
    /// Google knowing the account `sub` with the address `email`, verified
    /// or not, whose device flow is done at once.
    pub fn account(sub: &str, email: &str, verified: bool) -> Self {
        Self {
            device: (
                200,
                serde_json::json!({
                    "device_code": "AH-1Ng-device-code",
                    "user_code": "GQVQ-JKEC",
                    "verification_url": "https://www.google.com/device",
                    "expires_in": 1800,
                    "interval": 5,
                })
                .to_string(),
            ),
            tokens: RefCell::new(vec![(
                200,
                serde_json::json!({
                    "access_token": GOOGLE_TOKEN,
                    "expires_in": 3599,
                    "scope": "openid https://www.googleapis.com/auth/userinfo.email",
                    "token_type": "Bearer",
                    "id_token": "eyJ.id.token",
                    "refresh_token": "1//refresh-token",
                })
                .to_string(),
            )]),
            info: (
                200,
                serde_json::json!({
                    "azp": GOOGLE_CLIENT_ID,
                    "aud": GOOGLE_CLIENT_ID,
                    "sub": sub,
                    "scope": "openid https://www.googleapis.com/auth/userinfo.email",
                    "exp": "1797156000",
                    "expires_in": "3599",
                    "email": email,
                    "email_verified": if verified { "true" } else { "false" },
                    "access_type": "online",
                })
                .to_string(),
            ),
            requests: RefCell::new(Vec::new()),
        }
    }

    /// As it is, with the token endpoint answering `tokens` in turn.
    pub fn polled(self, tokens: Vec<(u16, String)>) -> Self {
        *self.tokens.borrow_mut() = tokens;
        self
    }

    /// As it is, with `tokeninfo` answering `status` and `body`.
    pub fn informing(mut self, status: u16, body: impl Into<String>) -> Self {
        self.info = (status, body.into());
        self
    }

    /// The requests made to `url`.
    pub fn requests_to(&self, url: &str) -> Vec<Requested> {
        self.requests
            .borrow()
            .iter()
            .filter(|request| request.url == url)
            .cloned()
            .collect()
    }
}

/// The access token the stand-in for Google gives.
pub const GOOGLE_TOKEN: &str = "ya29.test-google-token";

impl Http for MockGoogle {
    async fn send(
        &self,
        request: HttpRequest<'_>,
    ) -> Result<HttpResponse, inka_issuer::provider::HttpError> {
        use inka_issuer::provider::{GOOGLE_DEVICE_URL, GOOGLE_TOKEN_URL, GOOGLE_TOKENINFO_URL};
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
            ("POST", GOOGLE_DEVICE_URL) => self.device.clone(),
            ("POST", GOOGLE_TOKEN_URL) => {
                let mut tokens = self.tokens.borrow_mut();
                if tokens.len() > 1 {
                    tokens.remove(0)
                } else {
                    tokens.first().cloned().unwrap_or((500, String::new()))
                }
            }
            ("POST", GOOGLE_TOKENINFO_URL) => self.info.clone(),
            _ => (404, String::new()),
        };
        Ok(HttpResponse { status, body })
    }
}
