use crate::{Kind, Record};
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

fn list<'a>(v: &'a Value, k: &str) -> Result<&'a [Value]> {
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

/// Keep the listing order and publish only a complete read. Bound parallel
/// requests independently of the size of the music collection.
fn read_playlists(
    ids: &[String],
    read: impl Fn(&str) -> Result<Playlist> + Sync,
) -> Result<Vec<Playlist>> {
    let batch = |group: &[String]| group.iter().map(|id| read(id)).collect::<Result<Vec<_>>>();
    if ids.len() < 2 {
        return batch(ids);
    }
    std::thread::scope(|scope| {
        let jobs = ids
            .chunks(ids.len().div_ceil(4))
            .map(|group| scope.spawn(move || batch(group)))
            .collect::<Vec<_>>();
        let mut result = Vec::with_capacity(ids.len());
        for job in jobs {
            result.extend(
                job.join()
                    .map_err(|_| anyhow::anyhow!("Playlist reader stopped unexpectedly"))??,
            );
        }
        Ok(result)
    })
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
    fn post(&self, method: &str, params: &[(&str, &str)]) -> Result<ureq::Body> {
        let r = self
            .http
            .post(self.url(method))
            .send_form(self.auth().into_iter().chain(params.iter().copied()))
            .with_context(|| {
                format!("{method} failed. Check your connection and server address")
            })?;
        ensure!(
            r.status().is_success(),
            "Unexpected server response. Check your server address"
        );
        Ok(r.into_body())
    }
    fn json(&self, method: &str, params: &[(&str, &str)]) -> Result<Value> {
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
        let (mut snapshot, _) = self.download(None, &progress)?;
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

    pub(crate) fn download(
        &self,
        baseline: Option<HashMap<String, String>>,
        progress: &impl Fn(String),
    ) -> Result<(Snapshot, HashSet<String>)> {
        let mut result = Snapshot::default();
        progress("Reading artists…".into());
        let artists = self.json("getArtists", &[])?;
        ensure!(artists["artists"].is_object(), "Incomplete artist list");
        for index in list(&artists["artists"], "index")? {
            for a in list(index, "artist")? {
                result.artists.push(Record::parse(a, Kind::Artist)?);
            }
        }
        let mut ids = HashSet::new();
        loop {
            progress(format!("Reading albums… {}", ids.len()));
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
        let mut unchanged = HashSet::new();
        let mut tracks = if baseline.is_some() {
            HashMap::new()
        } else {
            self.all_tracks(!ids.is_empty(), progress)?
        };
        for album in &mut result.albums {
            if let Some(old) = &baseline
                && old.get(&album.id) == Some(&serde_json::to_string(&album)?)
            {
                unchanged.insert(album.id.clone());
                continue;
            }
            let mut rows = tracks.remove(&album.id).unwrap_or_default();
            if rows.is_empty() || rows.len() != album.count {
                progress(format!("Reading album… {}", album.title));
                let body = self.json("getAlbum", &[("id", &album.id)])?;
                ensure!(body["album"].is_object(), "Missing album during sync");
                rows = list(&body["album"], "song")?
                    .iter()
                    .map(|s| Record::parse(s, Kind::Song))
                    .collect::<Result<_>>()?;
            }
            ensure!(
                album.count == 0 || !rows.is_empty(),
                "Missing songs for {}",
                album.title
            );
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
        Ok((result, unchanged))
    }
    fn all_tracks(
        &self,
        has_albums: bool,
        progress: &impl Fn(String),
    ) -> Result<HashMap<String, Vec<Record>>> {
        let mut tracks: HashMap<String, Vec<Record>> = HashMap::new();
        let mut seen = HashSet::new();
        let mut offset = 0;
        loop {
            progress(format!("Reading songs… {offset}"));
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
                Err(_) if offset == 0 && has_albums => break,
                other => other?,
            };
            ensure!(
                response["searchResult3"].is_object(),
                "Incomplete song list"
            );
            let songs = list(&response["searchResult3"], "song")?;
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
            if before == seen.len() {
                break;
            }
            offset += songs.len();
        }
        Ok(tracks)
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
    let readers = std::sync::Mutex::new(HashSet::new());
    let playlists = read_playlists(&ids, |id| {
        readers.lock().unwrap().insert(std::thread::current().id());
        Ok(Playlist {
            id: id.into(),
            ..Default::default()
        })
    })?;
    assert_eq!(readers.into_inner().unwrap().len(), 4);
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
