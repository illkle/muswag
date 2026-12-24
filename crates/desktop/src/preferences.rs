mod menus;
use super::panel::{button, prose};
use super::popovers::divider;
use super::sidebar::{sidebar_frame, sidebar_links};
use super::*;
pub(crate) use menus::Menu;

const SECTIONS: [(Section, &str, &str, Icon); 3] = [
    (Section::General, "general", "General", SlidersHorizontal),
    (Section::Playback, "playback-settings", "Playback", Waveform),
    (
        Section::ServerSync,
        "server-sync",
        "Server & sync",
        ArrowsClockwise,
    ),
];

fn setting(title: &str, detail: &str, action: El) -> El {
    let mut copy = col()
        .grow(1.)
        .min_w(0.)
        .gap(3.)
        .child(label(title, 15., INK));
    if !detail.is_empty() {
        copy = copy.child(prose(detail, 13.5, theme::DESCRIPTION));
    }
    line().gap(20.).min_h(36.).child(copy).child(action)
}

fn segments() -> El {
    line().gap(2.).padding(3.).radius(9.).fill(rgb(SELECT))
}

fn segment(node: El, on: bool, compact: bool) -> El {
    let node = node
        .h(30.)
        .gap(6.)
        .px(if compact { 7. } else { 12. })
        .radius(6.);
    if on {
        node.fill(rgb(PRIMARY)).hover_fill(rgb(PRIMARY))
    } else {
        node.hover_fill(rgb(TRACK))
    }
}

impl Music {
    pub(super) fn flush_setting(&mut self) {
        if let Some((i, _)) = self.pending_setting.take() {
            self.m.apply_setting(i, self.fields[i].text.as_str());
        }
    }

    pub(super) fn settings(&self, cx: &Cx<Self>, section: Section, width: f32, height: f32) -> El {
        let m = &self.m;
        let compact = width < 840.;
        let inset = ((width - NAV - 728.) / 2.).max(if compact { 18. } else { 40. });
        let mut links = sidebar_links();
        // Read a threshold, not every scroll position. Rune invalidates the
        // highlight only as a heading crosses the top of the reading area.
        let mut active = Section::General;
        for (page, ..) in SECTIONS {
            if cx.window_layout_with(page.anchor(), |rect| rect[1] <= TOP + 84.) == Some(true) {
                active = page;
            }
        }
        let mut content = col().gap(46.);
        for (page, key, title, icon) in SECTIONS {
            let mut item = self
                .sidebar_link(key, icon, title, page == active, A::Settings(page))
                .focusable(true)
                .disabled(m.logging_out);
            if page == Section::ServerSync
                && (!m.pending_changes.is_empty() || !m.personal_pending.is_empty())
            {
                item = item
                    .child(el().grow(1.))
                    .child(el().size(6., 6.).radius(3.).fill(rgb(INK)));
            }
            links = links.child(item);
            let block = col()
                .key(page.anchor())
                .pt(10.)
                .gap(18.)
                .child(weight(title, 24., INK, 600.).pb(6.));
            content = content.child(match page {
                Section::General => self.general(block, compact),
                Section::Playback => self.playback_settings(block),
                // Leave room to land on the final heading even in a tall window.
                Section::ServerSync => {
                    self.server_settings(block.min_h(height - TOP).pb(24.), compact)
                }
                Section::Logout => unreachable!(),
            });
        }
        let footer = col()
            .gap(4.)
            .py(8.)
            .child(
                self.sidebar_link(
                    "reset-settings",
                    ArrowCounterClockwise,
                    "Reset to defaults",
                    false,
                    A::ResetSettings,
                )
                .focusable(true)
                .disabled(m.logging_out || section == Section::Logout)
                .help("Review what will change before you reset"),
            )
            .child(divider())
            .child(
                self.sidebar_link(
                    "back-to-library",
                    CaretLeftFill,
                    if section == Section::Logout {
                        "Cancel"
                    } else {
                        "Back to library"
                    },
                    false,
                    A::Cancel,
                )
                .focusable(true)
                .disabled(m.logging_out),
            );
        let nav = sidebar_frame(el().window_drag(), links)
            .child(el().grow(1.))
            .child(footer);
        let mut main = col()
            .grow(1.)
            .min_w(0.)
            .child(el().h(TOP).window_drag())
            .child(
                col()
                    .key("settings-scroll")
                    .grow(1.)
                    .min_h(0.)
                    .px(inset)
                    .scroll(ScrollSpec::default())
                    .child(content)
                    .scroll_bar_styled(bar_style()),
            );
        if !m.error.is_empty() || !m.progress.is_empty() {
            let message = if m.error.is_empty() {
                prose(&m.progress, 13., DIM)
            } else {
                prose(&m.error, 13., INK)
            };
            main = main.child(divider()).child(message.px(inset).py(12.));
        }
        let page = row()
            .key("settings")
            .size(width, height)
            .fill(rgb(BG))
            .child(nav)
            .child(main);
        if let Some(dialog) = m.dialog {
            page.child(self.panel(dialog, width, height))
        } else if let Some(menu) = self.settings_menu {
            page.child(self.settings_popup(menu))
        } else {
            page
        }
    }

    fn general(&self, body: El, compact: bool) -> El {
        let m = &self.m;
        let mut modes = segments();
        for (key, name, icon, mode) in [
            ("system", "System", Laptop, Theme::System),
            ("light", "Light", Sun, Theme::Light),
            ("dark", "Dark", Moon, Theme::Dark),
        ] {
            let on = m.prefs.theme == mode;
            let color = if on { BG } else { NAV_INK };
            let mut option = click(key, A::Appearance(mode)).label(name);
            if !compact {
                option = option.child(self.icon(icon, color));
            }
            modes = modes.child(segment(option, on, compact).child(weight(name, 13., color, 500.)));
        }
        let scale = m.prefs.zoom_steps;
        let zoom = segments()
            .child(
                click("zoom-out", A::Zoom(-1))
                    .label("Zoom out")
                    .disabled(scale <= -3)
                    .size(34., 30.)
                    .center()
                    .child(label("−", 18., INK)),
            )
            .child(
                click("zoom-reset", A::Zoom(0))
                    .label("Reset zoom")
                    .size(60., 30.)
                    .center()
                    .child(weight(
                        format!("{}%", 100 + i16::from(scale) * 10),
                        14.,
                        INK,
                        500.,
                    )),
            )
            .child(
                click("zoom-in", A::Zoom(1))
                    .label("Zoom in")
                    .disabled(scale >= 5)
                    .size(34., 30.)
                    .center()
                    .child(label("+", 18., INK)),
            );
        body.child(setting("Theme", "", modes))
            .child(divider())
            .child(setting(
                "Interface size",
                "Click the percentage to reset to 100%.",
                zoom,
            ))
            .child(divider())
            .child(self.updates_row())
    }

    fn updates_row(&self) -> El {
        use updates::Status;
        let status = match &self.updates {
            Status::Local => {
                return setting(
                    "Updates",
                    "Automatic updates are off in local builds.",
                    line().gap(6.).child(self.icon(Package, DIM)).child(label(
                        "Local preview",
                        14.,
                        DIM,
                    )),
                );
            }
            Status::Ready(v, _) => format!("Version {v} is ready"),
            Status::Checking => "Checking…".into(),
            Status::Current => "Up to date".into(),
            Status::Failed(error) => error.clone(),
        };
        let action = if matches!(self.updates, Status::Ready(..)) {
            "Install and restart"
        } else {
            "Check for updates"
        };
        setting(
            "Updates",
            &format!(
                "Nightly {} · {status}",
                updates::NIGHTLY.unwrap_or_default()
            ),
            secondary(
                line()
                    .key("update-now")
                    .role("button")
                    .focusable(true)
                    .radius(7.)
                    .px(12.)
                    .h(36.)
                    .cursor(Cursor::Pointer)
                    .disabled(matches!(self.updates, Status::Checking))
                    .child(weight(action, 14., INK, 500.))
                    .on_press(|s: &mut Self, tx: &mut Tx| s.update_now(tx)),
            ),
        )
    }

    fn validated(&self, field: usize, row: El) -> El {
        // Keep the editor at the same path as validation messages appear.
        let mut content = col().gap(4.).child(row);
        if let Some(message) = setting_error(field, self.fields[field].text.as_str()) {
            content = content.child(
                line()
                    .key(format!("error-{field}"))
                    .gap(6.)
                    .child(self.icon(WarningCircle, INK))
                    .child(prose(message, 13., INK).grow(1.).min_w(0.)),
            );
        }
        content
    }

    fn playback_settings(&self, body: El) -> El {
        let audio = setting(
            "Audio cache",
            "Set the limit to 0 to clear and disable caching.",
            line()
                .gap(9.)
                .child(self.form_input(AUDIO_LIMIT, "0", false).w(103.))
                .child(label("MB", 13., theme::DESCRIPTION).w(34.)),
        );
        self.engine_panel(
            body.child(self.validated(AUDIO_LIMIT, audio))
                .child(divider()),
        )
    }

    fn refresh_settings(&self, body: El, compact: bool) -> El {
        let covers = if self.m.covers_cleared {
            "Cache cleared"
        } else {
            "Up to 512 MB · Refreshes after 7 days"
        };
        let clear = button("clear-covers", "Clear cache", A::ClearCovers, false);
        let clear = if self.m.covers_cleared {
            clear.child(self.icon(Check, INK))
        } else {
            clear
        };
        let description = col()
            .gap(4.)
            .min_w(0.)
            .child(label("Page refresh", 15., INK))
            .child(prose(
                "How long to reuse saved data when you reopen a page.",
                13.5,
                theme::DESCRIPTION,
            ));
        let mut pages = col().gap(10.);
        for (i, icon) in [
            (1, VinylRecord),
            (2, MicrophoneStage),
            (3, House),
            (4, Heart),
        ] {
            let row = line()
                .gap(9.)
                .child(self.icon(icon, DIM))
                .child(label(self.m.form.fields[i].0, 14., INK).grow(1.))
                .child(self.interval(i));
            pages = pages.child(self.validated(i, row));
        }
        let refresh = if compact {
            col().gap(14.).child(description).child(pages)
        } else {
            row()
                .gap(32.)
                .child(description.grow(1.))
                .child(pages.w(302.))
        };
        body.child(divider())
            .child(setting("Cover cache", covers, clear))
            .child(divider())
            .child(refresh)
    }

    fn account(&self, compact: bool) -> El {
        let m = &self.m;
        let (status, color) = match m.server_reachable {
            Some(true) => ("Connected", INK),
            Some(false) => ("Unavailable", QUIET),
            None => ("Checking…", DIM),
        };
        let status = click("server-status", A::CheckServer)
            .help("Check server connection")
            .disabled(m.server_reachable.is_none())
            .gap(7.)
            .h(26.)
            .px(6.)
            .child(if m.server_reachable == Some(false) {
                self.icon(WarningCircle, INK)
            } else {
                el().size(7., 7.).radius(4.).fill(rgb(color))
            })
            .child(label(status, 13., theme::DESCRIPTION));
        let info = col()
            .grow(1.)
            .min_w(0.)
            .gap(3.)
            .child(weight(&m.server, 16., INK, 550.))
            .child(label(
                format!("Signed in as {}", m.username),
                13.5,
                theme::DESCRIPTION,
            ));
        let account = line().gap(14.);
        let account = if compact {
            account.child(info.child(status))
        } else {
            account.child(info).child(status)
        };
        account.child(button(
            "logout",
            "Log out…",
            A::Settings(Section::Logout),
            false,
        ))
    }

    fn server_settings(&self, body: El, compact: bool) -> El {
        let m = &self.m;
        let account = if m.settings == Some(Section::Logout) {
            self.logout_settings()
        } else {
            self.account(compact)
        };
        let schedule = setting("Automatic sync", "", self.interval(0));
        let mut body = body
            .child(account)
            .child(divider())
            .child(setting(
                "Sync library",
                &self.last_sync(),
                button("sync-now", "Sync now", A::SyncLibrary, false),
            ))
            .child(divider())
            .child(self.validated(0, schedule));
        if !m.pending_changes.is_empty() || !m.personal_pending.is_empty() {
            body = self.pending_settings(body.child(divider()).child(weight(
                "Pending changes",
                15.,
                INK,
                500.,
            )));
        }
        self.refresh_settings(body, compact)
    }

    fn last_sync(&self) -> String {
        if self.m.synced_at == 0 {
            return "Never synced".into();
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let sec = now.saturating_sub(self.m.synced_at);
        match sec {
            0..60 => "Synced just now".into(),
            60..3600 => format!("Last synced {} min ago", sec / 60),
            3600..86400 => format!("Last synced {} h ago", sec / 3600),
            _ => format!("Last synced {} d ago", sec / 86400),
        }
    }

    fn logout_settings(&self) -> El {
        let m = &self.m;
        let mut panel = col()
            .key(Section::Logout.anchor())
            .gap(12.)
            .pt(10.)
            .child(weight(format!("Log out of {}?", m.server), 15., INK, 500.))
            .child(prose(
                "Logging out clears this device’s library, audio cache, queue and listening history. Music and saved changes stay on the server.",
                14.,
                DIM,
            ));
        let pending = !m.pending_changes.is_empty() || !m.personal_pending.is_empty();
        if pending {
            panel = panel
                .child(prose(
                    format!(
                        "Pending changes · {} playlists, {} favorites, {} listens",
                        m.pending_changes.len(),
                        m.personal_pending.edits,
                        m.personal_pending.listens
                    ),
                    14.,
                    INK,
                ))
                .child(
                    button("sync-logout", "Sync and log out", A::SyncLogout, true)
                        .disabled(m.logging_out),
                );
        }
        let (key, name, action) = if pending {
            (
                "discard-logout",
                "Discard changes and log out",
                A::DiscardLogout,
            )
        } else {
            ("confirm-logout", "Log out", A::ConfirmLogout)
        };
        let confirm = click(key, action)
            .h(36.)
            .px(12.)
            .gap(6.)
            .disabled(m.logging_out)
            .fill(rgb(INK).alpha(0.13))
            .hover_fill(rgb(INK).alpha(0.25))
            .child(self.icon(SignOut, INK))
            .child(weight(name, 14., INK, 500.));
        panel.child(
            line()
                .gap(8.)
                .justify_end()
                .child(button("cancel", "Cancel", A::Cancel, false).disabled(m.logging_out))
                .child(confirm),
        )
    }
    fn pending_settings(&self, mut panel: El) -> El {
        let m = &self.m;
        let outbox = &m.personal_pending;
        if !outbox.is_empty() {
            panel = panel
                .child(weight("Favorites and listens", 14., INK, 550.))
                .child(label(
                    format!(
                        "{} favorite changes · {} listens pending",
                        outbox.edits, outbox.listens
                    ),
                    13.,
                    DIM,
                ));
            if outbox.issues.iter().any(|issue| !issue.retryable) {
                panel = panel.child(prose(
                    "The server may have received these listens. Keep them locally to avoid sending duplicates.",
                    13., DIM,
                ));
            }
            for (i, issue) in outbox.issues.iter().enumerate() {
                let mut actions = line()
                    .gap(6.)
                    .child(label(&issue.title, 13., INK).grow(1.).shrink());
                if issue.retryable {
                    actions = actions.child(button(
                        format!("retry-favorite-{i}"),
                        "Retry",
                        A::ResolvePersonal(issue.clone(), true),
                        false,
                    ));
                }
                panel = panel
                    .child(label(
                        if !issue.retryable {
                            "Unconfirmed listen"
                        } else if issue.listen {
                            "Listen rejected"
                        } else {
                            "Favorite change rejected"
                        },
                        12.,
                        DIM,
                    ))
                    .child(actions.child(button(
                        format!("resolve-personal-{i}"),
                        if issue.listen {
                            "Keep local"
                        } else {
                            "Use server"
                        },
                        A::ResolvePersonal(issue.clone(), false),
                        false,
                    )));
            }
        }
        if !m.pending_changes.is_empty() {
            let mut pending = col().key("pending-list").gap(8.);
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
        panel
    }
    pub(super) fn engine_panel(&self, mut panel: El) -> El {
        let m = &self.m;
        let (details, icon, color) = match &m.engine {
            Some(Ok(e)) => (
                format!("mpv {} · {}", e.version, e.source),
                CheckCircle,
                INK,
            ),
            Some(Err(e)) => (format!("mpv unavailable · {e}"), WarningCircle, INK),
            None => ("Checking for mpv…".into(), ArrowsClockwise, DIM),
        };
        let details = line()
            .gap(5.)
            .child(self.icon(icon, color))
            .child(prose(details, 13.5, theme::DESCRIPTION).grow(1.).min_w(0.));
        let mut info = col()
            .grow(1.)
            .min_w(0.)
            .gap(3.)
            .child(label("Playback engine", 15., INK))
            .child(details);
        let actions = if m.settings.is_some() {
            if !m.prefs.mpv_path.is_empty() {
                info = info.child(label(&m.prefs.mpv_path, 13., DIM).help(&m.prefs.mpv_path));
            }
            self.menu_trigger(Menu::Engine, "Playback engine options")
                .child(weight("Options", 14., INK, 500.))
                .child(self.icon(CaretDown, NAV_INK))
        } else {
            button("check", "Check again", A::Discover(None), false)
        };
        panel = panel.child(line().gap(16.).child(info).child(actions));
        // Setup has no settings menu. Keep the recovery actions directly accessible.
        if m.settings.is_none() {
            panel = panel.child(divider()).child(setting(
                "Custom mpv path",
                "Choose an installed copy of mpv or mpv.app.",
                button("choose", "Choose mpv…", A::PickEngine, false),
            ));
            if !m.prefs.mpv_path.is_empty() {
                panel = panel.child(divider()).child(setting(
                    "Selected path",
                    &m.prefs.mpv_path,
                    button(
                        "reset",
                        "Automatic",
                        A::Discover(Some(String::new())),
                        false,
                    ),
                ));
            }
        }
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
        panel
    }
}
