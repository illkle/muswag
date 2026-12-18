use super::*;
impl Music {
    pub(super) fn sidebar(&self, cx: &Ctx) -> Div {
        let m = &self.m;
        let mut history = line()
            .h(px(TOP))
            .justify_end()
            .child(title_drag().flex_1().h_full());
        for (i, disabled, a) in [
            (CaretLeftFill, m.back.is_empty(), A::Back),
            (CaretRightFill, m.forward.is_empty(), A::Forward),
        ] {
            history = history.child(
                sidebar_button(cx, ("history", i as usize), a)
                    .mt(px(6.))
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(i, if disabled { QUIET } else { INK })),
            );
        }
        let mut links = stack().gap(px(4.)).pt(px(8.));
        for (i, name, on, a) in m.nav_items() {
            let a = if matches!(a, A::Open(View::Songs(_))) {
                A::Open(self.history.songs.clone().unwrap_or_else(View::songs))
            } else {
                a
            };
            let c = if on { INK } else { NAV_INK };
            links = links.child(
                sidebar_button(cx, name, a)
                    .px(px(8.))
                    .h(px(32.))
                    .gap(px(8.))
                    .when(on, |d| d.bg(rgb(PANEL)))
                    .child(self.icon(i, c))
                    .child(
                        label(name, 14., c)
                            .font_weight(FontWeight::MEDIUM)
                            .group_hover("sidebar-button", |v| v.text_color(rgb(INK))),
                    ),
            );
        }
        let head = line()
            .mt(px(16.))
            .h(px(32.))
            .pl(px(8.))
            .gap(px(2.))
            .child(
                label("Playlists", 12., QUIET)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1(),
            )
            .child(
                sidebar_button(cx, "refresh", A::ReloadPlaylists)
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(ArrowsClockwise, INK)),
            )
            .child(
                sidebar_button(cx, "create", A::Create)
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(Plus, INK)),
            );
        let mut playlists = stack()
            .id("playlists")
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|s, e, w, cx| s.open_sidebar_menu(None, e, w, cx)),
            )
            .flex_1()
            .overflow_y_scroll()
            .gap(px(4.))
            .pt(px(4.));
        for (j, playlist) in m.entries.iter().enumerate() {
            let (id, name) = (&playlist.id, &playlist.name);
            let on = matches!(&m.view,View::Playlist{id:k,..} if k==id);
            let c = if on { INK } else { NAV_INK };
            playlists = playlists.child(
                sidebar_button(
                    cx,
                    ("playlist", j),
                    A::Open(View::Playlist {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                )
                .px(px(8.))
                .h(px(32.))
                .gap(px(8.))
                .when(on, |d| d.bg(rgb(PANEL)))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener({
                        let id = id.clone();
                        let readonly = playlist.readonly;
                        move |s, e, w, cx| {
                            cx.stop_propagation();
                            if !readonly {
                                s.open_sidebar_menu(Some(id.clone()), e, w, cx);
                            }
                        }
                    }),
                )
                .when(!playlist.songs.is_empty(), |v| {
                    v.on_drag(
                        Drag {
                            source: Source::Playlist(id.clone()),
                            generation: m.generation,
                            label: name.clone(),
                        },
                        preview,
                    )
                })
                .when(!playlist.readonly, |row| {
                    row.drag_over::<Drag>(|v, d, _, _| {
                        if matches!(d.source, Source::Playlist(_)) {
                            v
                        } else {
                            v.bg(rgb(SELECT)).border_2().border_color(rgb(ACCENT))
                        }
                    })
                    .on_drop(cx.listener({
                        let id = id.clone();
                        move |s, d: &Drag, _, cx| {
                            s.drop_tracks(d, Some(id.clone()), cx);
                        }
                    }))
                })
                .child(self.icon(if on { PlaylistFill } else { Playlist }, c))
                .child(
                    label(name, 14., c)
                        .flex_1()
                        .font_weight(FontWeight::MEDIUM)
                        .group_hover("sidebar-button", |v| v.text_color(rgb(INK))),
                )
                .when(
                    m.pending_changes.iter().any(|change| change.id() == id),
                    |v| {
                        v.child(
                            div()
                                .id(("pending-edit", j))
                                .test_support()
                                .size(px(6.))
                                .rounded_full()
                                .bg(rgb(if m.playlist_issues.contains_key(id) {
                                    0xffaaaa
                                } else {
                                    DIM
                                }))
                                .role(gpui::Role::Image)
                                .aria_label("Changes pending")
                                .tooltip(|_, cx| {
                                    cx.new(|_| commands::Hint("Changes pending")).into()
                                }),
                        )
                    },
                ),
            );
        }
        if m.entries.is_empty() {
            playlists = playlists.child(label("No playlists yet.", 12., DIM).px_2().pt_1());
        }
        let footer = sidebar_button(cx, "server", A::Settings)
            .px(px(8.))
            .gap(px(10.))
            .h(px(40.))
            .my_2()
            .when(m.dialog == Some(Dialog::Settings), |d| d.bg(rgb(PANEL)))
            .child(if matches!(m.engine, Some(Err(_))) {
                self.icon(WarningCircle, 0xffaaaa)
            } else {
                self.icon(HardDrives, NAV_INK)
            })
            .child(
                label(&m.server, 14., NAV_INK)
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(self.icon(CaretUpDown, NAV_INK));
        stack()
            .w(px(NAV))
            .flex_shrink_0()
            .px(px(8.))
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(0x1e1e1e))
            .child(history)
            .child(links)
            .child(head)
            .child(playlists)
            .when(!m.progress.is_empty(), |d| {
                d.child(label(&m.progress, 12., DIM).px_2())
            })
            .when(
                !m.pending_changes.is_empty() && m.progress.is_empty(),
                |d| {
                    d.child(sidebar_button(cx, "pending", A::SyncSettings).child(label(
                        "Review playlist edits",
                        13.,
                        ACCENT,
                    )))
                },
            )
            .child(footer)
    }
}
