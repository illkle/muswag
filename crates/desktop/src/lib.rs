mod actions;
mod artwork;
mod browsing;
mod controls;
mod covers;
mod dialogs;
mod events;
mod icons;
mod item;
mod layout;
mod pages;
mod search;
mod selection;
mod settings;
#[cfg(test)]
mod tests;
mod transport;
mod worker;

pub use actions::{Action, list_row, popup_row};
pub use artwork::ArtworkState;
pub use browsing::{SongList, View};
pub use dialogs::{Dialog, Form};
pub use icons::*;
pub use image::RgbaImage;
pub use item::{Item, time};
pub use layout::*;
pub use muswag_library::{
    AlbumOrder, CatalogProgress, QueueGap, QueueRows, QueueTail, SongField, SongOrder,
};
use pages::PageCache;
pub use pages::{PageSlot, ReadKey};
pub use search::{Search, SearchHit};
pub use selection::{AddTo, SelectedRows, Selection};
pub use settings::{CatalogSync, CoverCache, NumericSetting, RefreshPage, Section, SyncState};
pub use worker::{Event, Page, Transport};

pub use muswag_library::personal::Media;
use muswag_library::personal::{Counts, Resource, Stars};
use muswag_library::{Change, Playlist};
use std::{
    cell::RefCell,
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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct AccountEpoch(u64);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ArtEpoch(u64);

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Art {
    epoch: ArtEpoch,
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

pub struct PlaylistIssue {
    pub message: String,
    pub retrying: bool,
}

pub struct Model<I> {
    pub stars: Stars,
    star_intents: HashMap<Media, HashMap<String, (bool, usize)>>,
    pub counts: Counts,
    pub home: [Vec<Item>; 2],
    failures: HashSet<Resource>,
    pub cover_cache: CoverCache,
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
    pub sync: SyncState,
    pub dialog: Option<Dialog>,
    pub settings: Option<Section>,
    pub form: Form,
    pub entries: Arc<[Playlist]>,
    pub pending_changes: Vec<Change>,
    pub oldest_playlist_edit: Option<std::time::SystemTime>,
    pub personal_pending: muswag_library::personal::Pending,
    pub playlist_issues: HashMap<String, PlaylistIssue>,
    pub diagnostic_stats: Option<Result<muswag_library::personal::DiagnosticStats, &'static str>>,
    pub diagnostics: Option<Result<Vec<muswag_library::personal::Diagnostic>, &'static str>>,
    pub logout_status: Option<&'static str>,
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
    account: AccountEpoch,
    row_revision: i64,
    pages: PageCache<30>,
    recent: Vec<(View, Page)>,
    pub selected: Selection,
    // A view change or a new edit retires any earlier placement request.
    playlist_edit: u64,
    pub now: Option<Item>,
    playlist_row: Option<(String, usize)>,
    playing_row: Option<usize>,
    pub upcoming: Vec<Item>,
    pub queue_keys: Arc<[u64]>,
    pub manual_len: usize,
    pub unplayable: HashSet<String>,
    queue_pages: PageCache<8>,
    pub source_name: String,
    pub queue_tail: QueueTail,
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
    pub audio_cache_warning: Option<String>,
    pub online: bool,
    pub loading: bool,
    pub art: ArtworkState<I>,
    pub scroll: Option<usize>,
    pub prefix: String,
    last_key: Instant,
    find_id: u64,
}
impl<I> Model<I> {
    pub fn new() -> (Self, async_channel::Receiver<Event>) {
        Self::connect(None)
    }
    /// Drain earlier edits and the final playback checkpoint off the UI thread.
    pub fn shutdown(&mut self, finished: impl FnOnce() + Send + 'static) {
        let Some(worker) = self.worker.stop() else {
            finished();
            return;
        };
        let _ = worker::background("library-shutdown", move || {
            let _ = worker.join();
            finished();
        });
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
            sync: SyncState::default(),
            dialog: None,
            settings: None,
            form: Form::default(),
            entries: Arc::default(),
            pending_changes: vec![],
            oldest_playlist_edit: None,
            personal_pending: Default::default(),
            playlist_issues: Default::default(),
            diagnostic_stats: None,
            diagnostics: None,
            logout_status: None,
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
            account: AccountEpoch::default(),
            row_revision: 0,
            pages: PageCache::default(),
            recent: Vec::new(),
            selected: Selection::default(),
            playlist_edit: 0,
            now: None,
            playlist_row: None,
            playing_row: None,
            upcoming: vec![],
            queue_keys: Arc::default(),
            manual_len: 0,
            unplayable: HashSet::new(),
            queue_pages: PageCache::default(),
            source_name: String::new(),
            queue_tail: Default::default(),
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
            audio_cache_warning: None,
            online: false,
            loading: true,
            art: ArtworkState::default(),
            cover_cache: CoverCache::Idle,
            scroll: None,
            prefix: String::new(),
            last_key: Instant::now(),
            find_id: 0,
        }
    }
    fn send(&self, r: Request) {
        if matches!(r, Request::Find(..) | Request::LocateSong(..)) {
            self.worker.navigated(self.generation, self.find_id);
        }
        let _ = self.worker.requests.try_send(r);
    }
    fn control(&self, c: Control) {
        self.send(Request::Control(c))
    }
    pub fn artwork(&self, item: &Item, side: u32) -> Option<&I> {
        self.art.get(item, side, |key, priority| {
            self.send(Request::Art(key, priority))
        })
    }
    pub fn status(&self) -> &str {
        if !self.error.is_empty() {
            &self.error
        } else if !self.online {
            "Opening library…"
        } else if self.can_retry_library() {
            "Could not read the library."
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
