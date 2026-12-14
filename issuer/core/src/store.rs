//! What the issuer stores, and the SQL it stores it with.
//!
//! The Worker runs [`sql`] on D1, and the tests run the same statements on
//! SQLite, over the tables of `issuer/migrations`. Three tables, and nothing
//! else:
//!
//! - `challenges`: the challenges handed out and not used yet, with when
//!   they expire. One is deleted when it is used, and every expired one the
//!   next time a challenge is handed out.
//! - `log`: the public log ([`LogRow`]): the certificates issued, and the
//!   keys stopped.
//! - `accounts`: per key fingerprint, the transformed account numbers
//!   ([`crate::AccountKey`]) the key was certified for.

use crate::{CertifiedKey, LogRow};

/// The storage failed. It says which step failed, never what the step was
/// given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the storage failed")]
pub struct StoreError;

/// The issuer's storage: D1 in the Worker, SQLite or memory in the tests.
// The Worker runs on one thread, so the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait Store {
    /// Stores `challenge`, to expire at `expires_at` (Unix seconds), and
    /// deletes every challenge that expired by `now`.
    async fn put_challenge(
        &self,
        challenge: &str,
        expires_at: u64,
        now: u64,
    ) -> Result<(), StoreError>;

    /// Deletes `challenge` when it is stored and has not expired by `now`,
    /// and says whether it did: a challenge is taken once.
    async fn take_challenge(&self, challenge: &str, now: u64) -> Result<bool, StoreError>;

    /// The last row of the log.
    async fn last_row(&self) -> Result<Option<LogRow>, StoreError>;

    /// Appends `row`, a certificate's, to the log and stores `account`, the
    /// transformed account number, for its key, in one transaction, when
    /// `row` follows the last row of the log and the log has no stop of its
    /// key. Says whether it did: `false` when another row came in first, or
    /// the key was stopped.
    async fn append(&self, row: &LogRow, account: &str) -> Result<bool, StoreError>;

    /// Appends `row`, a stop's, to the log when it follows the last row of
    /// the log and the log has no stop of its key. Says whether it did:
    /// `false` when another row came in first, or another stop of the key.
    async fn append_stop(&self, row: &LogRow) -> Result<bool, StoreError>;

    /// Up to `limit` rows after the sequence number `after`, in order.
    async fn rows_after(&self, after: u64, limit: u32) -> Result<Vec<LogRow>, StoreError>;

    /// The row of the certificate of the hash `hash`.
    async fn row_of_certificate(&self, hash: &str) -> Result<Option<LogRow>, StoreError>;

    /// The rows of the key of the fingerprint `fingerprint`, in order: its
    /// certificates, and its stop when it was stopped. The first 1000, for
    /// `GET /log/key/…`.
    async fn rows_of_key(&self, fingerprint: &str) -> Result<Vec<LogRow>, StoreError>;

    /// The stop of the key of the fingerprint `fingerprint`, when the log has
    /// one.
    async fn stop_of_key(&self, fingerprint: &str) -> Result<Option<LogRow>, StoreError>;

    /// Whether the key of the fingerprint `fingerprint` was certified for
    /// `account`, the transformed account number.
    async fn key_of_account(&self, account: &str, fingerprint: &str) -> Result<bool, StoreError>;

    /// The keys certified for `account`, the transformed account number,
    /// each with the days of its first and last certificate and of its stop,
    /// over the whole log: the first [`crate::MAX_KEYS_LISTED`], in the
    /// order of their first certificate, then of their fingerprints.
    async fn keys_of_account(&self, account: &str) -> Result<Vec<CertifiedKey>, StoreError>;

    /// Whether the owner of the key of the fingerprint `fingerprint` stopped
    /// it, so that the issuer certifies it no more: whether the log has a
    /// stop of it.
    async fn key_stopped(&self, fingerprint: &str) -> Result<bool, StoreError>;
}

/// The SQL of each [`Store`] step, for SQLite (D1). Parameters are numbered
/// as in the doc of each.
pub mod sql {
    /// Deletes the challenges expired by `?1` (now).
    pub const PURGE_CHALLENGES: &str = "DELETE FROM challenges WHERE expires_at <= ?1";

    /// Stores the challenge `?1`, expiring at `?2`.
    pub const PUT_CHALLENGE: &str = "INSERT INTO challenges (value, expires_at) VALUES (?1, ?2)";

    /// Deletes the challenge `?1` when it has not expired by `?2` (now);
    /// one row changed means it was taken.
    pub const TAKE_CHALLENGE: &str = "DELETE FROM challenges WHERE value = ?1 AND expires_at > ?2";

    /// The last row of the log.
    pub const LAST_ROW: &str = "SELECT seq, kind, certificate_hash, key_fingerprint, date, \
                                previous_hash FROM log ORDER BY seq DESC LIMIT 1";

    /// Appends the row `?1`–`?6` (`seq`, `kind`, `certificate_hash`, `key_fingerprint`, `date`,
    /// `previous_hash`) when it follows the last row and the log has no stop of the key `?4`;
    /// no row changed means another row came in first, or the key was stopped. A stopped key
    /// so gets neither a certificate nor a second stop, however the requests interleave.
    pub const APPEND_ROW: &str = "INSERT INTO log (seq, kind, certificate_hash, key_fingerprint, \
                                  date, previous_hash) \
                                  SELECT ?1, ?2, ?3, ?4, ?5, ?6 \
                                  WHERE (SELECT COALESCE(MAX(seq), 0) FROM log) = ?1 - 1 \
                                  AND NOT EXISTS (SELECT 1 FROM log WHERE key_fingerprint = ?4 \
                                  AND kind = 'stop')";

    /// Stores the transformed account `?2` for the key `?1`, when the row
    /// `?3` of the log is the certificate of the hash `?4`: run in the
    /// transaction of [`APPEND_ROW`], it stores nothing when that appended
    /// nothing.
    pub const PUT_ACCOUNT: &str = "INSERT OR IGNORE INTO accounts (key_fingerprint, account) \
                                   SELECT ?1, ?2 \
                                   WHERE EXISTS (SELECT 1 FROM log WHERE seq = ?3 \
                                   AND certificate_hash = ?4)";

    /// Up to `?2` rows after the sequence number `?1`.
    pub const ROWS_AFTER: &str = "SELECT seq, kind, certificate_hash, key_fingerprint, date, \
                                  previous_hash FROM log WHERE seq > ?1 ORDER BY seq LIMIT ?2";

    /// The row of the certificate hash `?1`.
    pub const ROW_OF_CERTIFICATE: &str = "SELECT seq, kind, certificate_hash, key_fingerprint, \
                                          date, previous_hash FROM log \
                                          WHERE certificate_hash = ?1";

    /// The rows of the key fingerprint `?1`.
    pub const ROWS_OF_KEY: &str = "SELECT seq, kind, certificate_hash, key_fingerprint, date, \
                                   previous_hash FROM log WHERE key_fingerprint = ?1 \
                                   ORDER BY seq LIMIT 1000";

    /// The stop of the key fingerprint `?1`.
    pub const STOP_OF_KEY: &str = "SELECT seq, kind, certificate_hash, key_fingerprint, date, \
                                   previous_hash FROM log WHERE key_fingerprint = ?1 \
                                   AND kind = 'stop' ORDER BY seq LIMIT 1";

    /// One row, `owned` = 1, when the key fingerprint `?2` was certified for
    /// the transformed account `?1`; none when it was not.
    pub const KEY_OF_ACCOUNT: &str = "SELECT 1 AS owned FROM accounts WHERE account = ?1 \
                                      AND key_fingerprint = ?2";

    /// The keys certified for the transformed account `?1`, up to `?2`, each
    /// with the days of its first and last certificate and of its stop.
    pub const KEYS_OF_ACCOUNT: &str = "SELECT a.key_fingerprint AS key_fingerprint, \
                                       MIN(l.date) AS first_certified, \
                                       MAX(l.date) AS last_certified, \
                                       (SELECT s.date FROM log s \
                                       WHERE s.key_fingerprint = a.key_fingerprint \
                                       AND s.kind = 'stop' ORDER BY s.seq LIMIT 1) AS stopped \
                                       FROM accounts a JOIN log l \
                                       ON l.key_fingerprint = a.key_fingerprint \
                                       AND l.kind = 'certificate' \
                                       WHERE a.account = ?1 GROUP BY a.key_fingerprint \
                                       ORDER BY first_certified, a.key_fingerprint LIMIT ?2";

    /// One row, `stopped` = 1, when the key fingerprint `?1` was stopped; none when
    /// it was not.
    pub const KEY_STOPPED: &str = "SELECT 1 AS stopped FROM log WHERE key_fingerprint = ?1 \
                                   AND kind = 'stop' LIMIT 1";
}
