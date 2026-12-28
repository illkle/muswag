mod actions;
mod browsing;
mod controls;
mod covers;
mod dialogs;
mod events;
mod icons;
mod item;
mod layout;
mod search;
mod selection;
mod settings;
#[cfg(test)]
mod tests;
mod transport;
mod worker;

pub use actions::Action;
pub use browsing::{SongList, View};
pub use dialogs::{Dialog, Form};
pub use icons::*;
pub use image::RgbaImage;
pub use item::{Item, time};
pub use layout::*;
pub use muswag_library::{AlbumOrder, QueueGap, SongField, SongOrder};
pub use search::{Search, SearchHit};
pub use selection::Selection;
pub use settings::{AUDIO_LIMIT, Section, setting_error};
pub use worker::{Event, Page};

pub use muswag_library::personal::Media;
use muswag_library::personal::{Counts, Resource, Stars};
use muswag_library::{Change, Playlist};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};
use worker::{Control, PlayFrom, Request, Worker};

const PAGE: usize = 100;
const QUEUE_LOW_WATER: usize = 10;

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
    pub favorite_albums_link: bool,
    pub favorite_artists_link: bool,
    pub favorite_songs_link: bool,
    pub zoom_steps: i8,
    pub mpv_path: String,
    pub audio_device: String,
    pub audio_cache_mb: u32,
    pub interval: u64,
    pub album_minutes: u32,
    pub artist_minutes: u32,
    pub home_minutes: u32,
    pub favorites_minutes: u32,
    pub queue_open: bool,
    pub sidebar_width: u16,
    pub queue_width: u16,
    pub album_order: AlbumOrder,
    pub tile_size: usize,
    pub setup_done: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            favorite_albums_link: false,
            favorite_artists_link: false,
            favorite_songs_link: true,
            zoom_steps: 0,
            mpv_path: String::new(),
            audio_device: String::new(),
            audio_cache_mb: 1000,
            interval: 10080,
            album_minutes: 0,
            artist_minutes: 0,
            home_minutes: 0,
            favorites_minutes: 1,
            tile_size: 1,
            queue_open: false,
            sidebar_width: NAV as u16,
            queue_width: QUEUE as u16,
            album_order: AlbumOrder::default(),
            setup_done: false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Art {
    session: u64,
    id: String,
    side: u32,
}

impl Art {
    pub const THUMBNAIL: u32 = 96;
    pub const FULL: u32 = 400;

    pub fn thumbnail(&self) -> Self {
        Self {
            side: Self::THUMBNAIL,
            ..self.clone()
        }
    }
}

pub struct Model<I> {
    pub stars: Stars,
    star_intents: HashMap<Media, HashMap<String, (bool, usize)>>,
    pub counts: Counts,
    pub home: [Vec<Item>; 2],
    failures: HashSet<Resource>,
    pub covers_cleared: bool,
    worker: Worker,
    pub view: View,
    song_order: SongOrder,
    favorite_date_descending: Option<bool>,
    pub search: Search,
    reveal_song: Option<String>,
    pub total: usize,
    back: Vec<browsing::HistoryEntry>,
    forward: Vec<browsing::HistoryEntry>,
    pub artists: Vec<Item>,
    pub favorite_artists: Vec<Item>,
    pub releases: HashMap<usize, Item>,
    pub playlist_art: Vec<usize>,
    pub server: String,
    pub server_reachable: Option<bool>,
    server_probe: u64,
    pub url: String,
    pub username: String,
    playlist_comments: bool,
    pub progress: String,
    pub dialog: Option<Dialog>,
    pub settings: Option<Section>,
    pub form: Form,
    pub entries: Arc<[Playlist]>,
    pub pending_changes: Vec<Change>,
    pub oldest_playlist_edit: Option<std::time::SystemTime>,
    pub personal_pending: muswag_library::personal::Pending,
    pub playlist_issues: HashMap<String, String>,
    pub logging_out: bool,
    pub prefs: Preferences,
    pub panel_preview: Option<(Pane, u16)>,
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
    row_revision: i64,
    pages: HashMap<usize, Vec<Item>>,
    recent: Vec<(View, Page)>,
    pending: RefCell<HashSet<usize>>,
    pub selected: Selection,
    pending_placement: Option<(Vec<String>, Range<usize>)>,
    pub now: Option<Item>,
    playlist_row: Option<(String, usize)>,
    playing_row: Option<usize>,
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
    pub download: Option<muswag_library::audio::DownloadProgress>,
    buffered: Vec<(f64, f64)>,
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
    art: HashMap<String, covers::Cached<I>>,
    pixel_scale: Cell<f32>,
    grid_side: Cell<u32>,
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
        Self::connect(None)
    }
    /// Run the normal worker against a disposable profile without global environment changes.
    #[cfg(feature = "snap")]
    pub fn scene_profile(root: &std::path::Path) -> (Self, async_channel::Receiver<Event>) {
        Self::connect(Some(root.to_owned()))
    }
    fn connect(profile: Option<std::path::PathBuf>) -> (Self, async_channel::Receiver<Event>) {
        let (worker, events) = worker::connect(profile);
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
            stars: Default::default(),
            star_intents: Default::default(),
            counts: Default::default(),
            home: Default::default(),
            failures: Default::default(),
            search: Search::default(),
            reveal_song: None,
            song_order: SongOrder::default(),
            favorite_date_descending: None,
            view: if std::env::var("MUSWAG_VIEW").as_deref() == Ok("albums") {
                View::Albums { favorites: false }
            } else {
                View::songs()
            },
            total: 0,
            back: vec![],
            forward: vec![],
            artists: vec![],
            favorite_artists: vec![],
            releases: HashMap::new(),
            playlist_art: vec![],
            server: String::new(),
            server_reachable: None,
            server_probe: 0,
            url: String::new(),
            username: String::new(),
            playlist_comments: true,
            progress: String::new(),
            dialog: None,
            settings: None,
            form: Form::default(),
            entries: Arc::default(),
            pending_changes: vec![],
            oldest_playlist_edit: None,
            personal_pending: Default::default(),
            playlist_issues: Default::default(),
            logging_out: false,
            prefs: Preferences::default(),
            panel_preview: None,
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
            row_revision: 0,
            pages: HashMap::new(),
            recent: Vec::new(),
            pending: RefCell::default(),
            selected: Selection::default(),
            pending_placement: None,
            now: None,
            playlist_row: None,
            playing_row: None,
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
            buffered: Vec::new(),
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
            pixel_scale: Cell::new(1.),
            grid_side: Cell::new(Art::FULL),
            failed: HashMap::new(),
            frame: 1,
            album_art: HashMap::new(),
            waiting: RefCell::default(),
            covers_cleared: false,
            scroll: None,
            prefix: String::new(),
            last_key: Instant::now(),
            find_id: 0,
        }
    }
    fn send(&self, r: Request) {
        let _ = self.worker.requests.try_send(r);
    }
    fn control(&self, c: Control) {
        self.send(Request::Control(c))
    }
    pub fn cover_failed(&self, it: &Item) -> bool {
        self.failed.contains_key(self.cover_id(it))
    }
    pub fn begin_frame(&mut self, mut release: impl FnMut(I)) {
        // Use the previous complete frame to protect everything on screen.
        // On wide displays the visible set alone can exceed the cache target.
        const MAX_ENTRIES: usize = 160;
        // Keep roughly the same number of cards on low- and high-DPI screens.
        let target = if self.view.tile_grid() {
            let side = self.grid_side.get() as usize;
            (40 * side * side * 4).clamp(6 * 1024 * 1024, covers::MEMORY_TARGET)
        } else {
            covers::MEMORY_TARGET
        };
        let mut bytes: usize = self.art.values().map(|v| v.bytes).sum();
        if bytes > target || self.art.len() > MAX_ENTRIES {
            let mut candidates = self
                .art
                .iter()
                .filter(|(_, v)| v.last_seen.get() < self.frame)
                .map(|(key, v)| (v.last_seen.get(), key.clone()))
                .collect::<Vec<_>>();
            candidates.sort_unstable_by_key(|(age, _)| *age);
            for (_, key) in candidates {
                if bytes <= target && self.art.len() <= MAX_ENTRIES {
                    break;
                }
                if let Some(old) = self.art.remove(&key) {
                    bytes -= old.bytes;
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
            .filter(|id| !id.is_empty())
            .map_or(&item.cover, String::as_str)
    }
    pub fn set_cover_layout(&self, scale: f32, tile: f32) {
        self.pixel_scale.set(scale);
        self.grid_side
            .set(self.cover_side(tile - 2. * CONTENT_INSET));
    }

    pub fn cover_side(&self, edge: f32) -> u32 {
        // Keep list thumbnails cheap. Round cards up in steps so a small
        // resize doesn't require decoding the entire grid again.
        if edge <= 60. {
            return Art::THUMBNAIL;
        }
        let pixels = edge * self.pixel_scale.get();
        [Art::THUMBNAIL, 160, 200, 256, 320]
            .into_iter()
            .find(|&side| side as f32 >= pixels)
            .unwrap_or(Art::FULL)
    }

    pub fn art_key(&self, item: &Item, side: u32) -> Option<Art> {
        let id = self.cover_id(item);
        (!id.is_empty()).then(|| Art {
            session: self.session,
            id: id.into(),
            side,
        })
    }

    pub fn artwork(&self, item: &Item, side: u32) -> Option<&I> {
        use std::sync::atomic::Ordering;
        let id = self.cover_id(item);
        if id.is_empty() {
            return None;
        }
        let found = self.art.get(id);
        if let Some(hit) = found {
            hit.last_seen.set(self.frame);
            if hit.side >= side && Instant::now() < hit.expires {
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
            let key = Art {
                session: self.session,
                id: id.into(),
                side: found.map_or(side, |hit| side.max(hit.side)),
            };
            self.send(Request::Art(key, priority));
        }
        found.map(|hit| &hit.image)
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
    pub fn save_preferences(&self) {
        self.send(Request::Preferences(self.prefs.clone()))
    }
}
