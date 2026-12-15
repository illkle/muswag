CREATE TABLE credentials(id INTEGER PRIMARY KEY CHECK(id=1), url TEXT NOT NULL, username TEXT NOT NULL, salt TEXT NOT NULL, token TEXT NOT NULL);
CREATE TABLE state(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE songs(
    id TEXT PRIMARY KEY, data TEXT NOT NULL, album TEXT NOT NULL, artist TEXT NOT NULL,
    disc INTEGER, track INTEGER, title_key TEXT NOT NULL, artist_key TEXT NOT NULL, album_key TEXT NOT NULL
);
CREATE INDEX titles ON songs(title_key,id);
CREATE INDEX by_artist ON songs(artist_key,id);
CREATE INDEX by_album ON songs(album_key,id);
CREATE INDEX tracks ON songs(album,disc,track,id);
CREATE TABLE albums(id TEXT PRIMARY KEY, data TEXT NOT NULL, artist TEXT NOT NULL, sort_artist TEXT NOT NULL, released TEXT NOT NULL, added TEXT NOT NULL);
CREATE TABLE artists(id TEXT PRIMARY KEY, data TEXT NOT NULL, name TEXT NOT NULL);
CREATE TABLE credits(artist TEXT, song TEXT REFERENCES songs(id) ON DELETE CASCADE, PRIMARY KEY(artist,song));
CREATE TABLE playlists(id TEXT PRIMARY KEY, data TEXT NOT NULL);
CREATE TABLE edits(id TEXT PRIMARY KEY, data TEXT NOT NULL);
