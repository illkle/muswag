use super::*;

fn sidebar_button(key: impl Into<String>, action: A) -> El {
    click(key, action).focusable(false)
}

pub(super) fn sidebar_links() -> El {
    col().gap(3.)
}

pub(super) fn sidebar_frame(header: El, links: El) -> El {
    col()
        .w(NAV)
        .pl(12.)
        .pr(13.)
        .fill(rgb(SIDE))
        .child(el().absolute(NAV - 1., 0.).w(1.).h_full().fill(rgb(BORDER)))
        .child(header.h(TOP).pb(8.))
        .child(links)
}

impl Music {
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
            .child(weight(name, 14., c, if on { 610. } else { 450. }).shrink());
        if on {
            link.fill(rgb(SELECT)).hover_fill(rgb(SELECT))
        } else {
            link
        }
    }

    pub(super) fn sidebar(&self) -> El {
        let m = &self.m;
        let mut history = line()
            .justify_end()
            .child(el().grow(1.).h_full().window_drag());
        for (i, disabled, a) in [
            (CaretLeftFill, m.back.is_empty(), A::Back),
            (CaretRightFill, m.forward.is_empty(), A::Forward),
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
            .scroll(ScrollSpec::default())
            .gap(2.);
        for (i, p) in m.entries.iter().enumerate() {
            let (id, name) = (&p.id, &p.name);
            let on = matches!(&m.view,View::Playlist{id:k,..} if k==id);
            playlists = playlists.child(
                self.draggable(
                    self.sidebar_link(
                        format!("playlist-{i}"),
                        if on { PlaylistFill } else { Playlist },
                        name,
                        on,
                        A::Open(View::Playlist {
                            id: id.clone(),
                            name: name.clone(),
                        }),
                    )
                    .data(DropTarget::Playlist(id.clone())),
                    Source::Playlist(id.clone()),
                ),
            )
        }
        let mut server = col().grow(1.).min_w(0.).child(weight(
            if m.server.is_empty() {
                "Settings"
            } else {
                &m.server
            },
            14.,
            INK,
            560.,
        ));
        if !m.username.is_empty() {
            server = server.child(label(&m.username, 12., DIM));
        }
        let footer = sidebar_button("server", A::Settings(Section::General))
            .label(if m.server.is_empty() {
                "Server settings".to_owned()
            } else {
                format!("Server settings for {}", m.server)
            })
            .px(10.)
            .gap(10.)
            .h(56.)
            .child(
                line()
                    .size(32., 32.)
                    .center()
                    .radius(9.)
                    .fill(rgb(SELECT))
                    .child(self.icon_at(HardDrives, INK, 18.)),
            )
            .child(server)
            .child(self.icon_at(GearSix, NAV_INK, 19.));
        let mut sidebar = sidebar_frame(history, links)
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
        if !m.progress.is_empty() {
            sidebar = sidebar.child(label(&m.progress, 12., DIM).px(10.).py(8.))
        }
        if !m.pending_changes.is_empty() || !m.personal_pending.is_empty() {
            sidebar = sidebar.child(
                sidebar_button("pending", A::Settings(Section::ServerSync))
                    .label("Changes pending")
                    .h(38.)
                    .gap(6.)
                    .px(6.)
                    .child(self.icon(WarningCircle, INK))
                    .child(label("Review pending changes", 13., INK).shrink()),
            )
        }
        sidebar
            .child(popovers::divider().mx(10.))
            .child(col().py(10.).child(footer))
    }
}
