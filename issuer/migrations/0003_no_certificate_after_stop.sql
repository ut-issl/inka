-- No certificate is logged for a key once it is stopped (#441), whatever SQL
-- appends it. The Worker's own append already checks this, but a request the
-- Worker deployed before stops existed was serving when a deploy began keeps
-- running its own append, which does not. This refuses that append too.

CREATE TRIGGER log_no_certificate_after_stop BEFORE INSERT ON log
WHEN NEW.kind = 'certificate' AND EXISTS (
  SELECT 1 FROM log WHERE kind = 'stop' AND key_fingerprint = NEW.key_fingerprint
)
BEGIN
  SELECT RAISE(ABORT, 'the key is stopped');
END;
