use super::*;
use std::time::{Duration, SystemTime};

#[derive(Default)]
pub(super) enum PendingBadge {
    #[default]
    Hidden,
    Waiting(f64),
    Visible,
}

impl PendingBadge {
    pub fn poll(&mut self, now: f64) -> bool {
        if matches!(self, Self::Waiting(at) if now >= *at) {
            *self = Self::Visible;
            return true;
        }
        false
    }

    pub fn visible(&self) -> bool {
        matches!(self, Self::Visible)
    }
}

fn sidebar_button(key: impl Into<String>, action: A) -> El {
    click(key, action).keyboard_focus_only()
}

pub(super) fn sidebar_links() -> El {
    col().gap(3.)
}

pub(super) fn sidebar_frame(width: f32, header: El, links: El) -> El {
    col()
        .w(width)
        .pl(12.)
        .pr(13.)
        .fill(rgb(SIDE))
        .child(
            el().absolute(width - 1., 0.)
                .w(1.)
                .h_full()
                .fill(rgb(BORDER)),
        )
        .child(header.h(TOP).pb(8.))
        .child(links)
}

impl Music {
    // Automatic listen submissions stay in Server & sync. Only explicit
    // playlist and favorite edits need a delayed reminder in the library.
    pub(super) fn oldest_edit(&self) -> Option<SystemTime> {
        self.m
            .oldest_playlist_edit
            .into_iter()
            .chain(self.m.personal_pending.oldest_edit)
            .min()
    }

    pub(super) fn update_pending_badge(&mut self, tx: &mut Tx) {
        self.pending_badge = match self.oldest_edit() {
            None => PendingBadge::Hidden,
            Some(since) => {
                let delay =
                    Duration::from_secs(60).saturating_sub(since.elapsed().unwrap_or_default());
                if delay.is_zero() {
                    PendingBadge::Visible
                } else {
                    let at = tx.clock() + delay.as_secs_f64();
                    tx.wake_at(at);
                    PendingBadge::Waiting(at)
                }
            }
        };
    }

    pub(super) fn sidebar_link(
        &self,
        key: impl Into<String>,
        icon: Icon,
        name: &str,
        on: bool,
        action: A,
    ) -> El {
        let c = if on { INK } else { NAV_INK };
        let playlist = matches!(icon, Playlist | PlaylistFill);
        let icon = self.icon_at(
            icon,
            if playlist && !on { QUIET } else { c },
            if playlist { 17. } else { 19. },
        );
        let icon = if matches!(action, A::Settings(Section::ServerSync)) && self.m.sync.active() {
            motion::spin(icon)
        } else {
            icon
        };
        let link = sidebar_button(key, action)
            .px(12.)
            .h(if playlist { 34. } else { 38. })
            .gap(11.)
            .a11y_selected(on)
            .child(if on {
                icon.key("current-section")
            } else {
                icon
            })
            .child(
                weight(name, 14., c, if on { 610. } else { 450. })
                    .truncate_middle()
                    .help_when_truncated(name)
                    .shrink(),
            );
        if on {
            link.fill(rgb(SELECT)).hover_fill(rgb(SELECT))
        } else {
            link
        }
    }

    fn playlist_link(&self, i: usize, reduced: bool) -> El {
        let m = &self.m;
        let p = &m.entries[i];
        let (id, name) = (&p.id, &p.name);
        let on = matches!(&m.view,View::Playlist{id:k,..} if k==id);
        let mut link = self.sidebar_link(
            format!("playlist-{i}"),
            if on { PlaylistFill } else { Playlist },
            name,
            on,
            A::Open(View::Playlist {
                id: id.clone(),
                name: name.clone(),
            }),
        );
        if !p.readonly {
            link = link.data(DropTarget::Playlist(id.clone()));
            if self.playlist_feedback.contains_key(id) {
                link = link.child(
                    el().key("playlist-added")
                        .absolute(0., 0.)
                        .w_full()
                        .h_full()
                        .radius(9.)
                        .fill(rgb(INK).alpha(0.12))
                        .border(1.5, rgb(INK).alpha(0.85))
                        .transition(rune::Transition::opacity())
                        .transition_motion(rune::Anim::INSTANT, motion::confirmation(reduced))
                        .animated_changes(),
                );
            }
            if self.dragging.as_ref().and_then(|d| d.playlist.as_ref()) == Some(id) {
                link = link.fill(rgb(SELECT)).hover_fill(rgb(SELECT)).child(
                    el().key("playlist-drop")
                        .absolute(0., 0.)
                        .w_full()
                        .h_full()
                        .radius(9.)
                        .border(1.5, rgb(INK).alpha(0.85)),
                );
            }
        }
        self.draggable(link, Source::Playlist(id.clone()))
    }

    pub(super) fn sidebar(&self, width: f32, reduced: bool) -> El {
        let m = &self.m;
        let mut history = line()
            .justify_end()
            .child(el().grow(1.).h_full().window_drag());
        for (i, disabled, a) in [
            (CaretLeftFill, m.previous_view().is_none(), A::Back),
            (CaretRightFill, m.next_view().is_none(), A::Forward),
        ] {
            history = history.child(
                sidebar_button(format!("history-{i:?}"), a)
                    .disabled(disabled)
                    .size(30., 30.)
                    .center()
                    .child(self.icon_at(i, if disabled { theme::SCROLLBAR } else { NAV_INK }, 18.)),
            );
        }
        let mut links = sidebar_links();
        for (icon, name, on, action) in m.nav_items() {
            links = links.child(self.sidebar_link(name, icon, name, on, action));
        }
        let mut first = true;
        for (kind, section, name) in Preferences::FAVORITE_LINKS {
            if !m.prefs.favorite_link(kind) {
                continue;
            }
            if first {
                links = links.child(popovers::divider().mx(10.).my(9.));
                first = false;
            }
            let on = m.view.library_filter() == Some((kind, true));
            links = links.child(self.sidebar_link(
                format!("favorite-{section}"),
                if on { HeartFill } else { Heart },
                name,
                on,
                A::Open(m.library_view(kind, true)),
            ));
        }
        let head = sidebar_button("create", A::Create)
            .h(36.)
            .gap(11.)
            .px(12.)
            .child(self.icon_at(Plus, NAV_INK, 18.))
            .child(weight("New playlist", 14., NAV_INK, 480.));
        let mut playlists = col()
            .key("playlists")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default());
        if !m.entries.is_empty() {
            playlists = playlists.child(
                col()
                    .key("playlist-items")
                    .gap(2.)
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        m.entries.len(),
                        34.,
                        |_: &Self, i| format!("playlist-{i}").into(),
                        move |s, i| s.playlist_link(i, reduced),
                    ),
            );
        }
        let mut server = col().grow(1.).min_w(0.).child(
            weight(
                if m.server.is_empty() {
                    "Settings"
                } else {
                    &m.server
                },
                14.,
                INK,
                560.,
            )
            .truncate_middle()
            .help_when_truncated(&m.server),
        );
        // Keep the playlist viewport fixed while a background sync runs.
        let (icon, detail) = if m.sync.active() {
            (self.activity(18.).key("sidebar-sync"), "Syncing…")
        } else if self.updates.ready() {
            (
                self.icon_at(Package, INK, 18.).key("sidebar-update"),
                "Update ready",
            )
        } else {
            (self.icon_at(HardDrives, INK, 18.), m.username.as_str())
        };
        if !detail.is_empty() {
            server = server.child(
                label(detail, 12., DIM)
                    .truncate_middle()
                    .help_when_truncated(detail),
            );
        }
        let mut gear = el()
            .size(19., 19.)
            .child(self.icon_at(GearSix, NAV_INK, 19.));
        if self.pending_badge.visible() {
            gear = gear.child(
                el().key("pending-dot")
                    .label("Changes pending")
                    .help("Unsynced changes in Server & sync")
                    .absolute(12., -4.)
                    .size(11., 11.)
                    .radius(5.5)
                    .fill(rgb(INK))
                    .border(2., rgb(SIDE)),
            );
        }
        let mut footer = sidebar_button("server", A::Settings(Section::General));
        let mut name = if m.server.is_empty() {
            "Server settings".to_owned()
        } else {
            format!("Server settings for {}", m.server)
        };
        if m.sync.active() {
            footer = footer.help(&m.progress);
            name.push_str(&format!(", {}", m.progress));
        } else if self.updates.ready() {
            name.push_str(", update ready");
        }
        let footer = footer
            .label(name)
            .px(10.)
            .gap(10.)
            .h(56.)
            .child(
                line()
                    .size(32., 32.)
                    .center()
                    .radius(9.)
                    .fill(rgb(SELECT))
                    .child(icon),
            )
            .child(server)
            .child(gear);
        let mut sidebar = sidebar_frame(width, history, links)
            .child(popovers::divider().mx(10.).mt(12.).mb(10.))
            .child(head)
            .child(playlists.pb(6.).scroll_bar_styled(bar_style()))
            .child(
                el().h(0.).child(
                    el().absolute(0., -14.)
                        .w_full()
                        .h(14.)
                        .gradient(rgb(SIDE).alpha(0.), rgb(SIDE)),
                ),
            );
        if !m.sync.active() && !m.progress.is_empty() {
            sidebar = sidebar.child(label(&m.progress, 12., DIM).px(10.).py(8.))
        }
        sidebar
            .child(popovers::divider().mx(10.))
            .child(col().py(10.).child(footer))
            .child(self.resize_handle(Pane::Sidebar, width))
    }

    pub(super) fn resize_handle(&self, pane: Pane, width: f32) -> El {
        let (key, label, x, direction, min, max, default) = match pane {
            Pane::Sidebar => (
                "resize-sidebar",
                "Resize sidebar",
                width - 6.,
                1.,
                NAV_MIN,
                NAV_MAX,
                NAV,
            ),
            Pane::Queue => (
                "resize-queue",
                "Resize queue",
                -1.,
                -1.,
                QUEUE_MIN,
                QUEUE_MAX,
                QUEUE,
            ),
        };
        el().key(key)
            .role("separator")
            .orientation(rune::Orientation::Vertical)
            .label(label)
            .absolute(x, 0.)
            .w(7.)
            .h_full()
            .cursor(Cursor::ResizeColumn)
            .hover_group_pointer()
            .child(
                el().absolute(if direction > 0. { 4. } else { 1. }, 0.)
                    .w(2.)
                    .h_full()
                    .fill(rgb(INK).alpha(0.35))
                    .group_opacity(0., 1.),
            )
            .press_fill(rgb(INK).alpha(0.12))
            .on_drag(move |s: &mut Self, d, tx| {
                tx.instant();
                // A concurrent save (e.g. zoom) must never persist an unfinished drag.
                s.m.panel_preview = None;
                if d.cancelled() {
                    return;
                }
                if d.phase == Phase::Down {
                    // Travel is in window points. Keep the initial bounds fixed
                    // even as the divider and the library move under the pointer.
                    let limit = if s.m.settings.is_some() {
                        max
                    } else {
                        max.min(width + s.layout.get().main - MAIN_MIN)
                    };
                    d.set_data_xy([width, limit.floor().max(width)]);
                    return;
                }
                let [start, limit] = d.data_xy();
                let next = if d.phase == Phase::Up && d.clicks == 2 && d.dx.abs() < 4. {
                    default
                } else {
                    let delta = (direction * d.dx / s.zoom.get()).round();
                    let width = (start + delta).clamp(min, limit);
                    // A constrained pane may already be narrower than its saved width.
                    if width == start {
                        return;
                    }
                    width.round()
                } as u16;
                if d.phase == Phase::Move {
                    s.m.panel_preview = Some((pane, next));
                    return;
                }
                let pref = match pane {
                    Pane::Sidebar => &mut s.m.prefs.sidebar_width,
                    Pane::Queue => &mut s.m.prefs.queue_width,
                };
                if *pref != next {
                    *pref = next;
                    s.m.save_preferences();
                }
            })
    }
}
