mod controls;
mod icons;
mod layout;
mod search;
mod worker;

pub use image::{Frame, RgbaImage};
pub use search::Search;
pub use worker::Event;
use worker::{Request, Worker};
mod dialogs;
pub use dialogs::{Dialog, Form};
use muswag_library::{Change, Playlist, Record, player::Update};
use std::ops::Range;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use worker::Control;

const PAGE: usize = 100;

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
    pub mpv_path: String,
    pub audio_device: String,
    pub interval: u64,
    pub queue_open: bool,
    pub album_order: String,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            mpv_path: String::new(),
            audio_device: String::new(),
            interval: 0,
            queue_open: false,
            album_order: "year-desc".into(),
        }
    }
}

pub use icons::*;
pub use layout::*;

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Songs(String),
    Albums,
    Artists,
    Artist { id: String, name: String },
    Playlist { id: String, name: String },
    Album { id: String, name: String },
}
impl View {
    pub fn songs() -> Self {
        Self::Songs("title".into())
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Songs(_) => "Songs",
            Self::Albums => "Albums",
            Self::Artists => "Artists",
            Self::Artist { name, .. } | Self::Playlist { name, .. } => name,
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
    pub cover: String,
    pub portrait: bool,
    pub time: String,
    pub key: u64,
    pub year: String,
    pub track: Option<usize>,
    pub seconds: f64,
}
pub fn time(seconds: f64) -> String {
    let t = seconds as u32;
    format!("{}:{:02}", t / 60, t % 60)
}
impl From<&Record> for Item {
    fn from(r: &Record) -> Self {
        Self {
            id: r.id.clone(),
            title: r.title.clone(),
            artist: r.artist.clone(),
            album: r.album.clone(),
            album_id: r.album_id.clone(),
            artist_id: r.artist_id.clone(),
            cover: r.cover.clone(),
            time: time(r.duration),
            seconds: r.duration,
            year: r.release.chars().take(4).collect(),
            track: r.track,
            ..Default::default()
        }
    }
}
impl Item {
    pub fn artist_view(&self) -> View {
        View::Artist {
            id: self.id.clone(),
            name: self.title.clone(),
        }
    }

    fn portrait(r: &Record) -> Self {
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
    portrait: bool,
}
#[derive(Clone)]
pub enum Action {
    Open(View),
    FocusSearch,
    ClearSearch,
    Sort(&'static str),
    AlbumOrder(bool),
    Back,
    Forward,
    ShowQueue,
    Shuffle,
    ShuffleSource,
    Mute,
    Volume(f64),
    ReloadPlaylists,
    Settings,
    PlaybackSettings,
    Appearance(Theme),
    CycleSync,
    SignIn,
    Logout,
    Submit,
    Cancel,
    Field(usize),
    Create,
    Edit,
    Delete,
    Append(String),
    RemoveSongs,
    MoveSongs(bool),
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
    Remove(u64),
    MoveBefore(u64, u64),
    Seek(f64),
}
#[derive(Default)]
pub struct Selection {
    pub rows: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
}
impl Selection {
    fn select(&mut self, i: usize, shift: bool, toggle: bool) {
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
    pub playlists: Vec<(String, String)>,
    pub server: String,
    pub url: String,
    pub username: String,
    pub progress: String,
    pub dialog: Option<Dialog>,
    pub form: Form,
    pub entries: Vec<Playlist>,
    pub pending_changes: Vec<Change>,
    pub prefs: Preferences,
    pub shuffle: bool,
    pub volume: f32,
    pub muted: bool,

    pub detail: Option<Item>,
    pub metadata: String,
    pub generation: u64,
    session: u64,
    pages: HashMap<usize, Vec<Item>>,
    pending: RefCell<HashSet<usize>>,
    pub selected: Selection,
    pub now: Option<Item>,
    pub manual: Vec<Item>,
    pub upcoming: Vec<Item>,
    pub playing: bool,
    pub pos: f64,
    pub duration: f64,
    pub error: String,
    pub online: bool,
    pub loading: bool,
    art: HashMap<Art, Option<I>>,
    art_order: VecDeque<Art>,
    waiting: RefCell<HashSet<Art>>,
    pub scroll: Option<usize>,
    pub prefix: String,
    last_key: Instant,
    find_id: u64,
}
impl<I> Model<I> {
    pub fn new() -> (Self, async_channel::Receiver<Event>) {
        let (worker, events) = worker::connect();
        (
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
                playlists: vec![],
                server: String::new(),
                url: String::new(),
                username: String::new(),
                progress: String::new(),
                dialog: None,
                form: Form::default(),
                entries: vec![],
                pending_changes: vec![],
                prefs: Preferences::default(),
                shuffle: false,
                volume: 0.,
                muted: false,

                detail: None,
                metadata: String::new(),
                generation: 0,
                session: 0,
                pages: HashMap::new(),
                pending: RefCell::default(),
                selected: Selection::default(),
                now: None,
                manual: vec![],
                upcoming: vec![],
                playing: false,
                pos: 0.,
                duration: 0.,
                error: String::new(),
                online: false,
                loading: true,
                art: HashMap::new(),
                art_order: VecDeque::new(),
                waiting: RefCell::default(),
                scroll: None,
                prefix: String::new(),
                last_key: Instant::now(),
                find_id: 0,
            },
            events,
        )
    }
    fn send(&self, r: Request) {
        let _ = self.worker.requests.try_send(r);
    }
    fn control(&self, c: Control) {
        self.send(Request::Control(c))
    }
    fn load(&self, start: usize) {
        if self.online && self.pending.borrow_mut().insert(start) {
            let _ = self.worker.requests.try_send(Request::Page(
                self.generation,
                self.view.clone(),
                start,
                self.prefs.album_order.clone(),
            ));
        }
    }
    pub fn item(&self, i: usize) -> Option<&Item> {
        if i >= self.total {
            return None;
        }
        let start = match self.view {
            View::Albums | View::Songs(_) => i / PAGE * PAGE,
            _ => 0,
        };
        if let Some(page) = self.pages.get(&start) {
            return page.get(i - start);
        }
        self.load(start);
        None
    }
    pub fn image(&self, id: &str, large: bool) -> Option<&I> {
        self.load_art(id, large, false)
    }
    pub fn artwork(&self, item: &Item, large: bool) -> Option<&I> {
        self.load_art(&item.cover, large, item.portrait)
    }
    fn load_art(&self, id: &str, large: bool, portrait: bool) -> Option<&I> {
        if id.is_empty() {
            return None;
        }
        let key = Art {
            session: self.session,
            id: id.into(),
            large,
            portrait,
        };
        if let Some(value) = self.art.get(&key) {
            return value.as_ref();
        }
        let mut waiting = self.waiting.borrow_mut();
        if waiting.len() < 64
            && !waiting.contains(&key)
            && self
                .worker
                .requests
                .try_send(Request::Art(key.clone()))
                .is_ok()
        {
            waiting.insert(key);
        }
        None
    }
    pub fn layout(&self, width: f32) -> Layout {
        let artist = matches!(self.view, View::Artist { .. });
        let mut layout = Layout::new(
            width,
            self.prefs.queue_open,
            artist || matches!(self.view, View::Album { .. }),
        );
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
        if self.view != view {
            self.back.push(self.view.clone());
            self.forward.clear();
            self.open(view);
        }
    }
    fn open(&mut self, view: View) {
        self.releases.clear();
        let view = if view == View::Artists {
            self.artists.first().map(Item::artist_view).unwrap_or(view)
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
        self.total = 0;
        self.scroll = Some(0);
        self.loading = true;
        self.load(0)
    }
    pub fn update(&mut self, event: Event, make: impl FnOnce(RgbaImage) -> I) -> Vec<I> {
        let mut removed = vec![];
        match event {
            Event::Preferences(p) => {
                self.prefs = p;
                #[cfg(feature = "snap")]
                if std::env::var("MUSWAG_QUEUE").as_deref() == Ok("1") {
                    self.prefs.queue_open = true;
                }
            }
            Event::Session(url, user) => {
                self.session += 1;
                self.waiting.get_mut().clear();
                self.online = true;
                self.error.clear();
                self.progress.clear();
                self.server = url
                    .split_once("://")
                    .map_or(&*url, |(_, v)| v)
                    .split('/')
                    .next()
                    .unwrap_or_default()
                    .into();
                self.url = url;
                self.username = user;
                self.dialog = None;
                self.form = Form::default();
                if self.url.is_empty() {
                    self.act(Action::SignIn)
                }
                if self.url.is_empty() {
                    self.view = View::songs();
                }
                self.back.clear();
                self.forward.clear();
                self.search = Search::default();
                removed.extend(self.art.drain().filter_map(|(_, i)| i));
                self.art_order.clear();
            }
            Event::Library(playlists, artists, edits) => {
                self.artists = artists;
                self.entries = playlists;
                self.pending_changes = edits;
                self.playlists = self
                    .entries
                    .iter()
                    .map(|p| (p.id.clone(), p.name.clone()))
                    .collect();
                let mut view = self.view.clone();
                if let View::Playlist { id, .. } = &view
                    && !self.entries.iter().any(|p| p.id == *id)
                {
                    view = View::songs();
                }
                self.art.retain(|_, img| img.is_some());
                self.art_order.retain(|k| self.art.contains_key(k));
                self.open(view);
            }
            Event::Transport(t) => {
                self.shuffle = t.shuffled;
                self.now = t.now;
                self.manual = t.manual;
                self.upcoming = t.upcoming;
                self.playing = t.playing;
                self.volume = t.volume as f32 / 100.;
                self.muted = t.muted;
                self.pos = t.position;
                self.duration = self.now.as_ref().map_or(0., |i| i.seconds);
            }
            Event::Player(u) => match u {
                Update::Position(p) => self.pos = p,
                Update::Duration(d) => self.duration = d,
                Update::Pause(p) => self.playing = !p && self.now.is_some(),
                _ => (),
            },
            Event::Status(s) => self.progress = s,
            Event::Results(q, hits) => self.search.set(q, hits),
            Event::Page(g, start, data) if self.generation == g => {
                self.pending.get_mut().remove(&start);
                if start == 0 {
                    self.releases = data.releases.into_iter().collect();
                    self.detail = data.detail;
                    self.metadata = data.metadata;
                    // Warm the first viewport even when the OS has suspended presentation.
                    for row in data.rows.iter().take(15) {
                        self.artwork(row, self.view == View::Albums);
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
            Event::Jump(g, i) if self.find_id == g && i < self.total => {
                self.selected.select(i, false, false);
                self.scroll = Some(i)
            }
            Event::Image(key, img) if key.session == self.session => {
                self.waiting.get_mut().remove(&key);
                // Evict incrementally, avoiding a burst of reloads on a full cache.
                if self.art.len() >= 160
                    && let Some(old) = self.art_order.pop_front()
                {
                    removed.extend(self.art.remove(&old).flatten());
                }
                self.art_order.push_back(key.clone());
                self.art.insert(key, img.map(make));
            }
            Event::Error(e) => {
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
            Action::CycleSync => {
                self.prefs.interval = match self.prefs.interval {
                    0 => 15,
                    15 => 30,
                    30 => 60,
                    _ => 0,
                };
                self.save_preferences()
            }
            Action::ReloadPlaylists => self.send(Request::Sync),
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
            Action::AlbumOrder(reverse) => {
                self.prefs.album_order = match (self.prefs.album_order.as_str(), reverse) {
                    ("year-desc", true) => "year",
                    ("year", true) => "year-desc",
                    ("artist", true) => "artist-desc",
                    ("artist-desc", true) => "artist",
                    ("year" | "year-desc", false) => "artist",
                    ("artist" | "artist-desc", false) => "added",
                    _ => "year-desc",
                }
                .into();
                self.save_preferences();
                self.open(View::Albums)
            }
            Action::Sort(col) => {
                if let View::Songs(sort) = &self.view {
                    self.open(View::Songs(if sort == col {
                        format!("{col}-desc")
                    } else {
                        col.into()
                    }))
                }
            }
            Action::Select(i, shift, toggle) => {
                if matches!(self.view, View::Albums | View::Artists) {
                    self.act(Action::Activate(i))
                } else if i < self.total {
                    self.find_id += 1;
                    self.selected.select(i, shift, toggle)
                }
            }
            Action::Activate(i) => {
                if let Some(row) = self.item(i) {
                    if self.view == View::Albums {
                        self.navigate(View::Album {
                            id: row.id.clone(),
                            name: row.title.clone(),
                        })
                    } else {
                        self.control(Control::Start(self.view.clone(), Some(i)))
                    }
                }
            }
            Action::Add => self.add(None),
            Action::Append(id) => self.add(Some(id)),
            Action::Toggle => self.control(Control::Toggle),
            Action::Next => self.control(Control::Next),
            Action::Previous => self.control(Control::Previous),
            Action::Queue(key) => self.control(Control::Select(key)),
            Action::MoveBefore(key, before) => self.control(Control::Move(key, before)),
            Action::Remove(key) => self.control(Control::Remove(key)),
            Action::ClearQueue => self.control(Control::Clear),
            Action::Seek(f) => self.control(Control::Seek(f.clamp(0., 0.999) * self.duration)),
            other => self.dialog_action(other),
        }
    }
    fn add(&self, playlist: Option<String>) {
        if self.selected.rows.is_empty() {
            return;
        }
        if let View::Songs(sort) = &self.view {
            self.send(Request::Selection(
                sort.clone(),
                self.selected.ranges(),
                playlist,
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
                self.control(Control::Enqueue(ids))
            }
        }
    }
    pub fn key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
        if !self.online {
            return false;
        }
        if self.dialog.is_some() {
            return self.dialog_key(key, shift, cmd);
        }
        if self.search.focused && !cmd {
            return self.search_key(key);
        }
        if cmd {
            match key {
                "f" => self.act(Action::FocusSearch),
                "," => self.act(Action::Settings),
                "r" => self.act(Action::ReloadPlaylists),
                "n" => self.act(Action::Create),
                "enter" => self.act(Action::Add),
                "a" if self.view != View::Albums && self.total > 0 => {
                    self.selected.select(0, false, false)
                }
                _ => return false,
            }
            if key == "a" {
                self.selected.select(self.total - 1, true, false)
            }
            return true;
        }
        let typing = !self.prefix.is_empty() && self.last_key.elapsed() < Duration::from_secs(1);
        match key {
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
                if self.total > 0 && self.view != View::Albums =>
            {
                let at = self.selected.cursor.unwrap_or(0);
                let i = match key {
                    "up" => at.saturating_sub(1),
                    "down" => at + usize::from(self.selected.cursor.is_some()),
                    "home" => 0,
                    "end" => self.total - 1,
                    "pageup" => at.saturating_sub(10),
                    _ => at + 10,
                }
                .min(self.total - 1);
                self.find_id += 1;
                self.selected.select(i, shift, false);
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
                        sort.clone(),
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
