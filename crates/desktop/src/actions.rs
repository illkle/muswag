//! Route pointer and keyboard actions through the same model operations.
use super::*;
use rune_kit_core::list_nav::NavStep::{Down, End, Home, PageDown, PageUp, Up};

/// The first arrow in a popup highlights an edge. Once highlighted,
/// the cursor wraps between the last and first matching items.
pub fn popup_row(key: &str, at: Option<usize>, len: usize) -> Option<usize> {
    match (key, at) {
        ("down", None) => Home,
        ("down", _) => Down,
        ("up", _) => Up,
        _ => return None,
    }
    .target(at, len, true)
}

/// Start at the first visible row unless the key names an absolute position.
pub fn list_row(
    key: &str,
    at: Option<usize>,
    len: usize,
    first: usize,
    page: usize,
) -> Option<usize> {
    let step = match key {
        "home" => Home,
        "end" => End,
        "up" => Up,
        "down" => Down,
        "pageup" => PageUp(page),
        "pagedown" => PageDown(page),
        _ => return None,
    };
    if at.is_none() && !matches!(step, Home | End) {
        return Some(first.min(len.checked_sub(1)?));
    }
    step.target(at, len, false)
}

#[derive(Clone)]
pub enum Action {
    SetStar(Media, String, bool),
    RefreshPersonal,
    ResolvePersonal(muswag_library::personal::Issue, bool),
    FavoriteLink(Media, bool),
    Open(View),
    OpenHit(usize),
    PlayHit(usize),
    SearchFilter(Option<muswag_library::Kind>),
    PlayResult(usize),
    PlayMedia(View, Option<String>),
    FocusSearch,
    ClearSearch,
    Sort(SongField),
    SortByDateAdded,
    AlbumMenu,
    AlbumOrder(AlbumOrder),
    TileSize(usize),
    Back,
    Forward,
    ShowQueue,
    Shuffle,
    PlaySource,
    PlayAlbum(String, String),
    ShuffleSource,
    VolumeMenu,
    Mute,
    Volume { fraction: f32, save: bool },
    ReloadPlaylists,
    SyncLibrary,
    RescanLibrary,
    RetryLibrary,
    CheckServer,
    ClearCovers,
    Settings(Section),
    Zoom(i8),
    ResetSettings,
    Discover(Option<String>),
    Install,
    InstallGuide,
    Installer(usize),
    CopyInstall,
    CopyAndOpenTerminal,
    PickEngine,
    FinishSetup,

    Appearance(Theme),
    SignIn,
    ConfirmLogout,
    SyncLogout,
    OpenDiagnosticLog,
    ClearDiagnostics,
    DiscardLogout,
    Submit,
    Cancel,

    Create,
    CreateSelected,
    CreateWith(SelectedRows),
    CopyPlaylist(String),
    Edit(String),
    Delete(String),
    RemoveSongs,
    MoveSongs(usize),
    InsertSongs(usize, Vec<String>),
    Discard(String),
    Retry(String),
    ClearQueue,
    Select(usize, bool, bool),
    Activate(usize),
    Add(AddTo),
    Toggle,
    Next,
    Previous,
    Queue(u64),
    MoveQueued(QueueRows, QueueGap),
    RemoveQueued(QueueRows),
    UndoRemoval,
    Seek(f64),
}

impl<I> Model<I> {
    pub fn can_retry_library(&self) -> bool {
        (!self.online && !self.error.is_empty()) || (self.total == 0 && self.pages.failed(0))
    }

    pub fn act(&mut self, a: Action) {
        if !self.online {
            if matches!(a, Action::RetryLibrary) && !self.error.is_empty() {
                self.error.clear();
                self.loading = true;
                self.worker.restart();
                self.pages.clear();
                self.load(0);
            }
            return;
        }
        self.error.clear();
        if !matches!(
            a,
            Action::FocusSearch
                | Action::OpenHit(_)
                | Action::PlayHit(_)
                | Action::Back
                | Action::Forward
        ) {
            self.search = Search::default();
        }
        match a {
            Action::RetryLibrary if self.pages.failed(0) => self.show(self.view.clone()),
            Action::RetryLibrary => (),
            Action::OpenHit(i) => self.activate_hit(i, false),
            Action::PlayHit(i) => self.activate_hit(i, true),
            Action::PlayResult(i) => self.activate_result(i, true),
            Action::PlayMedia(view, song) => self.play_media(view, song),
            Action::SearchFilter(kind) => {
                if let View::Search {
                    query,
                    kind: previous,
                } = &self.view
                    && kind != *previous
                {
                    self.show(View::Search {
                        query: query.clone(),
                        kind,
                    });
                }
            }
            Action::FocusSearch | Action::ClearSearch => self.search.focused = true,
            Action::SetStar(kind, id, wanted) => {
                // Capture the rendered intent. Two clicks can arrive before the first
                // local write is acknowledged or a new frame has been rendered.
                let pending = self
                    .star_intents
                    .entry(kind)
                    .or_default()
                    .entry(id.clone())
                    .or_insert((!wanted, 0));
                pending.0 = !pending.0;
                pending.1 += 1;
                let wanted = pending.0;
                self.send(Request::SetStar(kind, id, wanted))
            }
            Action::RefreshPersonal => self.open_personal(true),
            Action::ResolvePersonal(issue, retry) => {
                self.send(Request::ResolvePersonal(issue, retry))
            }
            Action::FavoriteLink(kind, enabled) => {
                match kind {
                    Media::Album => self.prefs.favorite_albums_link = enabled,
                    Media::Artist => self.prefs.favorite_artists_link = enabled,
                    Media::Song => self.prefs.favorite_songs_link = enabled,
                }
                self.save_preferences()
            }
            Action::Open(v) => self.navigate(v),
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
            Action::ShowQueue => {
                self.prefs.queue_open = !self.prefs.queue_open;
                self.save_preferences()
            }
            Action::Settings(section) => self.open_settings(section),
            Action::OpenDiagnosticLog => {
                if self.settings == Some(Section::Diagnostics) && self.dialog.is_none() {
                    self.dialog = Some(Dialog::DiagnosticLog);
                    self.send(Request::Diagnostics { clear: false });
                }
            }
            Action::ClearDiagnostics => {
                if self.dialog == Some(Dialog::DiagnosticLog) {
                    self.send(Request::Diagnostics { clear: true });
                    self.send(Request::DiagnosticStats);
                }
            }
            Action::ResetSettings => {
                if self.settings.is_some()
                    && self.settings != Some(Section::Logout)
                    && self.logout_status.is_none()
                {
                    self.dialog = Some(Dialog::ResetSettings);
                }
            }
            Action::Cancel if self.dialog == Some(Dialog::ResetSettings) => self.dialog = None,
            Action::Cancel if self.dialog == Some(Dialog::DiagnosticLog) => {
                self.dialog = None;
                self.diagnostics = None;
            }
            Action::Zoom(step) => self.change_zoom(step),
            Action::ConfirmLogout | Action::SyncLogout | Action::DiscardLogout => self.logout(a),
            Action::Cancel if self.settings.is_some() => {
                if self.logout_status.is_some() {
                    return;
                }
                if self.settings == Some(Section::Logout) {
                    self.settings = Some(Section::ServerSync);
                } else {
                    self.settings = None;
                    self.diagnostic_stats = None;
                    self.diagnostics = None;
                    self.form = Form::default();
                }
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
            Action::ClearCovers => {
                if self.cover_cache != CoverCache::Clearing {
                    self.cover_cache = CoverCache::Clearing;
                    self.send(Request::ClearCovers(self.art.epoch));
                }
            }
            Action::CheckServer => self.check_server(),
            Action::SyncLibrary | Action::RescanLibrary => {
                if !self.sync.active() {
                    let force = matches!(a, Action::RescanLibrary);
                    self.start_catalog(force);
                    self.send(Request::Sync { force });
                }
            }
            Action::Shuffle => self.control(Control::Shuffle(!self.shuffle)),
            Action::PlayAlbum(id, name) => {
                self.control(Control::Start(View::Album { id, name }, PlayFrom::First))
            }
            Action::PlaySource => self.control(Control::Start(self.view.clone(), PlayFrom::First)),
            Action::ShuffleSource => {
                self.control(Control::Start(self.view.clone(), PlayFrom::Shuffle))
            }
            Action::Mute => self.set_volume(self.volume, !self.muted, true),
            Action::Volume { fraction, save } => self.set_volume(fraction, false, save),
            Action::AlbumOrder(order) => self.sort_albums(order),
            Action::TileSize(size) => {
                self.prefs.tile_size = size;
                self.dialog = None;
                self.scroll = Some(0);
                self.save_preferences();
            }
            Action::Sort(col) => self.sort_songs(col),
            Action::SortByDateAdded => self.sort_by_date_added(),
            Action::Select(i, shift, toggle) => self.select_row(i, shift, toggle),
            Action::Activate(i) => self.activate(i),
            Action::Add(target) => self.add_selection(target),
            Action::Toggle => self.control(Control::Toggle),
            Action::Next => self.control(Control::Next),
            Action::Previous => self.control(Control::Previous),
            Action::Queue(key) => self.control(Control::Select(key)),
            Action::MoveQueued(keys, before) => self.control(Control::Move(keys, before)),
            Action::RemoveQueued(keys) => self.control(Control::Remove(keys)),
            Action::ClearQueue => self.control(Control::ClearManual),
            Action::UndoRemoval => self.send(Request::UndoRemoval),
            Action::Seek(f) => self.seek(f),
            other => self.dialog_action(other),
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
        if key == "enter"
            && self.can_retry_library()
            && !self.search.focused
            && self.dialog.is_none()
            && self.settings.is_none()
        {
            self.act(Action::RetryLibrary);
            return true;
        }
        if !self.online || self.dialog.is_some() || self.settings.is_some() {
            return false;
        }
        if self.search.focused {
            if cmd && shift && key == "enter" {
                if self.search.current()
                    && let Some(hit) = self.search.cursor.and_then(|i| self.search.hits.get(i))
                {
                    self.add_result(&hit.item, AddTo::Queue(QueueGap::Enqueue));
                }
                return true;
            }
            return self.search_key(key);
        }
        if !self.view.tile_grid()
            && let Some(i) = list_row(key, self.selected.cursor, self.total, first, page)
        {
            self.find_id += 1;
            if cmd {
                self.selected.cursor = Some(i);
            } else {
                self.selected
                    .select(i, shift && !self.view.is_search(), false);
            }
            self.scroll = Some(i);
            return true;
        }
        if cmd {
            match key {
                "f" => self.act(Action::FocusSearch),
                "," => self.act(Action::Settings(Section::General)),
                "r" if shift => self.act(Action::RefreshPersonal),
                "p" if shift => self.act(Action::ReloadPlaylists),
                "r" => self.act(Action::SyncLibrary),
                "n" => self.act(Action::Create),
                "enter" if shift => self.act(Action::Add(AddTo::Queue(QueueGap::Enqueue))),
                "enter" if self.view.is_search() => return false,
                "enter" => {
                    if let Some(i) = self.selected.cursor {
                        self.selected.select(i, false, true);
                    }
                }
                "a" if self.total > 0 && !self.view.is_search() => {
                    self.selected.select_range(0..self.total);
                }
                "z" if !shift => self.act(Action::UndoRemoval),
                _ => return false,
            }
            return true;
        }
        let typing = !self.prefix.is_empty() && self.last_key.elapsed() < Duration::from_secs(1);
        match key {
            "escape" if !self.selected.is_empty() => self.selected = Selection::default(),
            "escape" => match self.view {
                View::Album { .. } | View::Artist { .. } | View::Search { .. } => {
                    self.act(Action::Back)
                }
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
            _ if key.chars().count() == 1 || key == "backspace" => match &self.view {
                View::Songs(list) if key != "backspace" => {
                    if !typing {
                        self.prefix.clear()
                    }
                    self.prefix.push_str(key);
                    self.last_key = Instant::now();
                    self.find_id += 1;
                    self.send(Request::Find(self.find_id, *list, self.prefix.clone()));
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }
}
