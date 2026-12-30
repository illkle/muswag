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
        if self.m.search.text != self.search.text.as_str() {
            self.search = TextEdit::new(&self.m.search.text);
            if self.m.search.focused {
                tx.focus("search", false);
            }
        }
        // The confirmation sits above the settings editors. Keep drafts intact on cancel.
        if self.fields.len() != self.m.form.fields.len()
            || (old != self.m.dialog && self.m.settings.is_none())
        {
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
            if !self.fields.is_empty() && self.m.settings.is_none() {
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
            A::Submit if self.m.dialog != Some(Dialog::ResetSettings) => {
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
            .placeholder(hint, rgb(QUIET))
            .color(rgb(INK))
            .w_full()
            .on_edit_opt(move |s: &mut Self| s.fields.get_mut(i));
        let border = rgb(if edit.focused { QUIET } else { TRACK });
        if multi {
            return col()
                .key("description-scroll")
                .h(84.)
                .w_full()
                .clip_rounded(9.)
                .fill(rgb(theme::FIELD))
                .border(1., border)
                .scroll(ScrollSpec::default())
                .child(
                    field
                        .min_h(84.)
                        .px(11.)
                        .py(8.)
                        .wrap_anywhere()
                        .return_inserts_newline(true)
                        .on_submit(|s: &mut Self, tx| s.act(A::Submit, tx)),
                )
                .scroll_bar_styled(bar_style());
        }
        let field = field
            .single_line()
            .h(if self.m.settings.is_some() { 36. } else { 42. })
            .px(11.)
            .py(if self.m.settings.is_some() { 8. } else { 11. })
            .radius(9.)
            .fill(rgb(theme::FIELD))
            .border(1., border);
        if self.m.settings.is_some() {
            let setting = NumericSetting::ALL[i];
            return field
                .on_input_change(move |s: &mut Self, tx: &mut Tx| {
                    tx.instant();
                    if !setting.presets().is_empty() {
                        // Keep the editor mounted even as the user types a preset value.
                        s.custom_intervals.insert(setting);
                    }
                    // A valid prefix (e.g. 2 in 2000 MB) can evict cached tracks.
                    // Keep the draft until submission or focus leaves the editor.
                    s.pending_setting = Some(setting);
                })
                .on_focus_change(move |s: &mut Self, focused, _| {
                    if !focused && s.pending_setting == Some(setting) {
                        s.flush_setting();
                    }
                })
                .on_submit(move |s: &mut Self, _| {
                    // Enter can also retry a blocked cleanup without editing the value.
                    s.pending_setting = Some(setting);
                    s.flush_setting();
                });
        }
        field.on_submit(|s: &mut Self, tx| s.act(A::Submit, tx))
    }

    fn fields(&self, d: Dialog) -> El {
        let mut fields = col().gap(16.);
        for (i, (name, _)) in self.m.form.fields.iter().enumerate() {
            let placeholder = match *name {
                "Server URL" => "https://music.example.com",
                "Password" => "Password or LMS API key",
                "Name" => "Playlist name",
                "Description" => "Optional",
                _ => "",
            };
            fields = fields.child(
                col()
                    .gap(7.)
                    .child(weight(*name, 14., theme::ROW_TEXT, 510.))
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
                    .checked(checked)
                    .focusable(true)
                    .gap(8.)
                    .cursor(Cursor::Pointer)
                    .child(tick)
                    .child(label(
                        "Visible to other users on the server",
                        14.,
                        theme::ROW_TEXT,
                    ))
                    .on_press(|s: &mut Self| s.m.form.public = !s.m.form.public),
            );
        }
        fields
    }

    pub(super) fn shows_form_feedback(&self) -> bool {
        matches!(
            self.m.dialog,
            Some(Dialog::Login | Dialog::Setup | Dialog::Create | Dialog::Edit | Dialog::Delete)
        )
    }

    fn feedback(&self, mut body: El) -> El {
        if !self.m.progress.is_empty() {
            body = body.child(prose(&self.m.progress, 13., DIM))
        }
        if !self.m.error.is_empty() {
            body = body.child(prose(&self.m.error, 13., theme::DANGER).key("form-error"))
        }
        body
    }

    fn welcome(&self, width: f32, height: f32, setup: bool) -> El {
        let form_width = (width - 72.).min(if setup { 468. } else { 428. });
        let (title, help) = if setup {
            (
                "Set up playback",
                "Playback requires mpv. You can set it up now or later in Settings.",
            )
        } else {
            (
                "Connect your server",
                "Use your Navidrome, gonic, LMS or Subsonic account.",
            )
        };
        let mut form = col()
            .w(form_width)
            .gap(if height < 620. { 16. } else { 24. });
        let heading = col()
            .gap(8.)
            .child(weight(
                title,
                if height < 620. { 28. } else { 32. },
                INK,
                690.,
            ))
            .child(prose(help, 15., DIM));
        form = form.child(heading);
        if setup {
            form = form
                .child(self.engine_panel(col().gap(if height < 620. { 10. } else { 16. })))
                .child(button("submit", "Continue", A::FinishSetup, true).h(44.));
        } else {
            let action = if self.m.prefs.setup_done {
                "Log in"
            } else {
                "Connect"
            };
            form = form
                .child(self.fields(Dialog::Login))
                .child(button("connect", action, A::Submit, true).h(44.));
        }
        let body = line()
            .w_full()
            .min_h(height)
            .pt(44.)
            .pb(36.)
            .justify_center()
            .child(self.feedback(form));
        col()
            .absolute(0., 0.)
            .key("welcome")
            .size(width, height)
            .fill(rgb(BG))
            .scroll(ScrollSpec::default())
            .modal_tx(false, |_: &mut Self, _| {})
            .child(body)
            .child(el().absolute(0., 0.).w_full().h(44.).window_drag())
    }

    pub(super) fn with_panel(
        &self,
        app: El,
        d: Dialog,
        width: f32,
        height: f32,
        reduced: bool,
    ) -> El {
        use Dialog::*;
        let m = &self.m;
        let (title, submit) = match d {
            TrackMenu(x, y) | SidebarMenu(x, y) => {
                return app.child(self.menu(x, y, width, height));
            }
            VolumeMenu => return app.child(self.volume_menu()),
            AlbumMenu => return app.child(self.album_menu(reduced)),
            Login if m.url.is_empty() => return app.child(self.welcome(width, height, false)),
            Setup => return app.child(self.welcome(width, height, true)),
            Login => ("Update login", "Log in"),
            Create => ("New playlist", "Create"),
            Edit => ("Playlist details", "Save"),
            Delete => ("Delete playlist?", "Delete"),
            ResetSettings => ("Reset settings to defaults?", "Reset settings"),
        };
        let mut panel = surface(col())
            .key(format!("panel-{d:?}"))
            .w(448.)
            .max_h(height - 32.)
            .scroll(ScrollSpec::default())
            .padding(24.)
            .gap(22.)
            .modal_tx(true, |s: &mut Self, tx| {
                s.act(A::Cancel, tx);
                motion::animate(tx);
            })
            .child(weight(title, 20., INK, 650.).pr(22.));
        panel = match d {
            Login | Create | Edit => panel.child(self.fields(d)),
            ResetSettings => panel.child(prose(
                "All settings will be reset except for your account, queue, and album display preferences.",
                14., theme::DESCRIPTION,
            )),
            Delete => {
                let name = m.form.original.as_ref().map_or("", |p| p.name.as_str());
                panel.child(prose(
                    format!("“{name}” will be removed from this device and from the server. This action cannot be undone."),
                    14., DIM,
                ))
            }
            _ => unreachable!(),
        };
        if self.shows_form_feedback() {
            panel = self.feedback(panel);
        }
        panel = panel.child(
            click("close", A::Cancel)
                .label("Close")
                .absolute(400., 16.)
                .size(32., 32.)
                .center()
                .hover_fill(rgb(SELECT))
                .child(self.icon(X, DIM)),
        );
        let mut footer = line().justify_end().gap(8.).child(
            click("cancel", A::Cancel).h(36.).px(14.).child(weight(
                "Cancel",
                14.,
                theme::ROW_TEXT,
                500.,
            )),
        );
        let b = if d == Delete {
            click("submit", A::Submit)
                .h(36.)
                .px(12.)
                .gap(6.)
                .fill(rgb(theme::DANGER).alpha(0.13))
                .hover_fill(rgb(theme::DANGER).alpha(0.25))
                .child(self.icon(Trash, theme::DANGER))
                .child(weight(submit, 14., theme::DANGER, 500.))
        } else if matches!(d, Create | Edit) && self.fields[0].text.trim().is_empty() {
            click("submit", A::Submit)
                .disabled(true)
                .h(36.)
                .px(14.)
                .fill(rgb(HOVER))
                .border(1., rgb(BORDER))
                .child(weight(submit, 14., QUIET, 500.))
        } else {
            button(
                if d == Login { "connect" } else { "submit" },
                submit,
                A::Submit,
                true,
            )
            .px(14.)
        };
        footer = footer.child(b);
        panel = panel.child(footer);
        let overlay = col()
            .absolute(0., 0.)
            .key("overlay")
            .w_full()
            .h_full()
            .fill(Color::srgb(0).alpha(if theme::light() { 0.25 } else { 0.61 }));
        // Siblings exit independently. A disappearing scrim would otherwise
        // take the dialog with it before its scale transition finishes.
        let layer = col()
            .key(format!("dialog-{d:?}"))
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .center()
            .child(panel);
        app.child(motion::Surface::Scrim.apply(overlay, reduced))
            .child(motion::Surface::Dialog.apply(layer, reduced))
    }
}
