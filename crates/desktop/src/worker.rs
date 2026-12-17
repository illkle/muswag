use crate::covers;
use crate::{Art, Item, PAGE, Preferences, View, time};
use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender, unbounded};
use muswag_library::{
    player::{Player, Update},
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
    pub manual: Vec<Item>,
    pub upcoming: Vec<Item>,
    pub shuffled: bool,
    pub volume: u8,
    pub muted: bool,
    pub playing: bool,
    pub position: f64,
}
pub enum Event {
    Engine(Option<Result<engine::Engine>>),
    EnginePath(String),
    SyncedAt(u64),
    Preferences(Preferences),
    Session(String, String),
    Volume(u8, bool),
    Library(Arc<[Playlist]>, Vec<Item>, Vec<Change>),
    Playlists(Arc<[Playlist]>, Vec<Change>),
    Results(String, Vec<Hit>),
    Status(String),
    Page(u64, usize, Box<Page>),
    Jump(u64, usize),
    Transport(Box<Transport>),
    Skipped(Art),
    AlbumArt(std::collections::HashMap<String, String>),
    Image(Art, Option<image::RgbaImage>),
    Player(Update),
    Error(String),
}
pub enum Control {
    Start(View, Option<usize>),
    Enqueue(Vec<String>),
    Toggle,
    Next,
    Previous,
    Shuffle(bool),
    Select(u64),
    Remove(u64),
    Move(u64, Option<u64>),
    Seek(f64),
    Volume(u8, bool),
    Clear,
}
pub enum Request {
    Discover(Option<String>),
    Discovered(u64, Option<String>, Result<engine::Engine>),
    AddAlbum(String, Option<String>),
    AlbumSelection(String, Vec<Range<u32>>, Option<String>),
    Preferences(Preferences),
    AutoSync,
    LoginChecked(Result<Client>),
    Page(u64, View, usize),
    PrepareSearch,
    Search(String),
    Find(u64, String, String),
    Selection(View, Vec<Range<u32>>, Option<String>),
    Control(Control),
    Login(Credentials),
    Logout,
    Sync,
    Change(Change),
    Discard(String),
    Retry(String),
    Append(String, Vec<String>),
    Art(Art, covers::Priority),
    Synced(Result<Snapshot>),
    Saved(String, Result<Vec<Playlist>>),
    Playback(u64, Update),
    Shutdown,
}
pub struct Worker {
    pub requests: Sender<Request>,
    join: Option<thread::JoinHandle<()>>,
}
#[cfg(test)]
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
    state.restore()?;
    state.handle(Request::Discover(None))?;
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
    }
    Ok(())
}

struct State {
    db: Library,
    events: Sender<Event>,
    tx: Sender<Request>,
    images: Sender<covers::Job>,
    client: Option<Client>,
    queue: Queue,
    engine: Option<engine::Engine>,
    probe: u64,
    player: Option<Player>,
    prefetched: Option<u64>,
    playing: bool,
    volume: u8,
    muted: bool,
    position: f64,
    last_save: Instant,
    session: u64,
    busy: bool,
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
            db,
            events,
            tx,
            images,
            client: None,
            queue: Queue::default(),
            engine: None,
            probe: 0,
            player: None,
            prefetched: None,
            playing: false,
            volume: 70,
            muted: false,
            position: 0.,
            last_save: Instant::now(),
            session: 0,
            busy: false,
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
    fn restore(&mut self) -> Result<()> {
        self.player = None;
        self.prefetched = None;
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
        self.prefs = prefs.clone();
        self.emit(Event::Preferences(prefs));
        self.queue = self.db.load("queue")?;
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
        self.emit(Event::AlbumArt(self.db.album_art()?));
        self.library()?;
        self.transport()?;
        if self.client.is_some() && (self.last_sync == 0 || self.sync_due()?) {
            self.sync()?
        }
        Ok(())
    }
    fn persist(&self) -> Result<()> {
        self.db.save("queue", &self.queue)?;
        self.db.save("position", &self.position)?;
        self.db.save("volume", &(self.volume, self.muted))
    }
    fn library(&mut self) -> Result<()> {
        self.song_count = None;
        let artists = self.db.artists()?.into_iter().map(Item::portrait).collect();
        self.refresh_playlists()?;
        self.emit(Event::Library(
            self.playlists.clone(),
            artists,
            self.db.pending()?,
        ));
        Ok(())
    }
    fn refresh_playlists(&mut self) -> Result<()> {
        self.playlists = self.db.playlists()?.into();
        self.layouts.clear();
        Ok(())
    }
    fn playlists(&mut self) -> Result<()> {
        self.refresh_playlists()?;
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
        if self.busy {
            return Ok(());
        }
        let client = self.client()?;
        self.busy = true;

        let (tx, events) = (self.tx.clone(), self.events.clone());
        thread::spawn(move || {
            let result = client.sync(|s| {
                let _ = events.try_send(Event::Status(s));
            });
            let _ = tx.try_send(Request::Synced(result));
        });
        Ok(())
    }
    fn edit(&mut self, mut change: Change) -> Result<()> {
        ensure!(!self.busy, "Wait for the current sync to finish");
        let client = self.client()?;
        if let Some(old) = self
            .db
            .pending()?
            .into_iter()
            .find(|c| c.id() == change.id())
        {
            ensure!(
                !old.attempted,
                "Review the pending write in server settings first"
            );
            change.base = old.base;
        }
        let id = change.id().to_owned();
        change.attempted = true;
        self.db.stage(&change)?;
        self.playlists()?;
        self.busy = true;
        self.emit(Event::Status("Saving playlist…".into()));
        let tx = self.tx.clone();
        thread::spawn(move || {
            change.attempted = false;
            let result = client
                .apply(&change)
                .and_then(|_| client.playlists())
                .context("Playlist needs review in server settings");
            let _ = tx.try_send(Request::Saved(id, result));
        });
        Ok(())
    }
    fn append(&mut self, id: String, ids: Vec<String>) -> Result<()> {
        let p = self
            .playlists
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .context("Playlist missing")?;
        let mut local = p.clone();
        local.songs.extend(ids);
        self.edit(Change {
            base: Some(p),
            local: Some(local),
            attempted: false,
        })
    }
    fn review(&mut self, id: String, retry: bool) -> Result<()> {
        ensure!(!self.busy, "Wait for sync to finish");
        let client = self.client()?;
        let edit = self
            .db
            .pending()?
            .into_iter()
            .find(|c| c.id() == id)
            .context("No pending edits")?;
        self.busy = true;
        self.emit(Event::Status("Checking server playlists…".into()));
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = if retry {
                client.reconcile(edit)
            } else {
                client.playlists()
            };
            let _ = tx.try_send(Request::Saved(id, result));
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
                    let _ = tx.try_send(Request::Discovered(id, choice, result));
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
                self.emit(Event::Engine(Some(result)));
                if path_changed {
                    self.restart_player()?;
                }
            }
            Request::AlbumSelection(order, ranges, playlist) => {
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
                    self.control(Control::Enqueue(ids))?;
                }
            }
            Request::AddAlbum(album, playlist) => {
                let ids = self.db.album_song_ids(&album)?;
                if let Some(id) = playlist {
                    self.append(id, ids)?;
                } else {
                    self.control(Control::Enqueue(ids))?;
                }
            }
            Request::Preferences(mut p) => {
                // A theme or layout change may have crossed a probe in flight.
                // Only discovery writes the validated player path.
                p.mpv_path.clone_from(&self.prefs.mpv_path);
                p.setup_done |= self.prefs.setup_done;
                let reset = self.prefs.audio_device != p.audio_device;
                self.db.save("preferences", &p)?;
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
                ensure!(!self.busy, "Please wait for sync to finish");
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
                    let _ = tx.try_send(Request::LoginChecked(client.ping().map(|_| client)));
                });
            }
            Request::LoginChecked(result) => {
                self.busy = false;
                let client = result?;
                self.db.login(client.credentials())?;
                self.db.save("synced_at", &0_u64)?;
                self.restore()?;
            }
            Request::Logout => {
                ensure!(!self.busy, "Please wait for sync to finish");
                ensure!(
                    self.db.pending()?.is_empty(),
                    "Resolve pending playlists before signing out"
                );
                self.db.logout()?;
                // Theme, setup and playback settings belong to the device.
                self.db.save("preferences", &self.prefs)?;
                self.restore()?;
            }
            Request::Sync => self.sync()?,
            Request::Synced(snapshot) => {
                self.busy = false;
                self.emit(Event::Status(String::new()));
                self.db.replace(&snapshot?)?;
                self.emit(Event::AlbumArt(self.db.album_art()?));
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs();
                self.db.save("synced_at", &now)?;
                self.last_sync = now;
                self.emit(Event::SyncedAt(now));
                self.library()?;
                self.transport()?;
            }
            Request::Change(edit) => self.edit(edit)?,
            Request::Append(id, ids) => self.append(id, ids)?,
            Request::Saved(id, result) => {
                self.busy = false;
                self.emit(Event::Status(String::new()));
                self.db.resolve(&id, &result?)?;
                self.playlists()?;
            }
            Request::Discard(id) => self.review(id, false)?,
            Request::Retry(id) => self.review(id, true)?,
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
            Request::PrepareSearch => self.db.prepare_search(),
            Request::Search(q) => {
                let hits = self.db.search_with_playlists(&q, &self.playlists)?;
                self.emit(Event::Results(q, hits))
            }
            Request::Find(g, sort, text) => self.emit(Event::Jump(
                g,
                self.db.song_position(SongOrder::parse(&sort), &text)? as usize,
            )),
            Request::Page(g, v, start) => {
                let page = self.page(&v, start)?;
                self.emit(Event::Page(g, start, Box::new(page)));
            }
            Request::Control(c) => self.control(c)?,
            Request::Selection(view, ranges, playlist) => {
                let ids = match view {
                    View::Songs(sort) => self.db.song_ids(SongOrder::parse(&sort), ranges)?,
                    View::Playlist { id, .. } => self.playlist_ids(&id, ranges)?,
                    _ => bail!("Unsupported selection"),
                };
                if let Some(id) = playlist {
                    self.append(id, ids)?
                } else {
                    self.control(Control::Enqueue(ids))?
                }
            }
            Request::Playback(session, u) if session == self.session => self.playback(u)?,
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
    fn playlist_ids(&mut self, id: &str, ranges: Vec<Range<u32>>) -> Result<Vec<String>> {
        let (p, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        let mut ids = Vec::new();
        for r in ranges {
            let end = (r.end as usize).min(layout.positions.len());
            if let Some(positions) = layout.positions.get(r.start as usize..end) {
                ids.extend(positions.iter().map(|&i| p.songs[i].clone()));
            }
        }
        Ok(ids)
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
            View::Artist { id, .. } => {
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
                page.total = layout.positions.len();
                if start == 0 {
                    page.playlist_art = layout.artwork.clone();
                    page.metadata = p.comment.clone();
                    page.detail = Some(Item {
                        title: p.name.clone(),
                        artist: format!("{} songs • {}", page.total, time(layout.seconds)),
                        ..Default::default()
                    });
                }
                let positions = layout.positions.get(start..).unwrap_or_default();
                let ids: Vec<_> = positions
                    .iter()
                    .take(PAGE)
                    .map(|&i| p.songs[i].clone())
                    .collect();
                self.db.tracks(ids)?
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
    fn transport(&self) -> Result<()> {
        let rows = |slots: Vec<&Occurrence>| -> Result<Vec<Item>> {
            let items = self.db.tracks(slots.iter().map(|s| &s.id))?;
            let mut rows = items.into_iter().peekable();
            Ok(slots
                .into_iter()
                .filter_map(|s| {
                    if rows.peek()?.id != s.id {
                        return None;
                    }
                    let mut item = Item::from(rows.next()?);
                    item.key = s.key;
                    Some(item)
                })
                .collect())
        };
        self.emit(Event::Transport(Box::new(Transport {
            now: rows(self.queue.current.iter().collect())?.pop(),
            manual: rows(self.queue.manual.iter().collect())?,
            upcoming: rows(self.queue.upcoming().take(100).collect())?,
            shuffled: self.queue.shuffled,
            playing: self.playing,
            volume: self.volume,
            muted: self.muted,
            position: self.position,
        })));
        Ok(())
    }
    fn prefetch(&mut self) -> Result<()> {
        if self.player.is_none() || self.queue.current.is_none() {
            return Ok(());
        }
        let next = self
            .queue
            .manual
            .front()
            .or_else(|| self.queue.upcoming().next());
        let key = next.map(|i| i.key);
        if key != self.prefetched {
            let url = next.map(|i| self.client()?.stream(&i.id)).transpose()?;
            if let Some(p) = &mut self.player {
                p.prefetch(url.as_deref())?
            }
            self.prefetched = key;
        }
        Ok(())
    }
    fn restart_player(&mut self) -> Result<()> {
        if self.player.take().is_some() {
            self.session += 1;
            self.prefetched = None;
            if self.playing {
                self.play()?;
                self.prefetch()?;
            }
        }
        Ok(())
    }
    fn play(&mut self) -> Result<()> {
        self.prefetched = None;
        self.playing = false;
        let Some(current) = &self.queue.current else {
            if let Some(player) = &mut self.player {
                player.stop()?
            }
            return Ok(());
        };
        let url = self.client()?.stream(&current.id)?;
        if self.player.is_none() {
            self.session += 1;
            let tx = self.tx.clone();
            let generation = self.session;
            let audio = std::env::var("MUSWAG_AUDIO_DEVICE")
                .unwrap_or_else(|_| self.prefs.audio_device.clone());
            self.player = Some(Player::with_path(
                self.engine
                    .as_ref()
                    .context("Open Playback engine to check mpv")?
                    .path
                    .to_str()
                    .context("Invalid mpv path")?,
                &audio,
                move |update| {
                    let _ = tx.try_send(Request::Playback(generation, update));
                },
            )?);
        }
        let player = self.player.as_mut().unwrap();
        player.volume(self.volume, self.muted)?;
        player.load(&url, self.position)?;
        self.playing = true;
        Ok(())
    }
    fn playback(&mut self, u: Update) -> Result<()> {
        match u {
            Update::Position(pos) => {
                self.position = pos;
                if self.last_save.elapsed() > Duration::from_secs(3) {
                    self.db.save("position", &pos)?;
                    self.last_save = Instant::now();
                }
            }
            Update::Pause(p) => self.playing = !p && self.queue.current.is_some(),
            Update::Ended => {
                self.queue.advance();
                self.position = 0.;
                let next = self.queue.current.as_ref().map(|o| o.key);
                if next.is_some() && next == self.prefetched.take() {
                    self.playing = true;
                } else {
                    self.play()?
                }
                self.prefetch()?;
                self.persist()?;
                return self.transport();
            }
            Update::Exited | Update::Error => {
                self.playing = false;
                self.session += 1;
                self.player = None;
                self.transport()?;
                bail!("Playback stopped. Check mpv and your server connection")
            }
            _ => (),
        }
        self.emit(Event::Player(u));
        Ok(())
    }
    fn control(&mut self, c: Control) -> Result<()> {
        use Control::*;
        let mut load = false;
        match c {
            Start(v, index) => {
                let ids = if let View::Songs(sort) = v {
                    self.db.song_ids(
                        SongOrder::parse(&sort),
                        std::iter::once(0..u32::MAX).collect(),
                    )?
                } else if let View::Album { id, .. } = v {
                    self.db.album_song_ids(&id)?
                } else if let View::Playlist { id, .. } = v {
                    self.playlist_ids(&id, std::iter::once(0..u32::MAX).collect())?
                } else {
                    self.page(&v, 0)?.rows.into_iter().map(|r| r.id).collect()
                };
                ensure!(
                    !ids.is_empty() && index.is_none_or(|i| i < ids.len()),
                    "No songs in this view"
                );
                self.queue.start(ids, index);
                load = true;
            }
            Toggle => {
                if self.queue.current.is_none() {
                    self.queue.advance();
                    load = true
                } else if let Some(p) = &mut self.player {
                    p.pause(self.playing)?;
                    self.playing = !self.playing;
                    self.emit(Event::Player(Update::Pause(!self.playing)));
                    return Ok(());
                } else {
                    self.play()?;
                    self.prefetch()?;
                    self.emit(Event::Player(Update::Pause(false)));
                    return Ok(());
                }
            }
            Next => {
                self.queue.advance();
                load = true
            }
            Previous => {
                if self.position > 3. {
                    return self.control(Seek(0.));
                }
                self.queue.previous();
                load = true
            }
            Select(key) => {
                if self
                    .queue
                    .current
                    .as_ref()
                    .is_some_and(|item| item.key == key)
                {
                    return self.control(Seek(0.));
                }
                if !self.queue.select(key) {
                    return Ok(());
                }
                load = true
            }
            Seek(seconds) => {
                if let Some(p) = &mut self.player {
                    p.seek(seconds)?
                }
                self.position = seconds;
                self.db.save("position", &seconds)?;
                self.last_save = Instant::now();
                self.emit(Event::Player(Update::Position(seconds)));
                return Ok(());
            }
            Volume(n, muted) => {
                self.volume = n;
                self.muted = muted;
                if let Some(p) = &mut self.player {
                    p.volume(n, muted)?
                }
                self.db.save("volume", &(n, muted))?;
                self.emit(Event::Volume(n, muted));
                return Ok(());
            }
            Enqueue(ids) => self.queue.enqueue(ids),
            Remove(key) => self.queue.remove(key),
            Move(key, before) => self.queue.move_before(key, before),
            Shuffle(on) => self.queue.shuffle(on),
            Clear => self.queue.manual.clear(),
        }
        if load {
            self.position = 0.;
            self.play()?
        }
        self.prefetch()?;
        self.persist()?;
        self.transport()
    }
}
fn metadata(a: &Record) -> String {
    [
        a.release.clone(),
        format!("{} songs", a.count),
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
    fn state(dir: &std::path::Path) -> Result<(State, Receiver<Event>)> {
        let db = Library::open(dir, None)?;
        let (events, rx) = unbounded();
        Ok((State::new(db, events, unbounded().0, unbounded().0), rx))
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
        assert_eq!(first.total, 206);
        assert_eq!(first.rows.len(), PAGE);
        assert_eq!(first.playlist_art, [0, 60, 121, 181]);
        assert_eq!(first.detail.unwrap().artist, "206 songs • 6:52");
        assert_eq!(s.page(&view, PAGE)?.rows[0].id, "99");
        assert_eq!(s.page(&view, 2 * PAGE)?.rows.len(), 6);
        assert_eq!(
            s.playlist_ids("mix", vec![99..101, 205..210])?,
            ["99", "99", "204"]
        );
        assert_eq!(
            s.playlist_ids("mix", std::iter::once(0..u32::MAX).collect())?,
            ids
        );
        let mut local = playlist.clone();
        local.songs.reverse();
        s.db.stage(&Change {
            base: Some(playlist),
            local: Some(local),
            attempted: true,
        })?;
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
        s.control(Control::Seek(7.5))?;
        assert!(matches!(
            events.try_recv(),
            Ok(Event::Player(Update::Position(7.5)))
        ));
        assert_eq!(s.db.load::<f64>("position")?, 7.5);
        assert!(s.db.load::<Option<Queue>>("queue")?.is_none());
        Ok(())
    }
}
