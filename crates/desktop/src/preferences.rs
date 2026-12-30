mod activity;
mod engine;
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

fn quantity(n: i64, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn setting(title: &str, detail: &str, action: El) -> El {
    let mut copy = col()
        .grow(1.)
        .min_w(0.)
        .gap(3.)
        .child(weight(title, 15., INK, 530.));
    if !detail.is_empty() {
        copy = copy.child(prose(detail, 13.5, theme::DESCRIPTION));
    }
    line().gap(20.).min_h(36.).child(copy).child(action)
}

fn segments() -> El {
    line().gap(2.).padding(3.).radius(10.).fill(rgb(SELECT))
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
    fn numeric_input(&self, setting: NumericSetting) -> El {
        self.single_line_field(setting.index(), "0")
            .h(36.)
            .py(8.)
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
            })
    }

    pub(super) fn flush_setting(&mut self) {
        if let Some(field) = self.pending_setting.take() {
            self.m
                .apply_setting(field, self.fields[field.index()].text.as_str());
        }
    }

    pub(super) fn settings(
        &self,
        cx: &Cx<Self>,
        section: Section,
        width: f32,
        height: f32,
        layout: Layout,
    ) -> El {
        let nav_width = layout.nav;
        let m = &self.m;
        let compact = width - nav_width < 840. - NAV;
        let inset = ((width - nav_width - 756.) / 2.).max(if compact { 18. } else { 32. });
        let mut links = sidebar_links();
        // Read a threshold, not every scroll position. Rune invalidates the
        // highlight only as a heading crosses the top of the reading area.
        let top = cx
            .window_layout_with("settings-scroll", |rect| rect[1])
            .unwrap_or(0.);
        let mut active = Section::General;
        for (page, ..) in SECTIONS {
            if cx.window_layout_with(page.anchor(), move |rect| rect[1] <= top + 84.) == Some(true)
            {
                active = page;
            }
        }
        // A short final section reaches the bottom before its heading can
        // reach the top. Follow the actual viewport, including zoom and errors.
        let extra = self.sync_error_height(cx);
        if let Some(bottom) = cx.window_layout_with("settings-scroll", |[_, y, _, h]| y + h)
            && cx.window_layout_with(Section::ServerSync.anchor(), move |[_, y, _, h]| {
                y + h <= bottom + extra + 1.
            }) == Some(true)
        {
            // In tall windows Playback and Server & sync can share the
            // same final position. Honor the clicked link if both fit.
            active = if cx.window_layout_with(section.anchor(), move |r| r[1] >= top - 1.)
                == Some(true)
            {
                section
            } else {
                Section::ServerSync
            };
        }
        let mut content = col().gap(14.);
        for (page, key, title, icon) in SECTIONS {
            let mut item = self
                .sidebar_link(key, icon, title, page == active, A::Settings(page))
                .focusable(true)
                .disabled(m.logging_out);
            if (page == Section::ServerSync && self.pending_badge.visible())
                || (page == Section::General && self.updates.ready())
            {
                item = item
                    .child(el().grow(1.))
                    .child(el().size(6., 6.).radius(3.).fill(rgb(INK)));
            }
            links = links.child(item);
            let mut section = col()
                .key(page.anchor())
                .pt(if layout.caption_height > 0. { 6. } else { 23. })
                .gap(22.)
                .child(weight(title, 22., INK, 660.).window_drag());
            if page == Section::ServerSync {
                section = section.pb(26.);
            }
            let gap = if compact { 12. } else { 15. };
            let block = col().gap(gap);
            let fields = match page {
                Section::General => self.general(block, compact),
                Section::Playback => self.playback_settings(block),
                Section::ServerSync => self.server_settings(block, compact, gap),
                Section::Logout => unreachable!(),
            };
            content = content.child(section.child(fields));
        }
        let footer = col()
            .gap(4.)
            .py(8.)
            .child(
                self.sidebar_link(
                    "reset-settings",
                    ArrowCounterClockwise,
                    if nav_width < NAV {
                        "Reset settings"
                    } else {
                        "Reset to defaults"
                    },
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
        let close = if section == Section::Logout {
            "Cancel logout"
        } else {
            "Close settings"
        };
        let nav = sidebar_frame(
            nav_width,
            line().window_drag().justify_end().child(
                click("close-settings", A::Cancel)
                    .label(close)
                    .help(close)
                    .disabled(m.logging_out)
                    .size(30., 30.)
                    .center()
                    .child(self.icon(X, NAV_INK)),
            ),
            links,
        )
        .child(el().grow(1.))
        .child(footer)
        .child(self.resize_handle(Pane::Sidebar, nav_width));
        let mut main = col()
            .grow(1.)
            .min_w(0.)
            .child(el().h(layout.caption_height).window_drag())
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
        if !m.error.is_empty() {
            main = main
                .child(divider())
                .child(prose(&m.error, 13., theme::DANGER).px(inset).py(12.));
        }
        let page = row()
            .key("settings")
            .size(width, height)
            .fill(rgb(BG))
            .child(nav.instant_changes())
            .child(main.instant_changes());
        if let Some(dialog) = m.dialog {
            self.with_panel(page, dialog, width, height, cx.is_reduced_motion())
        } else if let Some(menu) = self.settings_menu {
            page.child(
                motion::Surface::Menu("settings-menu")
                    .apply(self.settings_popup(menu), cx.is_reduced_motion()),
            )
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
            let mut option = click(key, A::Appearance(mode))
                .label(name)
                .a11y_selected(on);
            if !compact {
                option = option.child(self.icon(icon, color));
            }
            modes = modes.child(segment(option, on, compact).child(weight(name, 13., color, 500.)));
        }
        let scale = m.prefs.zoom_steps;
        let requested = 100 + i16::from(scale) * 10;
        let effective = (self.zoom.get() * 100.).round() as i16;
        let zoom_hint = if effective < requested {
            format!(
                "Window limits zoom to {effective}%. Preferred size: {requested}%. Click to reset."
            )
        } else {
            "Click the percentage to reset to 100%.".into()
        };
        let zoom = segments()
            .child(
                click("zoom-out", A::Zoom(-1))
                    .label("Zoom out")
                    .disabled(scale <= -3)
                    .size(34., 30.)
                    .center()
                    .child(self.icon(Minus, INK)),
            )
            .child(
                click("zoom-reset", A::Zoom(0))
                    .label("Reset zoom")
                    .size(60., 30.)
                    .center()
                    .child(weight(format!("{effective}%"), 14., INK, 500.)),
            )
            .child(
                click("zoom-in", A::Zoom(1))
                    .label("Zoom in")
                    .disabled(scale >= 5)
                    .size(34., 30.)
                    .center()
                    .child(self.icon(Plus, INK)),
            );
        body.child(setting("Theme", "", modes))
            .child(divider())
            .child(setting("Interface size", &zoom_hint, zoom))
            .child(divider())
            .child(self.favorite_links(compact))
            .child(divider())
            .child(self.updates_row(compact))
    }

    fn favorite_links(&self, compact: bool) -> El {
        let mut options = line().gap(if compact { 3. } else { 9. });
        for (kind, name, label) in Preferences::FAVORITE_LINKS {
            let on = self.m.prefs.favorite_link(kind);
            let mut tick = line().size(16., 16.).radius(4.).center();
            tick = if on {
                tick.fill(rgb(PRIMARY)).child(self.icon(Check, BG))
            } else {
                tick.border(1., rgb(QUIET))
            };
            options = options.child(
                click(format!("shortcut-{name}"), A::FavoriteLink(kind, !on))
                    .label(format!("Show {label} in sidebar"))
                    .role("checkbox")
                    .checked(on)
                    .h(34.)
                    .gap(7.)
                    .px(6.)
                    .child(tick)
                    .child(weight(name, 13., if on { INK } else { NAV_INK }, 490.)),
            );
        }
        let title = "Favorites in sidebar";
        if compact {
            col()
                .gap(4.)
                .child(weight(title, 15., INK, 530.))
                .child(options)
        } else {
            setting(title, "", options)
        }
    }

    fn validated(&self, field: NumericSetting, row: El) -> El {
        // Keep the editor at the same path as validation messages appear.
        let mut content = col().gap(4.).child(row);
        let i = field.index();
        if let Err(message) = field.parse(self.fields[i].text.as_str()) {
            content = content.child(
                line()
                    .key(format!("error-{i}"))
                    .gap(6.)
                    .child(self.icon(WarningCircle, theme::DANGER))
                    .child(prose(message, 13., theme::DANGER).grow(1.).min_w(0.)),
            );
        }
        content
    }

    fn playback_settings(&self, body: El) -> El {
        let audio = setting(
            "Audio cache",
            self.m
                .audio_cache_warning
                .as_deref()
                .filter(|message| *message != self.m.error)
                .unwrap_or("Set the limit to 0 to clear and disable caching."),
            line()
                .gap(9.)
                .child(self.numeric_input(NumericSetting::AudioCacheMb).w(116.))
                .child(label("MB", 13., theme::DESCRIPTION).w(34.)),
        );
        self.engine_panel(
            body.child(self.validated(NumericSetting::AudioCacheMb, audio))
                .child(divider()),
        )
    }

    fn refresh_settings(&self, body: El, compact: bool) -> El {
        let covers = match self.m.cover_cache {
            CoverCache::Idle => "Up to 512 MB · Refreshes after 7 days",
            CoverCache::Clearing => "Clearing cached covers…",
            CoverCache::Cleared => "Cache cleared",
            CoverCache::Failed => "Some cached covers could not be removed.",
        };
        let clear = button("clear-covers", "Clear cache", A::ClearCovers, false);
        let clear = match self.m.cover_cache {
            CoverCache::Clearing => clear.disabled(true).child(self.activity(16.)),
            CoverCache::Cleared => clear.child(self.icon(Check, INK)),
            CoverCache::Failed => clear.child(self.icon(WarningCircle, theme::DANGER)),
            CoverCache::Idle => clear.child(self.icon(Trash, INK)),
        };
        let description = col()
            .gap(4.)
            .min_w(0.)
            .child(weight("Page refresh", 15., INK, 530.))
            .child(prose(
                "How long to reuse saved data when you reopen a page.",
                13.5,
                theme::DESCRIPTION,
            ));
        let mut pages = col().gap(10.);
        for (page, icon) in [
            (RefreshPage::Album, VinylRecord),
            (RefreshPage::Artist, MicrophoneStage),
            (RefreshPage::Home, House),
            (RefreshPage::Favorites, Heart),
        ] {
            let field = NumericSetting::Refresh(page);
            let row = line()
                .gap(9.)
                .child(self.icon(icon, DIM))
                .child(label(self.m.form.fields[field.index()].0, 14., INK).grow(1.))
                .child(self.interval(field));
            pages = pages.child(self.validated(field, row));
        }
        let refresh = if compact {
            col().gap(14.).child(description).child(pages)
        } else {
            row()
                .gap(32.)
                .child(description.grow(1.))
                .child(pages.w(334.))
        };
        body.child(divider())
            .child(setting("Cover cache", covers, clear))
            .child(divider())
            .child(refresh)
    }

    fn account(&self, compact: bool) -> El {
        let m = &self.m;
        let (status, icon) = match m.server_reachable {
            Some(true) => ("Connected", self.icon(CheckCircle, INK)),
            Some(false) => ("Unavailable", self.icon(WarningCircle, theme::DANGER)),
            None => ("Checking…", self.activity(16.).key("server-spinner")),
        };
        let status = click("server-status", A::CheckServer)
            .help("Check server connection")
            .disabled(m.server_reachable.is_none())
            .gap(7.)
            .h(26.)
            .px(6.)
            .child(icon)
            .child(label(status, 13., theme::DESCRIPTION));
        let info = col()
            .grow(1.)
            .min_w(0.)
            .gap(3.)
            .child(
                weight(&m.server, 16., INK, 550.)
                    .truncate_middle()
                    .help_when_truncated(&m.server),
            )
            .child(
                label(
                    format!("Signed in as {}", m.username),
                    13.5,
                    theme::DESCRIPTION,
                )
                .truncate_middle()
                .help_when_truncated(&m.username),
            );
        let account = line().gap(14.);
        let account = if compact {
            account.child(info.child(status))
        } else {
            account
                .child(
                    line()
                        .key("server-icon")
                        .size(40., 40.)
                        .center()
                        .radius(10.)
                        .fill(rgb(SELECT))
                        .child(self.icon_at(HardDrives, INK, 21.)),
                )
                .child(info)
                .child(status)
        };
        account.child(button(
            "logout",
            "Log out…",
            A::Settings(Section::Logout),
            false,
        ))
    }

    fn server_settings(&self, body: El, compact: bool, gap: f32) -> El {
        let m = &self.m;
        let account = if m.settings == Some(Section::Logout) {
            self.logout_settings()
        } else {
            self.account(compact).key("server-account")
        };
        let schedule = setting(
            "Automatic sync",
            "",
            self.interval(NumericSetting::AutoSync),
        );
        let mut body = body
            .child(account)
            .child(divider())
            .child(self.sync_row(compact))
            .child(divider())
            .child(self.validated(NumericSetting::AutoSync, schedule));
        if !m.pending_changes.is_empty() || !m.personal_pending.is_empty() {
            let title = line()
                .gap(8.)
                .child(self.icon(WarningCircle, INK))
                .child(weight("Pending changes", 15., INK, 560.));
            let pending = col()
                .key("pending-changes")
                .gap(gap)
                .child(divider())
                .child(title);
            body = body.child(self.pending_settings(pending, compact));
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
        if m.logging_out {
            return line()
                .key(Section::Logout.anchor())
                .gap(10.)
                .min_h(44.)
                .child(self.activity(19.))
                .child(weight("Syncing changes before logout…", 15., INK, 530.));
        }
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
                        "Pending changes · {} · {} · {}",
                        quantity(m.pending_changes.len() as i64, "playlist"),
                        quantity(m.personal_pending.edits, "favorite"),
                        quantity(m.personal_pending.listens, "listen")
                    ),
                    14.,
                    INK,
                ))
                .child(button(
                    "sync-logout",
                    "Sync and log out",
                    A::SyncLogout,
                    true,
                ));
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
            .fill(rgb(theme::DANGER).alpha(0.13))
            .hover_fill(rgb(theme::DANGER).alpha(0.25))
            .child(self.icon(SignOut, theme::DANGER))
            .child(weight(name, 14., theme::DANGER, 500.));
        panel.child(
            line()
                .flex_wrap()
                .gap(8.)
                .justify_end()
                .child(button("cancel", "Cancel", A::Cancel, false))
                .child(confirm),
        )
    }
    fn pending_settings(&self, mut panel: El, compact: bool) -> El {
        let m = &self.m;
        let outbox = &m.personal_pending;
        if !outbox.is_empty() {
            panel = panel.child(label(
                format!(
                    "{} · {} pending",
                    quantity(outbox.edits, "favorite change"),
                    quantity(outbox.listens, "listen")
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
                let mut actions = line().gap(6.).child(
                    prose(&issue.title, 13., INK)
                        .wrap_anywhere()
                        .grow(1.)
                        .min_w(0.),
                );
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
            let mut pending = col().key("pending-list").gap(12.);
            for (i, change) in m.pending_changes.iter().enumerate() {
                let Some(p) = change.local.as_ref().or(change.base.as_ref()) else {
                    continue;
                };
                let mut copy = col().gap(3.).min_w(0.).grow(1.).child(
                    weight(&p.name, 14., INK, 540.)
                        .wrap_anywhere()
                        .help(&p.name),
                );
                if let Some(issue) = m.playlist_issues.get(change.id()) {
                    copy = copy.child(prose(issue, 13., DIM));
                }
                let mut actions = line().flex_wrap().gap(8.);
                if change.local.is_some() {
                    actions = actions.child(button(
                        format!("copy-{i}"),
                        "Save as copy",
                        A::CopyPlaylist(change.id().into()),
                        false,
                    ));
                }
                actions = actions
                    .child(button(
                        format!("retry-{i}"),
                        "Retry",
                        A::Retry(change.id().into()),
                        false,
                    ))
                    .child(button(
                        format!("discard-{i}"),
                        "Use server",
                        A::Discard(change.id().into()),
                        false,
                    ));
                let entry = if compact {
                    col().gap(10.)
                } else {
                    line().gap(16.)
                };
                pending = pending.child(
                    entry
                        .key(format!("pending-playlist-{i}"))
                        .child(copy)
                        .child(actions),
                );
            }
            panel = panel.child(pending).child(prose(
                "Using the server version discards your local playlist edits.",
                13.,
                DIM,
            ));
        }
        panel
    }
}
