-- The issuer's tables (docs/en/design/issuer.md, "What is stored"). These
-- three tables are all it stores.

-- The challenges handed out by POST /challenge and not used yet. A random
-- value and when it expires: nothing about who asked for it.
CREATE TABLE challenges (
  value TEXT PRIMARY KEY NOT NULL,
  expires_at INTEGER NOT NULL
) STRICT;

-- The public log: one row per certificate issued. Nothing in it points at an
-- account.
CREATE TABLE log (
  seq INTEGER PRIMARY KEY NOT NULL CHECK (seq >= 1),
  certificate_hash TEXT NOT NULL UNIQUE,
  key_fingerprint TEXT NOT NULL,
  date TEXT NOT NULL,
  previous_hash TEXT NOT NULL
) STRICT;

CREATE INDEX log_key_fingerprint ON log (key_fingerprint);

-- The log is only appended to: a row is never changed or deleted.
CREATE TRIGGER log_no_update BEFORE UPDATE ON log
BEGIN
  SELECT RAISE(ABORT, 'the log is append-only');
END;

CREATE TRIGGER log_no_delete BEFORE DELETE ON log
BEGIN
  SELECT RAISE(ABORT, 'the log is append-only');
END;

-- Per key fingerprint, HMAC-SHA256 of `<provider>:<account number>` under the
-- secret ACCOUNT_HMAC_KEY, in lowercase hexadecimal. A key certified for two
-- accounts has two rows.
CREATE TABLE accounts (
  key_fingerprint TEXT NOT NULL,
  account TEXT NOT NULL,
  PRIMARY KEY (key_fingerprint, account)
) STRICT, WITHOUT ROWID;
