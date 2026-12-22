mod controls;
mod covers;
mod icons;
mod layout;
mod search;
mod worker;

pub use image::RgbaImage;
pub use muswag_library::{AlbumOrder, QueueGap, SongField, SongOrder};
pub use search::Search;
pub use worker::Event;
use worker::{Page, Request, Worker};
mod dialogs;
pub use dialogs::{Dialog, Form, SYNC_UNITS};
use muswag_library::{Change, Playlist, Record, player::Update};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    time::{Duration, Instant},
};
use std::{ops::Range, sync::Arc};
use worker::Control;

const PAGE: usize = 100;
const QUEUE_LOW_WATER: usize = 10;
// Enough for the top-level views and a few recent details, at most 600 rows.
const RECENT_VIEWS: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: Theme,
    pub zoom_steps: i8,
    pub mpv_path: String,
    pub audio_device: String,
    pub audio_cache_mb: u32,
    pub interval: u64,
    pub queue_open: bool,
    pub album_order: AlbumOrder,
    pub tile_size: usize,
    pub setup_done: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            zoom_steps: 0,
            mpv_path: String::new(),
            audio_device: String::new(),
            audio_cache_mb: 1000,
            interval: 10080,
            tile_size: 1,
            queue_open: false,
            album_order: AlbumOrder::default(),
            setup_done: false,
        }
    }
}

pub use icons::*;
pub use layout::*;

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Songs(SongOrder),
    Albums,
    Artists,
    Discography { id: String, name: String },
    Artist { id: String, name: String },
    Playlist { id: String, name: String },
    Album { id: String, name: String },
}
impl View {
    pub fn songs() -> Self {
        Self::Songs(SongOrder::default())
    }
    pub fn album_grid(&self) -> bool {
        matches!(self, Self::Albums | Self::Artist { .. })
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Songs(_) => "Songs",
            Self::Albums => "Albums",
            Self::Artists => "Artists",
            Self::Artist { name, .. }
            | Self::Discography { name, .. }
            | Self::Playlist { name, .. } => name,
            Self::Album { name, .. } => name,
        }
    }
}
#[derive(Default, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: String,
    pub artist_id: String,
    pub credits: Vec<(String, String)>,
    pub cover: String,
    pub portrait: bool,
    pub own_albums: usize,
    pub unavailable: bool,
    pub release_info: String,
    pub hide_credit: bool,
    pub time: String,
    pub key: u64,
    pub year: String,
    pub track: Option<usize>,
    pub seconds: f64,
}
pub fn time(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "-".into();
    }
    let t = seconds as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}
impl From<Record> for Item {
    fn from(r: Record) -> Self {
        Self {
            id: r.id,
            title: r.title,
            artist: r.artist,
            album: r.album,
            album_id: r.album_id,
            artist_id: r.artist_id,
            credits: r
                .credits
                .into_iter()
                .zip(r.credit_names)
                .filter(|(_, name)| !name.is_empty())
                .collect(),
            cover: r.cover,
            time: if r.duration > 0. {
                time(r.duration)
            } else {
                "-".into()
            },
            seconds: r.duration,
            year: r.release.chars().take(4).collect(),
            track: r.track,
            ..Default::default()
        }
    }
}
impl Item {
    pub fn discography(&self) -> View {
        View::Discography {
            id: self.id.clone(),
            name: self.title.clone(),
        }
    }

    fn portrait(r: Record) -> Self {
        Self {
            portrait: true,
            ..Self::from(r)
        }
    }
    pub fn caption(&self) -> String {
        [self.artist.as_str(), self.year.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ")
    }
    pub fn initial(&self) -> String {
        let name = if self.album.is_empty() {
            &self.title
        } else {
            &self.album
        };
        name.trim()
            .chars()
            .next()
            .unwrap_or('♪')
            .to_uppercase()
            .collect()
    }
}
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Art {
    session: u64,
    id: String,
    large: bool,
}
#[derive(Clone)]
pub enum Action {
    Open(View),
    FocusSearch,
    ClearSearch,
    Sort(SongField),
    AlbumMenu,
    AlbumOrder(AlbumOrder),
    TileSize(usize),
    Back,
    Forward,
    ShowQueue,
    Shuffle,
    ShuffleSource,
    Mute,
    Volume(f64),
    ReloadPlaylists,
    SyncLibrary,
    Settings,
    PlaybackSettings,
    SyncSettings,
    AudioDevice,
    AudioCache,
    Discover(Option<String>),
    About,
    Install,
    InstallGuide,
    Installer(usize),
    CopyInstall,
    CopyAndOpenTerminal,
    PickEngine,
    FinishSetup,

    Appearance(Theme),
    SignIn,
    Logout,
    SyncLogout,
    DiscardLogout,
    Submit,
    Cancel,

    Create,
    CreateSelected,
    CreateWithSongs(Vec<String>),
    CreateQueued(Vec<u64>),
    CopyPlaylist(String),
    Edit(String),
    Delete(String),
    Append(String),
    RemoveSongs,
    MoveSongs(usize),
    InsertSongs(usize, Vec<String>),
    Discard(String),
    Retry(String),
    ClearQueue,
    Select(usize, bool, bool),
    Activate(usize),
    Add,
    Toggle,
    Next,
    Previous,
    Queue(u64),
    MoveQueued(Vec<u64>, QueueGap),
    RemoveQueued(Vec<u64>),
    Seek(f64),
}
#[derive(Default)]
pub struct Selection {
    pub rows: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
}
impl Selection {
    pub fn select(&mut self, i: usize, shift: bool, toggle: bool) {
        if shift {
            let a = *self.anchor.get_or_insert(i);
            self.rows = (a.min(i)..=a.max(i)).collect();
        } else {
            self.anchor = Some(i);
            if !toggle {
                self.rows.clear();
            }
            if !self.rows.insert(i) {
                self.rows.remove(&i);
            }
        }
        self.cursor = Some(i);
    }
    fn ranges(&self) -> Vec<Range<u32>> {
        let mut spans = Vec::new();
        let mut it = self.rows.iter().copied().peekable();
        while let Some(start) = it.next() {
            let mut end = start + 1;
            while it.next_if_eq(&end).is_some() {
                end += 1
            }
            spans.push(start as u32..end as u32);
        }
        spans
    }
}
pub struct Model<I> {
    worker: Worker,
    pub view: View,
    pub search: Search,
    pub total: usize,
    pub back: Vec<View>,
    pub forward: Vec<View>,
    pub artists: Vec<Item>,
    pub releases: HashMap<usize, Item>,
    pub playlist_art: Vec<usize>,
    pub server: String,
    pub url: String,
    pub username: String,
    pub progress: String,
    pub dialog: Option<Dialog>,
    pub form: Form,
    pub entries: Arc<[Playlist]>,
    pub pending_changes: Vec<Change>,
    pub playlist_issues: HashMap<String, String>,
    pub logging_out: bool,
    pub prefs: Preferences,
    pub engine: Option<Result<muswag_library::engine::Engine, String>>,
    pub meter_available: bool,
    pub installers: muswag_library::engine::Installers,
    pub installer: usize,
    pub copied_install: bool,
    pub synced_at: u64,
    pub shuffle: bool,
    pub volume: f32,
    pub muted: bool,

    pub detail: Option<Item>,
    pub metadata: String,
    pub show_credits: bool,
    pub generation: u64,
    session: u64,
    pages: HashMap<usize, Vec<Item>>,
    recent: Vec<(View, Page)>,
    pending: RefCell<HashSet<usize>>,
    pub selected: Selection,
    pending_placement: Option<(Vec<String>, Range<usize>)>,
    pub now: Option<Item>,
    pub upcoming: Vec<Item>,
    pub queue_keys: Arc<[u64]>,
    pub manual_len: usize,
    pub unplayable: HashSet<String>,
    queue_pages: HashMap<usize, Vec<Item>>,
    queue_pending: RefCell<HashSet<usize>>,
    pub source_name: String,
    pub has_more: bool,
    extending: std::cell::Cell<bool>,
    pub buffering: bool,
    download: Option<muswag_library::audio::DownloadProgress>,
    cache_fill: Option<u8>,
    pub recovering: bool,
    pub playing: bool,
    pub pos: f64,
    pending_seek: Option<(usize, f64)>,
    pub duration: f64,
    pub error: String,
    pub online: bool,
    pub loading: bool,
    album_art: HashMap<String, String>,
    art: HashMap<Art, covers::Cached<I>>,
    failed: HashMap<String, Instant>,
    frame: u64,
    waiting: RefCell<HashMap<String, covers::Priority>>,
    pub scroll: Option<usize>,
    pub prefix: String,
    last_key: Instant,
    find_id: u64,
}
impl<I> Model<I> {
    pub fn new() -> (Self, async_channel::Receiver<Event>) {
        let (worker, events) = worker::connect();
        let model = Self::with_worker(worker);
        // Restore sends the initial library before the worker accepts this request.
        // Overlap its first query with window creation as well.
        model.load(0);
        (model, events)
    }
    /// Disconnected view model for Rune input and rendering tests.
    #[cfg(feature = "snap")]
    pub fn scene_fixture(rows: Vec<Item>) -> Self {
        let (worker, _) = worker::test_worker();
        let mut model = Self::with_worker(worker);
        model.view = View::songs();
        model.online = true;
        model.url = "http://127.0.0.1:1".into();
        model.loading = false;
        model.total = rows.len();
        model.pages.insert(0, rows);
        model
    }
    #[cfg(feature = "snap")]
    pub fn rendered_frames(&self) -> u64 {
        self.frame
    }
    fn with_worker(worker: Worker) -> Self {
        Self {
            worker,
            search: Search::default(),
            view: if std::env::var("MUSWAG_VIEW").as_deref() == Ok("albums") {
                View::Albums
            } else {
                View::songs()
            },
            total: 0,
            back: vec![],
            forward: vec![],
            artists: vec![],
            releases: HashMap::new(),
            playlist_art: vec![],
            server: String::new(),
            url: String::new(),
            username: String::new(),
            progress: String::new(),
            dialog: None,
            form: Form::default(),
            entries: Arc::default(),
            pending_changes: vec![],
            playlist_issues: Default::default(),
            logging_out: false,
            prefs: Preferences::default(),
            engine: None,
            meter_available: false,
            installers: Default::default(),
            installer: 0,
            copied_install: false,
            synced_at: 0,
            shuffle: false,
            volume: 0.,
            muted: false,

            detail: None,
            metadata: String::new(),
            show_credits: true,
            generation: 0,
            session: 0,
            pages: HashMap::new(),
            recent: Vec::new(),
            pending: RefCell::default(),
            selected: Selection::default(),
            pending_placement: None,
            now: None,
            upcoming: vec![],
            queue_keys: Arc::default(),
            manual_len: 0,
            unplayable: HashSet::new(),
            queue_pages: HashMap::new(),
            queue_pending: RefCell::default(),
            source_name: String::new(),
            has_more: false,
            extending: Default::default(),
            buffering: false,
            download: None,
            cache_fill: None,
            recovering: false,
            playing: false,
            pos: 0.,
            pending_seek: None,
            duration: 0.,
            error: String::new(),
            online: false,
            loading: true,
            art: HashMap::new(),
            failed: HashMap::new(),
            frame: 1,
            album_art: HashMap::new(),
            waiting: RefCell::default(),
            scroll: None,
            prefix: String::new(),
            last_key: Instant::now(),
            find_id: 0,
        }
    }
    fn send(&self, r: Request) {
        let _ = self.worker.requests.try_send(r);
    }
    /// During the initial open the HTTP reader can report progress first.
    /// For a later stall mpv measures its own buffer up to resumption.
    pub fn buffer_progress(&self) -> Option<f32> {
        if !self.buffering && !self.recovering {
            return None;
        }
        self.cache_fill
            .map(|n| f32::from(n) / 100.)
            .or_else(|| self.download.as_ref()?.fraction())
    }
    pub fn set_meter_visible(&self, visible: bool) {
        self.send(Request::Meter(visible))
    }
    fn control(&self, c: Control) {
        self.send(Request::Control(c))
    }
    fn load(&self, start: usize) {
        if self.pending.borrow_mut().insert(start) {
            let _ = self.worker.requests.try_send(Request::Page(
                self.generation,
                self.view.clone(),
                start,
            ));
        }
    }
    pub fn item(&self, i: usize) -> Option<&Item> {
        if i >= self.total {
            return None;
        }
        let start = match self.view {
            View::Albums | View::Songs(_) | View::Playlist { .. } => i / PAGE * PAGE,
            _ => 0,
        };
        if let Some(page) = self.pages.get(&start) {
            return page.get(i - start);
        }
        self.load(start);
        None
    }
    pub fn cover_failed(&self, it: &Item) -> bool {
        self.failed.contains_key(self.cover_id(it))
    }
    pub fn begin_frame(&mut self, mut release: impl FnMut(I)) {
        // Use the previous complete frame to protect everything on screen.
        // On wide displays the visible set alone can exceed the cache target.
        const TARGET: usize = 160;
        if self.art.len() > TARGET {
            let mut candidates = self
                .art
                .iter()
                .filter(|(_, v)| v.last_seen.get() < self.frame)
                .map(|(key, v)| (v.last_seen.get(), key.clone()))
                .collect::<Vec<_>>();
            candidates.sort_unstable_by_key(|(age, _)| *age);
            for (_, key) in candidates.into_iter().take(self.art.len() - TARGET) {
                if let Some(old) = self.art.remove(&key) {
                    release(old.image);
                }
            }
        }
        self.frame += 1;
        // A scrolled-away request can wait in either queue. Zero cancels it
        // without blocking the window or racing a new request for the same ID.
        use std::sync::atomic::Ordering;
        for priority in self.waiting.get_mut().values() {
            if priority.load(Ordering::Relaxed) < self.frame.saturating_sub(2) {
                priority.store(0, Ordering::Relaxed);
            }
        }
    }
    pub fn cover_id<'a>(&'a self, item: &'a Item) -> &'a str {
        self.album_art
            .get(&item.album_id)
            .map_or(&item.cover, String::as_str)
    }
    pub fn art_key(&self, item: &Item, large: bool) -> Option<Art> {
        let id = self.cover_id(item);
        (!id.is_empty()).then(|| Art {
            session: self.session,
            id: id.into(),
            large,
        })
    }

    pub fn artwork(&self, item: &Item, large: bool) -> Option<&I> {
        use std::sync::atomic::Ordering;
        let key = self.art_key(item, large)?;
        let id = key.id.as_str();
        let found = self.art.get_key_value(&key).or_else(|| {
            self.art.get_key_value(&Art {
                large: !large,
                ..key.clone()
            })
        });
        if let Some((cached_key, hit)) = found {
            hit.last_seen.set(self.frame);
            if !large || cached_key.large {
                return Some(&hit.image);
            }
        }
        let mut waiting = self.waiting.borrow_mut();
        if let Some(priority) = waiting.get(id) {
            priority.store(self.frame, Ordering::Relaxed);
        } else if self
            .failed
            .get(id)
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            let priority = covers::Priority::default();
            priority.store(self.frame, Ordering::Relaxed);
            waiting.insert(id.into(), priority.clone());
            self.send(Request::Art(key, priority));
        }
        found.map(|(_, hit)| &hit.image)
    }
    pub fn layout(&self, width: f32) -> Layout {
        let artist = matches!(self.view, View::Discography { .. });
        let mut layout = Layout::new(
            width,
            self.prefs.queue_open,
            artist || matches!(self.view, View::Album { .. }),
        );
        if matches!(self.view, View::Album { .. }) && !self.show_credits {
            layout.title += layout.album + 12.;
            layout.album = 0.;
        }
        if self.view.album_grid() {
            let width = [130., 180., 240., 300.][self.prefs.tile_size.min(3)];
            layout.cols = (((layout.main - 32.) / width) as usize).max(1);
            layout.tile = (layout.main - 32.) / layout.cols as f32;
        }
        if artist && layout.main >= 600. {
            let compact = Layout::new(width - NAV, self.prefs.queue_open, true);
            layout.title = compact.title;
            layout.album = compact.album;
            layout.list = compact.list;
        }
        layout
    }
    pub fn volume_icon(&self) -> Icon {
        if self.muted || self.volume == 0. {
            Icon::SpeakerXFill
        } else if self.volume < 0.5 {
            Icon::SpeakerLowFill
        } else {
            Icon::SpeakerHighFill
        }
    }
    fn navigate(&mut self, view: View) {
        if self.view == view {
            return;
        }
        // Picking a different artist in the browser replaces its selection.
        // Back leaves the browser instead of replaying every selection.
        if matches!(self.view, View::Discography { .. }) {
            if view == View::Artists {
                return;
            }
            if matches!(view, View::Discography { .. }) {
                self.open(view);
                return;
            }
        }
        self.back.push(self.view.clone());
        self.forward.clear();
        self.open(view);
    }
    fn open(&mut self, view: View) {
        // Keep only small first pages. Move their rows instead of cloning tracks
        // or retaining every page from a long scroll session.
        if !self.loading
            && let Some(rows) = self.pages.remove(&0)
            && rows.len() <= PAGE
        {
            self.recent.push((
                self.view.clone(),
                Page {
                    rows,
                    total: self.total,
                    releases: self.releases.drain().collect(),
                    detail: self.detail.take(),
                    metadata: std::mem::take(&mut self.metadata),
                    playlist_art: std::mem::take(&mut self.playlist_art),
                },
            ));
        }
        self.show(view);
        if self.recent.len() > RECENT_VIEWS {
            self.recent.remove(0);
        }
    }
    fn show(&mut self, view: View) {
        self.releases.clear();
        self.playlist_art.clear();
        let view = if view == View::Artists {
            self.artists.first().map(Item::discography).unwrap_or(view)
        } else {
            view
        };
        self.detail = None;
        self.metadata.clear();
        self.view = view;
        self.generation += 1;
        self.find_id += 1;
        self.prefix.clear();
        self.pending.get_mut().clear();
        self.pages.clear();
        self.selected = Selection::default();
        self.pending_placement = None;
        self.total = 0;
        self.scroll = Some(0);
        self.loading = true;
        if let Some(i) = self.recent.iter().position(|(v, _)| v == &self.view) {
            let (_, page) = self.recent.remove(i);
            self.set_page(0, page);
        } else {
            self.load(0)
        }
    }
    fn update_playlists(
        &mut self,
        playlists: Arc<[Playlist]>,
        edits: Vec<Change>,
        catalog_changed: bool,
    ) {
        if catalog_changed {
            self.recent.clear();
        } else {
            self.recent
                .retain(|(v, _)| !matches!(v, View::Playlist { .. }));
        }
        // Renamed and removed playlists must also update browser-style history.
        for history in [&mut self.back, &mut self.forward] {
            history.retain_mut(|view| {
                let View::Playlist { id, name } = view else {
                    return true;
                };
                let Some(p) = playlists.iter().find(|p| p.id == *id) else {
                    return false;
                };
                name.clone_from(&p.name);
                true
            });
        }
        let mut reload = catalog_changed;
        let mut placement = None;
        let mut view = self.view.clone();
        if let View::Playlist { id, name } = &mut view {
            let previous = self.entries.iter().find(|p| p.id == *id);
            let current = playlists.iter().find(|p| p.id == *id);
            reload |= previous != current;
            if let Some(p) = current {
                name.clone_from(&p.name);
                if reload
                    && !catalog_changed
                    && let Some((expected, range)) = self.pending_placement.take()
                    && p.songs == expected
                {
                    placement = Some((p.songs.len(), range));
                }
            } else {
                view = View::songs();
                reload = true;
            }
        }
        self.entries = playlists;
        if self.search.focused && !self.search.text.is_empty() {
            self.send(Request::Search(self.search.text.clone()));
        }
        self.pending_changes = edits;
        // The initial request is already in flight, with the restored sort order.
        if reload && !(self.generation == 0 && self.pending.get_mut().contains(&0)) {
            self.show(view);
            if let Some((len, range)) = placement {
                // Keep the viewport while the reordered pages arrive. A server
                // refresh with a different order must invalidate this selection.
                self.total = len;
                self.scroll = None;
                self.selected.select(range.start, false, false);
                self.selected.select(range.end - 1, true, false);
            }
        }
    }
    fn set_page(&mut self, start: usize, data: Page) {
        self.pending.get_mut().remove(&start);
        if start == 0 {
            self.releases = data.releases.into_iter().collect();
            self.playlist_art = data.playlist_art;
            self.show_credits = !matches!(self.view, View::Album { .. })
                || data
                    .detail
                    .as_ref()
                    .is_none_or(|a| data.rows.iter().any(|song| song.artist != a.artist));
            self.detail = data.detail;
            self.metadata = data.metadata;
            // Warm the first viewport even when the OS has suspended presentation.
            for row in data.rows.iter().take(if self.view.album_grid() {
                8
            } else if matches!(self.view, View::Songs(_)) {
                12
            } else {
                0
            }) {
                self.artwork(row, self.view.album_grid());
            }
        }
        self.total = data.total;
        self.loading = false;
        self.pages.insert(start, data.rows);
        if self.pages.len() > 30
            && let Some(&far) = self.pages.keys().max_by_key(|i| i.abs_diff(start))
        {
            self.pages.remove(&far);
        }
    }
    /// Keep the released thumb visible over any older ticks or queue snapshots
    /// already on their way from the playback worker.
    pub fn playhead(&self) -> f64 {
        self.pending_seek.map_or(self.pos, |(_, target)| target)
    }

    pub fn update(&mut self, event: Event, make: impl FnOnce(RgbaImage) -> I) -> Vec<I> {
        let mut removed = vec![];
        match event {
            Event::MeterAvailable(available) => self.meter_available = available,
            Event::EnginePath(path) => self.prefs.mpv_path = path,
            Event::Installers(options) => {
                self.installers = options;
                self.installer = 0;
                self.copied_install = false;
            }
            Event::Engine(value) => {
                self.engine = value.map(|r| r.map_err(|e| e.to_string()));
                if matches!(self.engine, Some(Ok(_)))
                    && !self.url.is_empty()
                    && !self.prefs.setup_done
                {
                    self.prefs.setup_done = true;
                }
                if matches!(self.engine, Some(Err(_)))
                    && !self.url.is_empty()
                    && !self.prefs.setup_done
                    && self.dialog.is_none()
                {
                    self.dialog = Some(Dialog::Setup);
                }
            }
            Event::Volume(n, muted) => {
                self.volume = n as f32 / 100.;
                self.muted = muted;
            }
            Event::SyncedAt(time) => self.synced_at = time,
            Event::Preferences(p) => {
                self.prefs = p;
                #[cfg(feature = "snap")]
                if std::env::var("MUSWAG_QUEUE").as_deref() == Ok("1") {
                    self.prefs.queue_open = true;
                }
            }
            Event::PlaylistRenamed(old, new) => {
                for view in self
                    .back
                    .iter_mut()
                    .chain(&mut self.forward)
                    .chain([&mut self.view])
                {
                    if let View::Playlist { id, .. } = view
                        && *id == old
                    {
                        id.clone_from(&new);
                    }
                }
            }
            Event::PlaylistIssues(issues) => self.playlist_issues = issues,
            Event::LoggingOut(active) => self.logging_out = active,
            Event::Session(url, user) => {
                self.unplayable.clear();
                self.playlist_issues.clear();
                self.logging_out = false;
                self.session += 1;
                self.recent.clear();
                self.pages.clear();
                for (_, priority) in self.waiting.get_mut().drain() {
                    priority.store(0, std::sync::atomic::Ordering::Relaxed);
                }
                self.online = true;
                self.error.clear();
                self.progress.clear();
                self.server = url
                    .split_once("://")
                    .map_or(&*url, |(_, v)| v)
                    .split('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                if let Some((host, port)) = self.server.rsplit_once(':')
                    && port.parse::<u16>().is_ok()
                {
                    self.server = host.to_string()
                }
                self.now = None;
                self.pending_seek = None;
                self.download = None;
                self.cache_fill = None;
                self.duration = 0.;
                self.url = url;
                self.username = user;
                self.dialog = None;
                self.form = Form::default();
                if self.url.is_empty() {
                    self.act(Action::SignIn)
                } else if !self.prefs.setup_done && matches!(self.engine, Some(Ok(_))) {
                    self.prefs.setup_done = true;
                } else if !self.prefs.setup_done && matches!(self.engine, Some(Err(_))) {
                    self.dialog = Some(Dialog::Setup);
                }
                if self.url.is_empty() {
                    self.view = View::songs();
                }
                self.back.clear();
                self.forward.clear();
                self.search = Search::default();
                removed.extend(self.art.drain().map(|(_, i)| i.image));
                self.album_art.clear();
                self.failed.clear();
            }
            Event::AlbumArt(map) => {
                self.album_art = map;
                self.failed.clear();
            }
            Event::Library(playlists, artists, edits) => {
                self.artists = artists;
                self.update_playlists(playlists, edits, true);
                // Let Rune finish creating the window before the background
                // reader competes with it for CPU and disk bandwidth.
                if self.synced_at > 0 && !self.url.is_empty() {
                    self.send(Request::PrepareSearch);
                }
            }
            Event::Playlists(playlists, edits) => self.update_playlists(playlists, edits, false),
            Event::InsertQueued(generation, gap, songs) if generation == self.generation => {
                self.act(Action::InsertSongs(gap, songs))
            }
            Event::QueuePage(keys, start, rows) if Arc::ptr_eq(&keys, &self.queue_keys) => {
                self.queue_pending.get_mut().remove(&start);
                self.queue_pages.insert(start, rows);
                if self.queue_pages.len() > 8
                    && let Some(&far) = self.queue_pages.keys().max_by_key(|i| i.abs_diff(start))
                {
                    self.queue_pages.remove(&far);
                }
            }
            Event::Transport(t) => {
                self.shuffle = t.shuffled;
                // Keep mpv's measured duration when only the queue changed.
                let changed = self.now.as_ref().map(|i| i.key) != t.now.as_ref().map(|i| i.key);
                if changed {
                    self.pending_seek = None;
                }
                if changed || !t.buffering || t.recovering {
                    self.cache_fill = None;
                }
                self.download = t.download;
                if changed || self.duration <= 0. {
                    self.duration = t.now.as_ref().map_or(0., |i| i.seconds);
                }
                self.now = t.now;
                if !Arc::ptr_eq(&self.queue_keys, &t.queue_keys) {
                    if t.queue_keys.len() > self.queue_keys.len()
                        && t.queue_keys.starts_with(&self.queue_keys)
                    {
                        self.queue_pages.retain(|_, rows| rows.len() == PAGE);
                    } else {
                        self.queue_pages.clear();
                    }
                    self.queue_keys = t.queue_keys;
                    self.extending.set(false);
                    self.queue_pending.get_mut().clear();
                }
                self.upcoming = t.upcoming;
                self.manual_len = t.manual_len;
                self.source_name = t.source_name;
                self.has_more = t.has_more;
                self.buffering = t.buffering;
                self.recovering = t.recovering;
                self.playing = t.playing;
                self.volume = t.volume as f32 / 100.;
                self.muted = t.muted;
                self.pos = t.position;
            }
            Event::Unplayable(id, failed) => {
                if failed {
                    self.unplayable.insert(id);
                } else {
                    self.unplayable.remove(&id);
                }
            }
            Event::SeekHandled(key) if self.now.as_ref().is_some_and(|it| it.key == key) => {
                // A later seek can return to the same target. Match ordered
                // replies by count rather than comparing timestamps.
                if let Some((count, _)) = &mut self.pending_seek {
                    *count -= 1;
                    if *count == 0 {
                        self.pending_seek = None;
                    }
                }
            }
            Event::Position(p, _) => self.pos = p,
            Event::Player(u) => match u {
                Update::Position(p) => self.pos = p,
                Update::Duration(d) => self.duration = d,
                Update::Buffering(buffering) => {
                    self.buffering = buffering;
                    if !buffering {
                        self.cache_fill = None;
                    }
                }
                // mpv can send the first fill level just before paused-for-cache.
                Update::CacheFill(n) => self.cache_fill = (n < 100 || self.buffering).then_some(n),
                Update::Loaded => self.recovering = false,
                Update::Pause(p) => self.playing = !p && self.now.is_some(),
                _ => (),
            },
            Event::Status(s) => self.progress = s,
            Event::Results(q, hits) => self.search.set(q, hits),
            Event::Page(g, start, data) if self.generation == g => {
                self.set_page(start, *data);
            }
            Event::Jump(g, i) if self.find_id == g && i < self.total => {
                self.selected.select(i, false, false);
                self.scroll = Some(i)
            }
            Event::Skipped(key) if key.session == self.session => {
                self.waiting.get_mut().remove(&key.id);
            }
            Event::Image(key, img) if key.session == self.session => {
                self.waiting.get_mut().remove(&key.id);
                if let Some(img) = img {
                    self.failed.remove(&key.id);
                    if let Some(old) = self.art.insert(
                        key,
                        covers::Cached {
                            image: make(img),
                            last_seen: self.frame.into(),
                        },
                    ) {
                        removed.push(old.image);
                    }
                } else {
                    self.failed.insert(key.id, Instant::now());
                }
            }
            Event::Error(e) => {
                self.pending_placement = None;
                self.loading = false;
                self.error = e;
                self.progress.clear();
                self.pending.get_mut().clear();
            }
            _ => (),
        }
        removed
    }
    pub fn status(&self) -> &str {
        if !self.error.is_empty() {
            &self.error
        } else if !self.online {
            "Opening library…"
        } else if !self.progress.is_empty() {
            &self.progress
        } else if self.loading {
            "Loading…"
        } else if self.total == 0 {
            "No results"
        } else {
            ""
        }
    }
    pub fn change_zoom(&mut self, step: i8) {
        self.prefs.zoom_steps = if step == 0 {
            0
        } else {
            self.prefs.zoom_steps.saturating_add(step).clamp(-3, 5)
        };
        self.save_preferences();
    }
    fn save_preferences(&self) {
        self.send(Request::Preferences(self.prefs.clone()))
    }
    pub fn act(&mut self, a: Action) {
        if !self.online {
            return;
        }
        self.error.clear();
        if !matches!(a, Action::FocusSearch) {
            self.search = Search::default();
        }
        match a {
            Action::FocusSearch | Action::ClearSearch => self.search.focused = true,
            Action::Open(v) => self.navigate(v),
            Action::Back => {
                if let Some(view) = self.back.pop() {
                    self.forward.push(self.view.clone());
                    self.open(view)
                }
            }
            Action::Forward => {
                if let Some(view) = self.forward.pop() {
                    self.back.push(self.view.clone());
                    self.open(view)
                }
            }
            Action::ShowQueue => {
                self.prefs.queue_open = !self.prefs.queue_open;
                self.save_preferences()
            }
            Action::Appearance(t) => {
                self.prefs.theme = t;
                self.save_preferences()
            }
            Action::Discover(p) => self.send(Request::Discover(p)),
            Action::FinishSetup => {
                self.prefs.setup_done = true;
                self.save_preferences();
                self.dialog = None;
            }
            Action::ReloadPlaylists => self.send(Request::RefreshPlaylists),
            Action::SyncLibrary => self.send(Request::Sync),
            Action::Shuffle => self.control(Control::Shuffle(!self.shuffle)),
            Action::ShuffleSource => self.control(Control::Start(self.view.clone(), None)),
            Action::Mute => self.control(Control::Volume(
                (self.volume * 100.).round() as u8,
                !self.muted,
            )),
            Action::Volume(f) => self.control(Control::Volume(
                (f.clamp(0., 1.) * 100.).round() as u8,
                false,
            )),
            Action::AlbumOrder(order) => {
                self.dialog = None;
                if self.prefs.album_order != order {
                    self.prefs.album_order = order;
                    self.save_preferences();
                    self.recent.retain(|(v, _)| *v != View::Albums);
                    self.show(View::Albums)
                }
            }
            Action::TileSize(size) => {
                self.prefs.tile_size = size;
                self.dialog = None;
                self.scroll = Some(0);
                self.save_preferences();
            }
            Action::Sort(col) => {
                if let View::Songs(sort) = &self.view {
                    self.open(View::Songs(sort.select(col)))
                }
            }
            Action::Select(i, shift, toggle) => {
                if self.view == View::Artists || (self.view.album_grid() && !shift && !toggle) {
                    self.act(Action::Activate(i))
                } else if i < self.total {
                    self.find_id += 1;
                    self.selected.select(i, shift, toggle)
                }
            }
            Action::Activate(i) => {
                if let Some(row) = self.item(i) {
                    if row.unavailable {
                        self.error = "This song is unavailable".into();
                        return;
                    }
                    if self.view.album_grid() {
                        self.navigate(View::Album {
                            id: row.id.clone(),
                            name: row.title.clone(),
                        })
                    } else {
                        self.control(Control::Start(self.view.clone(), Some(i)))
                    }
                }
            }
            Action::Add => self.add(None, QueueGap::Enqueue),
            Action::Append(id) => self.add(Some(id), QueueGap::Enqueue),
            Action::Toggle => self.control(Control::Toggle),
            Action::Next => self.control(Control::Next),
            Action::Previous => self.control(Control::Previous),
            Action::Queue(key) => self.control(Control::Select(key)),
            Action::MoveQueued(keys, before) => self.control(Control::Move(keys, before)),
            Action::RemoveQueued(keys) => self.control(Control::Remove(keys)),
            Action::ClearQueue => self.control(Control::ClearManual),
            Action::Seek(f) => {
                if let Some(it) = &self.now {
                    let target = f.clamp(0., 0.999) * self.duration;
                    let pending = self.pending_seek.map_or(0, |(count, _)| count);
                    self.pending_seek = Some((pending + 1, target));
                    self.control(Control::Seek(it.key, target));
                }
            }
            other => self.dialog_action(other),
        }
    }
    pub fn queue_item(&self, index: usize) -> Option<&Item> {
        if self.has_more
            && index.saturating_add(QUEUE_LOW_WATER) >= self.queue_keys.len()
            && !self.extending.replace(true)
        {
            self.send(Request::ExtendQueue(self.queue_keys.clone()));
        }
        if index < PAGE {
            return self.upcoming.get(index);
        }
        if index >= self.queue_keys.len() {
            return None;
        }
        let start = index / PAGE * PAGE;
        if let Some(page) = self.queue_pages.get(&start) {
            return page.get(index - start);
        }
        if self.queue_pending.borrow_mut().insert(start) {
            self.send(Request::QueuePage(self.queue_keys.clone(), start));
        }
        None
    }
    pub fn enqueue_queued(&self, keys: Vec<u64>) {
        self.enqueue_queued_before(keys, QueueGap::Enqueue);
    }
    pub fn enqueue_queued_before(&self, keys: Vec<u64>, before: QueueGap) {
        self.send(Request::DuplicateQueued(keys, before));
    }
    pub fn insert_queued(&self, keys: Vec<u64>, gap: usize) {
        self.send(Request::InsertQueued(self.generation, keys, gap));
    }
    pub fn append_queued(&self, keys: Vec<u64>, playlist: String) {
        self.send(Request::AppendQueued(keys, playlist));
    }
    pub fn drop_album(&self, album: String, playlist: Option<String>) {
        self.send(Request::AddAlbum(album, playlist, QueueGap::Enqueue));
    }
    pub fn drop_album_before(&self, album: String, before: QueueGap) {
        self.send(Request::AddAlbum(album, None, before));
    }
    pub fn enqueue_playlist(&self, id: &str) {
        self.enqueue_playlist_before(id, QueueGap::Enqueue);
    }
    pub fn enqueue_playlist_before(&self, id: &str, before: QueueGap) {
        self.send(Request::EnqueuePlaylist(id.to_owned(), before));
    }
    pub fn drop_song(&self, song: String, playlist: Option<String>) {
        if let Some(id) = playlist {
            self.send(Request::Append(id, vec![song]))
        } else {
            self.drop_song_before(song, QueueGap::Enqueue)
        }
    }
    pub fn drop_song_before(&self, song: String, before: QueueGap) {
        self.control(Control::Enqueue(vec![song], before))
    }
    pub fn enqueue_before(&self, before: QueueGap) {
        self.add(None, before)
    }
    fn add(&self, playlist: Option<String>, before: QueueGap) {
        if self.selected.rows.is_empty() {
            return;
        }
        if self.view == View::Albums {
            self.send(Request::AlbumSelection(
                self.prefs.album_order,
                self.selected.ranges(),
                playlist,
                before,
            ));
        } else if matches!(
            self.view,
            View::Playlist { .. } | View::Songs(_) | View::Artist { .. }
        ) {
            self.send(Request::Selection(
                self.view.clone(),
                self.selected.ranges(),
                playlist,
                before,
            ));
        } else {
            let ids = self
                .selected
                .rows
                .iter()
                .filter_map(|&i| self.item(i).map(|row| row.id.clone()))
                .collect();
            if let Some(id) = playlist {
                self.send(Request::Append(id, ids))
            } else {
                self.control(Control::Enqueue(ids, before))
            }
        }
    }
    pub fn key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
        self.key_in_view(key, shift, cmd, 0, 10)
    }
    pub fn key_in_view(
        &mut self,
        key: &str,
        shift: bool,
        cmd: bool,
        first: usize,
        page: usize,
    ) -> bool {
        if !self.online {
            return false;
        }
        if self.dialog.is_some() {
            return false;
        }
        if self.search.focused {
            return self.search_key(key);
        }
        if cmd && !matches!(key, "up" | "down" | "home" | "end" | "pageup" | "pagedown") {
            match key {
                "f" => self.act(Action::FocusSearch),
                "," => self.act(Action::Settings),
                "r" => self.act(Action::SyncLibrary),
                "n" => self.act(Action::Create),
                "enter" if shift => self.act(Action::Add),
                "enter" => {
                    if let Some(i) = self.selected.cursor {
                        self.selected.select(i, false, true);
                    }
                }
                "a" if self.total > 0 => self.selected.select(0, false, false),
                _ => return false,
            }
            if key == "a" {
                self.selected.select(self.total - 1, true, false)
            }
            return true;
        }
        let typing = !self.prefix.is_empty() && self.last_key.elapsed() < Duration::from_secs(1);
        match key {
            "escape" if !self.selected.rows.is_empty() => self.selected = Selection::default(),
            "escape" => match self.view {
                View::Album { .. } | View::Artist { .. } => self.act(Action::Back),
                _ => {
                    self.selected = Selection::default();
                    self.prefix.clear();
                    self.find_id += 1;
                    self.error.clear()
                }
            },
            "enter" => {
                if let Some(i) = self.selected.cursor.or((self.total > 0).then_some(0)) {
                    self.act(Action::Activate(i))
                }
            }
            "backspace" | "delete" if matches!(self.view, View::Playlist { .. }) => {
                self.act(Action::RemoveSongs)
            }
            " " if !typing => self.act(Action::Toggle),
            "up" | "down" | "home" | "end" | "pageup" | "pagedown"
                if self.total > 0 && !self.view.album_grid() =>
            {
                let at = self.selected.cursor.unwrap_or(0);
                let i = match key {
                    "up" | "down" | "pageup" | "pagedown" if self.selected.cursor.is_none() => {
                        first
                    }
                    "up" => at.saturating_sub(1),
                    "down" => at + 1,
                    "home" => 0,
                    "end" => self.total - 1,
                    "pageup" => at.saturating_sub(page),
                    _ => at + page,
                }
                .min(self.total - 1);
                self.find_id += 1;
                if cmd {
                    self.selected.cursor = Some(i);
                } else {
                    self.selected.select(i, shift, false);
                }
                self.scroll = Some(i);
            }
            _ if key.chars().count() == 1 || key == "backspace" => match &self.view {
                View::Songs(sort) if key != "backspace" => {
                    if !typing {
                        self.prefix.clear()
                    }
                    self.prefix.push_str(key);
                    self.last_key = Instant::now();
                    self.find_id += 1;
                    let _ = self.worker.requests.try_send(Request::Find(
                        self.find_id,
                        *sort,
                        self.prefix.clone(),
                    ));
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> (Model<()>, async_channel::Receiver<Request>) {
        let (worker, requests) = worker::test_worker();
        let mut model = Model::with_worker(worker);
        model.online = true;
        model.view = View::songs();
        (model, requests)
    }
    #[test]
    fn album_preferences_preserve_saved_names_and_default() {
        for (name, order) in [
            ("year", AlbumOrder::Year),
            ("year-desc", AlbumOrder::YearDesc),
            ("artist", AlbumOrder::Artist),
            ("artist-desc", AlbumOrder::ArtistDesc),
            ("added", AlbumOrder::Added),
        ] {
            let prefs: Preferences =
                serde_json::from_value(serde_json::json!({"album_order":name})).unwrap();
            assert_eq!(prefs.album_order, order);
            assert_eq!(serde_json::to_value(prefs).unwrap()["album_order"], name);
        }
        let prefs: Preferences =
            serde_json::from_str(r#"{"album_order":"unknown","zoom_steps":2}"#).unwrap();
        assert_eq!(prefs.album_order, AlbumOrder::YearDesc);
        assert_eq!(prefs.zoom_steps, 2);
        assert_eq!(Preferences::default().album_order, AlbumOrder::YearDesc);
    }

    #[test]
    fn song_headers_toggle_direction_and_find_uses_the_visible_order() {
        let (mut m, requests) = model();
        for (field, descending) in [
            (SongField::Title, true),
            (SongField::Artist, false),
            (SongField::Artist, true),
            (SongField::Artist, false),
        ] {
            m.act(Action::Sort(field));
            let expected = SongOrder { field, descending };
            assert_eq!(m.view, View::Songs(expected));
            assert_eq!(
                m.sort_icon(field),
                Some(if descending {
                    Icon::CaretDown
                } else {
                    Icon::CaretUp
                })
            );
            assert!(
                matches!(requests.try_recv(), Ok(Request::Page(_, View::Songs(order), 0)) if order == expected)
            );
            assert!(m.key("x", false, false));
            assert!(
                matches!(requests.try_recv(), Ok(Request::Find(_, order, text)) if order == expected && text == "x")
            );
        }
    }

    #[test]
    fn approaching_queue_end_requests_only_one_page_per_order() {
        let (mut m, requests) = model();
        let transport = |len, has_more| {
            Event::Transport(Box::new(worker::Transport {
                queue_keys: (1..=len).collect(),
                has_more,
                ..Default::default()
            }))
        };
        m.update(transport(50, true), |_| ());
        m.queue_item(39);
        assert!(requests.is_empty());
        m.queue_item(40);
        m.queue_item(49);
        let Request::ExtendQueue(keys) = requests.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(keys.len(), 50);
        assert!(requests.is_empty());
        m.update(transport(100, true), |_| ());
        m.queue_item(90);
        assert!(matches!(requests.try_recv(), Ok(Request::ExtendQueue(_))));
        m.update(transport(101, false), |_| ());
        m.queue_item(100);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::QueuePage(_, 100))
        ));
        assert!(requests.is_empty());
    }
    #[test]
    fn rapid_seeks_keep_the_latest_target_until_the_worker_catches_up() {
        let (mut m, _requests) = model();
        let track = |key| {
            Event::Transport(Box::new(worker::Transport {
                now: Some(Item {
                    key,
                    seconds: 100.,
                    ..Default::default()
                }),
                position: 4.,
                ..Default::default()
            }))
        };
        m.update(track(1), drop);
        for fraction in [0.25, 0.75, 0.25] {
            m.act(Action::Seek(fraction));
        }
        m.update(track(1), drop);
        assert_eq!(m.playhead(), 25.);
        for seconds in [25., 75., 25.] {
            m.update(Event::Position(seconds, Default::default()), drop);
            m.update(Event::SeekHandled(1), drop);
            assert_eq!(m.playhead(), 25.);
        }
        m.update(Event::Position(26., Default::default()), drop);
        assert_eq!(m.playhead(), 26.);
        m.act(Action::Seek(0.5));
        m.update(track(2), drop);
        assert_eq!(m.playhead(), 4.);
    }

    #[test]
    fn audio_cache_defaults_to_one_gb_and_accepts_zero() {
        let prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs.audio_cache_mb, 1000);
        let (mut m, requests) = model();
        m.act(Action::AudioCache);
        assert_eq!(m.form.fields[0].1, "1000");
        m.form.fields[0].1 = "-1".into();
        m.act(Action::Submit);
        assert_eq!(m.dialog, Some(Dialog::Cache));
        assert!(!m.error.is_empty());
        assert!(requests.try_recv().is_err());
        m.form.fields[0].1 = "0".into();
        m.act(Action::Submit);
        assert_eq!(m.dialog, None);
        assert!(matches!(requests.try_recv(),Ok(Request::Preferences(p)) if p.audio_cache_mb==0));
    }

    #[test]
    fn lengths_display_hours_and_drop_partial_seconds() {
        assert_eq!(time(59.94), "0:59");
        assert_eq!(time(3725.5), "1:02:05");
        assert_eq!(time(94500.), "26:15:00");
        assert_eq!(time(f64::NAN), "-");
    }
    fn playlist() -> Playlist {
        Playlist {
            id: "mix".into(),
            name: "Before".into(),
            ..Default::default()
        }
    }
    #[test]
    fn initial_page_is_requested_once_and_history_does_not_restore_stale_rows() {
        let (mut m, requests) = model();
        m.load(0);
        m.update(Event::Library(Arc::default(), vec![], vec![]), |_| ());
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Page(0, View::Songs(_), 0))
        ));
        assert!(requests.is_empty());
        let page = |id: &str| {
            Box::new(Page {
                rows: vec![Item {
                    id: id.into(),
                    ..Default::default()
                }],
                total: 1,
                ..Default::default()
            })
        };
        m.update(Event::Page(0, 0, page("track")), |_| ());
        m.act(Action::Open(View::Albums));
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Page(1, View::Albums, 0))
        ));
        m.update(Event::Page(1, 0, page("album")), |_| ());
        m.act(Action::Back);
        assert_eq!(m.item(0).unwrap().id, "track");
        m.update(Event::Page(1, 0, page("stale")), |_| ());
        assert_eq!(m.item(0).unwrap().id, "track");
        m.act(Action::Forward);
        assert_eq!(m.item(0).unwrap().id, "album");
        assert!(requests.is_empty());
        m.update(Event::Library(Arc::default(), vec![], vec![]), |_| ());
        assert!(m.item(0).is_none());
        assert!(m.recent.is_empty());
        m.act(Action::Back);
        assert!(m.loading && m.item(0).is_none());
    }

    #[test]
    fn playlist_selection_includes_unloaded_pages_and_edits_invalidate_history() {
        let (mut m, requests) = model();
        let p = playlist();
        let v = View::Playlist {
            id: p.id.clone(),
            name: p.name.clone(),
        };
        m.view = v.clone();
        m.set_page(
            0,
            Page {
                total: 500,
                rows: vec![Item::default(); PAGE],
                ..Default::default()
            },
        );
        assert!(m.item(405).is_none());
        assert!(matches!(requests.try_recv(), Ok(Request::Page(_, _, 400))));
        m.selected.select(0, false, false);
        m.selected.select(499, true, false);
        m.act(Action::Add);
        let Request::Selection(view, ranges, None, QueueGap::Enqueue) =
            requests.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(view, v);
        assert_eq!(ranges, std::iter::once(0..500).collect::<Vec<_>>());
        m.act(Action::Open(View::songs()));
        assert_eq!(m.recent.len(), 1);
        m.update(Event::Playlists(vec![p].into(), vec![]), |_| ());
        assert!(m.recent.is_empty());
    }
    #[test]
    fn playlist_drop_stages_one_edit_and_preserves_selection_on_acknowledgement() {
        let (mut m, requests) = model();
        let mut p = playlist();
        p.songs = (0..250).map(|i| i.to_string()).collect();
        m.view = View::Playlist {
            id: p.id.clone(),
            name: p.name.clone(),
        };
        m.entries = vec![p.clone()].into();
        m.total = p.songs.len();
        m.act(Action::Select(2, false, false));
        m.act(Action::MoveSongs(3));
        assert!(requests.is_empty());
        m.act(Action::Select(120, false, true));
        m.act(Action::MoveSongs(250));
        let Request::Order(change, _) = requests.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(change.base.as_ref(), Some(&p));
        let local = change.local.clone().unwrap();
        assert_eq!(&local.songs[248..], ["2", "120"]);
        assert!(requests.is_empty());
        m.update(Event::Playlists(vec![local].into(), vec![change]), |_| ());
        assert_eq!(m.selected.rows, [248, 249].into());
        assert_eq!(m.scroll, None);
        m.update(Event::Playlists(vec![p].into(), vec![]), |_| ());
        assert!(m.selected.rows.is_empty());
        assert_eq!(m.scroll, Some(0));
    }
    #[test]
    fn playlist_drop_rejects_missing_rows_and_invalid_gaps() {
        let (mut m, requests) = model();
        let mut p = playlist();
        p.songs = vec!["a".into(), "b".into()];
        m.view = View::Playlist {
            id: p.id.clone(),
            name: p.name.clone(),
        };
        m.entries = vec![p].into();
        m.total = 1;
        m.act(Action::Select(0, false, false));
        m.act(Action::MoveSongs(1));
        assert!(!m.error.is_empty());
        m.total = 2;
        m.act(Action::MoveSongs(3));
        assert!(requests.is_empty());
        m.act(Action::InsertSongs(1, vec!["b".into(), "c".into()]));
        let Request::Order(change, _) = requests.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(change.local.unwrap().songs, ["a", "b", "c", "b"]);
    }
    #[test]
    fn playlist_creation_captures_the_selection_when_the_dialog_opens() {
        let (mut model, requests) = model();
        model.total = 500;
        model.act(Action::Select(2, false, false));
        model.act(Action::Select(300, false, true));
        model.act(Action::CreateSelected);
        model.form.fields[0].1 = "Long mix".into();
        model.selected = Selection::default();
        model.act(Action::Submit);
        let Request::CreateSelected(p, _, ranges, _) = requests.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(p.name, "Long mix");
        assert_eq!(ranges, [2..3, 300..301]);
        assert!(model.dialog.is_none());
    }

    #[test]
    fn logout_requires_an_explicit_choice_for_pending_edits() {
        let (mut model, requests) = model();
        model.pending_changes = vec![Change {
            base: None,
            local: Some(playlist()),
            attempted: false,
        }];
        model.act(Action::Logout);
        model.act(Action::Submit);
        assert!(requests.is_empty());
        model.act(Action::SyncLogout);
        assert!(matches!(requests.try_recv(), Ok(Request::SyncLogout)));
        model.update(Event::LoggingOut(true), |_| ());
        model.act(Action::DiscardLogout);
        model.act(Action::Cancel);
        assert!(model.dialog == Some(Dialog::Logout));
        assert!(requests.is_empty());
        model.update(Event::LoggingOut(false), |_| ());
        model.act(Action::DiscardLogout);
        assert!(
            matches!(requests.try_recv(),Ok(Request::DiscardLogout(expected)) if expected == model.pending_changes)
        );
    }

    #[test]
    fn readonly_playlists_reject_keyboard_and_menu_edits() {
        let (mut model, requests) = model();
        let mut p = playlist();
        p.readonly = true;
        p.songs = vec!["track".into()];
        model.view = View::Playlist {
            id: p.id.clone(),
            name: p.name.clone(),
        };
        model.entries = vec![p].into();
        model.total = 1;
        model.act(Action::Select(0, false, false));
        for action in [
            Action::Edit("mix".into()),
            Action::Delete("mix".into()),
            Action::RemoveSongs,
        ] {
            model.act(action);
            assert!(model.error.contains("read-only"));
            assert!(model.dialog.is_none());
        }
        assert!(requests.is_empty());
    }

    #[test]
    fn stale_playlist_dialog_cannot_write_after_refresh() {
        for action in [Action::Edit("mix".into()), Action::Delete("mix".into())] {
            for deleted in [false, true] {
                let (mut m, requests) = model();
                let mut p = playlist();
                m.view = View::Playlist {
                    id: p.id.clone(),
                    name: p.name.clone(),
                };
                m.entries = vec![p.clone()].into();
                m.act(action.clone());
                p.public = true;
                let rows = if deleted { vec![] } else { vec![p] };
                m.update(Event::Library(rows.into(), vec![], vec![]), |_| ());
                m.act(Action::Submit);
                assert!(m.error.contains("playlist changed"));
                assert!(
                    !std::iter::from_fn(|| requests.try_recv().ok())
                        .any(|r| matches!(r, Request::Change(_)))
                );
            }
        }
    }
    #[test]
    fn unrelated_playlist_update_keeps_the_current_page() {
        let (mut m, requests) = model();
        m.total = 500;
        m.scroll = Some(240);
        m.selected.select(240, false, false);
        m.update(Event::Playlists(vec![playlist()].into(), vec![]), |_| ());
        assert_eq!(m.total, 500);
        assert_eq!(m.scroll, Some(240));
        assert!(m.selected.rows.contains(&240));
        assert!(requests.is_empty());
    }
    #[test]
    fn measured_duration_follows_the_current_occurrence() {
        let (mut m, _) = model();
        let playing = |key| {
            Event::Transport(Box::new(worker::Transport {
                now: Some(Item {
                    key,
                    ..Default::default()
                }),
                ..Default::default()
            }))
        };
        m.update(playing(1), |_| ());
        m.update(Event::Player(Update::Duration(42.)), |_| ());
        m.update(playing(1), |_| ());
        assert_eq!(m.duration, 42.);
        m.update(playing(2), |_| ());
        assert_eq!(m.duration, 0.);
    }
    #[test]
    fn a_large_visible_grid_does_not_evict_itself() {
        let (mut m, requests) = model();
        let rows = (0..220)
            .map(|i| Item {
                cover: i.to_string(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        for row in &rows {
            let key = Art {
                session: m.session,
                id: row.cover.clone(),
                large: true,
            };
            m.update(Event::Image(key, Some(RgbaImage::new(1, 1))), |_| ());
        }
        for _ in 0..3 {
            m.begin_frame(|_| panic!("evicted visible cover"));
            for row in &rows {
                assert!(m.artwork(row, true).is_some());
            }
        }
        assert!(requests.is_empty());
        m.begin_frame(|_| ());
        m.artwork(&rows[0], true);
        let mut evictions = 0;
        m.begin_frame(|_| evictions += 1);
        assert_eq!(evictions, 60);
        assert!(m.artwork(&rows[0], true).is_some());
    }
    #[test]
    fn disjoint_selection_resolves_in_library_order() {
        let mut s = Selection::default();
        s.select(500, false, false);
        s.select(98, true, false);
        s.select(101, false, true);
        s.select(4, false, true);
        assert_eq!(s.ranges(), vec![4..5, 98..101, 102..501]);
    }
    #[test]
    fn replacing_range_preserves_anchor() {
        let mut s = Selection::default();
        s.select(200, false, false);
        s.select(10, true, false);
        s.select(210, true, false);
        assert_eq!(s.ranges().as_slice(), std::slice::from_ref(&(200..211)));
    }
}
