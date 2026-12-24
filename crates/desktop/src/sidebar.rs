use super::*;

fn sidebar_button(key: impl Into<String>, action: A) -> El {
    click(key, action).focusable(false)
}

pub(super) fn sidebar_links() -> El {
    col().gap(4.).pt(8.)
}

pub(super) fn sidebar_frame(header: El, links: El) -> El {
    col()
        .w(NAV)
        .pl(8.)
        .pr(9.)
        .fill(rgb(SIDE))
        .child(
            el().absolute(NAV - 1., 0.)
                .w(1.)
                .h_full()
                .fill(rgb(0x1e1e1e)),
        )
        .child(header.h(TOP))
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
        let icon = self.icon(icon, c);
        let link = sidebar_button(key, action)
            .px(8.)
            .h(32.)
            .gap(8.)
            .child(if on {
                icon.key("current-section")
            } else {
                icon
            })
            .child(weight(name, 14., c, 400.).shrink());
        if on { link.fill(rgb(PANEL)) } else { link }
    }

    pub(super) fn sidebar(&self) -> El {
        let m = &self.m;
        let mut history = line()
            .pt(6.)
            .justify_end()
            .child(el().grow(1.).h_full().window_drag());
        for (i, disabled, a) in [
            (CaretLeftFill, m.back.is_empty(), A::Back),
            (CaretRightFill, m.forward.is_empty(), A::Forward),
        ] {
            history = history.child(
                sidebar_button(format!("history-{i:?}"), a)
                    .disabled(disabled)
                    .size(32., 32.)
                    .center()
                    .child(self.icon(i, if disabled { QUIET } else { INK })),
            );
        }
        let mut links = sidebar_links();
        for (i, name, on, a) in m.nav_items() {
            let a = if name == "Songs" {
                A::Open(self.history.songs.clone().unwrap_or_else(View::songs))
            } else {
                a
            };
            links = links.child(self.sidebar_link(name, i, name, on, a))
        }
        let head = line()
            .h(32.)
            .pl(8.)
            .gap(2.)
            .child(weight("Playlists", 12., QUIET, 500.).grow(1.))
            .child(
                sidebar_button("refresh", A::ReloadPlaylists)
                    .size(32., 32.)
                    .center()
                    .child(self.icon(ArrowsClockwise, INK)),
            )
            .child(
                sidebar_button("create", A::Create)
                    .size(32., 32.)
                    .center()
                    .child(self.icon(Plus, INK)),
            );
        let mut playlists = col()
            .key("playlists")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .gap(4.)
            .pt(4.);
        if m.entries.is_empty() && !m.loading {
            playlists = playlists.child(label("No playlists yet.", 13., DIM).padding(8.));
        }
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
        let footer = sidebar_button("server", A::Settings(Section::General))
            .label(if m.server.is_empty() {
                "Server settings".to_owned()
            } else {
                format!("Server settings for {}", m.server)
            })
            .px(8.)
            .gap(10.)
            .h(40.)
            .child(self.icon(HardDrives, NAV_INK))
            .child(weight(&m.server, 14., NAV_INK, 500.).grow(1.).shrink())
            .child(self.icon(GearSix, NAV_INK));
        let mut sidebar = sidebar_frame(history, links)
            .child(el().h(16.))
            .child(head)
            .child(playlists.scroll_bar_styled(bar_style()));
        if !m.progress.is_empty() {
            sidebar = sidebar.child(label(&m.progress, 12., DIM).px(8.))
        }
        if !m.pending_changes.is_empty() || !m.personal_pending.is_empty() {
            sidebar = sidebar.child(
                sidebar_button("pending", A::Settings(Section::ServerSync))
                    .label("Changes pending")
                    .child(label("Review pending changes", 13., ACCENT)),
            )
        }
        sidebar.child(col().py(8.).child(footer))
    }
}
