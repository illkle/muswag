use crate::{Action as A, Model, Request, View};
use muswag_library::{Change, Credentials, Playlist};

#[derive(Clone, Copy, PartialEq)]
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
    pub fields: Vec<(&'static str, String)>,
    pub focus: usize,
    pub select_all: bool,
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
                self.form = Form {
                    fields: vec![
                        ("Path to mpv", self.prefs.mpv_path.clone()),
                        ("Audio device", self.prefs.audio_device.clone()),
                    ],
                    ..Default::default()
                };
                self.dialog = Some(Playback)
            }
            A::SignIn => {
                self.form = Form {
                    focus: if self.url.is_empty() { 0 } else { 2 },
                    fields: vec![
                        ("Server URL", self.url.clone()),
                        ("Username", self.username.clone()),
                        ("Password or API key", String::new()),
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
            A::Field(i) => {
                self.form.focus = i;
                self.form.select_all = false;
            }
            A::Submit => match self.dialog {
                Some(Playback) => {
                    let path = self.form.fields[0].1.trim();
                    if !path.is_empty() && !std::path::Path::new(path).is_file() {
                        self.error = "Choose the path to the mpv executable".into();
                        return;
                    }
                    self.prefs.mpv_path = path.into();
                    self.prefs.audio_device = self.form.fields[1].1.trim().into();
                    self.save_preferences();
                    self.dialog = None;
                }
                Some(Login) => {
                    let f = &self.form.fields;
                    match Credentials::new(&f[0].1, &f[1].1, &f[2].1) {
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
    pub fn paste(&mut self, text: &str) {
        if let Some((_, value)) = self.form.fields.get_mut(self.form.focus) {
            if self.form.select_all {
                value.clear();
                self.form.select_all = false;
            }
            value.extend(text.chars().filter(|c| !c.is_control()));
        } else if self.search.focused {
            self.search.text.push_str(text.trim());
            self.send(Request::Search(self.search.text.clone()));
        }
    }
    pub(super) fn dialog_key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
        let form = &mut self.form;
        match key {
            "enter" => self.act(A::Submit),
            "escape" => self.act(A::Cancel),
            "tab" if !form.fields.is_empty() => {
                let n = form.fields.len();
                form.focus = (form.focus + if shift { n - 1 } else { 1 }) % n;
                form.select_all = false;
            }
            "a" if cmd => form.select_all = true,
            "backspace" | "delete" => {
                if let Some((_, s)) = form.fields.get_mut(form.focus) {
                    if form.select_all {
                        form.select_all = false;
                        s.clear();
                    } else {
                        s.pop();
                    }
                }
            }
            _ if !cmd && key.chars().count() == 1 => self.paste(key),
            _ => return false,
        }
        true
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
