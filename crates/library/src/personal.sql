CREATE TABLE IF NOT EXISTS favorites(kind TEXT, id TEXT, starred TEXT NOT NULL, PRIMARY KEY(kind,id));
CREATE TABLE IF NOT EXISTS favorite_edits(
    revision INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT, id TEXT,
    wanted INTEGER NOT NULL, changed TEXT NOT NULL, UNIQUE(kind,id)
);
CREATE VIEW IF NOT EXISTS effective_favorites AS
    SELECT kind,id,starred FROM favorites f WHERE NOT EXISTS
        (SELECT 1 FROM favorite_edits e WHERE e.kind=f.kind AND e.id=f.id)
    UNION ALL SELECT kind,id,changed FROM favorite_edits WHERE wanted;
CREATE TABLE IF NOT EXISTS play_stats(kind TEXT, id TEXT, plays INTEGER, played TEXT, PRIMARY KEY(kind,id));
-- Successful response time in Unix seconds, independent of request ordering.
CREATE TABLE IF NOT EXISTS refresh_times(resource TEXT PRIMARY KEY, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS listens(
    seq INTEGER PRIMARY KEY, song TEXT NOT NULL, album TEXT NOT NULL,
    started INTEGER NOT NULL, seconds REAL NOT NULL, delivery TEXT NOT NULL
);
-- The per-status sequence indexes in preview profiles forced a full history
-- scan for multi-status queries. seq is already the rowid in this index.
DROP INDEX IF EXISTS unsent_listens;
DROP INDEX IF EXISTS uncertain_listens;
DROP INDEX IF EXISTS rejected_listens;
CREATE INDEX IF NOT EXISTS queued_listens ON listens(delivery)
    WHERE delivery='pending' OR delivery='uncertain' OR delivery='rejected';
