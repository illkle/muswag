use super::*;

pub(super) fn button(key: impl Into<String>, title: &str, action: A, main: bool) -> El {
    let node = click(key, action)
        .h(36.)
        .px(12.)
        .gap(6.)
        .justify_center()
        .child(weight(title, 14., if main { BG } else { INK }, 500.));
    if main { primary(node) } else { secondary(node) }
}
pub(super) fn prose(copy: impl Into<String>, size: f32, c: u32) -> El {
    let mut font = TextStyle::new(size, 400.);
    font.line_height = size + 6.;
    text(copy.into()).font(font).color(rgb(c)).wrap()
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
    pub(super) fn form_input(&self, i: usize, hint: &str, multi: bool) -> El {
        let edit = &self.fields[i];
        let field = rune::text_input(edit, TextStyle::new(14., 400.))
            .key(format!("field-{i}"))
            .label(self.m.form.fields[i].0)
            .placeholder(hint, rgb(DIM))
            .color(rgb(INK))
            .w_full()
            .h(if multi { 66. } else { 36. })
            .px(11.)
            .py(8.)
            .radius(7.)
            .fill(rgb(theme::FIELD))
            .border(1., rgb(if edit.focused { QUIET } else { TRACK }))
            .on_edit_opt(move |s: &mut Self| s.fields.get_mut(i))
            .on_submit(|s: &mut Self, tx| s.act(A::Submit, tx));
        if multi {
            field.return_inserts_newline(true)
        } else {
            field.single_line()
        }
    }

    fn fields(&self, d: Dialog) -> El {
        let mut fields = col().gap(16.);
        for (i, (name, _)) in self.m.form.fields.iter().enumerate() {
            let placeholder = match *name {
                "Server URL" => "music.example.com",
                "Name" => "Late night mix",
                "Description" => "Optional",
                "Audio device" => "Automatic",
                _ => "",
            };
            fields = fields.child(
                col()
                    .gap(7.)
                    .child(weight(*name, 14., INK, 500.))
                    .child(self.form_input(i, placeholder, *name == "Description")),
            );
        }
        if matches!(d, Dialog::Create | Dialog::Edit) {
            let checked = self.m.form.public;
            let mut tick = line()
                .size(16., 16.)
                .center()
                .radius(4.)
                .border(1., rgb(TRACK))
                .fill(rgb(theme::FIELD));
            if checked {
                tick = tick.fill(rgb(PRIMARY)).child(self.icon(Check, BG))
            }
            fields = fields.child(
                line()
                    .key("public")
                    .role("checkbox")
                    .focusable(true)
                    .gap(8.)
                    .cursor(Cursor::Pointer)
                    .child(tick)
                    .child(label("Visible to other users on the server", 14., INK))
                    .on_press(|s: &mut Self| s.m.form.public = !s.m.form.public),
            );
        }
        fields
    }

    fn feedback(&self, mut body: El) -> El {
        if !self.m.progress.is_empty() {
            body = body.child(prose(&self.m.progress, 13., DIM))
        }
        if !self.m.error.is_empty() {
            body = body.child(prose(&self.m.error, 13., theme::DANGER))
        }
        body
    }

    fn welcome(&self, width: f32, height: f32, setup: bool) -> El {
        let wide = width >= 1024.;
        let inner = (width - 64.).min(960.);
        let gap = if wide { 64. } else { 32. };
        let form_width = if wide { 448. } else { 352. };
        let (title, one, two) = if setup {
            (
                "Set up playback",
                "muswag uses mpv to play your music. Install mpv to start listening, or continue now and set it up later.",
                "If you already have mpv, choose the installed application or let muswag find it on PATH.",
            )
        } else {
            (
                "Connect your music server",
                "muswag works with Subsonic servers including Navidrome, gonic and LMS. For LMS, enter your API key in the password field.",
                "After you log in, muswag syncs your songs, artists and albums for fast browsing and offline search. Covers are cached as you browse. Music streams from your server.",
            )
        };
        let copy = col()
            .w(inner - form_width - gap)
            .gap(16.)
            .child(weight(title, if wide { 30. } else { 23. }, INK, 600.))
            .child(prose(one, 16., DIM))
            .child(prose(two, 16., DIM));
        let form = col().w(form_width).gap(16.);
        let form = if setup {
            self.engine_panel(form)
                .child(button("submit", "Continue", A::FinishSetup, true))
        } else {
            form.child(self.fields(Dialog::Login)).child(
                button(
                    "connect",
                    if self.m.prefs.setup_done {
                        "Log in"
                    } else {
                        "Connect"
                    },
                    A::Submit,
                    true,
                )
                .h(40.),
            )
        };
        let header = line()
            .gap(10.)
            .child(
                line()
                    .size(36., 36.)
                    .radius(12.)
                    .center()
                    .fill(rgb(PRIMARY))
                    .child(self.icon(VinylRecordFill, PANEL)),
            )
            .child(weight("muswag", 18., INK, 600.));
        col()
            .absolute(0., 0.)
            .key("welcome")
            .size(width, height)
            .fill(rgb(BG))
            .scroll(ScrollSpec::default())
            .modal_tx(false, |_: &mut Self, _| {})
            .child(
                col()
                    .w(inner)
                    .min_h(height)
                    .pt(56.)
                    .pb(40.)
                    .ml((width - inner) / 2.)
                    .child(header)
                    .child(
                        row()
                            .grow(1.)
                            .items_center()
                            .py(40.)
                            .gap(gap)
                            .child(copy)
                            .child(self.feedback(form)),
                    ),
            )
            .child(el().absolute(0., 0.).w_full().h(TOP).window_drag())
    }

    pub fn panel(&self, d: Dialog, width: f32, height: f32) -> El {
        use Dialog::*;
        let m = &self.m;
        let (title, submit) = match d {
            TrackMenu(x, y) | SidebarMenu(x, y) => return self.menu(x, y, width, height),
            Settings => return self.account_menu(height),
            AlbumMenu => return self.album_menu(),
            Login if m.url.is_empty() => return self.welcome(width, height, false),
            Setup => return self.welcome(width, height, true),
            Login => ("Update login", "Log in"),
            Create => ("New playlist", "Create"),
            Edit => ("Playlist details", "Save"),
            Delete => ("Delete playlist?", "Delete"),
            Logout => ("Log out", "Log out"),
            Playback => ("Playback engine", ""),
            Sync => ("Library sync", "Save"),
            Audio => ("Audio device", "Save"),
            Cache => ("Audio cache", "Save"),
            About => ("Updates", ""),
        };
        let top = matches!(d, Playback | About | Sync | Logout);
        let title = if d == Logout {
            format!("Log out of {}?", m.server)
        } else {
            title.into()
        };
        let mut panel = col()
            .key(format!("panel-{d:?}"))
            .w(448.)
            .max_h(if top {
                height * 0.88 - 16.
            } else {
                height - 32.
            })
            .scroll(ScrollSpec::default())
            .padding(24.)
            .gap(if top { 16. } else { 22. })
            .radius(12.)
            .fill(rgb(PANEL))
            .border(1., rgb(TRACK))
            .modal_tx(true, |s: &mut Self, tx| s.act(A::Cancel, tx))
            .child(weight(title, 16., INK, 550.).pr(22.));
        panel = match d {
            Sync => self.sync_panel(panel),
            About => self.updates_panel(panel),
            Playback => self.engine_panel(panel),
            Cache => panel.child(self.fields(d)).child(prose(
                "Tracks you haven’t played recently are removed first. Enter 0 to clear and disable the cache.",
                14., DIM,
            )),
            Login | Create | Edit | Audio => panel.child(self.fields(d)),
            Delete => {
                let name = m.form.original.as_ref().map_or("", |p| p.name.as_str());
                panel.child(prose(
                    format!("“{name}” will be removed from this device and from the server. This action cannot be undone."),
                    14., DIM,
                ))
            }
            Logout => panel.child(prose(
                "Logging out clears this device’s library, audio cache, queue and listening history. Music and saved changes stay on the server.",
                14., DIM,
            )),
            _ => unreachable!(),
        };
        panel = self.feedback(panel);
        if d != Logout {
            panel = panel.child(
                click("close", A::Cancel)
                    .label("Close")
                    .absolute(400., 16.)
                    .size(32., 32.)
                    .center()
                    .hover_fill(rgb(SELECT))
                    .child(self.icon(X, DIM)),
            );
        }
        if !submit.is_empty() {
            let mut footer =
                line()
                    .justify_end()
                    .gap(8.)
                    .child(button("cancel", "Cancel", A::Cancel, false));
            if d == Logout && (!m.pending_changes.is_empty() || !m.personal_pending.is_empty()) {
                panel = panel
                    .child(prose(
                        format!(
                            "Pending changes · {} playlists, {} favorites, {} listens",
                            m.pending_changes.len(),
                            m.personal_pending.edits,
                            m.personal_pending.listens
                        ),
                        14.,
                        theme::DANGER,
                    ))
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
                    ));
            } else {
                let b = if matches!(d, Delete | Logout) {
                    click("submit", A::Submit)
                        .h(36.)
                        .px(12.)
                        .gap(6.)
                        .fill(rgb(theme::DANGER).alpha(0.13))
                        .hover_fill(rgb(theme::DANGER).alpha(0.25))
                        .child(self.icon(if d == Logout { SignOut } else { Trash }, theme::DANGER))
                        .child(weight(submit, 14., theme::DANGER, 500.))
                } else {
                    let b = button(
                        if d == Login { "connect" } else { "submit" },
                        submit,
                        A::Submit,
                        true,
                    );
                    if matches!(d, Create | Edit) && self.fields[0].text.trim().is_empty() {
                        b.disabled(true).opacity(0.5)
                    } else {
                        b
                    }
                };
                footer = footer.child(b);
            }
            panel = panel.child(footer)
        }
        let overlay = col()
            .absolute(0., 0.)
            .key("overlay")
            .w_full()
            .h_full()
            .fill(Color::srgb(0).alpha(if theme::color(BG) == BG { 0.5 } else { 0.2 }));
        (if top {
            overlay.items_center().pt(height * 0.12)
        } else {
            overlay.center()
        })
        .child(panel)
    }
}
