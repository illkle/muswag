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
const BANDS: [(&str, &str); 5] = [
    ("Bass", "Below 125 Hz"),
    ("Low mid", "125–400 Hz"),
    ("Mid", "400–1500 Hz"),
    ("High mid", "1.5–5 kHz"),
    ("Treble", "Above 5 kHz"),
];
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

// Shader modes 6–8 share the motion controls. Only blur, glow and
// brightness vary between finishes, keeping the three previews in sync.
const STYLES: [(&str, [f32; 3]); 3] = [
    ("Silk", [24., 65., 85.]),
    ("Mist", [75., 80., 85.]),
    ("Tide", [38., 55., 90.]),
];
const MIX: [f32; 6] = [25., 100., 1., 18., 10., 440.];
const MOTION_CONTROLS: [(&str, f32, f32, f32, &str); 9] = [
    ("Beat mix", 0., 100., 1., "%"),
    CONTROLS[0],
    ("Speed", 0.4, 2., 0.1, "×"),
    CONTROLS[3],
    CONTROLS[2],
    CONTROLS[7],
    ("Blur", 0., 100., 1., "%"),
    CONTROLS[5],
    ("Brightness", 0., 150., 1., "%"),
];

const GLOW: usize = STYLES.len();
const GLOW_DEFAULTS: [f32; 7] = [100., 130., 420., 90., 100., 1., 1.];
const GLOW_CONTROLS: [(&str, f32, f32, f32, &str); 7] = [
    CONTROLS[0],
    ("Smoothing", 40., 400., 10., " ms"),
    CONTROLS[7],
    MOTION_CONTROLS[8],
    ("Spread", 50., 160., 5., "%"),
    ("Drift speed", 0., 2., 0.1, "×"),
    ("Dot speed", 0.3, 2., 0.1, "×"),
];

pub(super) struct Drift {
    pub(super) compare: bool,
    pub(super) tuning: [f32; 6],
    finish: [[f32; 3]; STYLES.len()],
    pub(super) glow: [f32; 7],
    pub(super) library: bool,
    pub(super) selected: usize,
    row_size: bool,
    mode: usize,
    pub(super) solo: Option<usize>,
    settings: [[f32; 9]; MODES.len()],
    cycles: Live<f32>,
}

impl Default for Drift {
    fn default() -> Self {
        Self {
            compare: true,
            selected: GLOW,
            glow: GLOW_DEFAULTS,
            row_size: true,
            library: false,
            tuning: MIX,
            finish: STYLES.map(|(_, values)| values),
            mode: 0,
            solo: None,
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
            let size = if self.row_size { "Enlarge" } else { "Row size" };
            title = title.child(
                button("drift-size", size, false)
                    .px(8.)
                    .child(weight(size, 13., DIM, 500.))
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
            return if self.selected == GLOW {
                GLOW_CONTROLS[i]
            } else {
                MOTION_CONTROLS[i]
            };
        }
        match (self.mode, i) {
            (STANDING, 1) => ("Accents", 0., 100., 5., "%"),
            (1, 1) => ("Cycle time", 0.6, 2.3, 0.1, " s"),
            _ => CONTROLS[i],
        }
    }

    fn value(&self, i: usize) -> f32 {
        if !self.compare {
            self.settings[self.mode][i]
        } else if self.selected == GLOW {
            self.glow[i]
        } else if i < MIX.len() {
            self.tuning[i]
        } else {
            self.finish[self.selected][i - MIX.len()]
        }
    }

    fn set(&mut self, i: usize, value: f32) {
        let (_, min, max, step, _) = self.control(i);
        let value = ((value / step).round() * step).clamp(min, max);
        if !self.compare {
            self.settings[self.mode][i] = value;
        } else if self.selected == GLOW {
            self.glow[i] = value;
        } else if i < MIX.len() {
            self.tuning[i] = value;
        } else {
            self.finish[self.selected][i - MIX.len()] = value;
        }
    }

    fn slider(&self, i: usize, compact: bool, accent: u32) -> El {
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
                _ if self.compare && self.selected == GLOW => name,
                0 if self.compare => "0% is pure Liquid, 100% is pure Beats",
                5 if self.compare => "How long the swells last. Ripples fade sooner",
                _ if self.compare => name,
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
                        .fill(Color::srgb(accent))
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
    pub(crate) fn waves_in_library(&self) -> bool {
        self.drift.library && self.drift.selected != GLOW
    }

    pub(crate) fn row_shader(
        &self,
        mask: Option<&RowMask>,
        colors: palette::Palette,
    ) -> ElementShader {
        if let Some(mask) = mask {
            self.finish_shader(self.drift.selected, Some(mask), colors)
        } else {
            self.cover_shader(true, colors)
        }
    }

    fn cover_shader(&self, row: bool, colors: palette::Palette) -> ElementShader {
        let [a, b, c] = colors.accents.map(|v| v as f32);
        let [response, _, _, brightness, spread, drift, spin] = self.drift.glow;
        let light = if theme::color(BG) == BG { 0. } else { 1. };
        ElementShader::new(&*SHADER)
            .uniform_vec4([response * 0.01, brightness * 0.01, b, c])
            .uniform_vec4([if row { 1. } else { 0. }, light, 9., a])
            .live_vec4(&self.glow)
            .uniform_vec4([spread * 0.01, drift, spin, 0.])
            .live_f32(&self.play_mix)
            .live_f32(&self.fill)
            .clock(self.motion.get())
    }

    fn finish_shader(
        &self,
        i: usize,
        mask: Option<&RowMask>,
        colors: palette::Palette,
    ) -> ElementShader {
        if i == GLOW {
            return self.cover_shader(mask.is_some(), colors);
        }
        self.curves.shader(
            i,
            self.drift.finish[i],
            colors,
            mask,
            self.motion.get(),
            &self.play_mix,
        )
    }

    fn comparison(
        &self,
        width: f32,
        height: f32,
        now: Option<&Item>,
        legend: El,
        colors: palette::Palette,
    ) -> El {
        let d = &self.drift;
        let small = width < 500.;
        let reserve = if small {
            508.
        } else if width < 625. {
            468.
        } else {
            426.
        };
        let (title, duration) = match now {
            Some(track) if self.input == Input::Live => (track.title.as_str(), track.time.as_str()),
            _ => ("Midnight Bloom", "4:12"),
        };
        let mut rows = col().px(16.).gap(if small { 2. } else { 6. });
        for i in std::iter::once(GLOW).chain(0..GLOW) {
            let name = if i == GLOW { "Glow" } else { STYLES[i].0 };
            let active = i == d.selected;
            let surface = if d.row_size {
                // Use the same geometry, mask and shader as the album row.
                let mask = &self.preview;
                line()
                    .grow(1.)
                    .min_w(0.)
                    .h(ROW - 4.)
                    .px(6.)
                    .gap(12.)
                    .child(
                        el().key(format!("motion-{i}"))
                            .absolute(0., 0.)
                            .w_full()
                            .h_full()
                            .radius(8.)
                            .fill(rgb(INK).alpha(0.10))
                            .shader(self.finish_shader(i, Some(mask), colors)),
                    )
                    .child(el().w(32.))
                    .child(mask.title(title).grow(1.).flex_basis(0.))
                    .child(row_time(duration, true))
            } else {
                el().key(format!("motion-{i}"))
                    .grow(1.)
                    .min_w(0.)
                    .h(((height - reserve) / 4.).clamp(ROW, 200.))
                    .radius(8.)
                    .fill(rgb(PANEL))
                    .shader(self.finish_shader(i, None, colors))
            };
            rows = rows.child(
                line()
                    .key(format!("drift-style-{i}"))
                    .label(name)
                    .role("button")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .help(format!("Adjust the {name} finish"))
                    .gap(if small { 4. } else { 12. })
                    .py(2.)
                    .hover_group()
                    .child(
                        line()
                            .w(if small { 54. } else { 78. })
                            .h(30.)
                            .center()
                            .radius(7.)
                            .fill(rgb(if active { SELECT } else { BG }))
                            .child(
                                weight(name, 13., if active { INK } else { DIM }, 550.)
                                    .group_color(rgb(INK)),
                            ),
                    )
                    .child(surface)
                    .on_press(move |s: &mut Music, tx: &mut Tx| {
                        tx.instant();
                        s.lab.drift.selected = i;
                        if i == GLOW {
                            s.lab.drift.library = false;
                        }
                        s.revision += 1;
                    }),
            );
        }
        rows.child(legend)
    }

    fn classic(&self, width: f32, height: f32, legend: El, colors: palette::Palette) -> El {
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
        // Pack the three discrete controls to leave room for the cover
        // colours alongside the full 48-sample history.
        let shape = (((density * 10.).round() as u32) << 16)
            | ((glow as u32) << 8)
            | d.solo.map_or(0, |i| i as u32 + 1);
        let [a, b, c] = colors.accents.map(|v| v as f32);
        let shader = self
            .shader(d.mode, a)
            .uniform_vec4([gain / 100., seconds, spread / 100., idle / 100.])
            .uniform_f32(shape as f32)
            .uniform_vec2([b, c])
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

    pub(super) fn drift_panel(
        &self,
        width: f32,
        height: f32,
        now: Option<&Item>,
        colors: palette::Palette,
    ) -> El {
        let d = &self.drift;
        let small = width < 500.;
        let compact = width < 625.;
        let mut legend = line().gap(3.).center();
        for (i, (name, range)) in BANDS.into_iter().enumerate() {
            let solo = d.solo == Some(i);
            let visible = solo || d.solo.is_none();
            let color = colors.accents[[0, 0, 1, 2, 2][i]];
            let dot = Color::srgb(color).alpha(if visible { 1. } else { 0.25 });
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
                        s.lab.reset_comparison();
                    }
                    s.revision += 1;
                });
            legend = legend.child(if small { tab.grow(1.) } else { tab });
        }
        let glow = d.compare && d.selected == GLOW;
        let heading = if glow {
            let mut title = line()
                .gap(6.)
                .child(weight("Cover glow", 14., INK, 550.).grow(1.));
            for color in colors.swatches {
                title = title.child(el().size(13., 13.).radius(7.).fill(Color::srgb(color)));
            }
            title
        } else if d.compare {
            let toggle = if d.library {
                "In library"
            } else {
                "Use in library"
            };
            line().child(weight("Liquid + Beats", 14., INK, 550.).grow(1.))
                .child(button("drift-library", toggle, d.library)
                    .help("Preview the selected finish in track lists until you quit. Click again to turn off")
                    .px(8.).gap(6.)
                    .child(el().size(7.,7.).radius(4.).fill(if d.library { Color::srgb(colors.accents[0]) } else { rgb(QUIET) }))
                    .child(label(toggle, 12., if d.library { INK } else { DIM }))
                    .on_press(|s: &mut Music, tx: &mut Tx| {
                        tx.instant();
                        s.lab.drift.library = !s.lab.drift.library;
                        s.revision += 1;
                    }))
        } else {
            line().child(weight("Wave settings", 14., INK, 550.).grow(1.))
        };
        let reset = button("drift-reset", "Reset", false)
            .px(9.)
            .child(weight("Reset", 13., DIM, 500.))
            .on_press(|s: &mut Music, tx: &mut Tx| {
                tx.instant();
                let d = &mut s.lab.drift;
                if d.compare && d.selected == GLOW {
                    d.glow = GLOW_DEFAULTS;
                } else if d.compare {
                    d.tuning = MIX;
                    d.finish[d.selected] = STYLES[d.selected].1;
                } else {
                    d.settings[d.mode] = MODES[d.mode].2;
                    d.solo = None;
                }
                s.revision += 1;
            });
        let mut settings = col()
            .key(if glow {
                "glow-settings"
            } else if d.compare {
                "strand-settings"
            } else {
                "classic-settings"
            })
            .gap(if compact { 4. } else { 10. })
            .px(17.)
            .pb(if compact { 6. } else { 12. })
            .pt(if compact { 4. } else { 6. })
            .fill(rgb(PANEL))
            .radius(10.)
            .border(1., rgb(BORDER))
            .child(heading.child(reset));
        let count = if glow {
            GLOW_CONTROLS.len()
        } else if d.compare {
            MOTION_CONTROLS.len()
        } else {
            CONTROLS.len()
        };
        let columns = if compact { 2 } else { 3 };
        for start in (0..count).step_by(columns) {
            if d.compare && !glow && start == MIX.len() {
                settings = settings.child(el().h(1.).fill(rgb(BORDER))).child(weight(
                    format!("{} finish", STYLES[d.selected].0),
                    14.,
                    INK,
                    550.,
                ));
            }
            let mut row = line().gap(if small { 23. } else { 36. });
            for i in start..(start + columns).min(count) {
                row = row.child(d.slider(i, compact, colors.accents[0]));
            }
            settings = settings.child(row);
        }
        col()
            .min_h(0.)
            .grow(1.)
            .pt(3.)
            .gap(if compact { 5. } else { 8. })
            .child(if d.compare {
                self.comparison(width, height, now, legend, colors)
            } else {
                self.classic(width, height, legend, colors)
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
