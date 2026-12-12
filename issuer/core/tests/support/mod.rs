//! What the tests of the issuer share: the store on SQLite, with the tables
//! of `issuer/migrations` and the SQL the Worker runs on D1, and a stand-in
//! for GitHub's `GET /user`.

// Each test file uses a part of what is here.
#![allow(dead_code)]
// The store and the stand-in answer at once, as the traits allow, so their
// `async fn`s await nothing.
#![allow(clippy::unused_async_trait_impl)]

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use inka_issuer::store::{StoreError, sql};
use inka_issuer::{Http, HttpResponse, LogRow, Store};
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
        certificate_hash: row.get(1)?,
        key_fingerprint: row.get(2)?,
        date: row.get(3)?,
        previous_hash: row.get(4)?,
    })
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
        let mut connection = self.connection.borrow_mut();
        let transaction = connection.transaction().map_err(|_| StoreError)?;
        let appended = transaction
            .execute(
                sql::APPEND_ROW,
                params![
                    i(log_row.seq),
                    log_row.certificate_hash,
                    log_row.key_fingerprint,
                    log_row.date,
                    log_row.previous_hash
                ],
            )
            .map_err(|_| StoreError)?;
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
}

/// A request the stand-in got: the URL and the headers.
pub type Requested = (String, Vec<(String, String)>);

/// A stand-in for GitHub's `GET /user`: it answers `status` and `body` to
/// every request, and keeps the requests.
pub struct MockGitHub {
    pub status: u16,
    pub body: String,
    /// The URL and the headers of each request.
    pub requests: RefCell<Vec<Requested>>,
}

impl MockGitHub {
    /// GitHub knowing the token as the user `login`, number `id`, with the
    /// profile name `name`.
    pub fn user(login: &str, id: u64, name: Option<&str>) -> Self {
        Self::answering(
            200,
            serde_json::json!({
                "login": login,
                "id": id,
                "name": name,
                "email": "someone@example.com",
                "type": "User",
            })
            .to_string(),
        )
    }

    pub fn answering(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            body: body.into(),
            requests: RefCell::new(Vec::new()),
        }
    }
}

impl Http for MockGitHub {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<HttpResponse, inka_issuer::provider::HttpError> {
        self.requests.borrow_mut().push((
            url.to_owned(),
            headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        ));
        Ok(HttpResponse {
            status: self.status,
            body: self.body.clone(),
        })
    }
}
