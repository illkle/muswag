use crate::{CatalogProgress, Kind, Record, sync::ScanCoverage};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use url::Url;

/// Do not derive Debug. A signed Subsonic session is reusable.
#[derive(Clone)]
pub struct Credentials {
    pub url: String,
    pub username: String,
    pub(super) salt: String,
    pub(super) token: String,
}
impl Credentials {
    pub fn new(url: &str, user: &str, password: &str) -> Result<Self> {
        ensure!(
            !user.trim().is_empty() && !password.is_empty(),
            "Enter a username and password or API key"
        );
        let url = url.trim().trim_end_matches('/');
        validate(url)?;
        let salt = format!("{:032x}", rand::random::<u128>());
        let token = format!("{:x}", md5::compute(format!("{password}{salt}")));
        Ok(Self {
            url: url.into(),
            username: user.trim().into(),
            salt,
            token,
        })
    }
}
fn validate(url: &str) -> Result<Url> {
    let u = Url::parse(url).context("Enter a server address starting with http:// or https://")?;
    ensure!(
        matches!(u.scheme(), "http" | "https")
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none(),
        "Enter the server address without credentials or query parameters"
    );
    Ok(u)
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct ServerFeatures {
    pub playlist_comments: bool,
}

#[derive(Clone)]
pub struct Client {
    auth: Credentials,
    http: ureq::Agent,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub comment: String,
    #[serde(default)]
    pub public: bool,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub readonly: bool,
    pub songs: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Change {
    pub base: Option<Playlist>,
    pub local: Option<Playlist>,
    pub attempted: bool,
}
impl Change {
    pub fn id(&self) -> &str {
        &self
            .base
            .as_ref()
            .or(self.local.as_ref())
            .expect("playlist edit")
            .id
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub songs: Vec<Record>,
    pub albums: Vec<Record>,
    pub artists: Vec<Record>,
    pub playlists: Vec<Playlist>,
}

pub(crate) fn list<'a>(v: &'a Value, k: &str) -> Result<&'a [Value]> {
    match &v[k] {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => bail!("Invalid {k} list"),
    }
}
pub(crate) fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
/// A partial track list must never authorize deletion of local songs.
pub(crate) fn album_tracks<'a>(row: &'a Value, id: &str) -> Result<&'a [Value]> {
    ensure!(!id.is_empty() && text(row, "id") == id, "Unexpected album");
    let songs = list(row, "song")?;
    ensure!(
        row["songCount"].as_u64() == Some(songs.len() as u64),
        "Incomplete album response"
    );
    ensure!(
        songs.iter().all(|s| {
            let owner = text(s, "albumId");
            owner.is_empty() || owner == id
        }),
        "Invalid album tracks"
    );
    Ok(songs)
}

fn playlist(v: &Value, username: &str) -> Result<Playlist> {
    let id = text(v, "id");
    ensure!(!id.is_empty(), "Playlist ID missing");
    let songs = list(v, "entry")?
        .iter()
        .map(|e| text(e, "id"))
        .collect::<Vec<_>>();
    ensure!(
        songs.iter().all(|id| !id.is_empty()),
        "Invalid playlist entry"
    );
    ensure!(
        v["songCount"].as_u64() == Some(songs.len() as u64),
        "Incomplete playlist response"
    );
    let owner = text(v, "owner");
    Ok(Playlist {
        readonly: v["readonly"].as_bool().unwrap_or(false)
            || (!owner.is_empty() && owner.to_lowercase() != username.to_lowercase()),
        owner,
        id,
        name: text(v, "name"),
        comment: text(v, "comment"),
        public: v["public"].as_bool().unwrap_or(false),
        songs,
    })
}

/// Keep four reads in flight at most. A slow response must not hold up an
/// entire group of later requests. Only complete batches are published.
fn read_batch<T: Sync, R: Send>(
    items: &[T],
    read: impl Fn(&T) -> Result<R> + Sync,
    mut progress: impl FnMut(usize),
) -> Result<Vec<R>> {
    use std::sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    };
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::channel();
        let mut readers = Vec::new();
        if items.len() > 1 {
            for _ in 0..items.len().min(4) {
                let (send, next, read) = (send.clone(), &next, &read);
                let worker = std::thread::Builder::new()
                    .name("catalog-read".into())
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next.fetch_add(1, Relaxed);
                            let Some(item) = items.get(i) else { break };
                            let value = read(item);
                            if value.is_err() {
                                next.store(items.len(), Relaxed);
                            }
                            if send.send((i, value)).is_err() {
                                break;
                            }
                        }
                    });
                let Ok(worker) = worker else { break };
                readers.push(worker);
            }
        }
        drop(send);
        // A single item or a system unable to start another thread can use
        // the calling network worker without losing any rows.
        if readers.is_empty() {
            return items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let value = read(item)?;
                    progress(i + 1);
                    Ok(value)
                })
                .collect();
        }
        let mut rows: Vec<_> = (0..items.len()).map(|_| None).collect();
        let mut result = Ok(());
        for (n, (i, value)) in receive.into_iter().enumerate() {
            match value {
                Ok(value) => rows[i] = Some(value),
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
            progress(n + 1);
        }
        // Join every reader, including those still inside an HTTP call when
        // another reader failed. Progress callbacks stay on this thread.
        for reader in readers {
            if reader.join().is_err() {
                result = Err(anyhow::anyhow!("Catalog reader stopped unexpectedly"));
            }
        }
        result?;
        rows.into_iter()
            .map(|row| row.context("Incomplete catalog response"))
            .collect()
    })
}

fn read_playlists(
    ids: &[String],
    read: impl Fn(&str) -> Result<Playlist> + Sync,
) -> Result<Vec<Playlist>> {
    read_batch(ids, |id| read(id), |_| {})
}

impl Client {
    pub fn new(auth: Credentials) -> Result<Self> {
        validate(&auth.url)?;
        let http = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(45)))
            .build()
            .into();
        Ok(Self { auth, http })
    }
    pub fn credentials(&self) -> &Credentials {
        &self.auth
    }
    fn url(&self, method: &str) -> String {
        format!("{}/rest/{method}.view", self.auth.url.trim_end_matches('/'))
    }
    fn auth(&self) -> [(&'static str, &str); 5] {
        [
            ("v", "1.16.1"),
            ("c", "muswag"),
            ("u", &self.auth.username),
            ("t", &self.auth.token),
            ("s", &self.auth.salt),
        ]
    }
    pub(crate) fn post(&self, method: &str, params: &[(&str, &str)]) -> Result<ureq::Body> {
        let r = self
            .http
            .post(self.url(method))
            .send_form(self.auth().into_iter().chain(params.iter().copied()))
            .with_context(|| {
                format!("{method} failed. Check your connection and server address")
            })?;
        if method == "scrobble" && !r.status().is_success() {
            return Err(ureq::Error::StatusCode(r.status().as_u16()).into());
        }
        ensure!(
            r.status().is_success(),
            "Unexpected server response. Check your server address"
        );
        Ok(r.into_body())
    }
    pub(crate) fn json(&self, method: &str, params: &[(&str, &str)]) -> Result<Value> {
        let mut args = params.to_vec();
        args.push(("f", "json"));
        let mut v: Value = self
            .post(method, &args)?
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_json()
            .context("Expected a Subsonic response")?;
        let body = v["subsonic-response"].take();
        if body["status"] != "ok" {
            if body["status"] == "failed"
                && body["error"]["code"].is_number()
                && matches!(
                    method,
                    "createPlaylist" | "updatePlaylist" | "deletePlaylist"
                )
            {
                return Err(crate::playlists::Refusal(format!(
                    "Server rejected the playlist edit. {}",
                    body["error"]["message"]
                        .as_str()
                        .unwrap_or("Check your permissions")
                ))
                .into());
            }
            if matches!(method, "star" | "unstar")
                && body["status"] == "failed"
                && body["error"]["code"].as_i64().is_some_and(|code| code != 0)
            {
                return Err(crate::personal::StarRefused.into());
            }
            if method == "scrobble" {
                if body["status"] == "failed"
                    && let Some(code) = body["error"]["code"].as_i64()
                {
                    return Err(crate::personal::ListenRefused::Subsonic(code).into());
                }
                bail!("Invalid scrobble response");
            }
            if body["error"]["code"] == 40 {
                bail!("Sign in again with your username and password or LMS API key")
            }
            bail!(
                "{}: {}",
                method,
                body["error"]["message"]
                    .as_str()
                    .unwrap_or("Invalid response")
            )
        }
        Ok(body)
    }
    pub fn ping(&self) -> Result<()> {
        self.server_features().map(|_| ())
    }
    pub fn server_features(&self) -> Result<ServerFeatures> {
        let response = self.json("ping", &[])?;
        // LMS accepts updatePlaylist but ignores the comment parameter.
        Ok(ServerFeatures {
            playlist_comments: !text(&response, "type").eq_ignore_ascii_case("lms"),
        })
    }
    pub fn stream(&self, id: &str) -> Result<String> {
        let mut u = Url::parse(&self.url("stream"))?;
        u.query_pairs_mut().extend_pairs(self.auth()).extend_pairs([
            ("id", id),
            ("format", "raw"),
            ("maxBitRate", "0"),
            ("estimateContentLength", "true"),
        ]);
        Ok(u.into())
    }
    pub fn cover(&self, id: &str, side: u32) -> Result<Vec<u8>> {
        Ok(self
            .post("getCoverArt", &[("id", id), ("size", &side.to_string())])?
            .with_config()
            .limit(12 * 1024 * 1024)
            .read_to_vec()?)
    }
    pub(crate) fn playlist_ids(&self) -> Result<Vec<String>> {
        let response = self.json("getPlaylists", &[])?;
        ensure!(
            response["playlists"].is_object(),
            "Missing server playlist listing"
        );
        let mut seen = HashSet::new();
        list(&response["playlists"], "playlist")?
            .iter()
            .map(|row| {
                let id = text(row, "id");
                ensure!(
                    !id.is_empty() && seen.insert(id.clone()),
                    "Invalid playlist listing"
                );
                Ok(id)
            })
            .collect()
    }
    pub(crate) fn playlist(&self, id: &str) -> Result<Playlist> {
        let response = self.json("getPlaylist", &[("id", id)])?;
        let p = playlist(&response["playlist"], &self.auth.username)?;
        ensure!(p.id == id, "Wrong playlist ID in server response");
        Ok(p)
    }
    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        read_playlists(&self.playlist_ids()?, |id| self.playlist(id))
    }
    /// The desktop records the ID returned by create before attempting a metadata patch.
    pub fn write_playlist(&self, edit: &Change) -> Result<Option<String>> {
        ensure!(!edit.attempted, "Check the previous write before retrying");
        if let Some(base) = &edit.base {
            ensure!(!base.readonly, "This playlist is read-only");
            let current = self.playlist(&base.id)?;
            if current != *base {
                return Err(crate::playlists::Refusal(
                    "Playlist changed on the server. Review your edits".into(),
                )
                .into());
            }
        }
        match (&edit.base, &edit.local) {
            (None, Some(p)) => {
                let mut args = vec![("name", p.name.as_str())];
                args.extend(p.songs.iter().map(|id| ("songId", id.as_str())));
                let created = self.json("createPlaylist", &args)?;
                let id = text(&created["playlist"], "id");
                return Ok((!id.is_empty()).then_some(id));
            }
            (Some(p), None) => {
                self.json("deletePlaylist", &[("id", &p.id)])?;
            }
            (Some(base), Some(p)) => {
                let mut args = vec![("playlistId", base.id.as_str())];
                if base.name != p.name {
                    args.push(("name", &p.name));
                }
                if base.comment != p.comment {
                    args.push(("comment", &p.comment))
                }
                if base.public != p.public {
                    args.push(("public", if p.public { "true" } else { "false" }));
                }
                // Keep the longest prefix of the target already present as a
                // subsequence, remove skipped indices in descending order, then
                // append the remaining suffix. Repeated songs are independent.
                let mut kept = 0;
                let mut remove = vec![];
                for (i, song) in base.songs.iter().enumerate() {
                    if p.songs.get(kept) == Some(song) {
                        kept += 1;
                    } else {
                        remove.push(i.to_string());
                    }
                }
                args.extend(
                    remove
                        .iter()
                        .rev()
                        .map(|i| ("songIndexToRemove", i.as_str())),
                );
                args.extend(p.songs[kept..].iter().map(|i| ("songIdToAdd", i.as_str())));
                self.json("updatePlaylist", &args)?;
            }
            _ => bail!("Empty playlist edit"),
        }
        Ok(None)
    }
    pub fn sync(&self, progress: impl Fn(String)) -> Result<Snapshot> {
        let (mut snapshot, coverage) = self.download(None, &|stage| progress(stage.to_string()))?;
        // A bare Snapshot can be passed to replace(), which prunes all missing IDs.
        ensure!(
            matches!(coverage, ScanCoverage::AllSongs),
            "This server only supports album-based sync"
        );
        progress("Reading playlists…".into());
        snapshot.playlists = self.playlists()?;
        Ok(snapshot)
    }

    /// The scan token is useful only when the server explicitly reports an idle
    /// scanner and its last completed scan. Older servers require a full read.
    pub(crate) fn scan_token(&self) -> Option<String> {
        let response = self.json("getScanStatus", &[]).ok()?;
        let status = &response["scanStatus"];
        let last = text(status, "lastScan");
        (status["scanning"] == false && !last.is_empty())
            .then(|| format!("{} {}", last, text(status, "count")))
    }

    /// Keep the scope of the read with its rows until the publication transaction.
    pub(crate) fn download(
        &self,
        baseline: Option<HashMap<String, String>>,
        progress: &impl Fn(CatalogProgress),
    ) -> Result<(Snapshot, ScanCoverage)> {
        let mut result = Snapshot::default();
        progress(CatalogProgress::Artists);
        let artists = self.json("getArtists", &[])?;
        ensure!(artists["artists"].is_object(), "Incomplete artist list");
        for index in list(&artists["artists"], "index")? {
            for a in list(index, "artist")? {
                result.artists.push(Record::parse(a, Kind::Artist)?);
            }
        }
        let mut ids = HashSet::new();
        loop {
            progress(CatalogProgress::Albums(ids.len()));
            let response = self.json(
                "getAlbumList2",
                &[
                    ("type", "alphabeticalByArtist"),
                    ("size", "500"),
                    ("offset", &ids.len().to_string()),
                ],
            )?;
            ensure!(response["albumList2"].is_object(), "Incomplete album list");
            let albums = list(&response["albumList2"], "album")?;
            if albums.is_empty() {
                break;
            }
            let before = ids.len();
            for a in albums {
                let album = Record::parse(a, Kind::Album)?;
                if ids.insert(album.id.clone()) {
                    result.albums.push(album);
                }
            }
            ensure!(
                ids.len() > before,
                "The server repeated an album page. Try syncing again"
            );
        }
        let (coverage, mut tracks) = if let Some(old) = baseline {
            let mut unchanged = HashSet::new();
            for album in &result.albums {
                if old.get(&album.id) == Some(&serde_json::to_string(album)?) {
                    unchanged.insert(album.id.clone());
                }
            }
            (ScanCoverage::AlbumDelta { unchanged }, HashMap::new())
        } else if let Some(tracks) = self.all_tracks(!ids.is_empty(), progress)? {
            (ScanCoverage::AllSongs, tracks)
        } else {
            (ScanCoverage::AlbumFallback, HashMap::new())
        };
        let missing: Vec<_> = result
            .albums
            .iter()
            .filter(|album| {
                coverage.replaces_album(&album.id)
                    && tracks
                        .get(&album.id)
                        .is_none_or(|rows| rows.is_empty() || rows.len() != album.count)
            })
            .collect();
        self.fill_missing(&missing, &mut tracks, progress)?;
        // Merge on the caller in listing order, regardless of completion order.
        for album in &mut result.albums {
            if !coverage.replaces_album(&album.id) {
                continue;
            }
            let mut rows = tracks.remove(&album.id).context("Album tracks missing")?;
            album.count = rows.len();
            for song in &mut rows {
                song.album_id.clone_from(&album.id);
                if song.cover.is_empty() {
                    song.cover.clone_from(&album.cover);
                }
            }
            result.songs.extend(rows);
        }
        result.songs.extend(tracks.remove("").unwrap_or_default());
        ensure!(
            tracks.is_empty(),
            "Song list refers to an unlisted album. Try syncing again"
        );
        Ok((result, coverage))
    }
    fn fill_missing(
        &self,
        missing: &[&Record],
        tracks: &mut HashMap<String, Vec<Record>>,
        progress: &impl Fn(CatalogProgress),
    ) -> Result<()> {
        if missing.is_empty() {
            return Ok(());
        }
        let report = |completed| {
            progress(CatalogProgress::AlbumTracks {
                completed,
                total: missing.len(),
            })
        };
        report(0);
        let rows = read_batch(missing, |album| self.album_tracks(album), report)?;
        for (album, songs) in missing.iter().zip(rows) {
            tracks.insert(album.id.clone(), songs);
        }
        Ok(())
    }

    fn album_tracks(&self, album: &Record) -> Result<Vec<Record>> {
        let body = self.json("getAlbum", &[("id", &album.id)])?;
        let rows = album_tracks(&body["album"], &album.id)?
            .iter()
            .map(|s| Record::parse(s, Kind::Song))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            album.count == 0 || !rows.is_empty(),
            "Missing songs for {}",
            album.title
        );
        Ok(rows)
    }
    fn all_tracks(
        &self,
        has_albums: bool,
        progress: &impl Fn(CatalogProgress),
    ) -> Result<Option<HashMap<String, Vec<Record>>>> {
        let mut tracks: HashMap<String, Vec<Record>> = HashMap::new();
        let mut seen = HashSet::new();
        let mut offset = 0;
        loop {
            progress(CatalogProgress::Songs(offset));
            let response = match self.json(
                "search3",
                &[
                    ("query", ""),
                    ("artistCount", "0"),
                    ("albumCount", "0"),
                    ("songCount", "500"),
                    ("songOffset", &offset.to_string()),
                ],
            ) {
                Err(e)
                    if offset == 0
                        && has_albums
                        && matches!(
                            e.downcast_ref::<ureq::Error>(),
                            Some(ureq::Error::StatusCode(404 | 405 | 501))
                        ) =>
                {
                    return Ok(None);
                }
                other => other?,
            };
            ensure!(
                response["searchResult3"].is_object(),
                "Incomplete song list"
            );
            let songs = list(&response["searchResult3"], "song")?;
            if songs.is_empty() {
                break;
            }
            let before = seen.len();
            for s in songs {
                let record = Record::parse(s, Kind::Song)?;
                if seen.insert(record.id.clone()) {
                    tracks
                        .entry(record.album_id.clone())
                        .or_default()
                        .push(record);
                }
            }
            // Publishing a partial scan would delete unseen standalone tracks.
            ensure!(
                seen.len() > before,
                "The server repeated a song page. Try syncing again"
            );
            offset += songs.len();
        }
        Ok(Some(tracks))
    }
}

#[test]
fn playlist_details_require_a_complete_song_list_and_respect_ownership() -> Result<()> {
    let mut row = serde_json::json!({"id":"p","owner":"User", "songCount":1, "entry":[{"id":"a"}]});
    assert!(!playlist(&row, "user")?.readonly);
    assert!(playlist(&row, "someone else")?.readonly);
    row["owner"] = Value::Null;
    assert!(!playlist(&row, "user")?.readonly);
    row["readonly"] = Value::Bool(true);
    assert!(playlist(&row, "user")?.readonly);
    row["songCount"] = 2.into();
    assert!(playlist(&row, "user").is_err());
    Ok(())
}

#[test]
fn playlist_readers_are_bounded_and_keep_the_listing_order() -> Result<()> {
    let ids: Vec<_> = (0..35).map(|id| id.to_string()).collect();
    use std::sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    };
    let (started, calls) = mpsc::channel();
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let playlists = std::thread::scope(|scope| -> Result<_> {
        let job = scope.spawn(|| {
            read_playlists(&ids, |id| {
                peak.fetch_max(active.fetch_add(1, Relaxed) + 1, Relaxed);
                let (release, wait) = mpsc::channel();
                started.send(release)?;
                wait.recv_timeout(Duration::from_secs(5))?;
                active.fetch_sub(1, Relaxed);
                Ok(Playlist {
                    id: id.into(),
                    ..Default::default()
                })
            })
        });
        // Force overlapping reads and let later calls finish first.
        let next = || calls.recv_timeout(Duration::from_secs(5));
        let first = next()?;
        next()?.send(())?;
        first.send(())?;
        for _ in 2..ids.len() {
            next()?.send(())?;
        }
        job.join().unwrap()
    })?;
    assert!((2..=4).contains(&peak.into_inner()));
    assert_eq!(playlists.into_iter().map(|p| p.id).collect::<Vec<_>>(), ids);
    assert!(
        read_playlists(&ids, |id| {
            ensure!(id != "9", "incomplete read");
            Ok(Playlist::default())
        })
        .is_err()
    );
    Ok(())
}

#[test]
fn slow_first_playlist_does_not_hold_up_the_rest_of_its_batch() -> Result<()> {
    use std::sync::mpsc;
    let ids: Vec<_> = (0..12).map(|id| id.to_string()).collect();
    let (progress, received) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = std::sync::Mutex::new(wait);
    let playlists = std::thread::scope(|scope| -> Result<_> {
        let job = scope.spawn(|| {
            read_playlists(&ids, |id| {
                if id == "0" {
                    wait.lock().unwrap().recv_timeout(Duration::from_secs(5))?;
                } else {
                    progress.send(())?;
                }
                Ok(Playlist {
                    id: id.into(),
                    ..Default::default()
                })
            })
        });
        for _ in 1..ids.len() {
            received.recv_timeout(Duration::from_secs(5))?;
        }
        release.send(())?;
        job.join().unwrap()
    })?;
    assert_eq!(playlists.into_iter().map(|p| p.id).collect::<Vec<_>>(), ids);
    Ok(())
}

#[test]
fn album_fallback_is_bounded_and_merges_in_listing_order() -> Result<()> {
    use serde_json::json;
    use tiny_http::{Request, Response, Server};

    let server = Server::http("127.0.0.1:0").unwrap();
    let client = Client::new(Credentials::new(
        &format!("http://{}", server.server_addr()),
        "fixture",
        "fixture",
    )?)?;
    let receive = || {
        server
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .expect("missing request")
    };
    let reply = |req: Request, mut body: Value| {
        body["status"] = json!("ok");
        req.respond(Response::from_string(
            json!({"subsonic-response":body}).to_string(),
        ))
        .unwrap();
    };
    let albums = (0..6)
        .map(|i| json!({"id":i.to_string(),"coverArt":"cover","songCount":1}))
        .collect::<Vec<_>>();
    let full = client.clone();
    let (progress, received) = std::sync::mpsc::channel();
    let sync =
        std::thread::spawn(move || full.download(None, &|stage| progress.send(stage).unwrap()));
    reply(receive(), json!({"artists":{}}));
    reply(receive(), json!({"albumList2":{"album":albums}}));
    reply(receive(), json!({"albumList2":{}}));
    reply(
        receive(),
        json!({"searchResult3":{"song":[{"id":"s2","albumId":"2"}]}}),
    );
    reply(receive(), json!({"searchResult3":{}}));

    let album_request = || {
        let mut req = receive();
        assert_eq!(req.url(), "/rest/getAlbum.view");
        let mut form = String::new();
        req.as_reader().read_to_string(&mut form).unwrap();
        let id = url::form_urlencoded::parse(form.as_bytes())
            .find(|(k, _)| k == "id")
            .unwrap()
            .1
            .into_owned();
        (id, req)
    };
    // Hold four replies until all four have arrived. Release one slot for
    // the final album and complete the requests in a different order.
    let mut pending = (0..4).map(|_| album_request()).collect::<Vec<_>>();
    assert!(server.recv_timeout(Duration::from_millis(100))?.is_none());
    let respond = |(id, req): (String, Request)| {
        reply(
            req,
            json!({"album":{"id":id,"songCount":1,"song":[{"id":format!("s{id}")}]}}),
        )
    };
    respond(pending.pop().unwrap());
    respond(album_request());
    for r in pending.into_iter().rev() {
        respond(r);
    }
    let (snap, coverage) = sync.join().unwrap()?;
    assert!(matches!(coverage, ScanCoverage::AllSongs));
    let details = received.into_iter().filter_map(|stage| match stage {
        CatalogProgress::AlbumTracks { completed, total } => Some((completed, total)),
        _ => None,
    });
    // One album was already complete in the song listing.
    assert!(details.eq((0..=5).map(|completed| (completed, 5))));
    assert_eq!(snap.songs.len(), 6);
    for (i, song) in snap.songs.iter().enumerate() {
        assert_eq!(song.id, format!("s{i}"));
        assert_eq!(song.album_id, i.to_string());
        assert_eq!(song.cover, "cover");
    }

    // Incremental sync skips unchanged albums. A single failed detail
    // request must abort the snapshot even if another worker succeeded.
    let baseline = snap
        .albums
        .iter()
        .take(4)
        .map(|a| (a.id.clone(), serde_json::to_string(a).unwrap()))
        .collect();
    let sync = std::thread::spawn(move || client.download(Some(baseline), &|_| {}));
    reply(receive(), json!({"artists":{}}));
    reply(receive(), json!({"albumList2":{"album":albums}}));
    reply(receive(), json!({"albumList2":{}}));
    let first = album_request();
    let second = album_request();
    assert!(matches!(first.0.as_str(), "4" | "5"));
    assert!(matches!(second.0.as_str(), "4" | "5"));
    respond(first);
    reply(second.1, json!({"album":{"song":[]}}));
    assert!(sync.join().unwrap().is_err());
    Ok(())
}

#[test]
fn first_song_page_timeout_does_not_enable_album_fallback() -> Result<()> {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let mut client = Client::new(Credentials::new(
        &format!("http://{}", server.server_addr()),
        "fixture",
        "fixture",
    )?)?;
    client.http = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(250)))
        .build()
        .into();
    let read = std::thread::spawn(move || client.all_tracks(true, &|_| {}));
    let _unanswered = server
        .recv_timeout(Duration::from_secs(3))?
        .context("missing request")?;
    let Err(error) = read.join().unwrap() else {
        panic!("timeout accepted as a partial read")
    };
    assert!(matches!(
        error.downcast_ref::<ureq::Error>(),
        Some(ureq::Error::Timeout(_))
    ));
    Ok(())
}

#[test]
fn listen_log_distinguishes_timeout_invalid_payload_and_server_error() -> Result<()> {
    use crate::personal::{ListenFailure, ListenFailureKind, ListenStatus};
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let mut client = Client::new(Credentials::new(
        &format!("http://{}", server.server_addr()),
        "fixture",
        "fixture",
    )?)?;
    client.http = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_millis(350)))
        .build()
        .into();
    let dir = tempfile::tempdir()?;
    let mut db = crate::Library::open(dir.path(), None)?;
    for (status, body, expected) in [
        (200, None, "timed out"),
        (200, Some("private-server-text"), "Invalid JSON"),
        (
            200,
            Some(r#"{"subsonic-response":{"error":{"message":"private-server-text"}}}"#),
            "Invalid or missing Subsonic",
        ),
        (502, Some("private-server-text"), "HTTP 502"),
        (303, Some("private-server-text"), "HTTP 303"),
    ] {
        db.log_listen("song", 1, 32.)?;
        let listen = db.claim_listen()?.unwrap();
        let seq = listen.seq;
        let worker = client.clone();
        let job = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let error = worker.scrobble(&listen).unwrap_err();
            ListenFailure::request(&error, start.elapsed())
        });
        let request = server
            .recv_timeout(Duration::from_secs(3))?
            .context("no listen")?;
        if let Some(body) = body {
            let mut response = tiny_http::Response::from_string(body).with_status_code(status);
            if status == 303 {
                response.add_header(tiny_http::Header::from_bytes("Location", "/login").unwrap());
            }
            request.respond(response)?;
        }
        let failure = job.join().unwrap();
        assert_eq!(
            db.fail_listen(seq, failure)?,
            ListenFailureKind::UnknownOutcome
        );
        let rows = db.diagnostics()?;
        assert!(
            rows[0].reason.contains(expected),
            "expected {expected}, got {}",
            rows[0].reason
        );
        assert_eq!(rows[0].status, ListenStatus::Local);
        assert!(!rows[0].reason.contains("private-server-text"));
        assert!(db.claim_listen()?.is_none());
    }
    Ok(())
}
