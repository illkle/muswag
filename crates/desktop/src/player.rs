use super::*;
impl Music {
    fn slider(&self, volume: bool) -> El {
        let m = &self.m;
        let progress = if volume {
            if m.muted { 0. } else { m.volume }
        } else {
            (m.pos / m.duration.max(1.)).clamp(0., 1.) as f32
        };
        let d = col()
            .key(if volume { "volume" } else { "seek" })
            .label(if volume {
                "Volume"
            } else {
                "Playback position"
            })
            .role("slider")
            .range_value(progress as f64, 0., 1.)
            .h(16.)
            .justify_center()
            .cursor(Cursor::Pointer)
            .child(
                row()
                    .h(4.)
                    .radius(2.)
                    .fill(rgb(TRACK))
                    .child(el().h_full().radius(2.).w_frac(progress).fill(rgb(INK))),
            )
            .on_drag(move |s: &mut Self, d, tx| {
                if !d.cancelled() && (volume || matches!(d.phase, Phase::Up)) {
                    let f = (d.x / d.w.max(1.)) as f64;
                    s.act(if volume { A::Volume(f) } else { A::Seek(f) }, tx)
                }
            });
        if volume { d.w(112.) } else { d.grow(1.) }
    }
    pub(super) fn player(&self, l: Layout, h: f32) -> El {
        let m = &self.m;
        let time_width = if m.duration >= 3600. { 58. } else { 36. };
        let width = l.main - 2. * l.player_inset;
        let side = (width - 18. - 152.) / 2.;
        let mut current = line().w(side).gap(10.).min_w(0.);
        if let Some(it) = &m.now {
            current = current
                .key("now-playing")
                .label(format!("{} by {}", it.title, it.artist))
                .child(self.draggable(self.art(it, 40.), Source::Track(it.id.clone())))
                .child(
                    self.draggable(
                        col()
                            .grow(1.)
                            .shrink()
                            .min_w(0.)
                            .child(label(&it.title, 14., INK))
                            .child(if m.buffering || m.recovering {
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
                                credits(it, 12.)
                            }),
                        Source::Track(it.id.clone()),
                    ),
                )
        } else {
            current = current
                .child(self.icon(MusicNotes, DIM))
                .child(label("Nothing playing", 14., DIM).shrink())
        }
        let mut controls = line().gap(8.);
        for (j, (icon, c, a)) in m.transport().into_iter().enumerate() {
            let button = click(format!("control-{j}"), a)
                .size(32., 32.)
                .center()
                .child(self.icon(icon, c));
            controls = controls.child(if j == 2 {
                button.fill(rgb(PRIMARY)).radius(16.)
            } else {
                button
            })
        }
        let mut volume = line().w(side).gap(5.).justify_end().child(
            click("mute", A::Mute)
                .size(30., 30.)
                .center()
                .child(self.icon(m.volume_icon(), INK)),
        );
        if width >= 552. {
            volume = volume.child(self.slider(true))
        }
        let toggle = click("toggle", A::ShowQueue)
            .size(30., 30.)
            .center()
            .child(self.icon(if m.prefs.queue_open { QueueFill } else { Queue }, INK));
        volume = volume.child(if m.prefs.queue_open {
            toggle.fill(rgb(SELECT))
        } else {
            toggle
        });
        col()
            .key("player")
            .absolute(l.player_inset, h - 83.)
            .size(width, 78.)
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER))
            .padding(9.)
            .gap(4.)
            .child(line().h(40.).child(current).child(controls).child(volume))
            .child(
                line()
                    .gap(8.)
                    .child(label(time(m.pos), 12., DIM).key("elapsed").w(time_width))
                    .child(self.slider(false))
                    .child(right(time(m.duration), time_width)),
            )
    }
}
