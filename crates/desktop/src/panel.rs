use super::*;

fn button(key: impl Into<String>, title: &str, action: A, primary: bool) -> El {
    click(key, action)
        .h(32.)
        .px(12.)
        .justify_center()
        .fill(rgb(if primary { PRIMARY } else { SELECT }))
        .hover_fill(rgb(if primary { INK } else { TRACK }))
        .child(weight(title, 14., if primary { BG } else { INK }, 500.))
}

impl Music {
    pub(super) fn refresh_inputs(&mut self, old: Option<Dialog>, tx: &mut Tx) {
        if self.m.search.text.is_empty() && !self.search.text.is_empty() {
            self.search = TextEdit::new("");
        }
        if old != self.m.dialog || self.fields.len() != self.m.form.fields.len() {
            self.fields = self
                .m
                .form
                .fields
                .iter()
                .map(|(name, value)| {
                    let edit = TextEdit::new(value);
                    if *name == "Password" {
                        edit.secure()
                    } else {
                        edit
                    }
                })
                .collect();
            if !self.fields.is_empty() {
                tx.focus(format!("field-{}", self.m.form.focus), false)
            }
        }
    }
    pub(super) fn panel_action(&mut self, a: A, tx: &mut Tx) {
        match a {
            A::PickEngine => {
                tx.open_file(
                    Default::default(),
                    |s: &mut Self, result, tx| match result {
                        Ok(Some(path)) => {
                            s.act(A::Discover(Some(path.to_string_lossy().into_owned())), tx)
                        }
                        Err(e) => s.m.error = e.to_string(),
                        _ => (),
                    },
                )
            }
            A::Install => {
                let _ = tx.open_url("https://mpv.io/installation/");
            }
            A::InstallGuide => {
                if let Some(url) = self.m.installers.prerequisite {
                    let _ = tx.open_url(url);
                }
            }
            A::Installer(i) => {
                self.m.installer = i;
                self.m.copied_install = false
            }
            A::CopyInstall | A::CopyAndOpenTerminal => {
                if let Some(method) = self.m.installers.methods.get(self.m.installer) {
                    tx.copy(method.command());
                    self.m.copied_install = true;
                    if matches!(a, A::CopyAndOpenTerminal)
                        && let Err(e) = self.m.installers.open_terminal()
                    {
                        self.m.error = e.to_string()
                    }
                }
            }
            A::Submit => {
                for ((_, value), edit) in self.m.form.fields.iter_mut().zip(&self.fields) {
                    *value = edit.text.to_string()
                }
                self.m.act(a);
                if self.m.dialog == Some(Dialog::Login) && self.m.form.fields[2].1.is_empty() {
                    self.fields[2] = TextEdit::new("").secure();
                }
            }
            _ => self.m.act(a),
        }
    }
    pub fn panel(&self, d: Dialog, width: f32, height: f32) -> El {
        let m = &self.m;
        let (heading, submit, hint) = match d {
            Dialog::Login => (
                "Sign in to muswag",
                "Sign in",
                "Connect to your Subsonic music server.",
            ),
            Dialog::Create => ("New playlist", "Create", ""),
            Dialog::Edit => ("Edit playlist", "Save", ""),
            Dialog::Delete => (
                "Delete playlist?",
                "Delete",
                "This also deletes the playlist on your server.",
            ),
            Dialog::Logout => (
                "Sign out and clear this library?",
                "Sign out",
                "Your music and playlists stay on the server.",
            ),
            Dialog::TrackMenu(x, y) | Dialog::SidebarMenu(x, y) => {
                return self.menu(x, y, width, height);
            }
            Dialog::Playback => ("Playback engine", "Done", ""),
            Dialog::Setup => (
                "Set up playback",
                "Continue",
                "Install mpv to play music, or set it up later.",
            ),
            Dialog::Audio => (
                "Audio device",
                "Save",
                "Leave blank for automatic detection.",
            ),
            Dialog::About => ("Updates", "Done", ""),
            Dialog::Sync => (
                "Library sync",
                "Save",
                "Enter 0 to turn off automatic sync.",
            ),
            Dialog::AlbumMenu => ("Albums", "Done", ""),
            Dialog::Settings => ("Server & library", "Done", ""),
        };
        let mut panel = col()
            .key(format!("panel-{d:?}"))
            .w(480.)
            .max_h(height - 32.)
            .scroll(ScrollSpec::default())
            .padding(24.)
            .gap(12.)
            .radius(12.)
            .fill(rgb(PANEL))
            .border(1., rgb(TRACK))
            .modal_tx(false, |s: &mut Self, tx| s.act(A::Cancel, tx))
            .child(weight(heading, 22., INK, 600.));
        if !hint.is_empty() {
            panel = panel.child(label(hint, 14., DIM))
        }
        if d == Dialog::Settings {
            panel = panel
                .child(label(format!("{}  •  {}", m.username, m.server), 14., DIM))
                .child(
                    line()
                        .gap(8.)
                        .child(button("sync", "Sync now", A::SyncLibrary, false))
                        .child(button("signin", "Update login", A::SignIn, false))
                        .child(button("logout", "Sign out", A::Logout, false)),
                );
            let mut themes = line().gap(4.).child(label("Theme", 14., DIM).grow(1.));
            for (name, t) in [
                ("System", Theme::System),
                ("Dark", Theme::Dark),
                ("Light", Theme::Light),
            ] {
                themes = themes.child(button(
                    name.to_lowercase(),
                    name,
                    A::Appearance(t),
                    m.prefs.theme == t,
                ))
            }
            let interval = match m.prefs.interval {
                0 => "Off".to_owned(),
                n => format!("Every {n} minutes"),
            };
            panel = panel
                .child(themes)
                .child(
                    line()
                        .child(label("Periodic sync", 14., DIM).grow(1.))
                        .child(button("interval", &interval, A::SyncSettings, false)),
                )
                .child(button(
                    "playback-settings",
                    "Playback settings",
                    A::PlaybackSettings,
                    false,
                ));
            panel = panel.child(button("updates", "Updates", A::About, false));
            if !m.pending_changes.is_empty() {
                let mut pending = col()
                    .key("pending-list")
                    .max_h(135.)
                    .scroll(ScrollSpec::default())
                    .gap(8.);
                for (i, c) in m.pending_changes.iter().enumerate() {
                    let Some(p) = c.local.as_ref().or(c.base.as_ref()) else {
                        continue;
                    };
                    if let Some(issue) = m.playlist_issues.get(c.id()) {
                        pending = pending.child(label(issue, 12., DIM));
                    }
                    if c.local.is_some() {
                        pending = pending.child(button(
                            format!("copy-{i}"),
                            "Save as copy",
                            A::CopyPlaylist(c.id().into()),
                            false,
                        ));
                    }
                    pending = pending.child(
                        line()
                            .gap(8.)
                            .child(label(&p.name, 14., INK).grow(1.).shrink())
                            .child(button(
                                format!("retry-{i}"),
                                "Retry",
                                A::Retry(c.id().into()),
                                false,
                            ))
                            .child(button(
                                format!("discard-{i}"),
                                "Use server",
                                A::Discard(c.id().into()),
                                false,
                            )),
                    );
                }
                panel = panel
                    .child(label(
                        "Pending edits  •  Use server discards the local edit",
                        13.,
                        DIM,
                    ))
                    .child(pending);
            }
        }
        if d == Dialog::AlbumMenu {
            for (order, title) in [
                ("added", "Recently added"),
                ("year", "Year ↑"),
                ("year-desc", "Year ↓"),
                ("artist", "Artist ↑"),
                ("artist-desc", "Artist ↓"),
            ] {
                panel = panel.child(button(
                    order,
                    title,
                    A::AlbumOrder(order),
                    m.prefs.album_order == order,
                ));
            }
            let mut sizes = line().gap(4.);
            for (i, size) in ["Small", "Medium", "Large", "Largest"].iter().enumerate() {
                sizes = sizes.child(button(
                    format!("size-{i}"),
                    size,
                    A::TileSize(i),
                    i == m.prefs.tile_size,
                ))
            }
            panel = panel.child(sizes);
        }
        if d == Dialog::About {
            use updates::Status;
            let status = match &self.updates {
                Status::Local => "Local preview".into(),
                Status::Ready(v, _) => format!("Restart to install {v}"),
                Status::Checking => "Checking…".into(),
                Status::Current => "Up to date".into(),
                Status::Failed(e) => e.clone(),
            };
            panel = panel
                .child(label(
                    updates::NIGHTLY.unwrap_or("Development build"),
                    14.,
                    INK,
                ))
                .child(label(status, 14., DIM));
            if !matches!(self.updates, Status::Local) {
                panel = panel.child(
                    line()
                        .key("update-now")
                        .h(36.)
                        .child(label(
                            if matches!(self.updates, Status::Ready(..)) {
                                "Install and restart"
                            } else {
                                "Check for updates"
                            },
                            14.,
                            INK,
                        ))
                        .on_press(|s: &mut Self, tx: &mut Tx| s.update_now(tx)),
                )
            }
        }
        if matches!(d, Dialog::Playback | Dialog::Setup) {
            let status = match &m.engine {
                Some(Ok(e)) => format!("mpv {} · {} · {}", e.version, e.source, e.path.display()),
                Some(Err(e)) => e.clone(),
                None => "Checking for mpv…".into(),
            };
            panel = panel.child(text(status).color(rgb(DIM))).child(
                line()
                    .gap(6.)
                    .child(button("choose", "Choose mpv…", A::PickEngine, false))
                    .child(button("check", "Check again", A::Discover(None), false))
                    .child(button(
                        "reset",
                        "Automatic",
                        A::Discover(Some(String::new())),
                        false,
                    )),
            );
            if !matches!(m.engine, Some(Ok(_))) {
                panel = panel.child(button("install", "Install guide", A::Install, false));
                if m.installers.prerequisite.is_some() {
                    panel = panel.child(button(
                        "guide",
                        "Install package manager",
                        A::InstallGuide,
                        false,
                    ))
                }
                let mut methods = line().gap(4.);
                for (i, method) in m.installers.methods.iter().enumerate() {
                    methods = methods.child(button(
                        format!("method-{i}"),
                        method.name(),
                        A::Installer(i),
                        i == m.installer,
                    ))
                }
                if let Some(method) = m.installers.methods.get(m.installer) {
                    panel = panel
                        .child(methods)
                        .child(text(method.command()).color(rgb(INK)))
                        .child(button(
                            "copy",
                            if m.copied_install {
                                "Copied"
                            } else {
                                "Copy command"
                            },
                            A::CopyInstall,
                            false,
                        ));
                    if m.installers.has_terminal() {
                        panel = panel.child(button(
                            "terminal",
                            "Copy and open terminal",
                            A::CopyAndOpenTerminal,
                            false,
                        ))
                    }
                }
            }
            panel = panel.child(button("audio", "Audio device", A::AudioDevice, false));
        }
        if d == Dialog::Sync {
            let mut units = line().gap(4.);
            for (i, (unit, _)) in SYNC_UNITS.iter().enumerate() {
                units = units.child(
                    line()
                        .key(format!("unit-{i}"))
                        .padding(8.)
                        .radius(6.)
                        .fill(rgb(if i == m.form.unit { SELECT } else { BG }))
                        .child(label(*unit, 14., INK))
                        .on_press(move |s: &mut Self| s.m.form.unit = i),
                );
            }
            panel = panel.child(units);
        }
        if matches!(d, Dialog::Create | Dialog::Edit) {
            panel = panel.child(
                line()
                    .key("public")
                    .h(30.)
                    .child(label(
                        if m.form.public {
                            "☑ Public playlist"
                        } else {
                            "☐ Public playlist"
                        },
                        14.,
                        INK,
                    ))
                    .on_press(|s: &mut Self| s.m.form.public = !s.m.form.public),
            );
        }
        for (i, ((title, _), edit)) in m.form.fields.iter().zip(&self.fields).enumerate() {
            let field = rune::text_input(edit, TextStyle::new(15., 400.))
                .key(format!("field-{i}"))
                .label(*title)
                .single_line()
                .color(rgb(INK))
                .w_full()
                .h(38.)
                .px(12.)
                .py(9.)
                .radius(7.)
                .fill(rgb(BG))
                .border(1., rgb(if edit.focused { ACCENT } else { TRACK }))
                .on_edit_opt(move |s: &mut Self| s.fields.get_mut(i))
                .on_submit(|s: &mut Self, tx| s.act(A::Submit, tx));
            panel = panel.child(col().gap(4.).child(label(*title, 13., DIM)).child(field));
        }
        if !m.progress.is_empty() {
            panel = panel.child(label(&m.progress, 13., DIM))
        }
        if !m.error.is_empty() {
            panel = panel.child(
                text(m.error.clone())
                    .font(TextStyle::new(13., 400.))
                    .color(rgb(0xffaaaa)),
            )
        }
        let mut buttons = line().pt(8.).justify_end().gap(8.);
        if !m.url.is_empty() && d != Dialog::Settings {
            buttons = buttons.child(button("cancel", "Cancel", A::Cancel, false))
        }
        if d == Dialog::Logout && !m.pending_changes.is_empty() {
            panel = panel
                .child(label("You have unsynced playlist changes.", 14., INK))
                .child(button(
                    "sync-logout",
                    "Sync and log out",
                    A::SyncLogout,
                    true,
                ))
                .child(button(
                    "discard-logout",
                    "Discard changes and log out",
                    A::DiscardLogout,
                    false,
                ))
                .child(buttons);
        } else {
            panel = panel.child(buttons.child(button(
                if d == Dialog::Login {
                    "connect"
                } else {
                    "submit"
                },
                submit,
                if d == Dialog::Setup {
                    A::FinishSetup
                } else {
                    A::Submit
                },
                true,
            )));
        }
        col()
            .absolute(0., 0.)
            .key("overlay")
            .w_full()
            .h_full()
            .center()
            .fill(if m.url.is_empty() {
                rgb(BG)
            } else {
                Color::srgb(0).alpha(0.67)
            })
            .child(panel)
    }
}
