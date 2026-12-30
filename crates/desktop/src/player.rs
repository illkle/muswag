use super::*;

const WAIT_DELAY: f64 = 0.25;
const NO_TIME: &str = "–:––";

pub(super) struct Playhead {
    width: f32,
    played: rune::Live<f32>,
    fraction: rune::Live<f32>,
    elapsed: rune::LiveText,
}

impl Default for Playhead {
    fn default() -> Self {
        Self {
            width: 0.,
            played: rune::Live::new(0.),
            fraction: rune::Live::new(0.),
            elapsed: rune::LiveText::new(NO_TIME),
        }
    }
}

fn stamp(model: &Model<Pixels>, seconds: f64) -> String {
    if model.now.is_some() {
        time(seconds)
    } else {
        NO_TIME.into()
    }
}

impl Playhead {
    pub fn update(&self, model: &Model<Pixels>, bar: &SeekBar) {
        let seconds = bar.drag.map_or(model.playhead(), |f| f * model.duration);
        let fraction = (seconds / model.duration.max(1.)).clamp(0., 1.) as f32;
        self.elapsed.set_instant(stamp(model, seconds));
        self.fraction.set(fraction);
        self.played.set(self.width * fraction);
    }

    fn resize(&mut self, width: f32) {
        self.width = width;
        self.played.set(width * self.fraction.get());
    }
}

// Reset together on a track change. The live bindings above belong to the window.
#[derive(Default)]
pub(super) struct SeekBar {
    drag: Option<f64>,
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

    fn slider(&self, volume: bool, reduced: bool) -> El {
        let m = &self.m;
        let level = if m.muted { 0. } else { m.volume };
        let mut rail = row().h(4.).radius(2.).fill(rgb(TRACK));
        if !volume {
            rail = rail.child(self.seek_track());
        }
        let waiting = !volume && self.seek_bar.waiting && self.seek_bar.drag.is_none();
        let colors = if volume || waiting {
            palette::NEUTRAL
        } else {
            self.playing_palette()
        };
        let progress_fill = el().h_full().radius(2.);
        let progress_fill = if volume {
            progress_fill.w_frac(level)
        } else {
            progress_fill.live_width(&self.playhead.played)
        };
        let progress_fill = if waiting {
            // Leave contrast for the sweep over the already played portion too.
            progress_fill.fill(rgb(INK).mix(rgb(DIM), 0.38))
        } else if colors != palette::NEUTRAL {
            // Echo the cover on the playhead. Keep it brighter than the
            // buffer in dark mode, and darker than the buffer in light mode.
            let light = theme::light();
            let [edge, face] = colors.button_colors(light);
            let accent = |c: Color| c.mix(rgb(INK), if light { 0.18 } else { 0.36 });
            progress_fill.linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [(0., accent(edge)), (1., accent(face))],
            )
        } else {
            progress_fill.fill(rgb(INK))
        };
        rail = rail.child(
            progress_fill.child(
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
            .h(16.)
            .justify_center()
            .cursor(Cursor::Pointer)
            .child(rail)
            .on_drag(move |s: &mut Self, d, tx| {
                let f = (d.x / d.w.max(1.)).clamp(0., 1.);
                if volume {
                    s.m.act(A::Volume {
                        fraction: if d.cancelled() { s.m.volume } else { f },
                        save: d.cancelled() || d.phase == Phase::Up,
                    });
                } else if d.cancelled() {
                    s.seek_bar.drag = None;
                } else if d.phase == Phase::Up {
                    if s.seek_bar.drag.take().is_some() {
                        s.m.act(A::Seek(f64::from(f)));
                    }
                } else if d.phase == Phase::Down || s.seek_bar.drag.is_some() {
                    s.seek_bar.drag = Some(f64::from(f));
                }
                tx.instant();
            });
        if volume {
            d.w(112.).range_value(level as f64, 0., 1.)
        } else {
            d.grow(1.)
                .disabled(m.duration <= 0.)
                .live_range_value(&self.playhead.fraction)
                .on_layout_tx(|s: &mut Self, [_, _, width, _], tx| {
                    s.playhead.resize(width);
                    tx.live_only();
                })
        }
    }

    pub(super) fn volume_menu(&self) -> El {
        surface(line())
            .key("volume-menu")
            .anchored("mute", rune::Side::Top, rune::Align::End, 10.)
            .padding(8.)
            .gap(8.)
            .pr(16.)
            .modal_tx(true, |s: &mut Self, tx| s.act(A::Cancel, tx))
            .child(
                click("popup-mute", A::Mute)
                    .size(30., 30.)
                    .center()
                    .child(self.icon_at(self.m.volume_icon(), NAV_INK, 18.)),
            )
            .child(self.slider(true, false))
    }

    fn current_track(&self, width: f32, size: f32) -> El {
        let gap = if size < 40. { 6. } else { 12. };
        let mut current = line().w(width).gap(gap).min_w(0.);
        let Some(it) = &self.m.now else {
            return current
                .child(record(size))
                .child(label("Nothing playing", 14., DIM).shrink());
        };
        let title_size = if width < 150. {
            13.
        } else if size < 48. {
            14.
        } else {
            15.
        };
        let show_heart = width >= 188.;
        let show_menu = width >= 254.;
        let mut details_width = width - size - gap;
        if show_heart {
            details_width -= library::HEART_SIZE + gap;
        }
        if show_menu {
            details_width -= 32. + gap;
        }
        let details = col()
            .min_w(0.)
            .shrink()
            .gap(1.)
            .child(weight(&it.title, title_size, INK, 570.).help(&it.title))
            .child(credits::player_credits(it, details_width));
        current = current
            .key("now-playing")
            .label(format!("{} by {}", it.title, it.artist))
            .child(self.draggable(
                self.art(it, size).key("now-cover"),
                Source::Track(it.id.clone()),
            ))
            .child(self.draggable(details, Source::Track(it.id.clone())));
        if show_heart {
            current = current.child(self.heart("now-star", Media::Song, it));
        }
        if show_menu {
            current = current
                .hover_group()
                .child(self.more_button("more-now".into(), Source::Track(it.id.clone())));
        }
        current
    }

    fn controls(&self, size: f32, gap: f32) -> El {
        let m = &self.m;
        let mut controls = line().gap(gap).center();
        for (j, (icon, c, a)) in m.transport().into_iter().enumerate() {
            let disabled = match j {
                0 => m.now.is_none() && m.source_name.is_empty() && !m.shuffle,
                1 => m.now.is_none(),
                2 => m.now.is_none() && m.upcoming.is_empty(),
                _ => m.upcoming.is_empty(),
            };
            let n = if j == 2 { size + 6. } else { size };
            let icon_size = if size < 30. {
                15.
            } else if j == 2 {
                20.
            } else {
                18.
            };
            let button = click(format!("control-{j}"), a)
                .size(n, n)
                .disabled(disabled)
                .opacity(if disabled { 0.45 } else { 1. })
                .center()
                .child(self.icon_at(icon, c, icon_size));
            controls = controls.child(match j {
                0 if m.shuffle => button.fill(rgb(SELECT)).a11y_selected(true).child(
                    el().absolute(size / 2. - 1.5, size - 5.)
                        .size(3., 3.)
                        .radius(1.5)
                        .fill(rgb(INK)),
                ),
                2 => primary(button).radius(n / 2.),
                _ => button,
            });
        }
        let open = m.prefs.queue_open;
        let toggle = click("toggle", A::ShowQueue)
            .size(size, size)
            .center()
            .a11y_selected(open)
            .child(self.icon_at(
                if open { QueueFill } else { Queue },
                if open { INK } else { NAV_INK },
                if size < 30. { 16. } else { 19. },
            ));
        controls.child(if open {
            toggle.fill(rgb(SELECT))
        } else {
            toggle
        })
    }

    fn timeline(&self, reduced: bool) -> El {
        let m = &self.m;
        let time_width = if m.duration >= 36_000. {
            TIME_WIDTH
        } else if m.duration >= 3600. {
            54.
        } else {
            34.
        };
        self.playhead.update(m, &self.seek_bar);
        line()
            .gap(8.)
            .child(
                line().w(time_width).justify_end().child(
                    figure(NO_TIME, DIM)
                        .key("elapsed")
                        .live_text_reflow(&self.playhead.elapsed),
                ),
            )
            .child(self.slider(false, reduced))
            .child(figure(stamp(m, m.duration), DIM).w(time_width))
    }

    pub(super) fn player(&self, l: Layout, h: f32, reduced: bool) -> El {
        let width = l.main - 2. * l.player_inset;
        let tight = width < 440.;
        let stacked = width < 700.;
        let inset = if tight { 9. } else { 14. };
        let inside = width - 2. * inset;
        let (size, gap) = if tight { (26., 1.) } else { (32., 7.) };
        let mut panel = col()
            .key("player")
            // Catch hover and clicks in the gaps while keeping the library scrollable.
            .on_press(|_: &mut Self| {})
            .role("group")
            .wheel_passes_below()
            .absolute(l.player_inset, h - PLAYER + 4.)
            .size(width, 80.)
            .radius(17.)
            .fill(rgb(PANEL))
            .border(1., rgb(TRACK))
            .shadow(
                4.,
                22.,
                Color::BLACK.alpha(if theme::light() { 0.12 } else { 0.38 }),
            )
            .px(inset)
            .justify_center()
            .gap(6.);
        if let Some(it) = &self.m.now {
            panel = panel.child(self.artwork_glow(it, [240., 98.], [0., 0.42]).radius(17.));
        }
        let controls = self.controls(size, gap);
        let slider = width >= 552. && self.m.dialog != Some(Dialog::VolumeMenu);
        let mut volume = line().gap(5.).justify_end().child(
            click("mute", if slider { A::Mute } else { A::VolumeMenu })
                .size(size, size)
                .center()
                .child(self.icon_at(self.m.volume_icon(), NAV_INK, 18.)),
        );
        if slider {
            volume = volume.child(self.slider(true, reduced));
        }

        if stacked {
            // Reserve controls first, then give every remaining point to the title.
            let controls_width = 5. * size + 6. + 4. * gap;
            let right = size + if slider { 117. } else { 0. };
            let current = self.current_track(
                inside - controls_width - right - 12.,
                if tight { 34. } else { 42. },
            );
            panel
                .child(line().gap(6.).child(current).child(controls).child(volume))
                .child(self.timeline(reduced))
        } else {
            // Round the insets before sizing the rail so its two ends and
            // the animated buffering mask share the same pixel boundaries.
            let side = ((inside - (inside * 0.43).min(452.)) / 2.).round();
            let rail = inside - 2. * side;
            panel.child(
                line()
                    .key("player-wide")
                    .child(self.current_track(side, if side < 224. { 44. } else { 52. }))
                    .child(
                        col()
                            .w(rail)
                            .gap(6.)
                            .child(controls)
                            .child(self.timeline(reduced)),
                    )
                    .child(volume.w(side)),
            )
        }
    }
}
