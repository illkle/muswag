use super::*;

// In shader order, starting at mode 8. Settings are local to each experiment.
const MODES: [(&str, &str, [f32; 6]); 4] = [
    (
        "Five waves",
        "Each band travels from left to right.",
        [100., 1.8, 24., 26., 2., 50.],
    ),
    (
        "Pulse",
        "Sharp attacks send ripples to the right.",
        [140., 1.3, 10., 17., 3., 75.],
    ),
    (
        "Mirror",
        "Waves spread out from the center.",
        [100., 1.6, 12., 28., 1.3, 60.],
    ),
    (
        "Bands",
        "Bass on the left, treble on the right.",
        [120., 2.2, 0., 35., 2.5, 65.],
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
const CONTROLS: [(&str, f32, f32, f32, &str); 6] = [
    ("Response", 0., 200., 5., "%"),
    ("Travel time", 0.6, 2.3, 0.1, " s"),
    ("Separation", 0., 100., 1., "%"),
    ("Idle height", 0., 100., 1., "%"),
    ("Density", 1., 5., 0.1, "×"),
    ("Glow", 0., 100., 1., "%"),
];

pub(super) struct Drift {
    pub open: bool,
    mode: usize,
    solo: Option<usize>,
    green: bool,
    settings: [[f32; 6]; MODES.len()],
    cycles: Live<f32>,
}

impl Default for Drift {
    fn default() -> Self {
        Self {
            open: false,
            mode: 0,
            solo: None,
            green: false,
            settings: MODES.map(|(_, _, values)| values),
            cycles: Live::new(0.),
        }
    }
}

impl Drift {
    pub fn advance(&self, dt: f64) {
        if self.open {
            // Integrate speed so changing travel time doesn't jump to a new phase.
            let [_, seconds, _, _, density, _] = self.settings[self.mode];
            self.cycles
                .set((self.cycles.get() + dt as f32 * density / seconds) % 10.);
        }
    }

    fn set(&mut self, i: usize, value: f32) {
        let (_, min, max, step, _) = CONTROLS[i];
        self.settings[self.mode][i] = ((value / step).round() * step).clamp(min, max);
    }

    fn slider(&self, i: usize, compact: bool) -> El {
        let (name, min, max, step, unit) = CONTROLS[i];
        let value = self.settings[self.mode][i];
        let progress = (value - min) / (max - min);
        let text = if step < 1. {
            format!("{value:.1}{unit}")
        } else {
            format!("{value:.0}{unit}")
        };
        let track = col()
            .key(format!("drift-slider-{i}"))
            .label(name)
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
                let v = s.lab.drift.settings[s.lab.drift.mode][i];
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
    pub(super) fn drift_panel(&self, width: f32, height: f32) -> El {
        let d = &self.drift;
        let small = width < 500.;
        let compact = width < 625.;
        let reserved = if small {
            515.
        } else if compact {
            475.
        } else {
            460.
        };
        let mut tabs = line().gap(3.);
        for (i, (name, _, _)) in MODES.iter().enumerate() {
            let active = d.mode == i;
            let tab = button(format!("drift-mode-{i}"), name, active)
                .px(if small { 6. } else { 14. })
                .child(weight(*name, 13., if active { INK } else { DIM }, 500.))
                .on_press(move |s: &mut Music, tx: &mut Tx| {
                    tx.instant();
                    s.lab.drift.mode = i;
                    s.revision += 1;
                });
            tabs = tabs.child(if small { tab.grow(1.) } else { tab });
        }
        let [gain, seconds, spread, idle, density, glow] = d.settings[d.mode];
        let shader = self
            // The mode's high bit selects the green palette. All 64 parameter slots are in use.
            .shader((EXAMPLES.len() + d.mode) | if d.green { 16 } else { 0 })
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
        let mut legend = line().gap(3.).center();
        for (i, (name, range, color)) in BANDS.into_iter().enumerate() {
            let solo = d.solo == Some(i);
            let visible = solo || d.solo.is_none();
            let color = if d.green { GREEN[i] } else { color };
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
                    s.revision += 1;
                });
            legend = legend.child(if small { tab.grow(1.) } else { tab });
        }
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
        let reset = button("drift-reset", "Reset", false)
            .px(9.)
            .child(weight("Reset", 13., DIM, 500.))
            .on_press(|s: &mut Music, tx: &mut Tx| {
                tx.instant();
                let d = &mut s.lab.drift;
                d.settings[d.mode] = MODES[d.mode].2;
                d.solo = None;
                d.green = false;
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
            .child(
                line()
                    .child(weight("Wave settings", 14., INK, 550.).grow(1.))
                    .child(green)
                    .child(reset),
            );
        let columns = if compact { 2 } else { 3 };
        for start in (0..CONTROLS.len()).step_by(columns) {
            let mut row = line().gap(if small { 23. } else { 36. });
            for i in start..start + columns {
                row = row.child(d.slider(i, compact));
            }
            settings = settings.child(row);
        }
        col()
            .min_h(0.)
            .grow(1.)
            .pt(3.)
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
