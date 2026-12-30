-- Tantivy resolves hits by SQLite rowid. Display-only metadata is read from
-- SQLite for each query, so changing a cover or duration needs no new index.
CREATE TRIGGER search_songs_update AFTER UPDATE ON songs
WHEN old.rowid IS NOT new.rowid OR old.album IS NOT new.album
    OR old.title_key IS NOT new.title_key OR old.artist_key IS NOT new.artist_key
    OR substr(json_extract(old.data,'$.release'),1,4) IS NOT substr(json_extract(new.data,'$.release'),1,4)
BEGIN UPDATE state SET value=random() WHERE key='search_generation'; END;

CREATE TRIGGER search_albums_update AFTER UPDATE ON albums
WHEN old.rowid IS NOT new.rowid OR old.id IS NOT new.id
    OR old.sort_artist IS NOT new.sort_artist OR substr(old.released,1,4) IS NOT substr(new.released,1,4)
    OR json_extract(old.data,'$.title') IS NOT json_extract(new.data,'$.title')
BEGIN UPDATE state SET value=random() WHERE key='search_generation'; END;

CREATE TRIGGER search_artists_update AFTER UPDATE ON artists
WHEN old.rowid IS NOT new.rowid OR old.name IS NOT new.name
BEGIN UPDATE state SET value=random() WHERE key='search_generation'; END;
