mod discovery;
mod messages;
mod pages;
mod personal;
mod playback;
mod playlist;
mod selection;
mod session;
mod source;
mod sync;
#[cfg(test)]
mod tests;

use crate::covers;
use crate::{Art, Item, PAGE, Preferences, SongList, View, time};
use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender, unbounded};
pub use messages::{Control, Event, Page, PlayFrom, Request, Transport};
use muswag_library::{
    personal::{Counts, FavoriteIndex, FavoriteOrder, Media, Resource, Stars},
    player::{Player, Spectrum, Update},
    *,
};
use selection::Destination;
use std::{
    collections::HashMap,
    fs,
    ops::Range,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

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
pub fn connect(profile: Option<PathBuf>) -> (Worker, Receiver<Event>) {
    let (events, rx) = unbounded();
    let (requests, work) = unbounded();
    let tx = requests.clone();
    let join = thread::spawn(move || {
        if let Err(e) = run(events.clone(), tx, work, profile) {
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
fn run(
    events: Sender<Event>,
    tx: Sender<Request>,
    work: Receiver<Request>,
    profile: Option<PathBuf>,
) -> Result<()> {
    let (root, legacy) = match profile {
        Some(root) => (root, None),
        None => paths()?,
    };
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
            "Audio cache unavailable. Playing without disk storage.".into(),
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
    personal: personal::Personal,
    search: crate::search::SearchWorker,
    db: Library,
    events: Sender<Event>,
    tx: Sender<Request>,
    images: Sender<covers::Command>,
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
    preloads: Vec<audio::Source>,
    prefetched: Option<[Option<u64>; 2]>,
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
        images: Sender<covers::Command>,
    ) -> Self {
        Self {
            personal: Default::default(),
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
            preloads: Vec::new(),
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
    fn handle(&mut self, r: Request) -> Result<()> {
        match r {
            Request::Discover(choice) => self.discover(choice)?,
            Request::Discovered(id, choice, result) => self.discovered(id, choice, result)?,
            Request::Preferences(p) => self.save_preferences(p)?,

            Request::OpenPersonal(v, force) => self.open_personal(v, force)?,
            Request::SetStar(kind, id, wanted) => self.set_star(kind, id, wanted)?,
            Request::Personal(epoch, msg) => {
                if self.personal.epoch == epoch {
                    self.handle_personal(msg)?
                }
            }
            Request::Login(auth) => self.login(auth)?,
            Request::LoginChecked(result) => self.login_checked(result)?,
            Request::Features(url, features) => self.save_features(url, features)?,
            Request::Logout => self.logout(vec![])?,
            Request::SyncLogout => self.sync_logout()?,
            Request::DiscardLogout(expected, pending) => self.logout_all(expected, pending)?,
            Request::ResolvePersonal(issue, retry) => self.resolve_personal(issue, retry)?,

            Request::CheckServer(id) => {
                let client = self.client()?;
                let events = self.events.clone();
                thread::spawn(move || {
                    let _ = events.try_send(Event::ServerChecked(id, client.ping().is_ok()));
                });
            }
            Request::AutoSync => {
                self.retry_personal()?;
                if self.client.is_some() && self.sync_due()? {
                    self.sync()?
                }
            }
            Request::Sync | Request::RefreshPlaylists if self.writes.running.is_some() => {
                anyhow::bail!("Please wait for playlist changes to finish saving");
            }
            Request::Sync => {
                self.retry_personal()?;
                self.sync()?;
            }
            Request::RefreshPlaylists if self.busy => (),
            Request::RefreshPlaylists => self.sync_playlists()?,
            Request::PlaylistsRefreshed(remote) => self.playlists_refreshed(remote)?,
            Request::Synced(result) => self.synced(result)?,

            Request::Change(edit) => self.edit(edit)?,
            Request::Append(id, ids) => self.append(id, ids)?,
            Request::Order(edit, op) => self.order(edit, Some(op))?,
            Request::Inspected(id, result) => self.inspected(id, result)?,
            Request::Saved(id, result) => self.saved(id, result)?,
            Request::Resolve(edit, copy) => self.resolve_edit(edit, copy)?,
            Request::Retry(id) => self.retry_edit(id)?,
            Request::FlushEdits => self.schedule_edits()?,

            Request::AddAlbum(album, playlist, before) => self.select_groups(
                Media::Album,
                vec![album],
                Destination::Add(playlist, before),
            )?,
            Request::Selection(rows, playlist, before) => {
                self.select_rows(rows, Destination::Add(playlist, before))?
            }
            Request::CreateSelected(playlist, rows) => {
                self.select_rows(rows, Destination::Create(playlist))?
            }

            Request::ClearCovers(session) => {
                self.images
                    .try_send(covers::Command::Clear(session))
                    .map_err(|_| anyhow::anyhow!("Artwork cache is unavailable"))?;
            }
            Request::Art(a, priority) => {
                if self.client.as_ref().is_none_or(|client| {
                    self.images
                        .try_send(covers::Command::Load(covers::Job {
                            client: client.clone(),
                            art: a.clone(),
                            priority,
                        }))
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
            Request::FavoriteArtists(session) => {
                let artists = self
                    .db
                    .favorite_artists()?
                    .into_iter()
                    .map(Item::portrait)
                    .collect();
                self.emit(Event::FavoriteArtists(session, artists));
            }
            Request::LocateSong(g, order, id) => {
                if let Some(i) = self.db.song_offset(order, &id)? {
                    self.emit(Event::Jump(g, i))
                }
            }
            Request::Find(g, list, text) => {
                let index = match list {
                    SongList::All(sort) => self.db.song_position(sort, &text)? as usize,
                    SongList::Favorites(sort) => self
                        .personal
                        .filtered(&self.db, FavoriteOrder::Songs(sort))?
                        .position(&text),
                    SongList::ByDateAdded { descending } => self
                        .personal
                        .filtered(&self.db, FavoriteOrder::SongsByDate { descending })?
                        .position(&text),
                };
                self.emit(Event::Jump(g, index))
            }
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
            Request::Playback(session, generation, u)
                if session == self.session
                    && self.player.as_ref().is_some_and(|p| {
                        matches!(u, Update::Exited) || p.generation() == generation
                    }) =>
            {
                self.playback(u)?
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
            // The run loop handles shutdown. Other unmatched replies are stale.
            Request::Shutdown
            | Request::MeterReady(_)
            | Request::Playback(..)
            | Request::ExtendQueue(_)
            | Request::QueuePage(..) => (),
        }
        Ok(())
    }
}
