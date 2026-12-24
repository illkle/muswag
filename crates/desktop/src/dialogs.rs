use crate::{Action as A, Model, Request, View};
use muswag_library::{Change, Credentials, Playlist, playlists::Operation};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dialog {
    Login,
    Settings,
    AlbumMenu,
    TrackMenu(i32, i32),
    SidebarMenu(i32, i32),
    Playback,
    Sync,
    Audio,
    Cache,
    About,
    Setup,
    Create,
    Edit,
    Delete,
    Logout,
}
enum Seed {
    Selected(crate::selection::SelectedRows),
    Songs(Vec<String>),
    Queued(Vec<u64>),
}

#[derive(Default)]
pub struct Form {
    pub fields: Vec<(&'static str, String)>,
    pub focus: usize,
    pub public: bool,
    pub unit: usize,
    pub choosing_unit: bool,
    pub original: Option<Playlist>,
    seed: Option<Seed>,
}
pub const SYNC_UNITS: [(&str, u64); 4] =
    [("minute", 1), ("hour", 60), ("day", 1440), ("week", 10080)];
impl<I> Model<I> {
    pub fn save_interval(&mut self) -> bool {
        let minutes = self.form.fields[0]
            .1
            .trim()
            .parse::<u64>()
            .ok()
            .and_then(|v| v.checked_mul(SYNC_UNITS[self.form.unit].1));
        let Some(interval) = minutes.filter(|v| *v == 0 || (5..=525600).contains(v)) else {
            self.error =
                "Enter a whole number between 5 minutes and 1 year, or 0 to turn off.".into();
            return false;
        };
        self.error.clear();
        let mut values = [0; 4];
        for (i, value) in values.iter_mut().enumerate() {
            let (name, input) = &self.form.fields[i + 1];
            let Ok(n) = input.trim().parse::<u32>() else {
                self.error =
                    format!("{name} cache time must be a whole number of minutes, 0 or greater.");
                return false;
            };
            *value = n;
        }
        self.prefs.interval = interval;
        [
            self.prefs.album_minutes,
            self.prefs.artist_minutes,
            self.prefs.home_minutes,
            self.prefs.favorites_minutes,
        ] = values;
        self.save_preferences();
        true
    }
    pub fn current_playlist(&self) -> Option<&Playlist> {
        let View::Playlist { id, .. } = &self.view else {
            return None;
        };
        self.entries.iter().find(|p| p.id == *id)
    }
    fn change(&mut self, base: Option<Playlist>, local: Option<Playlist>) {
        self.send(Request::Change(Change {
            base,
            local,
            attempted: false,
        }));
        self.dialog = None;
        self.form = Form::default();
    }
    pub(super) fn dialog_action(&mut self, a: A) {
        use Dialog::*;
        match a {
            A::AlbumMenu => {
                self.dialog = Some(AlbumMenu);
                self.form = Form::default();
            }
            A::Settings => {
                self.dialog = Some(Settings);
                self.form = Form::default()
            }
            A::PlaybackSettings | A::About | A::SyncSettings | A::AudioDevice | A::AudioCache => {
                self.form = Form::default();
                self.dialog = Some(match a {
                    A::SyncSettings => {
                        self.covers_cleared = false;
                        let minutes = self.prefs.interval;
                        let unit = SYNC_UNITS
                            .iter()
                            .rposition(|(_, factor)| minutes > 0 && minutes.is_multiple_of(*factor))
                            .unwrap_or(0);
                        self.form.unit = unit;
                        self.form.fields.push((
                            "Sync automatically every",
                            (minutes / SYNC_UNITS[unit].1).to_string(),
                        ));
                        for (name, minutes) in [
                            ("Album", self.prefs.album_minutes),
                            ("Artist", self.prefs.artist_minutes),
                            ("Home", self.prefs.home_minutes),
                            ("Favorites", self.prefs.favorites_minutes),
                        ] {
                            self.form.fields.push((name, minutes.to_string()));
                        }
                        Sync
                    }
                    A::AudioCache => {
                        self.form
                            .fields
                            .push(("Maximum size (MB)", self.prefs.audio_cache_mb.to_string()));
                        Cache
                    }
                    A::AudioDevice => {
                        self.form
                            .fields
                            .push(("Audio device", self.prefs.audio_device.clone()));
                        Audio
                    }
                    A::About => About,
                    _ => Playback,
                })
            }
            A::SignIn => {
                self.form = Form {
                    focus: if self.url.is_empty() { 0 } else { 2 },
                    fields: vec![
                        ("Server URL", self.url.clone()),
                        ("Username", self.username.clone()),
                        ("Password", String::new()),
                    ],
                    ..Default::default()
                };
                self.dialog = Some(Login);
            }
            A::Create
            | A::CreateSelected
            | A::CreateWithSongs(_)
            | A::CreateQueued(_)
            | A::Edit(_)
            | A::Delete(_) => {
                let (dialog, id) = match &a {
                    A::Delete(id) => (Delete, Some(id)),
                    A::Edit(id) => (Edit, Some(id)),
                    _ => (Create, None),
                };
                let original = if let Some(id) = id {
                    let Some(current) = self.entries.iter().find(|p| &p.id == id) else {
                        self.error = "Playlist no longer available".into();
                        return;
                    };
                    if current.readonly {
                        self.error = "This playlist is read-only".into();
                        return;
                    }
                    Some(current.clone())
                } else {
                    None
                };
                let mut form = Form::default();
                if dialog != Delete {
                    let current = original.as_ref();
                    form.public = current.is_some_and(|p| p.public);
                    let name = current.map_or("", |p| p.name.as_str());
                    form.fields.push(("Name", name.to_owned()));
                    if self.playlist_comments {
                        let comment = current.map_or("", |p| p.comment.as_str());
                        form.fields.push(("Description", comment.to_owned()));
                    }
                }
                form.original = original;
                form.seed = match a {
                    A::CreateSelected => Some(Seed::Selected(self.selected_rows())),
                    A::CreateWithSongs(ids) => Some(Seed::Songs(ids)),
                    A::CreateQueued(keys) => Some(Seed::Queued(keys)),
                    _ => None,
                };
                self.form = form;
                self.dialog = Some(dialog);
            }
            A::Logout => {
                self.form = Form::default();
                self.dialog = Some(Logout);
            }
            A::SyncLogout | A::DiscardLogout
                if self.dialog == Some(Logout) && !self.logging_out =>
            {
                self.send(if matches!(a, A::SyncLogout) {
                    Request::SyncLogout
                } else {
                    Request::DiscardLogout(
                        self.pending_changes.clone(),
                        self.personal_pending.clone(),
                    )
                });
            }
            A::Cancel => {
                if !self.logging_out && !self.url.is_empty() {
                    self.dialog = None;
                    self.form = Form::default()
                }
            }
            A::Submit => match self.dialog {
                Some(Cache) => {
                    let Ok(limit) = self.form.fields[0].1.trim().parse::<u32>() else {
                        self.error =
                            "Enter a whole number of megabytes, or 0 to turn off caching.".into();
                        return;
                    };
                    self.error.clear();
                    self.prefs.audio_cache_mb = limit;
                    self.save_preferences();
                    self.form = Form::default();
                    self.dialog = None;
                }
                Some(Sync | Audio) => {
                    if self.dialog == Some(Sync) {
                        if !self.save_interval() {
                            return;
                        }
                    } else {
                        self.prefs.audio_device = self.form.fields[0].1.trim().to_owned();
                        self.save_preferences();
                    }
                    self.form = Form::default();
                    self.dialog = None;
                }
                Some(Login) => {
                    let f = &self.form.fields;
                    let address = f[0].1.trim();
                    let url = if address.contains("://") || address.is_empty() {
                        address.to_string()
                    } else {
                        format!("https://{address}")
                    };
                    match Credentials::new(&url, &f[1].1, &f[2].1) {
                        Ok(auth) => {
                            self.form.fields[2].1.clear();
                            self.send(Request::Login(auth))
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
                Some(Edit | Delete)
                    if self
                        .form
                        .original
                        .as_ref()
                        .is_none_or(|original| !self.entries.contains(original)) =>
                {
                    self.error =
                        "This playlist changed. Reopen it to review the latest version.".into();
                }
                Some(Create | Edit) => {
                    let f = &self.form.fields;
                    if f[0].1.trim().is_empty() {
                        self.error = "Enter a playlist name".into();
                        return;
                    }
                    let base = self.form.original.clone();
                    let mut p = base.clone().unwrap_or_else(|| Playlist {
                        id: format!("local-{:032x}", rand::random::<u128>()),
                        ..Default::default()
                    });
                    p.name = f[0].1.trim().into();
                    if let Some((_, comment)) = f.get(1) {
                        if !self.playlist_comments && *comment != p.comment {
                            self.error =
                                "This server does not support playlist descriptions.".into();
                            return;
                        }
                        p.comment.clone_from(comment);
                    }
                    p.public = self.form.public;
                    match self.form.seed.as_ref() {
                        Some(Seed::Selected(rows)) => {
                            self.send(Request::CreateSelected(p, rows.clone()));
                        }
                        Some(Seed::Queued(keys)) => {
                            self.send(Request::CreateQueued(p, keys.clone()))
                        }
                        songs => {
                            if let Some(Seed::Songs(ids)) = songs {
                                p.songs.clone_from(ids);
                            }
                            self.change(base, Some(p));
                            return;
                        }
                    }
                    self.dialog = None;
                    self.form = Form::default();
                }
                Some(Delete) => self.change(self.form.original.clone(), None),
                Some(Logout)
                    if !self.logging_out
                        && self.pending_changes.is_empty()
                        && self.personal_pending.is_empty() =>
                {
                    self.send(Request::Logout)
                }
                Some(Logout) => (),
                _ => self.dialog = None,
            },
            A::MoveSongs(_) | A::InsertSongs(..) | A::RemoveSongs => {
                let Some(base) = self.current_playlist() else {
                    return;
                };
                if base.readonly {
                    self.error = "This playlist is read-only".into();
                    return;
                }
                if self.total != base.songs.len() {
                    self.error =
                        "Some tracks are unavailable. Sync the library before editing".into();
                    return;
                }
                let mut local = base.clone();
                let rows = &self.selected.rows;
                let (placement, operation) = match a {
                    A::MoveSongs(gap) if gap <= self.total && !rows.is_empty() => (
                        Some(move_selection(&mut local.songs, rows, gap)),
                        Operation::Move(rows.iter().copied().collect(), gap),
                    ),
                    A::InsertSongs(gap, songs) if gap <= self.total && !songs.is_empty() => {
                        let range = gap..gap + songs.len();
                        local.songs.splice(gap..gap, songs.iter().cloned());
                        (Some(range), Operation::Insert(gap, songs))
                    }
                    A::RemoveSongs => {
                        take_rows(&mut local.songs, rows);
                        (None, Operation::Remove(rows.iter().copied().collect()))
                    }
                    _ => return,
                };
                if local != *base {
                    let base = base.clone();
                    if matches!(self.dialog, Some(TrackMenu(..))) {
                        self.dialog = None;
                    }
                    self.pending_placement = placement.map(|r| (local.songs.clone(), r));
                    self.send(Request::Order(
                        Change {
                            base: Some(base),
                            local: Some(local),
                            attempted: false,
                        },
                        operation,
                    ));
                }
            }
            A::Discard(ref id) | A::CopyPlaylist(ref id) => {
                if let Some(change) = self.pending_changes.iter().find(|c| c.id() == id) {
                    self.send(Request::Resolve(
                        change.clone(),
                        matches!(a, A::CopyPlaylist(_)),
                    ));
                }
            }
            A::Retry(id) => self.send(Request::Retry(id)),
            _ => (),
        }
    }
}

fn take_rows<T>(items: &mut Vec<T>, rows: &std::collections::BTreeSet<usize>) -> Vec<T> {
    let mut selected = rows.iter().copied().peekable();
    let mut index = 0;
    items
        .extract_if(.., |_| {
            let take = selected.next_if_eq(&index).is_some();
            index += 1;
            take
        })
        .collect()
}

/// The gap is in the original order. Remove by row so repeated song IDs
/// remain independent, then insert the selected block without reversing it.
fn move_selection<T>(
    items: &mut Vec<T>,
    rows: &std::collections::BTreeSet<usize>,
    gap: usize,
) -> std::ops::Range<usize> {
    let at = gap - rows.range(..gap).count();
    let moved = take_rows(items, rows);
    let end = at + moved.len();
    items.splice(at..at, moved);
    at..end
}

#[test]
fn moves_occurrences_in_order_across_the_drop_gap() {
    for (gap, expected, range) in [
        (0, "bdabce", 0..2),
        (3, "abbdce", 2..4),
        (6, "abcebd", 4..6),
    ] {
        let mut songs = b"abbcde".to_vec();
        assert_eq!(move_selection(&mut songs, &[1, 4].into(), gap), range);
        assert_eq!(songs, expected.as_bytes());
    }
    for gap in 1..=3 {
        let mut songs = vec![1, 2, 3, 4];
        assert_eq!(move_selection(&mut songs, &[1, 2].into(), gap), 1..3);
        assert_eq!(songs, [1, 2, 3, 4]);
    }
}
