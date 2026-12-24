CREATE TABLE IF NOT EXISTS favorite_changes(
    kind TEXT, id TEXT, revision INTEGER NOT NULL,
    PRIMARY KEY(kind,id)
) WITHOUT ROWID;

-- The empty ID is the last successful catalog scan, including deletions.
CREATE TABLE IF NOT EXISTS album_updates(id TEXT PRIMARY KEY, requested_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS album_update_times ON album_updates(requested_at);
-- A deleted song no longer has an owner to check against album_updates.
-- Expire these markers with the next successful, newer catalog scan.
CREATE TABLE IF NOT EXISTS song_deletions(id TEXT PRIMARY KEY, requested_at INTEGER NOT NULL);

-- Carry preview-only artist cards forward until a newer catalog confirms
-- the artist's discography. Empty pages also order overlapping requests.
CREATE TABLE IF NOT EXISTS artist_pages(
    id TEXT PRIMARY KEY, requested_at INTEGER NOT NULL, extras TEXT NOT NULL
);
INSERT OR IGNORE INTO artist_pages
    SELECT substr(key,length('artist_albums/')+1),0,value FROM state WHERE key GLOB 'artist_albums/*';
DELETE FROM state WHERE key GLOB 'artist_albums/*';

CREATE TABLE IF NOT EXISTS queue_source(
    snapshot INTEGER, position INTEGER, id TEXT NOT NULL,
    PRIMARY KEY(snapshot,position)
) WITHOUT ROWID;

-- A v6 queue has a cursor and shuffle seed but no copy of its source.
-- Freeze the current visible order before any new server changes arrive.
INSERT OR IGNORE INTO queue_source
    SELECT 1,row_number() OVER (ORDER BY starred DESC,id)-1,id
    FROM favorite_order WHERE kind='song' AND EXISTS (
        SELECT 1 FROM state WHERE key IN ('queue_live','queue')
        AND json_extract(value,'$.window.source')='Favorites'
    );
UPDATE state SET value=json_set(value,'$.window.snapshot',1)
    WHERE key IN ('queue_live','queue') AND json_extract(value,'$.window.source')='Favorites';

-- Preview builds stored the snapshot key inside the source variant.
UPDATE state SET value=json_set(value,
        '$.window.snapshot',json_extract(value,'$.window.source.FrozenPlaylist[1]'),
        '$.window.source',json_object('Playlist',json_extract(value,'$.window.source.FrozenPlaylist[0]')))
    WHERE key IN ('queue_live','queue') AND json_type(value,'$.window.source.FrozenPlaylist')='array';
UPDATE state SET value=json_set(value,
        '$.window.snapshot',coalesce(json_extract(value,'$.window.source.Snapshot'),
                                    json_extract(value,'$.window.source.FavoriteSnapshot')),
        '$.window.source',CASE WHEN json_extract(value,'$.source_name')='Songs'
            THEN json_object('Songs',coalesce((SELECT json_extract(value,'$[1]') FROM state WHERE key='songs_snapshot'),'title'))
            ELSE 'Favorites' END)
    WHERE key IN ('queue_live','queue') AND (json_type(value,'$.window.source.Snapshot')='integer'
        OR json_type(value,'$.window.source.FavoriteSnapshot')='integer');

-- Only changes to the effective order invalidate a virtual selection. A
-- confirmation that leaves the local order intact needs no new revision.
-- The old queue itself remains frozen while a new snapshot can be taken.
DROP TRIGGER IF EXISTS favorite_queue_insert;
DROP TRIGGER IF EXISTS favorite_queue_delete;
DROP TRIGGER IF EXISTS favorite_queue_update;
CREATE TRIGGER favorite_queue_insert AFTER INSERT ON favorite_order
BEGIN
    DELETE FROM state WHERE key='favorite_snapshot' AND new.kind='song';
    INSERT INTO state VALUES('favorite_rows_revision',1)
        ON CONFLICT(key) DO UPDATE SET value=value+1;
END;
CREATE TRIGGER favorite_queue_delete AFTER DELETE ON favorite_order
BEGIN
    DELETE FROM state WHERE key='favorite_snapshot' AND old.kind='song';
    INSERT INTO state VALUES('favorite_rows_revision',1)
        ON CONFLICT(key) DO UPDATE SET value=value+1;
END;
CREATE TRIGGER favorite_queue_update AFTER UPDATE OF starred ON favorite_order
WHEN new.starred<>old.starred BEGIN
    DELETE FROM state WHERE key='favorite_snapshot' AND new.kind='song';
    INSERT INTO state VALUES('favorite_rows_revision',1)
        ON CONFLICT(key) DO UPDATE SET value=value+1;
END;

-- A track may first arrive via getStarred2, then be added to a playlist
-- or queued before the next scan. Keep its only local record while in use.
CREATE VIEW IF NOT EXISTS referenced_tracks(id) AS
    SELECT j.value FROM playlists p, json_each(p.data,'$.songs') j
    UNION ALL SELECT j.value FROM edits e, json_each(e.data,'$.local.songs') j
    UNION ALL SELECT j.value FROM edits e, json_each(e.data,'$.base.songs') j
    UNION ALL SELECT j.value FROM edits e, json_each(e.data,'$.attempt.expected.songs') j
    UNION ALL SELECT json_extract(value,'$.current.id') FROM state WHERE key IN ('queue_live','queue')
    UNION ALL SELECT json_extract(j.value,'$.id') FROM state s, json_each(s.value) j
        WHERE s.key IN ('queue_items','queue_manual')
    UNION ALL SELECT json_extract(j.value,'$.id') FROM state s, json_each(s.value,'$.source') j
        WHERE s.key='queue'
    UNION ALL SELECT json_extract(j.value,'$.id') FROM state s, json_each(s.value,'$.manual') j
        WHERE s.key='queue'
    UNION ALL SELECT id FROM queue_source WHERE snapshot IN (
        SELECT json_extract(value,'$.window.snapshot') FROM state WHERE key IN ('queue_live','queue')
    );
