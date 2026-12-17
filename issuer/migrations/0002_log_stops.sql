-- The public log records stopped keys too (#441; docs/en/design/issuer.md,
-- "Stopping a key"). Each row gets a kind, `certificate` or `stop`, and a
-- stop has no certificate hash. The rows already there are certificates,
-- copied as they are: their hashes and the chain do not change.
--
-- SQLite cannot change the constraints of a column, so the table is made
-- again. Dropping the old table drops its triggers first, so the copy does
-- not fire them; they are made again on the new table.
--
-- The deploy applies this before the new Worker replaces the old one, which
-- appends rows without a kind: `kind` defaults to `certificate`, so the old
-- Worker goes on issuing until it is replaced.

CREATE TABLE log_with_stops (
  seq INTEGER PRIMARY KEY NOT NULL CHECK (seq >= 1),
  kind TEXT NOT NULL DEFAULT 'certificate' CHECK (kind IN ('certificate', 'stop')),
  certificate_hash TEXT UNIQUE,
  key_fingerprint TEXT NOT NULL,
  date TEXT NOT NULL,
  previous_hash TEXT NOT NULL,
  -- A certificate has its hash, and a stop has none.
  CHECK ((kind = 'certificate') = (certificate_hash IS NOT NULL))
) STRICT;

INSERT INTO log_with_stops (seq, kind, certificate_hash, key_fingerprint, date, previous_hash)
SELECT seq, 'certificate', certificate_hash, key_fingerprint, date, previous_hash FROM log;

DROP TABLE log;

ALTER TABLE log_with_stops RENAME TO log;

CREATE INDEX log_key_fingerprint ON log (key_fingerprint);

-- A key is stopped once: a second stop of it cannot be appended.
CREATE UNIQUE INDEX log_one_stop_per_key ON log (key_fingerprint) WHERE kind = 'stop';

-- The log is only appended to: a row is never changed or deleted.
CREATE TRIGGER log_no_update BEFORE UPDATE ON log
BEGIN
  SELECT RAISE(ABORT, 'the log is append-only');
END;

CREATE TRIGGER log_no_delete BEFORE DELETE ON log
BEGIN
  SELECT RAISE(ABORT, 'the log is append-only');
END;
