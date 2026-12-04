-- Additive, replay-safe migration for the dedicated private session database.
CREATE TABLE IF NOT EXISTS session_attempts (
  run_id INTEGER NOT NULL,
  attempt INTEGER NOT NULL CHECK (attempt = 1),
  request_id TEXT NOT NULL,
  generation TEXT NOT NULL,
  harness TEXT NOT NULL CHECK (harness IN ('claude', 'codex', 'pi')),
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  PRIMARY KEY (run_id, attempt)
) STRICT;

CREATE INDEX IF NOT EXISTS session_oldest ON session_attempts (created_at, run_id, attempt);
CREATE INDEX IF NOT EXISTS session_expiry ON session_attempts (expires_at, run_id, attempt);

CREATE TABLE IF NOT EXISTS session_chunks (
  run_id INTEGER NOT NULL,
  attempt INTEGER NOT NULL,
  sequence INTEGER NOT NULL CHECK (sequence BETWEEN 0 AND 15),
  state TEXT NOT NULL CHECK (state IN ('open', 'finished', 'partial', 'truncated')),
  payload BLOB NOT NULL CHECK (length(payload) BETWEEN 1 AND 16384),
  PRIMARY KEY (run_id, attempt, sequence),
  FOREIGN KEY (run_id, attempt) REFERENCES session_attempts (run_id, attempt) ON DELETE CASCADE
) STRICT;

-- Fixed reservations bound the compressed payload to 256 MiB even under concurrent writes.
-- Evict a whole attempt, deterministically oldest first, in the same transaction as admission.
CREATE TRIGGER IF NOT EXISTS session_slots AFTER INSERT ON session_attempts
WHEN (SELECT count(*) FROM session_attempts) > 1024
BEGIN
  DELETE FROM session_attempts WHERE (run_id, attempt) = (
    SELECT run_id, attempt FROM session_attempts ORDER BY created_at, run_id, attempt LIMIT 1
  );
END;
