use super::*;
impl Music {
    pub(super) fn player(&self, cx: &Ctx, l: Layout) -> Div {
        let m = &self.m;
        let time_width = if m.duration >= 3600. { 58. } else { 36. };
        let mut current = line().flex_1().min_w_0().gap(px(10.));
        if let Some(it) = &m.now {
            let target = View::Album {
                id: it.album_id.clone(),
                name: it.album.clone(),
            };
            let album_link = |key: &'static str, content: Div| {
                let view = target.clone();
                content.id(key).when(!it.album_id.is_empty(), |d| {
                    d.cursor_pointer()
                        .hover(|v| v.underline())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.m.act(A::Open(view.clone()));
                            cx.notify()
                        }))
                })
            };
            let now = current
                .id("now-playing")
                .test_support()
                .aria_label(format!("{} by {}", it.title, it.artist))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener({
                        let id = it.id.clone();
                        move |s, e, w, cx| s.open_menu(Target::Track(id.clone()), e, w, cx)
                    }),
                )
                .on_drag(
                    Drag {
                        source: Source::Track(it.id.clone()),
                        generation: m.generation,
                        label: it.title.clone(),
                    },
                    preview,
                )
                .child(album_link("playing-cover", self.art(it, 40.)))
                .child(
                    stack()
                        .flex_1()
                        .child(album_link("playing-title", label(&it.title, 14., INK)))
                        .child(if m.recovering || m.buffering {
                            label(
                                if m.recovering {
                                    "Reconnecting…"
                                } else {
                                    "Buffering…"
                                },
                                12.,
                                ACCENT,
                            )
                        } else {
                            self.credits(it, "now-credits", 12., cx)
                        }),
                );
            current = line().min_w_0().flex_1().child(now)
        } else {
            current = current
                .child(
                    line()
                        .size(px(40.))
                        .justify_center()
                        .rounded(px(4.))
                        .bg(rgb(SELECT))
                        .child(self.icon(MusicNotes, DIM)),
                )
                .child(label("Nothing playing", 14., DIM))
        }
        let mut controls = line().pr(px(40.)).gap(px(8.)).flex_shrink_0();
        for (j, (icon, c, a)) in m.transport().into_iter().enumerate() {
            controls = controls.child(
                control(cx, ("control", j), a)
                    .size(px(32.))
                    .justify_center()
                    .when(j == 2, |d| {
                        d.bg(rgb(PRIMARY)).rounded_full().hover(|v| v.opacity(0.88))
                    })
                    .when(j != 2, |d| d.hover(|v| v.bg(rgb(TRACK))))
                    .when(m.now.is_none() && j != 0, |d| d.opacity(0.55))
                    .child(self.icon(icon, c)),
            )
        }
        let mut volume = line().flex_1().min_w_0().gap(px(5.)).justify_end().child(
            click(cx, "mute", A::Mute)
                .size(px(30.))
                .justify_center()
                .child(self.icon(m.volume_icon(), INK)),
        );
        if l.main >= 580. {
            volume = volume.child(self.slider(cx, true))
        }
        volume = volume.child(
            click(cx, "toggle", A::ShowQueue)
                .size(px(30.))
                .justify_center()
                .when(m.prefs.queue_open, |d| d.bg(rgb(SELECT)))
                .when(!m.prefs.queue_open, |d| {
                    d.drag_over::<Drag>(|v, _, _, _| {
                        v.bg(rgb(SELECT)).border_2().border_color(rgb(ACCENT))
                    })
                    .on_drop(cx.listener(|s, drag: &Drag, _, cx| s.drop_tracks(drag, None, cx)))
                })
                .child(self.icon(if m.prefs.queue_open { QueueFill } else { Queue }, INK)),
        );
        let elapsed = if m.now.is_some() {
            time(self.ui.preview[0].map_or(m.pos, |p| p as f64 * m.duration))
        } else {
            "–:––".into()
        };
        stack()
            .absolute()
            .left(px(l.player_inset))
            .right(px(l.player_inset))
            .bottom(px(6.))
            .h(px(PLAYER - 6.))
            .rounded(px(11.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .p(px(8.))
            .gap(px(4.))
            .occlude()
            .child(
                line()
                    .h(px(40.))
                    .child(current)
                    .child(controls)
                    .child(volume),
            )
            .child(
                line()
                    .gap(px(8.))
                    .child(
                        label(&elapsed, 12., DIM)
                            .id("elapsed")
                            .test_support()
                            .role(gpui::Role::Timer)
                            .aria_label("Elapsed time")
                            .aria_value(elapsed)
                            .w(px(time_width)),
                    )
                    .child(self.slider(cx, false))
                    .child(
                        label(
                            if m.now.is_some() {
                                time(m.duration)
                            } else {
                                "–:––".into()
                            },
                            12.,
                            DIM,
                        )
                        .w(px(time_width))
                        .text_right(),
                    ),
            )
    }
}
