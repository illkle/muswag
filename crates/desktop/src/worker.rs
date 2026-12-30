mod discovery;
#[cfg(windows)]
mod media;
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
mod undo;

use crate::covers;
use crate::{Art, Item, PAGE, Preferences, QueueRows, QueueTail, SongList, View, time};
use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender, unbounded};
pub use messages::{Control, Event, Page, PlayFrom, Request, Transport};
use muswag_library::{
    personal::{Counts, FavoriteIndex, FavoriteOrder, Media, Resource, Stars},
    player::{Player, Remote, Spectrum, Update},
    *,
};
use selection::Destination;
use std::{
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

pub struct Worker {
    pub requests: Sender<Request>,
    join: Option<thread::JoinHandle<()>>,
    launcher: Option<Launcher>,
}

// Spawning a helper can fail under resource pressure. Return the error to the
// command handler while the session and its queues are still usable.
pub(crate) fn background(name: &'static str, job: impl FnOnce() + Send + 'static) -> Result<()> {
    #[cfg(test)]
    if tests::FAIL_JOB.get() == name {
        anyhow::bail!("Cannot start {name}");
    }
    thread::Builder::new()
        .name(name.into())
        .spawn(job)
        .with_context(|| format!("Cannot start {name}"))?;
    Ok(())
}
#[cfg(any(test, feature = "snap"))]
pub fn test_worker() -> (Worker, Receiver<Request>) {
    let (requests, rx) = unbounded();
    (
        Worker {
            requests,
            join: None,
            launcher: None,
        },
        rx,
    )
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(join) = self.stop() {
            let _ = join.join();
        }
    }
}
struct Launcher {
    events: Sender<Event>,
    profile: Option<PathBuf>,
    navigation: Arc<Navigation>,
}

// Rune already rejects outdated replies. Skip their reads as well so rapid
// navigation doesn't queue expensive discographies ahead of playback controls.
#[derive(Default)]
struct Navigation {
    view: AtomicU64,
    find: AtomicU64,
}

impl Navigation {
    fn stale(&self, request: &Request) -> bool {
        match request {
            Request::Page(g, ..) => *g < self.view.load(Relaxed),
            Request::LocateSong(g, ..) | Request::Find(g, ..) => *g < self.find.load(Relaxed),
            _ => false,
        }
    }
}

impl Launcher {
    fn launch(&self) -> (Sender<Request>, Option<thread::JoinHandle<()>>) {
        let (requests, work) = unbounded();
        let tx = requests.clone();
        let events = self.events.clone();
        let profile = self.profile.clone();
        let navigation = self.navigation.clone();
        let join = match thread::Builder::new()
            .name("library".into())
            .spawn(move || {
                if let Err(e) = run(events.clone(), tx, work, profile, navigation) {
                    let _ = events.try_send(Event::Error(format!("{e:#}")));
                }
            }) {
            Ok(join) => Some(join),
            Err(e) => {
                let _ = self.events.try_send(Event::Error(format!(
                    "Cannot start the library worker. {e}"
                )));
                None
            }
        };
        (requests, join)
    }
}

impl Worker {
    pub(super) fn stop(&mut self) -> Option<thread::JoinHandle<()>> {
        let join = self.join.take()?;
        let _ = self.requests.try_send(Request::Shutdown);
        Some(join)
    }

    pub(super) fn navigated(&self, view: u64, find: u64) {
        if let Some(launcher) = &self.launcher {
            launcher.navigation.view.store(view, Relaxed);
            launcher.navigation.find.store(find, Relaxed);
        }
    }

    // Reuse the window's reply channel but never replay commands or network
    // callbacks that were sent to a failed session.
    pub(super) fn restart(&mut self) {
        if let Some(launcher) = &self.launcher
            && self.requests.is_closed()
        {
            (self.requests, self.join) = launcher.launch();
        }
    }
}

pub fn connect(profile: Option<PathBuf>) -> (Worker, Receiver<Event>) {
    let (events, rx) = unbounded();
    let launcher = Launcher {
        events,
        profile,
        navigation: Arc::default(),
    };
    let (requests, join) = launcher.launch();
    (
        Worker {
            requests,
            join,
            launcher: Some(launcher),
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
    navigation: Arc<Navigation>,
) -> Result<()> {
    let (root, legacy) = match profile {
        Some(root) => (root, None),
        None => paths()?,
    };
    let _session = Library::lock_session(&root)?;
    let db = Library::open(&root, legacy.as_deref()).context("Cannot open the local library")?;
    let images = covers::start(root.join("covers"), events.clone());
    let mut state = State::new(db, events, tx, images);
    state.navigation = navigation;
    state.cache.unopened = Some(root);
    let publication = state.db.publication_lock();
    let startup = publication.lock().unwrap_or_else(|e| e.into_inner());
    state.restore()?;
    state.dispatch(Request::Discover(None));
    drop(startup);
    let timer = state.tx.downgrade();
    if let Err(error) = background("sync-timer", move || {
        loop {
            thread::sleep(Duration::from_secs(60));
            let Some(tx) = timer.upgrade() else { break };
            if tx.try_send(Request::AutoSync).is_err() {
                break;
            }
        }
    }) {
        state.emit(Event::Error(format!("{error:#}")));
    }
    state.process(work)
}

#[derive(Default)]
struct Deferred {
    requests: Vec<Request>,
    notified: bool,
    checkpoint: bool,
    listens: Vec<personal::PendingListen>,
}

impl Request {
    fn changes_queue(&self) -> bool {
        matches!(
            self,
            Self::Control(_) | Self::ExtendQueue(_) | Self::EnqueuePlaylist(..)
        )
    }
}

impl Deferred {
    fn ready(&self, request: &Request) -> bool {
        match request {
            #[cfg(windows)]
            Request::MediaCommands => true,
            Request::Playback(..)
            | Request::MeterReady(_)
            | Request::Meter(_)
            | Request::Art(..)
            | Request::Search(_)
            | Request::Searched(..)
            | Request::PrepareSearch
            | Request::Page(..)
            | Request::QueuePage(..)
            | Request::Find(..)
            | Request::LocateSong(..)
            | Request::Control(Control::Volume { .. } | Control::Seek(..)) => true,
            // Resolve occurrence keys and visible ranges now. The handler
            // checks the resulting edit or enqueue again with stable IDs.
            Request::AppendQueued(..)
            | Request::CreateQueued(..)
            | Request::InsertQueued(..)
            | Request::DuplicateQueued(..)
            | Request::CreateSelected(..)
            | Request::Selection(..)
            | Request::AddAlbum(..) => true,
            _ => request.changes_queue() && self.queue_ready(request),
        }
    }

    // Keep queue operations in order. Only wait for a pending library edit
    // when it can affect the source of the new queue.
    fn queue_ready(&self, request: &Request) -> bool {
        let playlist = match request {
            Request::EnqueuePlaylist(id, _)
            | Request::Control(Control::Start(View::Playlist { id, .. }, _)) => Some(id.as_str()),
            _ => None,
        };
        self.requests.iter().all(|earlier| match earlier {
            Request::Logout | Request::DiscardLogout(..) | Request::SyncLogout => false,
            // The undo stack covers both lists. A later queue removal must
            // never overtake a deferred deletion or its matching undo.
            Request::UndoRemoval => false,
            Request::Order(_, playlists::Operation::Remove(_))
                if matches!(
                    request,
                    Request::Control(Control::Remove(_) | Control::ClearManual)
                ) =>
            {
                false
            }
            Request::SetStar(Media::Song, ..) => !matches!(
                request,
                Request::Control(Control::Start(View::Songs(list), _)) if list.favorites()
            ),
            Request::Change(c) | Request::Order(c, _) | Request::Resolve(c, _) => {
                playlist != Some(c.id())
            }
            Request::Append(id, _) => playlist != Some(id.as_str()),
            _ => !earlier.changes_queue(),
        })
    }
}

impl State {
    fn process(&mut self, work: Receiver<Request>) -> Result<()> {
        let publication = self.db.publication_lock();
        while let Ok(request) = work.recv_blocking() {
            let shutdown = matches!(request, Request::Shutdown);
            // Both bulk writers send a completion request after dropping the
            // lock, even on failure. Shutdown must drain without that wakeup.
            let mut guard = if shutdown {
                publication.lock().unwrap_or_else(|e| e.into_inner())
            } else {
                match publication.try_lock() {
                    Ok(guard) => guard,
                    Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => {
                        self.during_publication(request);
                        continue;
                    }
                }
            };
            if let Some(deferred) = self.deferred.take() {
                for listen in deferred.listens {
                    if let Err(e) = self.store_listen(listen) {
                        self.emit(Event::Error(format!("{e:#}")));
                    }
                }
                if deferred.checkpoint
                    && let Err(e) = self.persist()
                {
                    self.emit(Event::Error(format!("{e:#}")));
                }
                if deferred.notified {
                    self.emit(Event::Status(if self.busy {
                        "Saving library…".into()
                    } else if self.reading_playlists {
                        "Reading playlists…".into()
                    } else {
                        String::new()
                    }));
                }
                for pending in deferred.requests {
                    self.dispatch(pending);
                }
            }
            if shutdown {
                guard.close();
                return self.persist();
            }
            self.dispatch(request);
        }
        Ok(())
    }

    fn during_publication(&mut self, request: Request) {
        self.deferred.get_or_insert_with(Default::default);
        if let Err(e) = self.handle(request) {
            self.emit(Event::Error(format!("{e:#}")));
        }
    }

    fn dispatch(&mut self, request: Request) {
        let failure: fn(anyhow::Error) -> Event = match request {
            Request::Sync { .. } | Request::Synced(_) => Event::catalog_failed,
            Request::RefreshPlaylists | Request::PlaylistsRefreshed(_) => Event::playlists_failed,
            _ => |error| Event::Error(format!("{error:#}")),
        };
        if let Err(err) = self.handle(request) {
            self.emit(failure(err));
        }
        if let Err(err) = self.flush_edits() {
            self.cancel_sync_logout();
            self.emit(Event::Error(format!("{err:#}")));
        }
    }

    fn defer_checkpoint(&mut self) -> bool {
        if let Some(pending) = &mut self.deferred {
            pending.checkpoint = true;
            return true;
        }
        false
    }
}

struct State {
    navigation: Arc<Navigation>,
    deferred: Option<Deferred>,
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
    #[cfg(windows)]
    media: Option<media::Session>,
    meter_visible: bool,
    meter_ready: bool,
    audio: Option<audio::AudioCache>,
    cache: session::CacheMaintenance,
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
    removals: Vec<undo::Removal>,
    prefs: Preferences,
    last_sync: u64,
    playlists: Arc<[Playlist]>,
    layouts: HashMap<String, PlaylistLayout>,
    song_count: Option<u32>,
    song_cursor: Option<pages::Cursor>,
}
impl State {
    fn new(
        db: Library,
        events: Sender<Event>,
        tx: Sender<Request>,
        images: Sender<covers::Command>,
    ) -> Self {
        Self {
            navigation: Arc::default(),
            deferred: None,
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
            #[cfg(windows)]
            media: None,
            meter_visible: false,
            meter_ready: false,
            audio: None,
            cache: Default::default(),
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
            removals: Vec::new(),
            prefs: Preferences::default(),
            last_sync: 0,
            playlists: Arc::default(),
            layouts: HashMap::new(),
            song_count: None,
            song_cursor: None,
        }
    }
    fn emit(&self, e: Event) {
        #[cfg(windows)]
        if let Some(session) = &self.media {
            session.publish(self, &e);
        }
        let _ = self.events.try_send(e);
    }
    fn handle(&mut self, r: Request) -> Result<()> {
        if self.navigation.stale(&r) {
            return Ok(());
        }
        if let Some(pending) = &mut self.deferred
            && !pending.ready(&r)
        {
            let notify = !pending.notified
                && matches!(
                    r,
                    Request::SetStar(..)
                        | Request::Change(_)
                        | Request::Order(..)
                        | Request::Append(..)
                );
            pending.notified |= notify;
            pending.requests.push(r);
            if notify {
                self.emit(Event::Status("Changes waiting for library update…".into()));
            }
            return Ok(());
        }
        match r {
            Request::Discover(choice) => self.discover(choice)?,
            Request::Discovered(id, choice, result) => self.discovered(id, choice, result)?,
            Request::Preferences(p) => self.save_preferences(p)?,
            Request::RetryAudioCache { timer } => self.retry_cache(timer),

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
                let events = self.events.clone();
                let check = self.client().and_then(|client| {
                    background("server-check", move || {
                        let _ = events.try_send(Event::ServerChecked(id, client.ping().is_ok()));
                    })
                });
                if check.is_err() {
                    self.emit(Event::ServerChecked(id, false));
                }
            }
            Request::AutoSync => {
                self.retry_personal()?;
                if self.client.is_some()
                    && self.sync_due()?
                    && let Err(error) = self.sync(false)
                {
                    self.emit(Event::catalog_failed(error));
                }
            }
            Request::Sync { .. } | Request::RefreshPlaylists if self.writes.running.is_some() => {
                anyhow::bail!("Please wait for playlist changes to finish saving");
            }
            Request::Sync { force } => {
                self.retry_personal()?;
                self.sync(force)?;
            }
            Request::RefreshPlaylists if self.busy => (),
            Request::RefreshPlaylists => self.sync_playlists()?,
            Request::PlaylistsRefreshed(remote) => self.playlists_refreshed(remote)?,
            Request::Synced(result) => self.synced(result)?,

            Request::Change(edit) => self.edit(edit)?,
            Request::Append(id, ids) => self.append(id, ids)?,
            Request::Order(edit, op) => self.order(edit, Some(op))?,
            Request::UndoRemoval => self.undo_removal()?,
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
                if self
                    .images
                    .try_send(covers::Command::Clear(session))
                    .is_err()
                {
                    self.emit(Event::CoversCleared(session, false));
                }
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
            Request::Search(q) => self.search.request(
                &self.db,
                &self.tx,
                Some((crate::search::Query::Quick(q), self.playlists.clone())),
            )?,
            Request::Searched(revision, playlists, result) => {
                if self.search.current(revision) && Arc::ptr_eq(&playlists, &self.playlists) {
                    self.emit(result?)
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
            Request::Page(g, View::Search { query, kind }, start) => {
                let job = crate::search::Query::Page {
                    generation: g,
                    query,
                    kind,
                    start,
                };
                self.search
                    .request(&self.db, &self.tx, Some((job, self.playlists.clone())))?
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
            // A second media key may already be queued when the first one
            // replaces the file. Only discard keys from a retired player.
            Request::Playback(session, _, Update::Remote(key))
                if session == self.session && self.player.is_some() =>
            {
                self.handle(Request::Control(match key {
                    Remote::Next => Control::Next,
                    Remote::Previous => Control::Previous,
                    Remote::Toggle => Control::Toggle,
                    Remote::SetPlaying(playing) => Control::SetPlaying(playing),
                }))?
            }
            Request::Playback(session, generation, u)
                if session == self.session
                    && self.player.as_ref().is_some_and(|p| {
                        matches!(u, Update::Exited) || p.generation() == generation
                    }) =>
            {
                self.playback(u)?
            }
            #[cfg(windows)]
            Request::MediaCommands => self.media_commands()?,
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
                let ids = self.queued_ids(keys)?;
                if !ids.is_empty() {
                    self.handle(Request::Append(playlist, ids))?;
                }
            }
            Request::CreateQueued(mut playlist, keys) => {
                playlist.songs = self.queued_ids(keys)?;
                ensure!(
                    !playlist.songs.is_empty(),
                    "Selected queue items have changed"
                );
                self.handle(Request::Change(Change {
                    base: None,
                    local: Some(playlist),
                    attempted: false,
                }))?;
            }
            Request::EnqueuePlaylist(id, before) => {
                let ids = self.playlist_ids(&id, std::iter::once(0..u32::MAX).collect())?;
                self.control(Control::Enqueue(ids, before))?;
            }
            Request::DuplicateQueued(keys, before) => {
                let ids = self.queued_ids(keys)?;
                self.handle(Request::Control(Control::Enqueue(ids, before)))?;
            }
            Request::InsertQueued(generation, keys, gap) => {
                let ids = self.queued_ids(keys)?;
                self.emit(Event::InsertQueued(generation, gap, ids));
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
