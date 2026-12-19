//! Side-by-side experiments. One signal and one short history feed the gallery and Drift lab.
mod drift;
use super::*;
use rune::{ElementShader, Live, ShaderSpec};
use std::sync::LazyLock;

pub(super) static SHADER: LazyLock<ShaderSpec> =
    LazyLock::new(|| ShaderSpec::new(include_str!("visualizers.wgsl")));

const EXAMPLES: [(&str, &str); 8] = [
    ("Drift", "Layered waves"),
    ("Echo", "Left to right"),
    ("Prism", "Frequency bars"),
    ("Orbit", "Radial spectrum"),
    ("Ripple", "Bass pulses"),
    ("Aurora", "Light curtains"),
    ("Sonogram", "Band history"),
    ("Sparks", "Particle field"),
];

#[derive(Default, Clone, Copy, PartialEq)]
enum Input {
    #[default]
    Live,
    Demo,
    Silence,
}

const STEP: f64 = 0.05;
const SAMPLES: usize = 48;

pub(super) struct Lab {
    input: Input,
    drift: drift::Drift,
    expanded: Option<usize>,
    pub motion: Cell<bool>,
    pub sample_time: Option<f64>,
    previous: Option<f64>,
    phase: f64,
    levels: Live<[f32; 4]>,
    high_phase: Live<[f32; 2]>,
    history: [Live<[f32; 4]>; SAMPLES / 4],
}

impl Default for Lab {
    fn default() -> Self {
        Self {
            input: Input::Live,
            drift: Default::default(),
            expanded: None,
            motion: Cell::new(false),
            sample_time: None,
            previous: None,
            phase: 0.,
            levels: Live::new([0.; 4]),
            high_phase: Live::new([0.; 2]),
            history: std::array::from_fn(|_| Live::new([0.; 4])),
        }
    }
}

// One exactly representable 24-bit integer per sample fits the five bands
// (5, 5, 5, 5 and 4 bits) in Rune's 64-float shader parameter budget.
fn pack(levels: [f32; 5]) -> f32 {
    let mut bits = 0u32;
    for (i, v) in levels.into_iter().enumerate() {
        let scale = if i == 4 { 15. } else { 31. };
        bits |= ((v.clamp(0., 1.) * scale).round() as u32) << (5 * i);
    }
    bits as f32
}

fn demo(t: f32) -> [f32; 5] {
    let hit = |period: f32, delay: f32, rate: f32| (-rate * (t - delay).rem_euclid(period)).exp();
    [
        hit(0.5, 0., 7.),
        0.28 + 0.22 * (t * 3.).sin() + 0.4 * hit(1., 0.75, 4.),
        0.32 + 0.28 * (t * 5.).sin(),
        hit(1., 0.5, 10.),
        hit(0.25, 0.125, 16.),
    ]
}

impl Lab {
    pub fn wants_audio(&self, m: &Model<Pixels>) -> bool {
        self.input == Input::Live && m.meter_available && m.playing && !m.buffering && !m.recovering
    }

    pub fn reset(&mut self) {
        self.sample_time = None;
        if self.previous.take().is_some() {
            self.phase = 0.;
            self.levels.set([0.; 4]);
            self.high_phase.set([0.; 2]);
            for group in &self.history {
                group.set([0.; 4]);
            }
        }
    }

    fn advance(&mut self, now: f64, target: [f32; 5]) {
        let dt = (now - self.previous.replace(now).unwrap_or(now)).clamp(0., 0.25);
        if dt == 0. {
            return;
        }
        self.drift.advance(dt);
        let [a, b, c, d] = self.levels.get();
        let mut values = [a, b, c, d, self.high_phase.get()[0]];
        for (v, input) in values.iter_mut().zip(target) {
            let time = if input > *v { 0.045 } else { 0.20 };
            *v += (input - *v) * (1. - (-dt as f32 / time).exp());
        }
        let [a, b, c, d, e] = values;
        self.levels.set([a, b, c, d]);
        self.phase += dt / STEP;
        while self.phase >= 1. {
            self.phase -= 1.;
            let mut carry = pack(values);
            for group in &self.history {
                let [a, b, c, d] = group.get();
                group.set([carry, a, b, c]);
                carry = d;
            }
        }
        self.high_phase.set([e, self.phase as f32]);
    }

    fn shader(&self, index: usize) -> ElementShader {
        let mut shader = ElementShader::new(&*SHADER)
            .live_vec4(&self.levels)
            .live_vec2(&self.high_phase)
            .uniform_f32(index as f32)
            .uniform_f32(if theme::color(BG) == 0xffffff { 1. } else { 0. })
            .clock(self.motion.get());
        if matches!(index, 1 | 4 | 6) || index >= EXAMPLES.len() {
            for group in &self.history {
                shader = shader.live_vec4(group);
            }
        }
        shader
    }
}

impl Music {
    // Only the visible test page needs this work. Live uniforms update the
    // retained shaders without rebuilding the list or polling mpv again.
    pub(super) fn poll_visualizers(&mut self, now: f64, tx: &mut Tx) -> bool {
        if self.m.view != View::Visualizers || !self.lab.motion.get() || !tx.window_visible() {
            self.lab.reset();
            return false;
        }
        let target = match self.lab.input {
            Input::Demo => demo(now as f32),
            Input::Live
                if self.meter.get() && self.lab.sample_time.is_some_and(|t| now - t < 0.2) =>
            {
                let [a, b, c, d] = self.bands.get();
                [a, b, c, d, self.treble.get()]
            }
            _ => [0.; 5],
        };
        self.lab.advance(now, target);
        false
    }

    pub(super) fn visualizers(&self, l: Layout, height: f32, shader: rune::ShaderStatus) -> El {
        let lab = &self.lab;
        let mut controls = line()
            .gap(2.)
            .padding(3.)
            .radius(9.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER));
        for (mode, title, key) in [
            (Input::Live, "Live", "viz-live"),
            (Input::Demo, "Demo", "viz-demo"),
            (Input::Silence, "No signal", "viz-silence"),
        ] {
            let selected = mode == lab.input;
            let button = line()
                .key(key)
                .label(title)
                .role("button")
                .focusable(true)
                .h(26.)
                .px(10.)
                .radius(6.)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut Self, tx: &mut Tx| {
                    tx.instant();
                    s.lab.input = mode;
                    s.revision += 1;
                })
                .child(weight(title, 13., if selected { INK } else { DIM }, 500.));
            controls = controls.child(if selected {
                button.fill(rgb(SELECT))
            } else {
                button.hover_fill(rgb(HOVER))
            });
        }
        let status = if shader.is_failed() {
            "Shaders unavailable on this device"
        } else if shader.is_pending() {
            "Preparing visualizers…"
        } else if !lab.motion.get() {
            "Reduced motion is on"
        } else {
            match lab.input {
                Input::Demo => "Simulated beat · no audio",
                Input::Silence => "Base motion only",
                Input::Live if !self.m.meter_available => "Live analysis unavailable · try Demo",
                Input::Live if !self.m.playing => "Play a track or try Demo",
                Input::Live if self.m.buffering || self.m.recovering => "Waiting for audio…",
                Input::Live => "Playing audio · five bands",
            }
        };
        let toggle = if lab.drift.open {
            "Gallery"
        } else {
            "Drift lab"
        };
        let switch = line()
            .key("viz-switch")
            .label(toggle)
            .role("button")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(26.)
            .px(9.)
            .gap(5.)
            .radius(7.)
            .fill(rgb(PANEL))
            .hover_fill(rgb(SELECT))
            .border(1., rgb(BORDER))
            .child(self.icon(
                if lab.drift.open {
                    CaretLeftFill
                } else {
                    SlidersHorizontal
                },
                ACCENT,
            ))
            .child(weight(toggle, 13., INK, 500.))
            .on_press(|s: &mut Self, tx: &mut Tx| {
                tx.instant();
                s.lab.drift.open = !s.lab.drift.open;
                s.revision += 1;
                tx.scroll_to_instant("viewport", 0., 0.);
            });
        let title = col()
            .min_w(0.)
            .grow(1.)
            .child(
                line()
                    .gap(12.)
                    .child(weight(
                        if lab.drift.open {
                            "Drift lab"
                        } else {
                            "Visualizers"
                        },
                        22.,
                        INK,
                        600.,
                    ))
                    .child(switch),
            )
            .child(label(status, 12., DIM));
        let header = if l.main < 500. {
            col().gap(8.).child(title).child(line().child(controls))
        } else {
            line().gap(8.).child(title).child(controls)
        };
        let page = col()
            .grow(1.)
            .min_h(0.)
            .on_visible(|s: &mut Music, _, tx| s.visible = tx.window_visible())
            .pt(TOP + 8.)
            .pb(PLAYER)
            .child(header.px(16.).pb(10.));
        if lab.drift.open {
            return page.child(lab.drift_panel(l.main, height));
        }
        let mut list = col()
            .key("viewport")
            .grow(1.)
            .min_h(0.)
            .px(16.)
            .pt(4.)
            .pb(10.)
            .gap(7.)
            .scroll(ScrollSpec::default())
            .on_scroll_offset({
                let offset = self.offset.clone();
                move |p| offset.set(p)
            });
        for (index, (name, caption)) in EXAMPLES.into_iter().enumerate() {
            let expanded = lab.expanded == Some(index);
            let key = format!("visualizer-{index}");
            let viz = el()
                .key(format!("viz-shader-{index}"))
                .grow(1.)
                .min_w(0.)
                .h_full()
                .radius(8.)
                .fill(rgb(PANEL))
                .shader(lab.shader(index));
            let mut row = line()
                .key(key.clone())
                .label(format!("{name}, {caption}"))
                .role("button")
                .focusable(true)
                .w_full()
                .h(if expanded { 164. } else { 61. })
                .pl(12.)
                .pr(6.)
                .py(5.)
                .gap(10.)
                .hover_group()
                .cursor(Cursor::Pointer)
                .radius(10.)
                .fill(rgb(PANEL))
                .hover_fill(rgb(HOVER))
                .border(1., rgb(if expanded { ACCENT } else { BORDER }))
                .on_press(move |s: &mut Self, tx: &mut Tx| {
                    tx.instant();
                    s.lab.expanded = if expanded { None } else { Some(index) };
                    s.revision += 1;
                    if !expanded {
                        tx.scroll_into_view(key.clone());
                    }
                });
            if l.main >= 520. {
                row = row.child(weight(format!("{:02}", index + 1), 12., QUIET, 500.).w(20.));
            }
            row = row
                .child(
                    col()
                        .w(if l.main >= 520. { 122. } else { 108. })
                        .child(weight(name, 15., INK, 550.))
                        .child(label(caption, 12., DIM)),
                )
                .child(viz)
                .child(
                    self.icon(if expanded { CaretUp } else { CaretDown }, DIM)
                        .group_opacity(0.45, 1.),
                );
            list = list.child(row);
        }
        page.child(list.scroll_bar_styled(bar_style().hover_target()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_shifts_at_fixed_intervals_and_silence_fades() {
        let mut lab = Lab::default();
        assert_eq!(pack([1.; 5]), 16_777_215.);
        lab.advance(0., [0.; 5]);
        lab.advance(0.051, [1.; 5]);
        let peak = lab.history[0].get()[0];
        assert!(peak > 0.);
        lab.advance(0.075, [0.; 5]);
        assert_eq!(lab.history[0].get(), [peak, 0., 0., 0.]);
        lab.advance(0.101, [0.; 5]);
        let [next, old, _, _] = lab.history[0].get();
        assert_eq!(old, peak);
        assert!(next > 0. && next < peak);
        for i in 3..=72 {
            lab.advance(i as f64 * STEP, [0.; 5]);
        }
        assert!(lab.history.iter().all(|v| v.get() == [0.; 4]));
    }
}
