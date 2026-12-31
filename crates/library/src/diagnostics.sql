-- Only failed submissions are recorded. Titles come from the current catalog
-- at read time. Never store request bodies, server messages or signed URLs.
CREATE TABLE IF NOT EXISTS listen_diagnostics(
    id INTEGER PRIMARY KEY,
    listen INTEGER NOT NULL REFERENCES listens(seq) ON DELETE CASCADE,
    occurred_at INTEGER,
    elapsed_ms INTEGER,
    reason TEXT NOT NULL
);
-- Earlier versions recorded the start of playback but no failure time or
-- underlying error. Never present the song's start time as a network event.
INSERT INTO listen_diagnostics(listen, reason)
    SELECT seq, CASE delivery WHEN 'rejected' THEN 'Server rejected the listen'
        ELSE 'No confirmation recorded by the previous version' END
    FROM listens WHERE delivery='uncertain' OR delivery='rejected'
    ORDER BY seq;
UPDATE listens SET delivery='local' WHERE delivery='uncertain' OR delivery='rejected';
