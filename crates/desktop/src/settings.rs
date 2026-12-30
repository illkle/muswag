//! Apply edits to the latest preferences so background mpv detection
//! and other settings survive each independent change.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Playback,
    ServerSync,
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

pub const AUDIO_LIMIT: usize = 5;

impl Section {
    pub fn anchor(self) -> &'static str {
        match self {
            Self::General => "settings-general",
            Self::Playback => "settings-playback",
            Self::ServerSync => "settings-server-sync",
            Self::Logout => "settings-logout",
        }
    }
}

fn sync_minutes(value: &str) -> Option<u64> {
    let n = value.parse::<u64>().ok()?;
    (n == 0 || (5..=525600).contains(&n)).then_some(n)
}

pub fn setting_error(field: usize, text: &str) -> Option<&'static str> {
    match field {
        0 if sync_minutes(text.trim()).is_none() => {
            Some("Enter 5 to 525600 minutes, or choose Never.")
        }
        0 => None,
        _ if text.trim().parse::<u32>().is_err() => Some("Enter a whole number of 0 or more."),
        _ => None,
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
        form.fields = vec![
            ("Automatic sync", self.interval.to_string()),
            ("Album", self.album_minutes.to_string()),
            ("Artist", self.artist_minutes.to_string()),
            ("Home", self.home_minutes.to_string()),
            ("Favorites", self.favorites_minutes.to_string()),
            ("Audio cache limit", self.audio_cache_mb.to_string()),
        ];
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
        if self.logging_out {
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
    }

    /// Each editor is independent. A partial number in one field must not
    /// prevent valid changes to a different setting.
    pub fn apply_setting(&mut self, field: usize, text: &str) {
        if self.settings.is_none() {
            return;
        }
        let value = text.trim();
        let p = &mut self.prefs;
        match field {
            0 => {
                let Some(minutes) = sync_minutes(value) else {
                    return;
                };
                if minutes == p.interval {
                    return;
                }
                p.interval = minutes;
            }
            _ => {
                let Ok(n) = value.parse::<u32>() else {
                    return;
                };
                let target = match field {
                    1 => &mut p.album_minutes,
                    2 => &mut p.artist_minutes,
                    3 => &mut p.home_minutes,
                    4 => &mut p.favorites_minutes,
                    AUDIO_LIMIT => &mut p.audio_cache_mb,
                    _ => return,
                };
                if *target == n {
                    if field == AUDIO_LIMIT && self.audio_cache_warning.is_some() {
                        self.send(Request::RetryAudioCache { timer: false });
                    }
                    return;
                }
                *target = n;
            }
        }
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

    pub(super) fn logout(&mut self, action: Action) {
        if self.settings != Some(Section::Logout) || self.logging_out {
            return;
        }
        match action {
            Action::SyncLogout => self.send(Request::SyncLogout),
            Action::DiscardLogout => self.send(Request::DiscardLogout(
                self.pending_changes.clone(),
                self.personal_pending.clone(),
            )),
            Action::ConfirmLogout
                if self.pending_changes.is_empty() && self.personal_pending.is_empty() =>
            {
                self.send(Request::Logout)
            }
            _ => (),
        }
    }
}
