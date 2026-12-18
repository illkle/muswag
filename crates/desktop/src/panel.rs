use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn version() -> &'static str {
    updates::NIGHTLY.unwrap_or(env!("CARGO_PKG_VERSION"))
}

fn button(
    cx: &Ctx,
    id: impl Into<gpui::ElementId>,
    title: &str,
    action: A,
    primary: bool,
) -> Control {
    control(cx, id, action)
        .hover(|v| {
            if primary {
                v.opacity(0.88)
            } else {
                v.bg(rgb(TRACK))
            }
        })
        .h(px(32.))
        .px_3()
        .justify_center()
        .border_1()
        .border_color(rgb(if primary { PRIMARY } else { TRACK }))
        .bg(rgb(if primary { PRIMARY } else { PANEL }))
        .child(label(title, 14., if primary { BG } else { INK }).font_weight(FontWeight::MEDIUM))
}
fn rule() -> Div {
    div()
        .w_full()
        .h(px(1.))
        .bg(rgb(BORDER))
        .my(px(5.))
        .flex_shrink_0()
}
fn prose(text: &str) -> Div {
    div()
        .text_size(px(16.))
        .line_height(px(24.))
        .text_color(rgb(DIM))
        .child(text.to_owned())
}
fn ago(at: u64) -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(at);
    match seconds {
        _ if at == 0 => "".into(),
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}
impl Music {
    pub fn action(&mut self, a: A, w: &mut Window, cx: &mut Ctx) {
        if matches!(
            self.m.dialog,
            Some(Dialog::TrackMenu(..) | Dialog::SidebarMenu(..))
        ) {
            self.m.dialog = None;
        }
        if matches!(
            a,
            A::Open(..)
                | A::ShowQueue
                | A::ClearQueue
                | A::FocusSearch
                | A::Back
                | A::Forward
                | A::RemoveQueued(_)
        ) {
            self.queue_selection.clear();
        }
        match a {
            A::Submit if self.m.dialog == Some(Dialog::Login) => {
                self.m.act(a);
                if self.m.form.fields[2].1.is_empty() {
                    self.ui.clear_password(w, cx);
                }
            }
            A::PickEngine => {
                let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Choose mpv".into()),
                });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = paths.await else {
                        return;
                    };
                    if let Some(path) = paths.first() {
                        let _ = this.update(cx, |s, cx| {
                            if matches!(s.m.dialog, Some(Dialog::Playback | Dialog::Setup)) {
                                s.m.act(A::Discover(Some(path.to_string_lossy().into_owned())));
                                cx.notify()
                            }
                        });
                    }
                })
                .detach();
            }
            A::Install => cx.open_url("https://mpv.io/installation/"),
            A::InstallGuide => {
                if let Some(url) = self.m.installers.prerequisite {
                    cx.open_url(url);
                }
            }
            A::Installer(index) => {
                self.m.installer = index;
                self.m.copied_install = false;
            }
            A::CopyInstall | A::CopyAndOpenTerminal => {
                if let Some(method) = self.m.installers.methods.get(self.m.installer) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(method.command().into()));
                    if !self.m.copied_install {
                        self.m.copied_install = true;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(1500))
                                .await;
                            let _ = this.update(cx, |s, cx| {
                                s.m.copied_install = false;
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                    if matches!(a, A::CopyAndOpenTerminal)
                        && let Err(e) = self.m.installers.open_terminal()
                    {
                        self.m.error = e.to_string();
                    }
                }
            }
            A::FocusSearch | A::ClearSearch => {
                if matches!(a, A::ClearSearch) {
                    self.ui.search.update(cx, |v, cx| v.set_value("", w, cx));
                }
                self.m.act(a);
                self.ui.search.update(cx, |f, cx| f.focus(w, cx));
            }
            _ => self.m.act(a),
        }
        cx.notify();
    }
    fn album_menu(&self, cx: &Ctx) -> Div {
        let mut menu = stack()
            .id("album-menu")
            .absolute()
            .left(px(NAV + 11.))
            .top(px(42.))
            .w(px(224.))
            .rounded(px(9.))
            .p_2()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .shadow_lg()
            .child(label("Sort by", 12., DIM).px_2().mb_1());
        let current = self.m.prefs.album_order.as_str();
        for (name, order) in [
            ("Year", "year-desc"),
            ("Artist", "artist"),
            ("Recently added", "added"),
        ] {
            let active = current.trim_end_matches("-desc") == order.trim_end_matches("-desc");
            let action = if active {
                A::Cancel
            } else {
                A::AlbumOrder(order)
            };
            menu = menu.child(
                click(cx, order, action)
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .child(
                        div()
                            .w(px(16.))
                            .when(active, |d| d.child(self.icon(Check, DIM))),
                    )
                    .child(label(name, 14., INK)),
            );
        }
        let mut sizes = line().bg(rgb(SELECT)).rounded_md().h(px(30.)).p(px(3.));
        for (i, size) in ["S", "M", "L", "XL"].iter().enumerate() {
            sizes = sizes.child(
                click(cx, ("size", i), A::TileSize(i))
                    .flex_1()
                    .h_full()
                    .justify_center()
                    .when(self.m.prefs.tile_size == i, |d| d.bg(rgb(TRACK)))
                    .child(label(*size, 14., INK)),
            );
        }
        menu = menu
            .child(label("Cover size", 12., DIM).px_2().mt_2().mb_1())
            .child(sizes);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(menu.on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.m.act(A::Cancel);
                cx.notify()
            })))
    }
    fn server_menu(&self, cx: &Ctx) -> Div {
        let m = &self.m;
        let item = |id: &'static str, icon: Icon, name: &str, a: A| {
            click(cx, id, a)
                .h(px(32.))
                .px_2()
                .gap_2()
                .child(self.icon(icon, DIM))
                .child(label(name, 14., INK).flex_1())
        };
        let playback = match &m.engine {
            Some(Ok(e)) => format!("mpv {}", e.version.split('-').next().unwrap_or_default()),
            Some(Err(_)) => "Not ready".into(),
            None => "Checking".into(),
        };
        let mut themes = line().bg(rgb(SELECT)).rounded_md().p(px(2.));
        for (id, icon, mode) in [
            ("light", Sun, Theme::Light),
            ("system", Laptop, Theme::System),
            ("dark", Moon, Theme::Dark),
        ] {
            let active = m.prefs.theme == mode;
            themes = themes.child(
                click(cx, id, A::Appearance(mode))
                    .w(px(30.))
                    .h(px(24.))
                    .justify_center()
                    .when(active, |v| v.bg(rgb(PANEL)))
                    .child(self.icon(icon, if active { INK } else { DIM })),
            );
        }
        let menu = stack()
            .id("server-menu")
            .absolute()
            .left(px(8.))
            .bottom(px(56.))
            .w(px(NAV - 16.))
            .p(px(6.))
            .rounded(px(9.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .shadow_lg()
            .occlude()
            .child(
                stack()
                    .px_2()
                    .pt(px(2.))
                    .pb_1()
                    .child(label("Signed in as", 12., DIM))
                    .child(label(&m.username, 14., INK)),
            )
            .child(rule())
            .child(
                line()
                    .child(
                        item(
                            "sync",
                            ArrowsClockwise,
                            if m.progress.is_empty() {
                                "Sync library"
                            } else {
                                "Syncing…"
                            },
                            A::SyncLibrary,
                        )
                        .flex_1()
                        .child(label(
                            if m.progress.is_empty() {
                                ago(m.synced_at)
                            } else {
                                String::new()
                            },
                            12.,
                            DIM,
                        )),
                    )
                    .child(div().h(px(16.)).w(px(1.)).bg(rgb(TRACK)))
                    .child(
                        click(cx, "sync-settings", A::SyncSettings)
                            .size(px(32.))
                            .justify_center()
                            .child(self.icon(GearSix, DIM)),
                    ),
            )
            .child(rule())
            .child(
                item("playback", Waveform, "Playback engine", A::PlaybackSettings)
                    .child(label(playback, 12., DIM)),
            )
            .child(item("updates", Package, "Updates", A::About).child(label(
                if matches!(self.updates, updates::Status::Ready(..)) {
                    "Update ready".to_string()
                } else {
                    format!("v{}", version())
                },
                12.,
                DIM,
            )))
            .child(
                line()
                    .px_2()
                    .gap_2()
                    .h(px(32.))
                    .child(self.icon(CircleHalf, DIM))
                    .child(label("Theme", 14., INK).flex_1())
                    .child(themes),
            )
            .child(rule())
            .child(item("logout", SignOut, "Log out…", A::Logout));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(menu.on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.m.act(A::Cancel);
                cx.notify()
            })))
    }
    fn engine_panel(&self, cx: &Ctx) -> Div {
        let m = &self.m;
        let (heading, detail, icon, color) = match &m.engine {
            Some(Ok(engine)) => (
                format!("mpv {}", engine.version),
                engine.source,
                CheckCircle,
                ACCENT,
            ),
            Some(Err(message)) => (
                "Playback unavailable".into(),
                message.as_str(),
                WarningCircle,
                0xffaaaa,
            ),
            None => (
                "Checking mpv…".into(),
                "Looking for an installation",
                Waveform,
                DIM,
            ),
        };
        let mut panel = stack().gap_3().child(
            line()
                .gap_2()
                .child(
                    stack()
                        .flex_1()
                        .child(label(heading, 14., INK).font_weight(FontWeight::MEDIUM))
                        .child(
                            line()
                                .gap_1()
                                .child(self.icon(icon, color))
                                .child(label(detail, 12., DIM).flex_1()),
                        ),
                )
                .child(
                    button(cx, "check", "Check again", A::Discover(None), false)
                        .gap_2()
                        .child(self.icon(ArrowsClockwise, INK)),
                ),
        );
        if let Some(Ok(engine)) = &m.engine {
            panel = panel.child(label(engine.path.display().to_string(), 12., DIM))
        }
        if !m.prefs.mpv_path.is_empty() {
            panel = panel.child(button(
                cx,
                "auto",
                "Reset to automatic",
                A::Discover(Some(String::new())),
                false,
            ));
        }
        if matches!(m.engine, Some(Err(_))) {
            panel = panel.child(rule()).child(
                line()
                    .child(label("Install mpv, then check again", 14., INK).flex_1())
                    .child(button(cx, "install", "Install guide", A::Install, false)),
            );
            if let Some(&method) = m.installers.methods.get(m.installer) {
                let mut options = stack().gap_2().flex_shrink_0();
                if m.installers.prerequisite.is_some() {
                    options = options.child(
                        line()
                            .child(
                                label(format!("Install {} first", method.name()), 13., DIM)
                                    .flex_1(),
                            )
                            .child(button(
                                cx,
                                "get-manager",
                                method.name(),
                                A::InstallGuide,
                                false,
                            )),
                    );
                } else if m.installers.methods.len() > 1 {
                    options = options.child(
                        line().gap_1().flex_wrap().children(
                            m.installers
                                .methods
                                .iter()
                                .enumerate()
                                .map(|(i, candidate)| {
                                    button(
                                        cx,
                                        ("method", i),
                                        candidate.name(),
                                        A::Installer(i),
                                        i == m.installer,
                                    )
                                    .h(px(26.))
                                    .px_2()
                                }),
                        ),
                    );
                }
                let hint = if method == muswag_library::engine::Manager::Chocolatey {
                    "Paste this in an administrator terminal."
                } else {
                    "Paste this command in your terminal."
                };
                options = options
                    .child(
                        prose(method.command())
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .text_color(rgb(INK))
                            .bg(rgb(SELECT))
                            .rounded_md()
                            .px_2()
                            .py_1(),
                    )
                    .child(
                        line()
                            .gap_2()
                            .child(button(
                                cx,
                                "copy",
                                if m.copied_install { "Copied" } else { "Copy" },
                                A::CopyInstall,
                                false,
                            ))
                            .when(
                                m.installers.has_terminal()
                                    && method != muswag_library::engine::Manager::Chocolatey,
                                |line| {
                                    line.child(button(
                                        cx,
                                        "terminal",
                                        "Copy & open terminal",
                                        A::CopyAndOpenTerminal,
                                        true,
                                    ))
                                },
                            ),
                    )
                    .child(label(hint, 12., DIM));
                panel = panel.child(options);
            }
        }
        let ready = matches!(m.engine, Some(Ok(_)));
        panel = panel.child(rule()).child(
            line()
                .gap_2()
                .child(
                    stack()
                        .flex_1()
                        .child(label(
                            if ready {
                                "Use a different mpv"
                            } else {
                                "Manual install"
                            },
                            14.,
                            INK,
                        ))
                        .child(label(
                            if cfg!(target_os = "macos") {
                                "Choose an installed mpv or mpv.app"
                            } else {
                                "Choose an installed mpv"
                            },
                            12.,
                            DIM,
                        )),
                )
                .child(
                    button(cx, "choose", "Choose mpv…", A::PickEngine, false)
                        .gap_2()
                        .child(self.icon(FolderOpen, INK)),
                ),
        );
        if m.dialog == Some(Dialog::Setup) {
            panel.child(button(
                cx,
                "continue",
                if ready { "Continue" } else { "Skip for now" },
                A::FinishSetup,
                ready,
            ))
        } else {
            panel.child(rule()).child(
                line()
                    .child(label("Audio device", 14., INK).flex_1())
                    .child(button(
                        cx,
                        "audio",
                        if m.prefs.audio_device.is_empty() {
                            "Automatic"
                        } else {
                            &m.prefs.audio_device
                        },
                        A::AudioDevice,
                        false,
                    )),
            )
        }
    }

    fn sync_controls(&self, cx: &Ctx) -> Div {
        use gpui_kit::base::input::Input;
        let m = &self.m;
        let status = if m.synced_at == 0 {
            "Never synced".into()
        } else {
            format!("Synced {}", ago(m.synced_at))
        };
        let unit = SYNC_UNITS[m.form.unit].0;
        let suffix = if m.form.fields[0].1 == "1" { "" } else { "s" };
        let row = |title: &str, detail: &str| {
            stack()
                .flex_1()
                .child(label(title, 14., INK))
                .child(label(detail, 12., DIM))
        };
        let picker = line()
            .h(px(32.))
            .w(px(144.))
            .rounded_md()
            .border_1()
            .border_color(rgb(TRACK))
            .bg(rgb(SELECT))
            .child(
                div()
                    .w(px(56.))
                    .px_2()
                    .text_size(px(14.))
                    .text_color(rgb(INK))
                    .child(Input::new(&self.ui.fields[0])),
            )
            .child(
                line()
                    .id("unit")
                    .hover(|v| v.bg(rgb(TRACK)))
                    .flex_1()
                    .h_full()
                    .border_l_1()
                    .border_color(rgb(TRACK))
                    .px_2()
                    .cursor_pointer()
                    .child(label(format!("{unit}{suffix}"), 14., INK).flex_1())
                    .child(self.icon(CaretUpDown, DIM))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.m.form.choosing_unit = !s.m.form.choosing_unit;
                        cx.notify()
                    })),
            );
        let mut controls = stack()
            .gap_3()
            .child(
                line().child(row("Library", &status)).child(
                    button(cx, "sync-now", "Sync now", A::SyncLibrary, false)
                        .gap_2()
                        .child(self.icon(ArrowsClockwise, INK)),
                ),
            )
            .child(rule())
            .child(
                line()
                    .child(row(
                        "Sync automatically every",
                        if m.prefs.interval == 0 {
                            "Off"
                        } else {
                            "Counted from the last sync"
                        },
                    ))
                    .child(picker),
            );
        if m.form.choosing_unit {
            let mut list = line().gap_1().justify_end();
            for (i, (name, factor)) in SYNC_UNITS.iter().copied().enumerate() {
                list = list.child(
                    line()
                        .id(("unit-choice", i))
                        .hover(|v| v.bg(rgb(TRACK)))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(rgb(SELECT))
                        .child(label(format!("{name}s"), 14., INK))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let minutes = s.m.prefs.interval;
                            let amount = if minutes == 0 {
                                0
                            } else {
                                ((minutes + factor / 2) / factor).max(5_u64.div_ceil(factor))
                            };
                            s.m.form.unit = i;
                            s.m.form.choosing_unit = false;
                            s.m.form.fields[0].1 = amount.to_string();
                            s.ui.fields[0]
                                .update(cx, |v, cx| v.set_value(amount.to_string(), w, cx));
                            s.m.save_interval();
                            cx.notify();
                        })),
                );
            }
            controls = controls.child(list);
        }
        if !m.error.is_empty() {
            controls = controls.child(button(cx, "signin", "Update login", A::SignIn, false));
        }
        controls
    }
    fn onboarding(&self, cx: &Ctx, setup: bool) -> Div {
        let m = &self.m;
        let (title, first, second) = if setup {
            (
                "Set up playback",
                "muswag plays music through mpv, a free, open-source media player that supports almost any audio format.",
                "If you already have mpv, muswag can use your existing installation, either from PATH or from a folder on disk.",
            )
        } else {
            (
                if m.prefs.setup_done {
                    "Log in to your server"
                } else {
                    "Connect your music server"
                },
                "muswag is developed using Navidrome, with occasional verification against gonic and LMS. Other Subsonic servers will likely work too.",
                "After you log in, muswag syncs the list of your songs, artists and albums. Navigation and search work locally. Covers are downloaded as you go and kept. Music is always streamed.",
            )
        };
        let mut form = if setup {
            self.engine_panel(cx)
        } else {
            stack()
                .gap_4()
                .children((0..m.form.fields.len()).map(|i| self.field(i, cx)))
                .child(
                    button(
                        cx,
                        "connect",
                        if !m.progress.is_empty() {
                            "Connecting…"
                        } else if m.prefs.setup_done {
                            "Log in"
                        } else {
                            "Connect"
                        },
                        A::Submit,
                        true,
                    )
                    .h(px(40.)),
                )
        };
        if !m.error.is_empty() {
            form = form.child(prose(&m.error).text_color(rgb(0xffaaaa)))
        }
        div()
            .absolute()
            .inset_0()
            .bg(rgb(BG))
            .occlude()
            .flex()
            .justify_center()
            .child(
                stack()
                    .size_full()
                    .max_w(px(1024.))
                    .px_8()
                    .pt(px(56.))
                    .pb(px(40.))
                    .child(
                        line()
                            .gap(px(10.))
                            .child(
                                line()
                                    .size(px(36.))
                                    .justify_center()
                                    .rounded(px(12.))
                                    .bg(rgb(PRIMARY))
                                    .child(self.icon(VinylRecordFill, BG)),
                            )
                            .child(label("muswag", 18., INK).font_weight(FontWeight::SEMIBOLD)),
                    )
                    .child(
                        stack().flex_1().justify_center().child(
                            div()
                                .flex()
                                .gap(px(64.))
                                .child(
                                    stack()
                                        .flex_1()
                                        .gap_4()
                                        .child(
                                            div()
                                                .text_size(px(30.))
                                                .line_height(px(36.))
                                                .text_color(rgb(INK))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(title),
                                        )
                                        .child(prose(first))
                                        .child(prose(second)),
                                )
                                .child(form.flex_1()),
                        ),
                    ),
            )
    }
    pub fn panel(&self, d: Dialog, w: &Window, cx: &Ctx) -> Div {
        let m = &self.m;
        let dialog_title;
        let (heading, submit) = match d {
            Dialog::Login if m.url.is_empty() => return self.onboarding(cx, false),
            Dialog::Setup => return self.onboarding(cx, true),
            Dialog::Settings => return self.server_menu(cx),
            Dialog::AlbumMenu => return self.album_menu(cx),
            Dialog::SidebarMenu(x, y) => return self.sidebar_menu(x, y, w, cx),
            Dialog::TrackMenu(x, y) => return self.track_menu(x, y, w, cx),
            Dialog::Login => ("Update login", "Log in"),
            Dialog::Playback => ("Playback engine", ""),
            Dialog::Sync => ("Library sync", ""),
            Dialog::About => ("Updates", ""),
            Dialog::Audio => ("Audio device", "Save"),
            Dialog::Create => ("New playlist", "Create"),
            Dialog::Edit => ("Edit playlist", "Save"),
            Dialog::Logout if !m.pending_changes.is_empty() || m.logging_out => {
                ("Log out with pending edits?", "")
            }
            Dialog::Logout => {
                dialog_title = format!("Log out of {}?", m.server);
                (dialog_title.as_str(), "Log out")
            }
            Dialog::Delete => {
                dialog_title = m
                    .form
                    .original
                    .as_ref()
                    .map(|p| format!("Delete “{}”?", p.name))
                    .unwrap_or_else(|| "Delete playlist?".into());
                (dialog_title.as_str(), "Delete")
            }
        };
        let mut panel = stack()
            .p_6()
            .gap_4()
            .w(px(448.))
            .when(d == Dialog::Logout, |v| v.gap_2())
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(12.))
            .shadow_lg()
            .child(
                line()
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(22.))
                            .text_color(rgb(INK))
                            .child(heading.to_owned())
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .when(d != Dialog::Logout, |v| {
                        v.child(
                            click(cx, "close", A::Cancel)
                                .size(px(20.))
                                .justify_center()
                                .child(self.icon(X, DIM)),
                        )
                    }),
            );
        match d {
            Dialog::Playback => panel = panel.child(self.engine_panel(cx)),
            Dialog::Logout if m.logging_out => panel=panel.child(prose("Finishing playlist changes…")),
            Dialog::Logout if !m.pending_changes.is_empty() => {
                panel=panel.child(prose("Some playlist edits are only on this computer. Sync before logging out to keep them. If syncing fails, you will stay logged in."))
                    .child(button(cx,"sync-logout","Sync and log out",A::SyncLogout,true))
                    .child(button(cx,"discard-logout","Discard edits and log out",A::DiscardLogout,false).hover(|v|v.bg(gpui::rgba(0xef444433))))
                    .child(button(cx,"cancel","Cancel",A::Cancel,false));
            }
            Dialog::Logout => panel = panel.child(prose(concat!(
                "Stops playback and clears the library and queue on this computer. ",
                "Your music and playlists stay on the server and sync again when you log back in."
            )).text_size(px(14.)).line_height(px(20.)).mb(px(16.))),
            Dialog::Delete => {
                panel = panel.child(prose(
                    "This will also delete the playlist from your server.",
                ))
            }
            Dialog::About => {
                use updates::Status;
                let (message, action) = match &self.updates {
                    Status::Local => ("Automatic updates are disabled in local builds.".into(), None),
                    Status::Checking => ("Checking for updates and downloading new builds…".into(), None),
                    Status::Current => ("You’re on the latest nightly.".into(), Some("Check again")),
                    Status::Failed(error) => (format!("Update failed. {error}"), Some("Try again")),
                    Status::Ready(version, _) if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none() =>
                        (format!("v{version} is ready. Open the Debian installer to finish."), Some("Open installer")),
                    Status::Ready(version, _) => (format!("v{version} will install when you quit."), Some("Restart and install")),
                };
                panel = panel.child(label(format!("muswag {}", version()), 14., INK)).child(prose(&message))
                    .when_some(action, |panel, text| panel.child(
                        line().id("update-action").role(gpui::Role::Button).cursor_pointer()
                        .rounded(px(7.)).h(px(32.)).px_3().justify_center().bg(rgb(PRIMARY))
                        .hover(|v| v.opacity(0.88)).child(label(text, 14., BG))
                        .on_click(cx.listener(|s, _, _, cx| s.update_now(cx)))
                    ));
            }
            Dialog::Audio => panel = panel.child(prose("Leave blank for automatic selection.")),
            Dialog::Sync => {
                panel = panel.child(self.sync_controls(cx));
                if !m.pending_changes.is_empty() {
                    let mut pending = stack()
                        .id("changes")
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .gap_2();
                    for (i, c) in m.pending_changes.iter().enumerate() {
                        let p = c.local.as_ref().or(c.base.as_ref()).unwrap();
                        let issue=m.playlist_issues.get(c.id());
                        pending=pending.child(stack().flex_shrink_0().gap_1()
                            .child(label(&p.name,14.,INK))
                            .child(prose(issue.map_or("Waiting to sync",String::as_str)).text_size(px(13.)).line_height(px(18.)))
                            .child(line().gap_2()
                                .child(button(cx,("retry",i),"Retry",A::Retry(c.id().into()),false))
                                .when(c.local.is_some(),|v| v.child(button(cx,("copy-edit",i),"Save as copy",A::CopyPlaylist(c.id().into()),false)))
                                .child(button(cx,("discard",i),"Use server",A::Discard(c.id().into()),false))));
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
            _ => {}
        }
        if d != Dialog::Sync {
            panel = panel.children((0..m.form.fields.len()).map(|i| self.field(i, cx)));
        }
        if matches!(d, Dialog::Create | Dialog::Edit) {
            use gpui_kit::base::{Checkbox, CheckboxState};
            let view = cx.entity().downgrade();
            let caption = "Visible to other users on the server";
            panel = panel.child(
                Checkbox::new("visibility")
                    .checked(m.form.public)
                    .accessibility_label(caption)
                    .on_change(move |state, _, _, cx| {
                        let _ = view.update(cx, |s, cx| {
                            s.m.form.public = state == CheckboxState::Checked;
                            cx.notify()
                        });
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        line()
                            .size(px(16.))
                            .justify_center()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(TRACK))
                            .bg(rgb(SELECT))
                            .when(m.form.public, |d| d.child(label("✓", 12., INK))),
                    )
                    .child(label(caption, 14., INK)),
            );
        }
        if !m.progress.is_empty() {
            panel = panel.child(label(&m.progress, 13., DIM))
        }
        if !m.error.is_empty() {
            panel = panel.child(prose(&m.error).text_color(rgb(0xffaaaa)))
        }
        if !submit.is_empty() {
            panel =
                panel.child(
                    line()
                        .justify_end()
                        .gap_2()
                        .child(
                            button(cx, "cancel", "Cancel", A::Cancel, false)
                                .px(px(10.))
                                .bg(rgb(SELECT)),
                        )
                        .child(if matches!(d, Dialog::Logout | Dialog::Delete) {
                            control(cx, "submit", A::Submit)
                                .gap(px(5.))
                                .px(px(10.))
                                .h(px(32.))
                                .bg(gpui::rgba(0xef444433))
                                .hover(|v| v.bg(gpui::rgba(0xef444455)))
                                .child(self.icon(
                                    if d == Dialog::Logout { SignOut } else { Trash },
                                    0xffaaaa,
                                ))
                                .child(label(submit, 14., 0xffaaaa).font_weight(FontWeight::MEDIUM))
                        } else {
                            button(cx, "submit", submit, A::Submit, true)
                        }),
                );
        }
        let top = matches!(
            d,
            Dialog::Sync | Dialog::Playback | Dialog::Logout | Dialog::About | Dialog::Audio
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .when(!top, |v| v.items_center())
            .occlude()
            .bg(gpui::rgba(0x000000aa))
            .child(
                panel
                    .id("dialog")
                    .when(top, |v| v.top(gpui::relative(0.12)))
                    .max_h(gpui::relative(0.90))
                    .overflow_y_scroll()
                    .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                        s.m.act(A::Cancel);
                        cx.notify()
                    })),
            )
    }
}
