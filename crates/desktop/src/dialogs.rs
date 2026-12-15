use crate::{Action as A, Model, Request, View};
use muswag_library::{Change, Credentials, Playlist};

#[derive(Clone, Copy, PartialEq)]
pub enum Dialog {
    Login,
    Settings,
    AlbumMenu,
    Playback,
    Sync,
    Audio,
    About,
    Setup,
    Create,
    Edit,
    Delete,
    Logout,
}
#[derive(Default)]
pub struct Form {
    pub fields: Vec<(&'static str, String)>,
    pub focus: usize,
    pub public: bool,
    pub unit: usize,
    pub choosing_unit: bool,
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
        if self.prefs.interval != interval {
            self.prefs.interval = interval;
            self.save_preferences();
        }
        true
    }
    fn current_playlist(&self) -> Option<Playlist> {
        let View::Playlist { id, .. } = &self.view else {
            return None;
        };
        self.entries.iter().find(|p| p.id == *id).cloned()
    }
    fn change(&mut self, base: Option<Playlist>, local: Option<Playlist>) {
        if !self.progress.is_empty() {
            self.error = "Wait for sync to finish".into();
            return;
        }
        self.send(Request::Change(Change {
            base,
            local,
            attempted: false,
        }));
        self.dialog = None;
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
            A::PlaybackSettings | A::About | A::SyncSettings | A::AudioDevice => {
                self.form = Form::default();
                self.dialog = Some(match a {
                    A::SyncSettings => {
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
                        Sync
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
            A::Create | A::Edit => {
                let editing = matches!(a, A::Edit);
                let current = if editing {
                    self.current_playlist().unwrap_or_default()
                } else {
                    Playlist::default()
                };
                self.form = Form {
                    public: current.public,
                    fields: vec![("Name", current.name), ("Description", current.comment)],
                    ..Default::default()
                };
                self.dialog = Some(if editing { Edit } else { Create });
            }
            A::Delete => {
                self.form = Form::default();
                self.dialog = Some(Delete);
            }
            A::Logout => {
                self.form = Form::default();
                self.dialog = Some(Logout);
            }
            A::Cancel => {
                if !self.url.is_empty() {
                    self.dialog = None;
                    self.form = Form::default()
                }
            }
            A::Submit => match self.dialog {
                Some(Sync | Audio) => {
                    if self.dialog == Some(Sync) {
                        if !self.save_interval() {
                            return;
                        }
                    } else {
                        self.prefs.audio_device = self.form.fields[0].1.trim().to_owned();
                    }
                    self.save_preferences();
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
                Some(Create | Edit) => {
                    let f = &self.form.fields;
                    if f[0].1.trim().is_empty() {
                        self.error = "Enter a playlist name".into();
                        return;
                    }
                    let base = if self.dialog == Some(Edit) {
                        self.current_playlist()
                    } else {
                        None
                    };
                    let mut p = base.clone().unwrap_or_else(|| Playlist {
                        id: format!("local-{:032x}", rand::random::<u128>()),
                        ..Default::default()
                    });
                    p.name = f[0].1.trim().into();
                    p.comment = f[1].1.clone();
                    p.public = self.form.public;
                    self.change(base, Some(p));
                }
                Some(Delete) => {
                    if let Some(p) = self.current_playlist() {
                        self.change(Some(p), None)
                    }
                }
                Some(Logout) => self.send(Request::Logout),
                _ => self.dialog = None,
            },
            A::MoveSongs(_) | A::RemoveSongs => {
                if let Some(base) = self.current_playlist() {
                    let mut local = base.clone();
                    if self.total != local.songs.len() {
                        self.error =
                            "Some tracks are unavailable. Sync the library before editing".into();
                        return;
                    }
                    let rows = &self.selected.rows;
                    match a {
                        A::MoveSongs(up) => {
                            move_selection(&mut local.songs, rows, up);
                        }
                        _ => {
                            for &i in rows.iter().rev() {
                                local.songs.remove(i);
                            }
                        }
                    }
                    if local != base {
                        self.change(Some(base), Some(local))
                    }
                }
            }
            A::Discard(id) => self.send(Request::Discard(id)),
            A::Retry(id) => self.send(Request::Retry(id)),
            _ => (),
        }
    }
}

/// Every selected run moves one position. Runs already against an edge stay there.
fn move_selection<T>(items: &mut [T], rows: &std::collections::BTreeSet<usize>, up: bool) {
    let mut selected = rows.clone();
    let mut step = |i: usize| {
        let j = if up { i.saturating_sub(1) } else { i + 1 };
        if j < items.len() && !selected.contains(&j) {
            selected.remove(&i);
            selected.insert(j);
            items.swap(i, j);
        }
    };
    if up {
        rows.iter().copied().for_each(&mut step)
    } else {
        rows.iter().rev().copied().for_each(&mut step)
    }
}

#[test]
fn moves_disjoint_runs_without_reversing_duplicates() {
    let mut items = [0, 1, 2, 3, 4, 5, 6];
    move_selection(&mut items, &[0, 1, 3, 4, 6].into(), true);
    assert_eq!(items, [0, 1, 3, 4, 2, 6, 5]);
    move_selection(&mut items, &[2, 3, 5].into(), false);
    assert_eq!(items, [0, 1, 2, 3, 4, 5, 6]);
}
