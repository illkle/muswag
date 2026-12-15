use crate::{Art, Item, PAGE, Preferences, View, time};
use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender, unbounded};
use muswag_library::{
    player::{Player, Update},
    *,
};
use std::{
    fs,
    ops::Range,
    path::PathBuf,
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
    Preferences(Preferences),
    Session(String, String),
    Library(Vec<Playlist>, Vec<Item>, Vec<Change>),
    Results(String, Vec<Hit>),
    Status(String),
    Page(u64, usize, Box<Page>),
    Jump(u64, usize),
    Transport(Box<Transport>),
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
    Move(u64, u64),
    Seek(f64),
    Volume(u8, bool),
    Clear,
}
pub enum Request {
    Preferences(Preferences),
    AutoSync,
    LoginChecked(Result<Client>),
    Page(u64, View, usize, String),
    Search(String),
    Find(u64, String, String),
    Selection(String, Vec<Range<u32>>, Option<String>),
    Control(Control),
    Login(Credentials),
    Logout,
    Sync,
    Change(Change),
    Discard(String),
    Retry(String),
    Append(String, Vec<String>),
    Art(Art),
    Synced(Result<Snapshot>),
    Saved(String, Result<Vec<Playlist>>),
    Playback(u64, Update),
    Shutdown,
}
pub struct Worker {
    pub requests: Sender<Request>,
    join: Option<thread::JoinHandle<()>>,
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
        // Import a signed login once. The two previews never share a writable database.
        let gpui = root.join("native/muswag.db");
        legacy = Some(if gpui.try_exists()? {
            gpui
        } else {
            root.join("library.db")
        });
    }
    Ok((root.join("rune"), legacy))
}
fn run(events: Sender<Event>, tx: Sender<Request>, work: Receiver<Request>) -> Result<()> {
    let (root, legacy) = paths()?;
    let db = Library::open(&root, legacy.as_deref())?;
    let lock = fs::File::create(root.join("session.lock"))?;
    lock.try_lock()
        .context("Muswag is already running with this library")?;
    let (images, jobs) = async_channel::unbounded::<(Client, Art)>();
    for _ in 0..3 {
        let (jobs, out, path) = (jobs.clone(), events.clone(), root.join("covers"));
        thread::spawn(move || {
            while let Ok((client, art)) = jobs.recv_blocking() {
                let image = cover(&client, &art, &path);
                if out.try_send(Event::Image(art, image)).is_err() {
                    break;
                }
            }
        });
    }
    let mut state = State {
        db,
        events,
        tx,
        images,
        client: None,
        queue: Queue::default(),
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
        last_sync: Instant::now(),
    };
    state.restore()?;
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

fn cover(client: &Client, art: &Art, path: &std::path::Path) -> Option<image::RgbaImage> {
    let side = if art.large { 400 } else { 96 };
    let auth = client.credentials();
    let key = md5::compute(format!("{}\0{}\0{}", auth.url, auth.username, art.id));
    let file = path.join(format!("{key:x}-{side}.png"));
    if let Ok(img) = image::open(&file) {
        return Some(img.into_rgba8());
    }
    let bytes = client.cover(&art.id, side).ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?.thumbnail(side, side).into_rgba8();
    let _ = fs::create_dir_all(path);
    let _ = img.save(file);
    Some(img)
}

struct State {
    db: Library,
    events: Sender<Event>,
    tx: Sender<Request>,
    images: Sender<(Client, Art)>,
    client: Option<Client>,
    queue: Queue,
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
    last_sync: Instant,
}
impl State {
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
        let prefs: Preferences = self.db.load("preferences")?;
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
        self.library()?;
        self.transport()?;
        if self.client.is_some() {
            self.sync()?
        }
        Ok(())
    }
    fn persist(&self) -> Result<()> {
        self.db.save("queue", &self.queue)?;
        self.db.save("position", &self.position)?;
        self.db.save("volume", &(self.volume, self.muted))
    }
    fn library(&self) -> Result<()> {
        let artists = self.db.artists()?.iter().map(Item::portrait).collect();
        self.emit(Event::Library(
            self.db.playlists()?,
            artists,
            self.db.pending()?,
        ));
        Ok(())
    }
    fn sync(&mut self) -> Result<()> {
        if self.busy {
            return Ok(());
        }
        let client = self.client()?;
        self.busy = true;
        self.last_sync = Instant::now();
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
        self.library()?;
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
            .db
            .playlists()?
            .into_iter()
            .find(|p| p.id == id)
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
            Request::Preferences(p) => {
                let reset =
                    self.prefs.audio_device != p.audio_device || self.prefs.mpv_path != p.mpv_path;
                self.db.save("preferences", &p)?;
                self.prefs = p;
                if reset && self.player.is_some() {
                    self.session += 1;
                    self.player = None;
                    self.prefetched = None;
                    if self.playing {
                        self.play()?;
                        self.prefetch()?
                    }
                }
            }
            Request::AutoSync => {
                if self.client.is_some()
                    && self.prefs.interval > 0
                    && self.last_sync.elapsed().as_secs() / 60 >= self.prefs.interval
                {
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
                self.restore()?;
            }
            Request::Logout => {
                ensure!(!self.busy, "Please wait for sync to finish");
                ensure!(
                    self.db.pending()?.is_empty(),
                    "Resolve pending playlists before signing out"
                );
                self.db.logout()?;
                self.restore()?;
            }
            Request::Sync => self.sync()?,
            Request::Synced(snapshot) => {
                self.busy = false;
                self.emit(Event::Status(String::new()));
                self.db.replace(&snapshot?)?;
                self.library()?;
                self.transport()?;
            }
            Request::Change(edit) => self.edit(edit)?,
            Request::Append(id, ids) => self.append(id, ids)?,
            Request::Saved(id, result) => {
                self.busy = false;
                self.emit(Event::Status(String::new()));
                self.db.resolve(&id, &result?)?;
                self.library()?;
            }
            Request::Discard(id) => self.review(id, false)?,
            Request::Retry(id) => self.review(id, true)?,
            Request::Art(a) => {
                if self.images.try_send((self.client()?, a.clone())).is_err() {
                    self.emit(Event::Image(a, None))
                }
            }
            Request::Search(q) => {
                let hits = self.db.search(&q)?;
                self.emit(Event::Results(q, hits))
            }
            Request::Find(g, sort, text) => self.emit(Event::Jump(
                g,
                self.db.song_position(SongOrder::parse(&sort), &text)? as usize,
            )),
            Request::Page(g, v, start, order) => {
                let page = self.page(&v, start, &order)?;
                self.emit(Event::Page(g, start, Box::new(page)))
            }
            Request::Control(c) => self.control(c)?,
            Request::Selection(sort, ranges, playlist) => {
                let ids = self.db.song_ids(SongOrder::parse(&sort), ranges)?;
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
    fn page(&mut self, v: &View, start: usize, order: &str) -> Result<Page> {
        let mut page = Page::default();
        let data = match v {
            View::Songs(sort) => {
                let songs = self
                    .db
                    .song_page(
                        SongOrder::parse(sort),
                        FromSong::Offset(start as u32),
                        PAGE as u32,
                        true,
                    )?
                    .unwrap();
                page.total = songs.total.unwrap_or_default() as usize;
                songs.songs
            }
            View::Albums => {
                let (albums, total) = self.db.albums(order, start, PAGE)?;
                page.total = total;
                albums
            }
            View::Artists => self.db.artists()?,
            View::Album { id, .. } => {
                let (album, songs) = self.db.album(id)?;
                if let Some(a) = album {
                    page.metadata = metadata(&a);
                    page.detail = Some(Item::from(&a));
                }
                songs
            }
            View::Artist { id, .. } => {
                let songs = self.db.artist(id)?;
                for (i, s) in songs.iter().enumerate() {
                    if (i == 0 || s.album_id != songs[i - 1].album_id)
                        && let (Some(a), _) = self.db.album(&s.album_id)?
                    {
                        let mut item = Item::from(&a);
                        item.artist = metadata(&a);
                        page.releases.push((i, item));
                    }
                }
                songs
            }
            View::Playlist { id, .. } => {
                let Some(p) = self.db.playlists()?.into_iter().find(|p| p.id == *id) else {
                    return Ok(page);
                };
                let songs = self.db.tracks(&p.songs)?;
                page.metadata = p.comment;
                page.detail = Some(Item {
                    title: p.name,
                    artist: format!(
                        "{} songs • {}",
                        songs.len(),
                        time(songs.iter().map(|s| s.duration).sum())
                    ),
                    cover: songs.first().map(|r| r.cover.clone()).unwrap_or_default(),
                    ..Default::default()
                });
                songs
            }
        };
        page.total = page.total.max(data.len());
        page.rows = data.iter().map(Item::from).collect();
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
                    let mut item = Item::from(&rows.next()?);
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
                &self.prefs.mpv_path,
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
                } else {
                    self.page(&v, 0, "")?
                        .rows
                        .into_iter()
                        .map(|r| r.id)
                        .collect()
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
                } else {
                    self.play()?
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
                self.queue.select(key);
                load = true
            }
            Seek(seconds) => {
                self.position = seconds;
                if let Some(p) = &mut self.player {
                    p.seek(seconds)?
                }
            }
            Volume(n, muted) => {
                self.volume = n;
                self.muted = muted;
                if let Some(p) = &mut self.player {
                    p.volume(n, muted)?
                }
                self.db.save("volume", &(n, muted))?;
                return self.transport();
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
