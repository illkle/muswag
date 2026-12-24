use super::*;
impl Music {
    fn elapsed(&self) -> f64 {
        self.seeking
            .filter(|(key, _)| self.m.now.as_ref().is_some_and(|it| it.key == *key))
            .map_or(self.m.playhead(), |(_, fraction)| {
                fraction * self.m.duration
            })
    }
    fn slider(&self, volume: bool) -> El {
        let m = &self.m;
        let progress = if volume {
            if m.muted { 0. } else { m.volume }
        } else {
            (self.elapsed() / m.duration.max(1.)).clamp(0., 1.) as f32
        };
        let d = col()
            .key(if volume { "volume" } else { "seek" })
            .label(if volume {
                "Volume"
            } else {
                "Playback position"
            })
            .role("slider")
            .hover_group_pointer()
            .range_value(progress as f64, 0., 1.)
            .h(16.)
            .justify_center()
            .cursor(Cursor::Pointer)
            .child(
                row().h(4.).radius(2.).fill(rgb(TRACK)).child(
                    el().h_full()
                        .radius(2.)
                        .w_frac(progress)
                        .fill(rgb(INK))
                        .child(
                            el().key(if volume { "volume-thumb" } else { "seek-thumb" })
                                .pin(None, Some(-4.), Some(-6.), None)
                                .size(12., 12.)
                                .radius(6.)
                                .fill(rgb(INK))
                                .group_opacity(0., 1.),
                        ),
                ),
            )
            .on_drag(move |s: &mut Self, d, tx| {
                let f = (d.x / d.w.max(1.)).clamp(0., 1.) as f64;
                if d.cancelled() {
                    s.seeking = None;
                } else if volume {
                    s.m.act(A::Volume(f));
                } else if let Some(it) = &s.m.now {
                    if d.phase == Phase::Down {
                        s.seeking = Some((it.key, f));
                    } else if matches!(d.phase, Phase::Up) {
                        if s.seeking.take().is_some_and(|(key, _)| key == it.key) {
                            s.m.act(A::Seek(f));
                        }
                    } else if let Some((_, value)) = &mut s.seeking {
                        *value = f;
                    }
                }
                tx.instant();
            });
        if volume {
            d.w(112.)
        } else {
            d.grow(1.).disabled(m.duration <= 0.)
        }
    }
    pub(super) fn player(&self, l: Layout, h: f32) -> El {
        let m = &self.m;
        let time_width = if m.duration >= 3600. { 58. } else { 36. };
        let width = l.main - 2. * l.player_inset;
        let compact = width < 420.;
        let button_size = if compact { 26. } else { 32. };
        let gap = if compact { 2. } else { 4. };
        let controls_width = 5. * button_size + 4. * gap + 8.;
        let side = (width - 18. - controls_width) / 2.;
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
                                    DIM,
                                )
                            } else {
                                credits(it, 12.)
                            }),
                        Source::Track(it.id.clone()),
                    ),
                );
            if side >= 152. {
                current = current.child(self.heart("now-star", Media::Song, it));
            }
        } else {
            current = current
                .child(self.icon(MusicNotes, DIM))
                .child(label("Nothing playing", 14., DIM).shrink())
        }
        let mut controls = line().gap(gap);
        for (j, (icon, c, a)) in m.transport().into_iter().enumerate() {
            let disabled = match j {
                0 => m.now.is_none() && m.source_name.is_empty() && !m.shuffle,
                1 => m.now.is_none(),
                2 => m.now.is_none() && m.upcoming.is_empty(),
                _ => m.upcoming.is_empty(),
            };
            let button = click(format!("control-{j}"), a)
                .size(button_size, button_size)
                .disabled(disabled)
                .opacity(if disabled { 0.5 } else { 1. })
                .center()
                .child(self.icon(icon, c));
            controls = controls.child(if j == 2 {
                primary(button).radius(16.).mx(4.)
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
            // Catch hover and clicks in the gaps while keeping the library scrollable.
            .on_press(|_: &mut Self| {})
            .role("group")
            .wheel_passes_below()
            .absolute(l.player_inset, h - 83.)
            .size(width, 78.)
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER))
            .padding(9.)
            .gap(4.)
            .child(
                line()
                    .h(40.)
                    .child(current)
                    .child(controls.child(el().w(button_size)))
                    .child(volume),
            )
            .child(
                line()
                    .gap(8.)
                    .child(
                        label(
                            if m.now.is_some() {
                                time(self.elapsed())
                            } else {
                                "–:––".into()
                            },
                            12.,
                            DIM,
                        )
                        .key("elapsed")
                        .w(time_width),
                    )
                    .child(self.slider(false))
                    .child(right(
                        if m.now.is_some() {
                            time(m.duration)
                        } else {
                            "–:––".to_string()
                        },
                        time_width,
                    )),
            )
    }
}
