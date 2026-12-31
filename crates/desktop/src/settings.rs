//! Apply edits to the latest preferences so background mpv detection
//! and other settings survive each independent change.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Playback,
    ServerSync,
    Diagnostics,
    Logout,
}

/// A playlist refresh can outlive the catalog request or run on its own.
#[derive(Default)]
pub struct SyncState {
    pub catalog: Option<CatalogSync>,
    pub playlists: bool,
    pub catalog_error: Option<String>,
    pub playlist_error: Option<String>,
}

pub struct CatalogSync {
    pub force: bool,
    pub stage: Option<CatalogProgress>,
}

impl SyncState {
    pub fn active(&self) -> bool {
        self.catalog.is_some() || self.playlists
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoverCache {
    Idle,
    Clearing,
    Cleared,
    Failed,
}

impl Section {
    pub fn anchor(self) -> &'static str {
        match self {
            Self::General => "settings-general",
            Self::Playback => "settings-playback",
            Self::ServerSync => "settings-server-sync",
            Self::Diagnostics => "settings-diagnostics",
            Self::Logout => "settings-logout",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefreshPage {
    Album,
    Artist,
    Home,
    Favorites,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NumericSetting {
    AutoSync,
    Refresh(RefreshPage),
    AudioCacheMb,
}

const SYNC: &[(u32, &str)] = &[
    (0, "Never"),
    (5, "5 min"),
    (15, "15 min"),
    (60, "1 hour"),
    (360, "6 hours"),
    (1440, "1 day"),
    (10080, "1 week"),
];
const PAGES: &[(u32, &str)] = &[
    (0, "Always"),
    (1, "1 min"),
    (5, "5 min"),
    (15, "15 min"),
    (60, "1 hour"),
];

impl NumericSetting {
    // The form's storage order also defines Rune's existing field-N keys.
    pub const ALL: [Self; 6] = [
        Self::AutoSync,
        Self::Refresh(RefreshPage::Album),
        Self::Refresh(RefreshPage::Artist),
        Self::Refresh(RefreshPage::Home),
        Self::Refresh(RefreshPage::Favorites),
        Self::AudioCacheMb,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&field| field == self).unwrap()
    }

    pub fn presets(self) -> &'static [(u32, &'static str)] {
        match self {
            Self::AutoSync => SYNC,
            Self::Refresh(_) => PAGES,
            Self::AudioCacheMb => &[],
        }
    }

    pub fn parse(self, text: &str) -> Result<u32, &'static str> {
        let n = text.trim().parse::<u32>();
        match self {
            Self::AutoSync => n
                .ok()
                .filter(|&n| n == 0 || (5..=525600).contains(&n))
                .ok_or("Enter 5 to 525600 minutes, or choose Never."),
            _ => n.map_err(|_| "Enter a whole number of 0 or more."),
        }
    }

    fn current(self, p: &Preferences) -> (&'static str, u64) {
        use RefreshPage::*;
        match self {
            Self::AutoSync => ("Automatic sync", p.interval),
            Self::Refresh(Album) => ("Album", p.album_minutes.into()),
            Self::Refresh(Artist) => ("Artist", p.artist_minutes.into()),
            Self::Refresh(Home) => ("Home", p.home_minutes.into()),
            Self::Refresh(Favorites) => ("Favorites", p.favorites_minutes.into()),
            Self::AudioCacheMb => ("Audio cache limit", p.audio_cache_mb.into()),
        }
    }

    fn set(self, p: &mut Preferences, n: u32) {
        use RefreshPage::*;
        match self {
            Self::AutoSync => p.interval = n.into(),
            Self::Refresh(Album) => p.album_minutes = n,
            Self::Refresh(Artist) => p.artist_minutes = n,
            Self::Refresh(Home) => p.home_minutes = n,
            Self::Refresh(Favorites) => p.favorites_minutes = n,
            Self::AudioCacheMb => p.audio_cache_mb = n,
        }
    }
}

impl Preferences {
    pub fn favorite_link(&self, kind: Media) -> bool {
        match kind {
            Media::Song => self.favorite_songs_link,
            Media::Album => self.favorite_albums_link,
            Media::Artist => self.favorite_artists_link,
        }
    }

    pub const FAVORITE_LINKS: [(Media, &'static str, &'static str); 3] = [
        (Media::Album, "Albums", "Favorite albums"),
        (Media::Artist, "Artists", "Favorite artists"),
        (Media::Song, "Songs", "Favorite songs"),
    ];

    fn settings_form(&self) -> Form {
        let mut form = Form::default();
        form.fields = NumericSetting::ALL
            .into_iter()
            .map(|field| {
                let (title, value) = field.current(self);
                (title, value.to_string())
            })
            .collect();
        form
    }
}

impl<I> Model<I> {
    pub(super) fn start_catalog(&mut self, force: bool) {
        self.sync.catalog = Some(CatalogSync { force, stage: None });
        self.sync.catalog_error = None;
        self.progress = "Checking library…".into();
    }

    pub(super) fn check_server(&mut self) {
        if !self.url.is_empty() {
            self.server_probe += 1;
            self.server_reachable = None;
            self.send(Request::CheckServer(self.server_probe));
        }
    }

    pub(super) fn open_settings(&mut self, section: Section) {
        if self.logout_status.is_some() {
            return;
        }
        if self.settings.is_none() {
            self.form = self.prefs.settings_form();
            if self.cover_cache != CoverCache::Clearing {
                self.cover_cache = CoverCache::Idle;
            }
            self.check_server();
        }
        self.settings = Some(section);
        self.diagnostic_stats = None;
        self.diagnostics = None;
        if section == Section::Diagnostics {
            self.send(Request::DiagnosticStats);
        }
    }

    /// Each editor is independent. A partial number in one field must not
    /// prevent valid changes to a different setting.
    pub fn apply_setting(&mut self, field: NumericSetting, text: &str) {
        if self.settings.is_none() {
            return;
        }
        let Ok(value) = field.parse(text) else {
            return;
        };
        if field.current(&self.prefs).1 == u64::from(value) {
            if field == NumericSetting::AudioCacheMb && self.audio_cache_warning.is_some() {
                self.send(Request::RetryAudioCache { timer: false });
            }
            return;
        }
        field.set(&mut self.prefs, value);
        self.save_preferences();
    }

    pub(super) fn reset_settings(&mut self) {
        let p = &self.prefs;
        let reset_engine = !p.mpv_path.is_empty();
        self.prefs = Preferences {
            setup_done: p.setup_done,
            queue_open: p.queue_open,
            tile_size: p.tile_size,
            album_order: p.album_order,
            audio_device: p.audio_device.clone(),
            mpv_path: p.mpv_path.clone(),
            ..Default::default()
        };
        self.form = self.prefs.settings_form();
        self.save_preferences();
        if reset_engine {
            self.send(Request::Discover(Some(String::new())));
        }
    }

    pub fn playlist_needs_review(&self, id: &str) -> bool {
        self.playlist_issues
            .get(id)
            .is_some_and(|issue| !issue.retrying)
    }

    pub fn logout_needs_review(&self) -> bool {
        !self.personal_pending.issues.is_empty()
            || self
                .pending_changes
                .iter()
                .any(|change| self.playlist_needs_review(change.id()))
    }

    pub(super) fn logout(&mut self, action: Action) {
        if self.settings != Some(Section::Logout) || self.logout_status.is_some() {
            return;
        }
        let request = match action {
            Action::SyncLogout if !self.logout_needs_review() => Request::SyncLogout,
            Action::DiscardLogout => {
                Request::DiscardLogout(self.pending_changes.clone(), self.personal_pending.clone())
            }
            Action::ConfirmLogout
                if self.pending_changes.is_empty() && self.personal_pending.is_empty() =>
            {
                Request::Logout
            }
            _ => return,
        };
        // Lock the decision immediately, including while publication defers the request.
        let status = if matches!(request, Request::SyncLogout) {
            "Syncing changes before logging out…"
        } else {
            "Logging out…"
        };
        if self.worker.requests.try_send(request).is_ok() {
            self.logout_status = Some(status);
        } else {
            self.error = "Could not log out. Restart the app and try again.".into();
        }
    }
}
