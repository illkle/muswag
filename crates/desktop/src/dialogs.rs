use crate::{Action as A, Model, Request, View};
use muswag_library::{Change, Credentials, Playlist};
use rune::TextEdit;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dialog {
    Login,
    Settings,
    Playback,
    Create,
    Edit,
    Delete,
    Logout,
}
#[derive(Default)]
pub struct Form {
    pub fields: Vec<(&'static str, TextEdit)>,
}
impl Form {
    fn new(fields: impl IntoIterator<Item = (&'static str, TextEdit)>, focus: usize) -> Self {
        let mut fields: Vec<_> = fields.into_iter().collect();
        fields[focus].1.focused = true;
        Self { fields }
    }
}
impl<I> Model<I> {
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
            A::Settings => {
                self.dialog = Some(Settings);
                self.form = Form::default()
            }
            A::PlaybackSettings => {
                self.form = Form::new(
                    [
                        ("Path to mpv", TextEdit::new(&self.prefs.mpv_path)),
                        ("Audio device", TextEdit::new(&self.prefs.audio_device)),
                    ],
                    0,
                );
                self.dialog = Some(Playback)
            }
            A::SignIn => {
                self.form = Form::new(
                    [
                        ("Server URL", TextEdit::new(&self.url)),
                        ("Username", TextEdit::new(&self.username)),
                        ("Password or API key", TextEdit::new("").secure()),
                    ],
                    if self.url.is_empty() { 0 } else { 2 },
                );
                self.dialog = Some(Login);
            }
            A::Create | A::Edit => {
                let editing = matches!(a, A::Edit);
                let current = if editing {
                    self.current_playlist().unwrap_or_default()
                } else {
                    Playlist::default()
                };
                self.form = Form::new(
                    [
                        ("Name", TextEdit::new(current.name)),
                        ("Description", TextEdit::new(current.comment)),
                    ],
                    0,
                );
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
                Some(Playback) => {
                    let path = self.form.fields[0].1.text.trim();
                    if !path.is_empty() && !std::path::Path::new(path).is_file() {
                        self.error = "Choose the path to the mpv executable".into();
                        return;
                    }
                    self.prefs.mpv_path = path.into();
                    self.prefs.audio_device = self.form.fields[1].1.text.trim().into();
                    self.save_preferences();
                    self.dialog = None;
                }
                Some(Login) => {
                    let f = &self.form.fields;
                    match Credentials::new(&f[0].1.text, &f[1].1.text, &f[2].1.text) {
                        Ok(auth) => {
                            self.form.fields[2].1.clear();
                            self.send(Request::Login(auth))
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
                Some(Create | Edit) => {
                    let f = &self.form.fields;
                    if f[0].1.text.trim().is_empty() {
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
                    p.name = f[0].1.text.trim().into();
                    p.comment = f[1].1.text.clone();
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
