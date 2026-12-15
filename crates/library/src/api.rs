use crate::Record;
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
    pub songs: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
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
fn playlist(v: &Value) -> Result<Playlist> {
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
    Ok(Playlist {
        id,
        name: text(v, "name"),
        comment: text(v, "comment"),
        public: v["public"].as_bool().unwrap_or(false),
        songs,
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
        self.json("ping", &[])?;
        Ok(())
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
    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let body = self.json("getPlaylists", &[])?;
        list(&body["playlists"], "playlist")?
            .iter()
            .map(|p| {
                let detail = self.json("getPlaylist", &[("id", &text(p, "id"))])?;
                playlist(&detail["playlist"])
            })
            .collect()
    }
    /// The caller has persisted an ambiguous attempt. Inspect the remote state before
    /// deciding whether the write still needs to happen. A renamed or deleted remote
    /// playlist must never be recreated implicitly.
    pub fn reconcile(&self, mut edit: Change) -> Result<Vec<Playlist>> {
        let remote = self.playlists()?;
        let current = remote.iter().find(|p| p.id == edit.id());
        if edit.base.is_none() {
            ensure!(
                !remote
                    .iter()
                    .any(|p| edit.local.as_ref().is_some_and(|l| p.name == l.name)),
                "A playlist with that name exists. Check it before choosing the server version"
            );
        }
        if current == edit.local.as_ref() {
            return Ok(remote);
        }
        ensure!(
            current == edit.base.as_ref(),
            "Playlist changed remotely. Check it before choosing the server version"
        );
        edit.attempted = false;
        self.apply(&edit)?;
        self.playlists()
    }
    /// Always check the server before writing. A lost response must never repeat an append.
    pub fn apply(&self, edit: &Change) -> Result<()> {
        ensure!(!edit.attempted, "Check the previous write before retrying");
        if let Some(base) = &edit.base {
            let current = self.json("getPlaylist", &[("id", &base.id)])?;
            ensure!(
                playlist(&current["playlist"])? == *base,
                "Playlist changed on the server. Review your edits"
            );
        }
        match (&edit.base, &edit.local) {
            (None, Some(p)) => {
                let mut args = vec![("name", p.name.as_str())];
                args.extend(p.songs.iter().map(|id| ("songId", id.as_str())));
                let created = self.json("createPlaylist", &args)?;
                if !p.comment.is_empty() || p.public {
                    let id = text(&created["playlist"], "id");
                    ensure!(!id.is_empty(), "Server did not return the new playlist ID");
                    let mut fields = vec![("playlistId", id.as_str()), ("comment", &p.comment)];
                    if p.public {
                        fields.push(("public", "true"));
                    }
                    self.json("updatePlaylist", &fields)?;
                }
            }
            (Some(p), None) => {
                self.json("deletePlaylist", &[("id", &p.id)])?;
            }
            (Some(base), Some(p)) => {
                let mut args = vec![("playlistId", base.id.as_str()), ("name", &p.name)];
                if base.comment != p.comment {
                    args.push(("comment", &p.comment))
                }
                if base.public != p.public {
                    args.push(("public", if p.public { "true" } else { "false" }));
                }
                let prefix = base
                    .songs
                    .iter()
                    .zip(&p.songs)
                    .take_while(|(a, b)| a == b)
                    .count();
                let remove = (prefix..base.songs.len())
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>();
                args.extend(remove.iter().map(|i| ("songIndexToRemove", i.as_str())));
                args.extend(
                    p.songs[prefix..]
                        .iter()
                        .map(|i| ("songIdToAdd", i.as_str())),
                );
                self.json("updatePlaylist", &args)?;
            }
            _ => bail!("Empty playlist edit"),
        }
        Ok(())
    }
    pub fn sync(&self, progress: impl Fn(String)) -> Result<Snapshot> {
        let mut result = Snapshot::default();
        progress("Reading artists…".into());
        let artists = self.json("getArtists", &[])?;
        for index in list(&artists["artists"], "index")? {
            for a in list(index, "artist")? {
                result.artists.push(Record::parse(a)?);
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
                let album = Record::parse(a)?;
                if ids.insert(album.id.clone()) {
                    result.albums.push(album);
                }
            }
            ensure!(
                ids.len() > before,
                "The server repeated an album page. Try syncing again"
            );
        }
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
                Err(_) if offset == 0 && !ids.is_empty() => break,
                other => other?,
            };
            let songs = list(&response["searchResult3"], "song")?;
            let before = seen.len();
            for s in songs {
                let record = Record::parse(s)?;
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
        for album in &mut result.albums {
            let mut rows = tracks.remove(&album.id).unwrap_or_default();
            if rows.is_empty() || rows.len() != album.count {
                let body = self.json("getAlbum", &[("id", &album.id)])?;
                ensure!(body["album"].is_object(), "Missing album during sync");
                rows = list(&body["album"], "song")?
                    .iter()
                    .map(Record::parse)
                    .collect::<Result<_>>()?;
            }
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
        progress("Reading playlists…".into());
        result.playlists = self.playlists()?;
        Ok(result)
    }
}
