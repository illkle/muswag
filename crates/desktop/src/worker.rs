mod playback;
mod playlist;
mod source;
use crate::covers;
use crate::{Art, Item, PAGE, Preferences, View, time};
use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender, unbounded};
use muswag_library::{
    player::{Player, Spectrum, Update},
    *,
};
use std::{
    collections::HashMap,
    fs,
    ops::Range,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Page {
    pub rows: Vec<Item>,
    pub total: usize,
    pub detail: Option<Item>,
    pub metadata: String,
    pub releases: Vec<(usize, Item)>,
    pub playlist_art: Vec<usize>,
}
#[derive(Default)]
pub struct Transport {
    pub now: Option<Item>,
    pub upcoming: Vec<Item>,
    pub queue_keys: Arc<[u64]>,
    pub manual_len: usize,
    pub source_name: String,
    pub has_more: bool,
    pub buffering: bool,
    pub download: Option<audio::DownloadProgress>,
    pub recovering: bool,
    pub shuffled: bool,
    pub volume: u8,
    pub muted: bool,
    pub playing: bool,
    pub position: f64,
}
pub enum Event {
    Engine(Option<Result<engine::Engine>>),
    EnginePath(String),
    MeterAvailable(bool),
    Installers(engine::Installers),
    SyncedAt(u64),
    Preferences(Preferences),
    Session(String, String),
    Features(ServerFeatures),
    Volume(u8, bool),
    Library(Arc<[Playlist]>, Vec<Item>, Vec<Change>),
    Playlists(Arc<[Playlist]>, Vec<Change>),
    PlaylistIssues(HashMap<String, String>),
    PlaylistRenamed(String, String),
    LoggingOut(bool),
    Results(String, Vec<Hit>),
    Status(String),
    Page(u64, usize, Box<Page>),
    Jump(u64, usize),
    Transport(Box<Transport>),
    QueuePage(Arc<[u64]>, usize, Vec<Item>),
    InsertQueued(u64, usize, Vec<String>),
    Skipped(Art),
    AlbumArt(std::collections::HashMap<String, String>),
    Image(Art, Option<image::RgbaImage>),
    Player(Update),
    Position(f64, Spectrum),
    SeekHandled(u64),
    Unplayable(String, bool),
    Error(String),
}
pub enum Control {
    Start(View, Option<usize>),
    Enqueue(Vec<String>, QueueGap),
    Toggle,
    Next,
    Previous,
    Shuffle(bool),
    Select(u64),
    Remove(Vec<u64>),
    Move(Vec<u64>, QueueGap),
    Seek(u64, f64),
    Volume(u8, bool),
    ClearManual,
}
pub enum Request {
    Discover(Option<String>),
    Discovered(u64, Option<String>, Result<engine::Engine>),
    AddAlbum(String, Option<String>, QueueGap),
    EnqueuePlaylist(String, QueueGap),
    QueuePage(Arc<[u64]>, usize),
    ExtendQueue(Arc<[u64]>),
    AppendQueued(Vec<u64>, String),
    DuplicateQueued(Vec<u64>, QueueGap),
    InsertQueued(u64, Vec<u64>, usize),
    AlbumSelection(String, Vec<Range<u32>>, Option<String>, QueueGap),
    Preferences(Preferences),
    AutoSync,
    LoginChecked(Result<(Client, ServerFeatures)>),
    Features(String, ServerFeatures),
    Page(u64, View, usize),
    PrepareSearch,
    Searched(u64, String, Arc<[Playlist]>, Result<Vec<Hit>>),
    Search(String),
    Find(u64, String, String),
    Selection(View, Vec<Range<u32>>, Option<String>, QueueGap),
    Control(Control),
    Login(Credentials),
    Logout,
    Sync,
    Change(Change),
    CreateQueued(Playlist, Vec<u64>),
    CreateSelected(Playlist, View, Vec<Range<u32>>, String),
    Order(Change, playlists::Operation),
    SyncLogout,
    DiscardLogout(Vec<Change>),
    Resolve(Change, bool),
    Retry(String),
    Append(String, Vec<String>),
    Art(Art, covers::Priority),
    Synced(Result<bool>),
    RefreshPlaylists,
    PlaylistsRefreshed(Result<Vec<Playlist>>),
    Inspected(String, Result<playlists::Remote>),
    Saved(String, Result<Option<String>>),
    FlushEdits,
    Playback(u64, u64, Update),
    Meter(bool),
    MeterReady(u64),
    Shutdown,
}
pub struct Worker {
    pub requests: Sender<Request>,
    join: Option<thread::JoinHandle<()>>,
}
#[cfg(any(test, feature = "snap"))]
pub fn test_worker() -> (Worker, Receiver<Request>) {
    let (requests, rx) = unbounded();
    (
        Worker {
            requests,
            join: None,
        },
        rx,
    )
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.requests.try_send(Request::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
pub fn connect() -> (Worker, Receiver<Event>) {
    let (events, rx) = unbounded();
    let (requests, work) = unbounded();
    let tx = requests.clone();
    let join = thread::spawn(move || {
        if let Err(e) = run(events.clone(), tx, work) {
            let _ = events.try_send(Event::Error(format!("{e:#}")));
        }
    });
    (
        Worker {
            requests,
            join: Some(join),
        },
        rx,
    )
}
fn paths() -> Result<(PathBuf, Option<PathBuf>)> {
    let custom = std::env::var_os("MUSWAG_HOME").map(PathBuf::from);
    let mut legacy = std::env::var_os("MUSWAG_IMPORT_DB").map(PathBuf::from);
    if let Some(root) = custom {
        return Ok((root, legacy));
    }
    let root = dirs::config_dir()
        .context("Cannot locate your application data")?
        .join("muswag");
    if legacy.is_none() {
        legacy = Some(root.join("library.db"))
    }
    Ok((root.join("native"), legacy))
}
fn run(events: Sender<Event>, tx: Sender<Request>, work: Receiver<Request>) -> Result<()> {
    let (root, legacy) = paths()?;
    let db = Library::open(&root, legacy.as_deref())?;
    let lock = fs::File::create(root.join("session.lock"))?;
    lock.try_lock()
        .context("Muswag is already running with this library")?;
    let images = covers::start(root.join("covers"), events.clone());
    let mut state = State::new(db, events, tx, images);
    state.audio = audio::AudioCache::open(&root).ok();
    state.restore()?;
    if state.audio.is_none() {
        state.emit(Event::Error(
            "Audio cache unavailable. Streaming directly from the server.".into(),
        ));
    }
    state.handle(Request::Discover(None))?;
    state.flush_edits()?;
    let timer = state.tx.downgrade();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(60));
            let Some(tx) = timer.upgrade() else { break };
            if tx.try_send(Request::AutoSync).is_err() {
                break;
            }
        }
    });
    while let Ok(request) = work.recv_blocking() {
        if matches!(request, Request::Shutdown) {
            state.persist()?;
            break;
        }
        if let Err(err) = state.handle(request) {
            state.emit(Event::Error(format!("{err:#}")));
        }
        if let Err(err) = state.flush_edits() {
            state.cancel_sync_logout();
            state.emit(Event::Error(format!("{err:#}")));
        }
    }
    Ok(())
}

struct State {
    search: crate::search::SearchWorker,
    db: Library,
    events: Sender<Event>,
    tx: Sender<Request>,
    images: Sender<covers::Job>,
    client: Option<Client>,
    queue: Queue,
    shuffled_source: Option<Vec<(usize, String)>>,
    engine: Option<engine::Engine>,
    probe: u64,
    player: Option<Player>,
    meter_visible: bool,
    meter_ready: bool,
    audio: Option<audio::AudioCache>,
    source: Option<audio::Source>,
    next_source: Option<audio::Source>,
    prefetched: Option<u64>,
    queue_keys: Arc<[u64]>,
    buffering: bool,
    recovering: bool,
    attempt: playback::Attempt,
    playing: bool,
    volume: u8,
    muted: bool,
    position: f64,
    seek: playback::SeekState,
    last_save: Instant,
    session: u64,
    busy: bool,
    reading_playlists: bool,
    writes: playlist::Writes,
    prefs: Preferences,
    last_sync: u64,
    playlists: Arc<[Playlist]>,
    layouts: HashMap<String, PlaylistLayout>,
    song_count: Option<u32>,
}
impl State {
    fn new(
        db: Library,
        events: Sender<Event>,
        tx: Sender<Request>,
        images: Sender<covers::Job>,
    ) -> Self {
        Self {
            search: Default::default(),
            db,
            events,
            tx,
            images,
            client: None,
            queue: Queue::default(),
            shuffled_source: None,
            engine: None,
            probe: 0,
            player: None,
            meter_visible: false,
            meter_ready: false,
            audio: None,
            source: None,
            next_source: None,
            prefetched: None,
            queue_keys: Arc::default(),
            buffering: false,
            recovering: false,
            attempt: Default::default(),
            playing: false,
            volume: 70,
            muted: false,
            position: 0.,
            seek: Default::default(),
            last_save: Instant::now(),
            session: 0,
            busy: false,
            reading_playlists: false,
            writes: Default::default(),
            prefs: Preferences::default(),
            last_sync: 0,
            playlists: Arc::default(),
            layouts: HashMap::new(),
            song_count: None,
        }
    }
    fn emit(&self, e: Event) {
        let _ = self.events.try_send(e);
    }
    fn client(&self) -> Result<Client> {
        self.client.clone().context("Please sign in")
    }
    fn resize_cache(&self, mb: u32) {
        let bytes = if self.client.is_some() {
            u64::from(mb) * 1_000_000
        } else {
            0
        };
        if let Some(cache) = &self.audio
            && cache.resize(bytes).is_err()
        {
            self.emit(Event::Error("Could not resize the audio cache".into()));
        }
    }
    fn restore(&mut self) -> Result<()> {
        self.writes = Default::default();
        self.player = None;
        self.source = None;
        self.next_source = None;
        self.prefetched = None;
        self.buffering = false;
        self.recovering = false;
        self.attempt = Default::default();
        self.seek = Default::default();
        self.playing = false;
        self.session += 1;
        self.client = self.db.credentials()?.map(Client::new).transpose()?;
        let mut prefs: Preferences = self.db.load("preferences")?;
        if self.client.is_some() && self.engine.is_some() && !prefs.setup_done {
            prefs.setup_done = true;
            self.db.save("preferences", &prefs)?;
        }
        self.last_sync = self.db.load("synced_at")?;
        self.emit(Event::SyncedAt(self.last_sync));
        self.resize_cache(prefs.audio_cache_mb);
        self.prefs = prefs.clone();
        self.emit(Event::Preferences(prefs));
        self.queue = self.db.load_queue()?;
        self.shuffled_source = None;
        self.position = self.db.load("position")?;
        (self.volume, self.muted) = self
            .db
            .load::<Option<(u8, bool)>>("volume")?
            .unwrap_or((70, false));
        let account = self.client.as_ref().map(|c| c.credentials());
        self.emit(Event::Session(
            account.map(|a| a.url.clone()).unwrap_or_default(),
            account.map(|a| a.username.clone()).unwrap_or_default(),
        ));
        if let Some(client) = self.client.clone() {
            if let Some(features) = self.db.load("server_features")? {
                self.emit(Event::Features(features));
            } else {
                // Older profiles and imported logins have no cached handshake.
                let tx = self.tx.clone();
                thread::spawn(move || {
                    if let Ok(features) = client.server_features() {
                        let _ = tx.try_send(Request::Features(
                            client.credentials().url.clone(),
                            features,
                        ));
                    }
                });
            }
        }
        self.emit(Event::AlbumArt(self.db.album_art()?));
        self.library()?;
        // Use the persisted source window on startup. Rebuilding a shuffled
        // library is only necessary at the boundary or on a catalog change.
        self.refresh_source(false)?;
        self.transport()?;
        if self.client.is_some() && (self.last_sync == 0 || self.sync_due()?) {
            self.sync()?
        }
        Ok(())
    }
    fn persist(&mut self) -> Result<()> {
        self.db
            .save_queue(&mut self.queue, self.position, (self.volume, self.muted))
    }
    fn library(&mut self) -> Result<()> {
        self.search.invalidate();
        self.queue_keys = Arc::default();
        self.song_count = None;
        let artists = self.db.artists()?.into_iter().map(Item::portrait).collect();
        self.refresh_playlists(self.db.playlists()?.into())?;
        self.emit(Event::Library(
            self.playlists.clone(),
            artists,
            self.db.pending()?,
        ));
        Ok(())
    }
    fn refresh_playlists(&mut self, playlists: Arc<[Playlist]>) -> Result<()> {
        self.playlists = playlists;
        self.layouts.clear();
        self.schedule_edits()
    }
    fn playlists(&mut self) -> Result<()> {
        let playlists = self.db.playlists()?;
        let changed = match self.queue.window.as_ref().map(|w| &w.source) {
            Some(SourceRef::Playlist(id)) => {
                self.playlists.iter().find(|p| &p.id == id)
                    != playlists.iter().find(|p| &p.id == id)
            }
            _ => false,
        };
        if changed {
            self.prepare_source_change()?;
        }
        self.refresh_playlists(playlists.into())?;
        if changed {
            self.refresh_source(true)?;
            self.persist()?;
            self.transport()?;
        }
        self.emit(Event::Playlists(self.playlists.clone(), self.db.pending()?));
        Ok(())
    }
    fn sync_due(&self) -> Result<bool> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        Ok(self.prefs.interval > 0
            && now.saturating_sub(self.last_sync) / 60 >= self.prefs.interval)
    }
    fn sync(&mut self) -> Result<()> {
        if self.busy || self.writes.running.is_some() {
            return Ok(());
        }
        let client = self.client()?;
        self.prepare_source_change()?;
        let mut writer = self.db.sync_connection()?;
        self.busy = true;
        self.sync_playlists()?;
        self.emit(Event::Status("Checking library…".into()));
        let (tx, events) = (self.tx.clone(), self.events.clone());
        thread::spawn(move || {
            let result = writer.sync_from(&client, |s| {
                let _ = events.try_send(Event::Status(s));
            });
            let _ = tx.try_send(Request::Synced(result));
        });
        Ok(())
    }
    fn sync_playlists(&mut self) -> Result<()> {
        if self.reading_playlists || self.writes.running.is_some() {
            return Ok(());
        }
        let client = self.client()?;
        self.reading_playlists = true;
        if !self.busy {
            self.emit(Event::Status("Reading playlists…".into()));
        }
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.try_send(Request::PlaylistsRefreshed(client.playlists()));
        });
        Ok(())
    }
    fn handle(&mut self, r: Request) -> Result<()> {
        match r {
            Request::Discover(choice) => {
                self.probe += 1;
                let id = self.probe;
                let manual = choice
                    .clone()
                    .unwrap_or_else(|| self.prefs.mpv_path.clone());
                let cached: String = if choice.is_none() {
                    self.db.load("last_mpv")?
                } else {
                    String::new()
                };
                self.emit(Event::Engine(None));
                let events = self.events.clone();
                let tx = self.tx.clone();
                thread::spawn(move || {
                    let result = if choice.as_ref().is_some_and(|p| !p.is_empty()) {
                        engine::check(std::path::Path::new(&manual), "Chosen manually").and_then(
                            |checked| {
                                if engine::has_override() {
                                    engine::discover("", "")
                                } else {
                                    Ok(checked)
                                }
                            },
                        )
                    } else {
                        engine::discover(&manual, &cached)
                    };
                    if result.is_err() {
                        let _ = events.try_send(Event::Installers(engine::Installers::detect()));
                    }
                    let candidate = result.as_ref().ok().cloned();
                    if tx.try_send(Request::Discovered(id, choice, result)).is_ok()
                        && candidate.is_some_and(|engine| engine.supports_meter())
                    {
                        let _ = tx.try_send(Request::MeterReady(id));
                    }
                });
            }
            Request::Discovered(id, choice, result) => {
                if id != self.probe {
                    return Ok(());
                }
                if let Ok(engine) = &result {
                    if engine.source != "Environment override"
                        && choice.as_ref().is_none_or(String::is_empty)
                        && self.prefs.mpv_path.is_empty()
                    {
                        self.db.save("last_mpv", &engine.path)?;
                    }
                    self.engine = Some(engine.clone());
                } else if choice.as_ref().is_some_and(|p| !p.is_empty()) {
                    self.emit(Event::Error(result.unwrap_err().to_string()));
                    self.emit(Event::Engine(Some(
                        self.engine.clone().context("mpv was not found"),
                    )));
                    return Ok(());
                } else {
                    self.engine = None;
                }
                // Persist a successful probe before the window can react to it.
                let ready = self.client.is_some() && self.engine.is_some();
                let mut path_changed = false;
                if choice.is_some() || (ready && !self.prefs.setup_done) {
                    let mut p = self.prefs.clone();
                    p.setup_done |= ready;
                    if let Some(path) = choice {
                        p.mpv_path = path;
                    }
                    self.db.save("preferences", &p)?;
                    path_changed = p.mpv_path != self.prefs.mpv_path;
                    self.prefs = p;
                    if path_changed {
                        self.emit(Event::EnginePath(self.prefs.mpv_path.clone()));
                    }
                }
                self.meter_ready = false;
                self.sync_meter();
                self.emit(Event::Engine(Some(result)));
                self.emit(Event::MeterAvailable(false));
                if path_changed {
                    self.restart_player()?;
                }
            }
            Request::AlbumSelection(order, ranges, playlist, before) => {
                let mut ids = Vec::new();
                for range in ranges {
                    let albums = self.db.albums(&order, range.start as usize, range.len())?.0;
                    for album in albums {
                        ids.extend(self.db.album_song_ids(&album.id)?);
                    }
                }
                if let Some(id) = playlist {
                    self.append(id, ids)?;
                } else {
                    self.control(Control::Enqueue(ids, before))?;
                }
            }
            Request::AddAlbum(album, playlist, before) => {
                let ids = self.db.album_song_ids(&album)?;
                if let Some(id) = playlist {
                    self.append(id, ids)?;
                } else {
                    self.control(Control::Enqueue(ids, before))?;
                }
            }
            Request::Preferences(mut p) => {
                // A theme or layout change may have crossed a probe in flight.
                // Only discovery writes the validated player path.
                p.mpv_path.clone_from(&self.prefs.mpv_path);
                p.setup_done |= self.prefs.setup_done;
                let reset = self.prefs.audio_device != p.audio_device;
                self.db.save("preferences", &p)?;
                if self.prefs.audio_cache_mb != p.audio_cache_mb {
                    self.resize_cache(p.audio_cache_mb);
                }
                self.prefs = p;
                if reset {
                    self.restart_player()?;
                }
            }
            Request::AutoSync => {
                if self.client.is_some() && self.sync_due()? {
                    self.sync()?
                }
            }
            Request::Login(auth) => {
                ensure!(
                    self.writes.running.is_none(),
                    "Wait for playlist sync to finish"
                );
                ensure!(
                    !self.busy && !self.reading_playlists,
                    "Please wait for sync to finish"
                );
                let client = Client::new(auth)?;
                self.emit(Event::Status("Checking login…".into()));
                if let Some(old) = &self.client {
                    let a = old.credentials();
                    let b = client.credentials();
                    ensure!(
                        a.username == b.username && a.url == b.url,
                        "Sign out before switching accounts"
                    );
                }
                self.busy = true;
                let tx = self.tx.clone();
                thread::spawn(move || {
                    let _ = tx.try_send(Request::LoginChecked(
                        client.server_features().map(|features| (client, features)),
                    ));
                });
            }
            Request::LoginChecked(result) => {
                self.busy = false;
                let (client, features) = result?;
                self.db.login(client.credentials())?;
                self.db.save("server_features", &features)?;
                self.db.save("synced_at", &0_u64)?;
                self.restore()?;
            }
            Request::Features(url, features) => {
                if self
                    .client
                    .as_ref()
                    .is_some_and(|c| c.credentials().url == url)
                {
                    self.db.save("server_features", &features)?;
                    self.emit(Event::Features(features));
                }
            }
            Request::Logout => self.logout(vec![])?,
            Request::SyncLogout => self.sync_logout()?,
            Request::DiscardLogout(expected) => self.logout(expected)?,
            Request::Sync | Request::RefreshPlaylists if self.writes.running.is_some() => {
                anyhow::bail!("Please wait for playlist changes to finish saving");
            }
            Request::Sync => self.sync()?,
            Request::RefreshPlaylists if self.busy => (),
            Request::RefreshPlaylists => self.sync_playlists()?,
            Request::PlaylistsRefreshed(remote) => {
                self.reading_playlists = false;
                if !self.busy {
                    self.emit(Event::Status(String::new()));
                }
                self.db.replace_playlists(&remote?)?;
                self.playlists()?;
            }
            Request::Synced(result) => {
                self.busy = false;
                self.emit(Event::Status(if self.reading_playlists {
                    "Reading playlists…".into()
                } else {
                    String::new()
                }));
                let changed = result?;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs();
                self.db.save("synced_at", &now)?;
                self.last_sync = now;
                self.emit(Event::SyncedAt(now));
                if changed {
                    self.emit(Event::AlbumArt(self.db.album_art()?));
                    self.library()?;
                    self.refresh_source(true)?;
                    self.persist()?;
                    self.transport()?;
                }
            }
            Request::Change(edit) => self.edit(edit)?,
            Request::Append(id, ids) => self.append(id, ids)?,
            Request::Order(edit, op) => self.order(edit, Some(op))?,
            Request::Inspected(id, result) => self.inspected(id, result)?,
            Request::Saved(id, result) => self.saved(id, result)?,
            Request::Resolve(edit, copy) => self.resolve_edit(edit, copy)?,
            Request::Retry(id) => self.retry_edit(id)?,
            Request::FlushEdits => self.schedule_edits()?,
            Request::CreateSelected(mut playlist, view, ranges, album_order) => {
                playlist.songs = match view {
                    View::Albums => {
                        let mut songs = vec![];
                        for range in ranges {
                            for album in self
                                .db
                                .albums(&album_order, range.start as usize, range.len())?
                                .0
                            {
                                songs.extend(self.db.album_song_ids(&album.id)?);
                            }
                        }
                        songs
                    }
                    View::Songs(sort) => self.db.song_ids(SongOrder::parse(&sort), ranges)?,
                    View::Playlist { id, .. } => self.playlist_ids(&id, ranges)?,
                    View::Artist { id, .. } => self.artist_selection(&id, ranges)?,
                    _ => {
                        let page = self.page(&view, 0)?;
                        ranges
                            .into_iter()
                            .flatten()
                            .filter_map(|i| page.rows.get(i as usize).map(|row| row.id.clone()))
                            .collect()
                    }
                };
                ensure!(!playlist.songs.is_empty(), "Selected songs have changed");
                self.edit(Change {
                    base: None,
                    local: Some(playlist),
                    attempted: false,
                })?;
            }
            Request::Art(a, priority) => {
                if self.client.as_ref().is_none_or(|client| {
                    self.images
                        .try_send(covers::Job {
                            client: client.clone(),
                            art: a.clone(),
                            priority,
                        })
                        .is_err()
                }) {
                    self.emit(Event::Image(a, None))
                }
            }
            Request::PrepareSearch => self.search.request(&self.db, &self.tx, None)?,
            Request::Search(q) => {
                self.search
                    .request(&self.db, &self.tx, Some((q, self.playlists.clone())))?
            }
            Request::Searched(revision, q, playlists, result) => {
                if self.search.current(revision) && Arc::ptr_eq(&playlists, &self.playlists) {
                    self.emit(Event::Results(q, result?))
                }
            }
            Request::Find(g, sort, text) => self.emit(Event::Jump(
                g,
                self.db.song_position(SongOrder::parse(&sort), &text)? as usize,
            )),
            Request::Page(g, v, start) => {
                let page = self.page(&v, start)?;
                self.emit(Event::Page(g, start, Box::new(page)));
            }
            Request::MeterReady(id) if id == self.probe && self.engine.is_some() => {
                self.meter_ready = true;
                self.emit(Event::MeterAvailable(true));
                self.sync_meter();
            }
            Request::Meter(visible) => {
                self.meter_visible = visible;
                self.sync_meter();
            }
            Request::Control(c) => self.control(c)?,
            Request::ExtendQueue(keys) if Arc::ptr_eq(&keys, &self.queue_keys) => {
                self.extend_queue()?;
                self.persist()?;
                self.transport()?;
            }
            Request::QueuePage(keys, start) if Arc::ptr_eq(&keys, &self.queue_keys) => {
                self.emit(Event::QueuePage(keys, start, self.queue_page(start)?));
            }
            Request::AppendQueued(keys, playlist) => {
                let ids = self.queue.selected_ids(&keys);
                if !ids.is_empty() {
                    self.append(playlist, ids)?;
                }
            }
            Request::CreateQueued(mut playlist, keys) => {
                playlist.songs = self.queue.selected_ids(&keys);
                ensure!(
                    !playlist.songs.is_empty(),
                    "Selected queue items have changed"
                );
                self.edit(Change {
                    base: None,
                    local: Some(playlist),
                    attempted: false,
                })?;
            }
            Request::EnqueuePlaylist(id, before) => {
                let ids = self.playlist_ids(&id, std::iter::once(0..u32::MAX).collect())?;
                self.control(Control::Enqueue(ids, before))?;
            }
            Request::Selection(view, ranges, playlist, before) => {
                let ids = match view {
                    View::Songs(sort) => self.db.song_ids(SongOrder::parse(&sort), ranges)?,
                    View::Playlist { id, .. } => self.playlist_ids(&id, ranges)?,
                    View::Artist { id, .. } => self.artist_selection(&id, ranges)?,
                    _ => bail!("Unsupported selection"),
                };
                if let Some(id) = playlist {
                    self.append(id, ids)?
                } else {
                    self.control(Control::Enqueue(ids, before))?
                }
            }
            Request::Playback(session, generation, u)
                if session == self.session
                    && self.player.as_ref().is_some_and(|p| {
                        matches!(u, Update::Exited) || p.generation() == generation
                    }) =>
            {
                self.playback(u)?
            }
            Request::DuplicateQueued(keys, before) => {
                self.control(Control::Enqueue(self.queue.selected_ids(&keys), before))?;
            }
            Request::InsertQueued(generation, keys, gap) => {
                self.emit(Event::InsertQueued(
                    generation,
                    gap,
                    self.queue.selected_ids(&keys),
                ));
            }
            _ => (),
        }
        Ok(())
    }
    fn playlist_layout(&mut self, id: &str) -> Result<Option<(&Playlist, &PlaylistLayout)>> {
        let Some(p) = self.playlists.iter().find(|p| p.id == id) else {
            return Ok(None);
        };
        if !self.layouts.contains_key(id) {
            self.layouts
                .insert(id.to_owned(), self.db.playlist_layout(p)?);
        }
        Ok(Some((p, &self.layouts[id])))
    }
    fn playlist_start(&mut self, id: &str, index: Option<usize>) -> Result<Option<usize>> {
        let (_, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        index
            .map(|i| {
                layout
                    .positions
                    .binary_search(&i)
                    .ok()
                    .context("This song is unavailable")
            })
            .transpose()
    }
    fn playlist_ids(&mut self, id: &str, ranges: Vec<Range<u32>>) -> Result<Vec<String>> {
        let (p, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        let mut ids = Vec::new();
        for r in ranges {
            let start = layout.positions.partition_point(|&i| i < r.start as usize);
            let end = layout.positions.partition_point(|&i| i < r.end as usize);
            ids.extend(
                layout.positions[start..end]
                    .iter()
                    .map(|&i| p.songs[i].clone()),
            );
        }
        Ok(ids)
    }
    fn artist_selection(&self, id: &str, ranges: Vec<Range<u32>>) -> Result<Vec<String>> {
        let (albums, _) = self.db.artist_albums(id)?;
        let mut songs = Vec::new();
        for i in ranges.into_iter().flatten() {
            if let Some(album) = albums.get(i as usize) {
                songs.extend(self.db.album_song_ids(&album.id)?);
            }
        }
        Ok(songs)
    }

    fn page(&mut self, v: &View, start: usize) -> Result<Page> {
        let mut page = Page::default();
        let data = match v {
            View::Songs(sort) => {
                let songs = self
                    .db
                    .song_page(
                        SongOrder::parse(sort),
                        FromSong::Offset(start as u32),
                        PAGE as u32,
                        self.song_count.is_none(),
                    )?
                    .unwrap();
                self.song_count = songs.total.or(self.song_count);
                page.total = self.song_count.unwrap_or_default() as usize;
                songs.songs
            }
            View::Albums => {
                let (albums, total) = self.db.albums(&self.prefs.album_order, start, PAGE)?;
                page.total = total;
                albums
            }
            View::Artists => self.db.artists()?,
            View::Album { id, .. } => {
                let (album, songs) = self.db.album(id)?;
                if let Some(a) = album {
                    page.metadata = metadata(&a);
                    page.detail = Some(Item::from(a));
                }
                songs
            }
            View::Artist { id, name } => {
                let (albums, own) = self.db.artist_albums(id)?;
                let mut artist = self.db.artist_info(id)?.unwrap_or_default();
                if artist.title.is_empty() {
                    artist.title.clone_from(name);
                }
                page.detail = Some(Item {
                    own_albums: own,
                    ..Item::from(artist)
                });
                page.metadata = [(own, "album"), (albums.len() - own, "appearance")]
                    .into_iter()
                    .filter(|(count, _)| *count > 0)
                    .map(|(count, kind)| {
                        format!("{count} {kind}{}", if count == 1 { "" } else { "s" })
                    })
                    .collect::<Vec<_>>()
                    .join(" • ");
                if albums.is_empty() {
                    page.metadata = "No albums in the synced local library.".into();
                }
                albums
            }
            View::Discography { id, .. } => {
                let songs = self.db.artist(id)?;
                for (i, s) in songs.iter().enumerate() {
                    if (i == 0 || s.album_id != songs[i - 1].album_id)
                        && let Some(a) = self.db.album_info(&s.album_id)?
                    {
                        let release_info = metadata(&a);
                        let mut item = Item::from(a);
                        item.release_info = release_info;
                        page.releases.push((i, item));
                    }
                }
                songs
            }
            View::Playlist { id, .. } => {
                let Some((p, layout)) = self.playlist_layout(id)? else {
                    return Ok(page);
                };
                page.total = p.songs.len();
                if start == 0 {
                    page.playlist_art = layout
                        .artwork
                        .iter()
                        .map(|i| layout.positions[*i])
                        .collect();
                    page.metadata = p.comment.clone();
                    let mut summary = format!(
                        "{} {} • {}",
                        page.total,
                        if page.total == 1 { "song" } else { "songs" },
                        time(layout.seconds)
                    );
                    if p.readonly {
                        if !p.owner.is_empty() {
                            summary.push_str(&format!(" • by {}", p.owner));
                        }
                        summary.push_str(" • read-only");
                    }
                    if page.total != layout.positions.len() {
                        summary.push_str(&format!(
                            " • {} unavailable",
                            page.total - layout.positions.len()
                        ));
                    }
                    page.detail = Some(Item {
                        title: p.name.clone(),
                        artist: summary,
                        ..Default::default()
                    });
                }
                let ids: Vec<_> = p.songs.iter().skip(start).take(PAGE).cloned().collect();
                let mut available = self.db.tracks(&ids)?.into_iter().peekable();
                page.rows = ids
                    .into_iter()
                    .map(|id| {
                        if let Some(row) = available.next_if(|song| song.id == id) {
                            Item::from(row)
                        } else {
                            Item {
                                id,
                                title: "Unavailable song".into(),
                                unavailable: true,
                                ..Default::default()
                            }
                        }
                    })
                    .collect();
                return Ok(page);
            }
        };
        page.total = page.total.max(data.len());
        page.rows = data.into_iter().map(Item::from).collect();
        for (index, (start, album)) in page.releases.iter().enumerate() {
            let end = page
                .releases
                .get(index + 1)
                .map_or(page.rows.len(), |r| r.0);
            let tracks = &mut page.rows[*start..end];
            if tracks.iter().all(|song| song.artist == album.artist) {
                for song in tracks {
                    song.hide_credit = true;
                }
            }
        }
        Ok(page)
    }
}
fn display_release(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = date.split('-');
    let year = parts.next().unwrap_or_default();
    let Some(month) = parts
        .next()
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|m| m.checked_sub(1))
        .and_then(|i| MONTHS.get(i))
    else {
        return year.into();
    };
    match parts.next().and_then(|d| d.parse::<u8>().ok()) {
        Some(day) => format!("{year} {month} {day}"),
        None => format!("{year} {month}"),
    }
}
fn metadata(a: &Record) -> String {
    [
        display_release(&a.release),
        if a.count == 1 {
            "1 song".into()
        } else {
            format!("{} songs", a.count)
        },
        time(a.duration),
        a.genre.clone(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" • ")
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn state(dir: &std::path::Path) -> Result<(State, Receiver<Event>)> {
        let db = Library::open(dir, None)?;
        let (events, rx) = unbounded();
        Ok((State::new(db, events, unbounded().0, unbounded().0), rx))
    }
    #[test]
    fn refresh_failures_do_not_discard_successful_parallel_results() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut state, events) = state(dir.path())?;
        let remote = Playlist {
            id: "p".into(),
            name: "New".into(),
            ..Default::default()
        };
        state.busy = true;
        state.reading_playlists = true;
        assert!(
            state
                .handle(Request::Synced(Err(anyhow::anyhow!("bad album"))))
                .is_err()
        );
        assert_eq!(state.last_sync, 0);
        assert!(state.reading_playlists);
        assert!(state.handle(Request::Logout).is_err());
        state.handle(Request::PlaylistsRefreshed(Ok(vec![remote.clone()])))?;
        assert!(!state.reading_playlists);
        assert_eq!(state.db.playlists()?, std::slice::from_ref(&remote));
        assert!(
            !std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Library(..)))
        );

        state.busy = true;
        state.reading_playlists = true;
        assert!(
            state
                .handle(Request::PlaylistsRefreshed(Err(anyhow::anyhow!(
                    "bad playlist"
                ))))
                .is_err()
        );
        assert!(state.busy);
        state.handle(Request::Synced(Ok(true)))?;
        assert!(state.last_sync > 0);
        assert!(
            std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Library(..)))
        );
        assert_eq!(state.db.playlists()?, [remote]);
        Ok(())
    }

    #[test]
    fn artist_profile_lists_albums_but_shuffles_tracks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut state, _) = state(dir.path())?;
        let album = |id: &str, artist: &str| Record {
            id: id.into(),
            artist_id: artist.into(),
            ..Default::default()
        };
        let song = |id: &str, album: &str, artist: &str| Record {
            id: id.into(),
            album_id: album.into(),
            artist_id: artist.into(),
            ..Default::default()
        };
        state.db.replace(&Snapshot {
            albums: vec![album("a", "artist"), album("b", "other")],
            songs: vec![
                song("1", "a", "artist"),
                song("2", "b", "artist"),
                song("3", "b", "other"),
            ],
            ..Default::default()
        })?;
        let view = View::Artist {
            id: "artist".into(),
            name: "Credited name".into(),
        };
        let page = state.page(&view, 0)?;
        assert_eq!(page.metadata, "1 album • 1 appearance");
        let detail = page.detail.unwrap();
        assert_eq!(detail.title, "Credited name");
        assert_eq!(detail.own_albums, 1);
        assert_eq!(page.rows[1].id, "b");
        assert_eq!(
            state.artist_selection("artist", std::iter::once(1..2).collect())?,
            ["2", "3"]
        );
        state.start_source(view, None)?;
        let mut ids = std::iter::once(state.queue.current.as_ref().unwrap())
            .chain(state.queue.upcoming())
            .map(|song| song.id.as_str())
            .collect::<Vec<_>>();
        ids.sort();
        assert_eq!(ids, ["1", "2"]);
        Ok(())
    }

    #[test]
    fn playlist_pages_keep_full_order_artwork_duration_and_pending_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let songs: Vec<_> = (0..205)
            .map(|i| Record {
                id: i.to_string(),
                album_id: format!("a{}", i / 60),
                duration: 2.,
                ..Default::default()
            })
            .collect();
        let mut ids: Vec<_> = songs.iter().map(|r| r.id.clone()).collect();
        ids.insert(100, "99".into());
        let mut playlist = Playlist {
            id: "mix".into(),
            name: "Mix".into(),
            songs: ids.clone(),
            ..Default::default()
        };
        playlist.songs.insert(1, "missing".into());
        s.db.replace(&Snapshot {
            songs,
            playlists: vec![playlist.clone()],
            ..Default::default()
        })?;
        s.library()?;
        let view = View::Playlist {
            id: "mix".into(),
            name: "Mix".into(),
        };
        let first = s.page(&view, 0)?;
        assert_eq!(first.total, 207);
        assert!(first.rows[1].unavailable);
        assert!(s.playlist_start("mix", Some(1)).is_err());
        assert_eq!(s.playlist_start("mix", Some(2))?, Some(1));
        assert_eq!(first.rows.len(), PAGE);
        assert_eq!(first.playlist_art, [0, 61, 122, 182]);
        assert_eq!(
            first.detail.unwrap().artist,
            "207 songs • 6:52 • 1 unavailable"
        );
        assert_eq!(s.page(&view, PAGE)?.rows[0].id, "99");
        assert_eq!(s.page(&view, 2 * PAGE)?.rows.len(), 7);
        assert_eq!(
            s.playlist_ids("mix", vec![100..102, 206..210])?,
            ["99", "99", "204"]
        );
        assert_eq!(
            s.playlist_ids("mix", std::iter::once(0..u32::MAX).collect())?,
            ids
        );
        let mut local = playlist.clone();
        local.songs.reverse();
        s.db.enqueue_edit(
            Change {
                base: Some(playlist),
                local: Some(local),
                attempted: false,
            },
            None,
        )?;
        s.playlists()?;
        assert_eq!(s.page(&view, 0)?.rows[0].id, "204");
        Ok(())
    }

    #[test]
    fn song_count_is_shared_between_pages_and_reset_on_refresh() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, _events) = state(dir.path())?;
        let mut data = Snapshot::default();
        for n in 0..=PAGE {
            data.songs.push(Record {
                id: n.to_string(),
                ..Default::default()
            });
        }
        s.db.replace(&data)?;
        s.library()?;
        assert_eq!(s.page(&View::songs(), 0)?.total, PAGE + 1);
        assert_eq!(s.page(&View::songs(), PAGE)?.total, PAGE + 1);
        s.db.replace(&Snapshot::default())?;
        s.library()?;
        assert_eq!(s.page(&View::songs(), 0)?.total, 0);
        Ok(())
    }
    #[test]
    fn manual_mpv_choice_survives_a_stale_preferences_write_and_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        let auth = Credentials::new("http://127.0.0.1:1", "fixture", "fixture")?;
        s.db.login(&auth)?;
        let stale = Preferences {
            interval: 0,
            ..Default::default()
        };
        s.db.save("preferences", &stale)?;
        // This profile has synced before and automatic refresh is off.
        s.db.save("synced_at", &1_u64)?;
        s.restore()?;
        assert!(!s.busy);
        while events.try_recv().is_ok() {}
        let path = dir.path().join("mpv");
        let choice = path.to_string_lossy().to_string();
        let engine = engine::Engine {
            path,
            version: "0.42.0".into(),
            source: "Chosen manually",
        };
        s.handle(Request::Discovered(0, Some(choice.clone()), Ok(engine)))?;
        assert!(matches!(events.try_recv(),Ok(Event::EnginePath(p)) if p==choice));
        assert!(matches!(events.try_recv(), Ok(Event::Engine(Some(Ok(_))))));
        s.handle(Request::Preferences(Preferences {
            queue_open: true,
            ..stale
        }))?;
        drop(s);
        let (mut restored, _) = state(dir.path())?;
        restored.restore()?;
        assert!(restored.prefs.setup_done && restored.prefs.queue_open);
        assert_eq!(restored.prefs.mpv_path, choice);
        assert!(!restored.busy);
        Ok(())
    }

    #[test]
    fn seeking_updates_only_the_position() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut s, events) = state(dir.path())?;
        s.queue.start(vec!["track".into()], Some(0));
        let key = s.queue.current.as_ref().unwrap().key;
        s.control(Control::Seek(key, 7.5))?;
        assert!(matches!(events.try_recv(), Ok(Event::Position(7.5, _))));
        assert!(matches!(events.try_recv()?, Event::SeekHandled(k) if k == key));
        s.control(Control::Seek(key + 1, 42.))?;
        assert!(events.is_empty());
        assert_eq!(s.db.load::<f64>("position")?, 7.5);
        assert!(s.db.load::<Option<Queue>>("queue")?.is_none());
        Ok(())
    }
}
