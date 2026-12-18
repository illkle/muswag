CREATE INDEX song_artist_lookup ON songs(artist,id);
CREATE INDEX album_artist_lookup ON albums(artist,id);
CREATE INDEX recent_albums ON albums(released DESC,id);
CREATE INDEX playlist_info ON songs(id,album,json_extract(data,'$.duration'));
