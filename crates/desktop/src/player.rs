use super::*;

const WAIT_DELAY: f64 = 0.25;

#[derive(Default)]
pub(super) struct SeekBar {
    waiting_at: Option<f64>,
    pub waiting: bool,
    ranges: Vec<(f32, f32)>,
    refresh_at: Option<f64>,
}

impl SeekBar {
    pub fn update(&mut self, model: &Model<Pixels>, transport: bool, tx: &mut Tx) {
        if model.now.is_none() || !(model.buffering || model.recovering) {
            self.waiting = false;
            self.waiting_at = None;
        } else if self.waiting_at.is_none() {
            let at = tx.clock() + WAIT_DELAY;
            self.waiting_at = Some(at);
            tx.wake_at(at);
        }
        if transport {
            self.refresh(model, tx);
        }
    }

    // Only poll the tiny progress snapshot while the file is growing.
    // Playback ticks stop during a stall or pause, downloads do not.
    fn refresh(&mut self, model: &Model<Pixels>, tx: &mut Tx) -> bool {
        self.refresh_at = None;
        let ranges = model.download.as_ref().map_or_else(Vec::new, |download| {
            if !download.finished() {
                let at = tx.clock() + 0.1;
                self.refresh_at = Some(at);
                tx.wake_at(at);
            }
            download.ranges()
        });
        if self.ranges == ranges {
            return false;
        }
        self.ranges = ranges;
        true
    }
}

impl Music {
    pub(super) fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if tx.window_visible() && self.visible {
            if !self.seek_bar.waiting && self.seek_bar.waiting_at.is_some_and(|at| now >= at) {
                self.seek_bar.waiting = true;
                self.indicator.start_buffering(now);
                changed = true;
            }
            if self.seek_bar.refresh_at.is_some_and(|at| now >= at) {
                changed |= self.seek_bar.refresh(&self.m, tx);
            }
        }
        self.poll_indicator(now, tx) || changed
    }

    fn seek_track(&self) -> El {
        let mut track = row().absolute(0., 0.).w_full().h_full();
        let fallback;
        let ranges = if self.seek_bar.ranges.is_empty() {
            fallback = self.m.buffered_ranges();
            &fallback
        } else {
            &self.seek_bar.ranges
        };
        let mut last = 0.;
        for (i, &(start, end)) in ranges.iter().enumerate() {
            if start > last {
                track = track.child(el().w_frac(start - last));
            }
            track = track.child(
                el().key(format!("downloaded-{i}"))
                    .w_frac(end - start)
                    .h_full()
                    .radius(2.)
                    .fill(rgb(DIM))
                    .opacity(0.65),
            );
            last = end;
        }
        track
    }

    fn wait_sweep(&self, reduced: bool) -> El {
        let reconnecting = self.m.recovering;
        let ink = rgb(if reconnecting { theme::DANGER } else { INK });
        let mut sweep = el()
            .key("seek-sweep")
            .w_frac(1. / 3.)
            .h_full()
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0., ink.alpha(0.)),
                    (0.25, ink.alpha(0.12)),
                    (0.52, ink.alpha(0.7)),
                    (0.64, ink.alpha(0.95)),
                    (0.78, ink.alpha(0.55)),
                    (1., ink.alpha(0.)),
                ],
            );
        if !reduced {
            // Slide offsets are in the sweep's own widths. Both ends of the
            // loop are outside the rail so the highlight never jumps back.
            sweep = sweep.looping(
                rune::LoopSpec::slide(1.5, [-2., 0.], [2., 0.]).easing(rune::Easing::LINEAR),
            );
        }
        row()
            .key("seek-wait")
            .label(if reconnecting {
                "Reconnecting"
            } else {
                "Loading audio"
            })
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .clip_rounded(2.)
            .center()
            .child(sweep)
    }

    fn elapsed(&self) -> f64 {
        self.seeking
            .filter(|(key, _)| self.m.now.as_ref().is_some_and(|it| it.key == *key))
            .map_or(self.m.playhead(), |(_, fraction)| {
                fraction * self.m.duration
            })
    }
    fn slider(&self, volume: bool, reduced: bool) -> El {
        let m = &self.m;
        let progress = if volume {
            if m.muted { 0. } else { m.volume }
        } else {
            (self.elapsed() / m.duration.max(1.)).clamp(0., 1.) as f32
        };
        let mut rail = row().h(4.).radius(2.).fill(rgb(TRACK));
        if !volume {
            rail = rail.child(self.seek_track());
        }
        let waiting = !volume && self.seek_bar.waiting && self.seeking.is_none();
        // Leave contrast for the sweep over the already played portion too.
        let played = if waiting {
            rgb(INK).mix(rgb(DIM), 0.38)
        } else {
            rgb(INK)
        };
        rail = rail.child(
            el().h_full()
                .radius(2.)
                .w_frac(progress)
                .fill(played)
                .child(
                    el().key(if volume { "volume-thumb" } else { "seek-thumb" })
                        .pin(None, Some(-4.), Some(-6.), None)
                        .size(12., 12.)
                        .radius(6.)
                        .fill(rgb(INK))
                        .group_opacity(0., 1.),
                ),
        );
        if waiting {
            rail = rail.child(self.wait_sweep(reduced));
        }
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
            .child(rail)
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
    pub(super) fn player(&self, l: Layout, h: f32, reduced: bool) -> El {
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
                            .child(credits(it, 12.)),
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
            volume = volume.child(self.slider(true, reduced))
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
                    .child(self.slider(false, reduced))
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
