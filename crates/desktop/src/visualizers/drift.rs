use super::*;

const STANDING: usize = 5;

// Shader modes 0–5. The first six values of Pulse are the selected preset.
// Each mode keeps its own slider positions for the current session.
const MODES: [(&str, &str, [f32; 9]); 6] = [
    (
        "Pulse",
        "Each attack travels right and fades away.",
        [50., 1.8, 10., 42., 1.1, 72., 60., 320., 0.],
    ),
    (
        "Together",
        "Sound moves the full width at once.",
        [50., 1.8, 10., 42., 1.1, 72., 50., 360., 100.],
    ),
    (
        "Five waves",
        "Each band travels from left to right.",
        [100., 1.8, 24., 26., 2., 50., 55., 200., 0.],
    ),
    (
        "Mirror",
        "Waves spread out from the center.",
        [100., 1.6, 12., 28., 1.3, 60., 55., 240., 0.],
    ),
    (
        "Bands",
        "Bass on the left, treble on the right.",
        [120., 2.2, 0., 35., 2.5, 65., 55., 220., 0.],
    ),
    (
        "Standing",
        "Each band rises and falls in place.",
        [65., 60., 10., 32., 1.1, 72., 60., 220., 0.],
    ),
];
const BANDS: [(&str, &str, u32); 5] = [
    ("Bass", "Below 125 Hz", 0xb0f54d),
    ("Low mid", "125–400 Hz", 0x28ebae),
    ("Mid", "400–1500 Hz", 0x42caff),
    ("High mid", "1.5–5 kHz", 0xac90ff),
    ("Treble", "Above 5 kHz", 0xff79b2),
];
const GREEN: [u32; 5] = [0xa0f22e, 0x7de94a, 0x5de567, 0x3cde7a, 0x1fdb8a];
// Name, minimum, maximum, step, unit.
const CONTROLS: [(&str, f32, f32, f32, &str); 9] = [
    ("Response", 0., 200., 5., "%"),
    ("Travel time", 0.6, 2.3, 0.1, " s"),
    ("Separation", 0., 100., 1., "%"),
    ("Idle height", 0., 100., 1., "%"),
    ("Density", 1., 5., 0.1, "×"),
    ("Glow", 0., 100., 1., "%"),
    ("Smoothing", 10., 180., 5., " ms"),
    ("Decay", 60., 1200., 20., " ms"),
    ("Link bands", 0., 100., 5., "%"),
];

const STYLES: [(&str, [f32; 6]); 3] = [
    ("Strings", [90., 1., 0., 17., 580., 55.]),
    ("Liquid", [110., 1., 0., 16., 440., 60.]),
    ("Beats", [170., 1., 0., 16., 180., 65.]),
];
const MOTION_CONTROLS: [(&str, f32, f32, f32, &str); 6] = [
    CONTROLS[0],
    ("Speed", 0.4, 2., 0.1, "×"),
    CONTROLS[2],
    CONTROLS[3],
    CONTROLS[7],
    CONTROLS[5],
];

pub(super) struct Drift {
    pub(super) compare: bool,
    pub(super) tuning: [[f32; 6]; STYLES.len()],
    selected: usize,
    row_size: bool,
    mode: usize,
    pub(super) solo: Option<usize>,
    green: bool,
    settings: [[f32; 9]; MODES.len()],
    cycles: Live<f32>,
}

impl Default for Drift {
    fn default() -> Self {
        Self {
            compare: true,
            selected: 0,
            row_size: false,
            tuning: STYLES.map(|(_, values)| values),
            mode: 0,
            solo: None,
            green: false,
            settings: MODES.map(|(_, _, values)| values),
            cycles: Live::new(0.),
        }
    }
}

impl Drift {
    pub(super) fn title(&self) -> El {
        let switch = if self.compare { "Classic" } else { "Compare" };
        let mut title = line()
            .gap(6.)
            .child(weight("Drift lab", 22., INK, 600.))
            .child(
                button("drift-switch", switch, false)
                    .px(8.)
                    .child(weight(switch, 13., DIM, 500.))
                    .on_press(|s: &mut Music, tx: &mut Tx| {
                        tx.instant();
                        s.lab.drift.compare = !s.lab.drift.compare;
                        s.lab.reset();
                        s.revision += 1;
                        tx.scroll_to_instant("viewport", 0., 0.);
                    }),
            );
        if self.compare {
            title = title.child(
                button("drift-size", "Row size", self.row_size)
                    .px(8.)
                    .child(weight(
                        "Row size",
                        13.,
                        if self.row_size { INK } else { DIM },
                        500.,
                    ))
                    .on_press(|s: &mut Music, tx: &mut Tx| {
                        tx.instant();
                        s.lab.drift.row_size = !s.lab.drift.row_size;
                        s.revision += 1;
                    }),
            );
        }
        title
    }

    pub(super) fn response(&self) -> Response {
        let [.., smoothing, decay, link] = self.settings[self.mode];
        Response {
            accents: match self.mode {
                0 | 1 => 1.,
                STANDING => self.settings[self.mode][1] * 0.01,
                _ => 0.,
            },
            smoothing: smoothing * 0.001,
            decay: decay * 0.001,
            link: link * 0.01,
        }
    }

    pub(super) fn advance(&self, dt: f64) {
        if self.mode == STANDING {
            return;
        }
        // Integrate speed so changing travel time doesn't jump to a new phase.
        let [_, seconds, _, _, density, ..] = self.settings[self.mode];
        let speed = if self.mode == 1 { 1. } else { density };
        self.cycles
            .set((self.cycles.get() + dt as f32 * speed / seconds) % 10.);
    }

    fn control(&self, i: usize) -> (&'static str, f32, f32, f32, &'static str) {
        if self.compare {
            return MOTION_CONTROLS[i];
        }
        match (self.mode, i) {
            (STANDING, 1) => ("Accents", 0., 100., 5., "%"),
            (1, 1) => ("Cycle time", 0.6, 2.3, 0.1, " s"),
            _ => CONTROLS[i],
        }
    }

    fn value(&self, i: usize) -> f32 {
        if self.compare {
            self.tuning[self.selected][i]
        } else {
            self.settings[self.mode][i]
        }
    }

    fn set(&mut self, i: usize, value: f32) {
        let (_, min, max, step, _) = self.control(i);
        let value = ((value / step).round() * step).clamp(min, max);
        if self.compare {
            self.tuning[self.selected][i] = value;
        } else {
            self.settings[self.mode][i] = value;
        }
    }

    fn slider(&self, i: usize, compact: bool) -> El {
        let (name, min, max, step, unit) = self.control(i);
        let value = self.value(i);
        let progress = (value - min) / (max - min);
        let text = if step < 1. {
            format!("{value:.1}{unit}")
        } else {
            format!("{value:.0}{unit}")
        };
        let track = col()
            .key(format!("drift-slider-{i}"))
            .label(name)
            .help(match i {
                1 if !self.compare && self.mode == STANDING => {
                    "Blend sustained levels with the attacks of new notes"
                }
                6 => "Soften the rise of each new impulse",
                7 => "How long an impulse lingers after a hit",
                8 => "At 100% a hit in any band moves all five waves",
                _ => name,
            })
            .role("slider")
            .range_value(value as f64, min as f64, max as f64)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .justify_center()
            .h(if compact { 20. } else { 23. })
            .child(
                row().h(4.).radius(2.).fill(rgb(TRACK)).child(
                    el().h_full()
                        .radius(2.)
                        .w_frac(progress)
                        .fill(rgb(ACCENT))
                        .child(
                            el().pin(None, Some(-4.), Some(-6.), None)
                                .size(12., 12.)
                                .radius(6.)
                                .fill(rgb(INK)),
                        ),
                ),
            )
            .on_drag(move |s: &mut Music, d, tx| {
                if !d.cancelled() {
                    tx.instant();
                    s.lab.drift.set(i, min + (max - min) * d.x / d.w.max(1.));
                    s.revision += 1;
                }
            })
            .on_key(move |s: &mut Music, ev: &KeyEvent, tx: &mut Tx| {
                let v = s.lab.drift.value(i);
                let next = match ev.key {
                    Key::Left | Key::Down => v - step,
                    Key::Right | Key::Up => v + step,
                    Key::Home => min,
                    Key::End => max,
                    _ => return false,
                };
                tx.instant();
                s.lab.drift.set(i, next);
                s.revision += 1;
                true
            });
        col()
            .grow(1.)
            .flex_basis(0.)
            .min_w(0.)
            .child(
                line()
                    .child(weight(name, 13., INK, 500.).grow(1.))
                    .child(label(text, 12., DIM)),
            )
            .child(track)
    }
}

fn button(key: impl Into<String>, name: &str, active: bool) -> El {
    let node = line()
        .key(key.into())
        .label(name.to_owned())
        .role("button")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(30.)
        .radius(7.)
        .center();
    if active {
        node.fill(rgb(SELECT))
    } else {
        node.hover_fill(rgb(HOVER))
    }
}

impl Lab {
    fn comparison(&self, width: f32, height: f32, legend: El) -> El {
        let d = &self.drift;
        let small = width < 500.;
        let reserve = if small {
            508.
        } else if width < 625. {
            468.
        } else {
            426.
        };
        let h = if d.row_size {
            ROW
        } else {
            ((height - reserve) / 3.).clamp(ROW, 200.)
        };
        let mut rows = col().px(16.).gap(6.);
        for (i, (name, _)) in STYLES.iter().copied().enumerate() {
            let active = i == d.selected;
            let surface = el()
                .key(format!("motion-{i}"))
                .grow(1.)
                .min_w(0.)
                .h(h)
                .fill(rgb(PANEL))
                .shader(self.curves.shader(i, d.tuning[i][5], self.motion.get()));
            rows = rows.child(
                line()
                    .key(format!("drift-style-{i}"))
                    .label(name)
                    .role("button")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .fill(rgb(PANEL))
                    .radius(10.)
                    .border(
                        1.,
                        if active {
                            rgb(ACCENT).alpha(0.65)
                        } else {
                            rgb(BORDER)
                        },
                    )
                    .hover_border(rgb(ACCENT).alpha(if active { 1. } else { 0.4 }))
                    .py(1.)
                    .px(if small { 9. } else { 16. })
                    .child(
                        weight(name, 13., if active { INK } else { DIM }, 550.).w(if small {
                            58.
                        } else {
                            76.
                        }),
                    )
                    .child(surface)
                    .on_press(move |s: &mut Music, tx: &mut Tx| {
                        tx.instant();
                        s.lab.drift.selected = i;
                        s.revision += 1;
                    }),
            );
        }
        rows.child(legend)
    }

    fn classic(&self, width: f32, height: f32, legend: El) -> El {
        let d = &self.drift;
        let small = width < 500.;
        let compact = width < 625.;
        let reserved = if small {
            530.
        } else if compact {
            490.
        } else {
            512.
        };
        let mut tabs = col().gap(3.);
        let mut tab_row = line().gap(3.);
        for (i, (name, _, _)) in MODES.iter().enumerate() {
            if width < 410. && i == 3 {
                tabs = tabs.child(tab_row);
                tab_row = line().gap(3.);
            }
            let active = d.mode == i;
            let tab = button(format!("drift-mode-{i}"), name, active)
                .px(if compact { 5. } else { 14. })
                .child(weight(*name, 13., if active { INK } else { DIM }, 500.))
                .on_press(move |s: &mut Music, tx: &mut Tx| {
                    tx.instant();
                    s.lab.drift.mode = i;
                    s.revision += 1;
                });
            tab_row = tab_row.child(if small { tab.grow(1.) } else { tab });
        }
        tabs = tabs.child(tab_row);
        let [gain, seconds, spread, idle, density, glow, ..] = d.settings[d.mode];
        let shader = self
            .shader(d.mode, d.green)
            .uniform_vec4([gain / 100., seconds, spread / 100., idle / 100.])
            .uniform_f32(density)
            .uniform_f32(glow / 100.)
            .uniform_f32(d.solo.map_or(-1., |i| i as f32))
            .live_f32(&d.cycles);
        let preview = el()
            .key("drift-preview")
            .w_full()
            .h((height - reserved).clamp(84., 250.))
            .radius(10.)
            .fill(rgb(PANEL))
            .shader(shader);
        col()
            .gap(if compact { 5. } else { 8. })
            .child(tabs.px(16.))
            .child(label(MODES[d.mode].1, 12., DIM).px(18.))
            .child(
                col().px(16.).child(
                    col()
                        .padding(1.)
                        .gap(2.)
                        .pb(5.)
                        .fill(rgb(PANEL))
                        .radius(11.)
                        .border(1., rgb(BORDER))
                        .child(preview)
                        .child(legend),
                ),
            )
    }

    pub(super) fn drift_panel(&self, width: f32, height: f32) -> El {
        let d = &self.drift;
        let small = width < 500.;
        let compact = width < 625.;
        let mut legend = line().gap(3.).center();
        for (i, (name, range, color)) in BANDS.into_iter().enumerate() {
            let solo = d.solo == Some(i);
            let visible = solo || d.solo.is_none();
            let color = if d.compare || d.green {
                GREEN[i]
            } else {
                color
            };
            let dot = rgb(color).alpha(if visible { 1. } else { 0.25 });
            let tab = button(format!("drift-band-{i}"), name, solo)
                .help(format!("{range} · Click to isolate or restore"))
                .gap(if small { 3. } else { 6. })
                .px(if small { 1. } else { 10. })
                .child(el().size(7., 7.).radius(4.).fill(dot))
                .child(label(name, 12., if visible { INK } else { QUIET }))
                .on_press(move |s: &mut Music, tx: &mut Tx| {
                    tx.instant();
                    s.lab.drift.solo = (!solo).then_some(i);
                    if s.lab.drift.compare {
                        s.lab.curves.reset();
                    }
                    s.revision += 1;
                });
            legend = legend.child(if small { tab.grow(1.) } else { tab });
        }
        let heading = if d.compare {
            line().child(
                weight(format!("{} settings", STYLES[d.selected].0), 14., INK, 550.).grow(1.),
            )
        } else {
            let green = button("drift-green", "Drift green", d.green)
                .gap(6.)
                .px(8.)
                .child(el().size(8., 8.).radius(4.).fill(rgb(ACCENT)))
                .child(label("Drift green", 12., if d.green { INK } else { DIM }))
                .on_press(|s: &mut Music, tx: &mut Tx| {
                    tx.instant();
                    s.lab.drift.green = !s.lab.drift.green;
                    s.revision += 1;
                });
            line()
                .child(weight("Wave settings", 14., INK, 550.).grow(1.))
                .child(green)
        };
        let reset = button("drift-reset", "Reset", false)
            .px(9.)
            .child(weight("Reset", 13., DIM, 500.))
            .on_press(|s: &mut Music, tx: &mut Tx| {
                tx.instant();
                let d = &mut s.lab.drift;
                if d.compare {
                    d.tuning[d.selected] = STYLES[d.selected].1;
                } else {
                    d.settings[d.mode] = MODES[d.mode].2;
                    d.solo = None;
                    d.green = false;
                }
                s.revision += 1;
            });
        let mut settings = col()
            .gap(if compact { 4. } else { 10. })
            .px(17.)
            .pb(if compact { 6. } else { 12. })
            .pt(if compact { 4. } else { 6. })
            .fill(rgb(PANEL))
            .radius(10.)
            .border(1., rgb(BORDER))
            .child(heading.child(reset));
        let count = if d.compare {
            MOTION_CONTROLS.len()
        } else {
            CONTROLS.len()
        };
        let columns = if compact { 2 } else { 3 };
        for start in (0..count).step_by(columns) {
            let mut row = line().gap(if small { 23. } else { 36. });
            for i in start..(start + columns).min(count) {
                row = row.child(d.slider(i, compact));
            }
            settings = settings.child(row);
        }
        col()
            .min_h(0.)
            .grow(1.)
            .pt(3.)
            .gap(if compact { 5. } else { 8. })
            .child(if d.compare {
                self.comparison(width, height, legend)
            } else {
                self.classic(width, height, legend)
            })
            .child(
                col()
                    .key("viewport")
                    .grow(1.)
                    .min_h(0.)
                    .px(16.)
                    .pb(10.)
                    .scroll(ScrollSpec::default())
                    .child(settings)
                    .scroll_bar_styled(bar_style().hover_target()),
            )
    }
}
