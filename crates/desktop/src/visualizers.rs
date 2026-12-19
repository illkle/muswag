//! Drift uses the existing mpv meter. The short signal history stays in memory.
mod drift;
mod motion;
use super::*;
use rune::{ElementShader, Live, ShaderSpec};
use std::sync::LazyLock;

pub(super) static SHADER: LazyLock<ShaderSpec> = LazyLock::new(|| {
    ShaderSpec::new(concat!(
        include_str!("playing.wgsl"),
        "\n",
        include_str!("visualizers.wgsl")
    ))
});

#[derive(Default, Clone, Copy, PartialEq)]
enum Input {
    #[default]
    Live,
    Demo,
    Silence,
}

// Each visible occurrence can have different text, e.g. a playlist with
// duplicates. Attenuate only the parts of the wave behind its labels.
#[derive(Clone)]
pub(super) struct RowMask {
    title_end: Live<f32>,
    pub(super) column: f32,
    credit_width: Live<f32>,
}

impl RowMask {
    pub(super) fn new(column: f32) -> Self {
        Self {
            title_end: Live::new(column),
            column,
            credit_width: Live::new(0.),
        }
    }

    fn measure(label: El, dst: &Live<f32>, offset: f32) -> El {
        let dst = dst.clone();
        label
            .min_w(0.)
            .shrink()
            .on_layout_any(move |[_, _, w, _], tx| {
                dst.set(offset + w);
                tx.live_only();
            })
    }

    pub(super) fn title(&self, name: &str) -> El {
        line()
            .min_w(0.)
            .child(Self::measure(row_title(name, true), &self.title_end, 50.))
    }

    pub(super) fn info(&self, info: El) -> El {
        line()
            .min_w(0.)
            .child(Self::measure(info, &self.title_end, 102.))
    }

    pub(super) fn credit(&self, label: El) -> El {
        Self::measure(label, &self.credit_width, 0.)
    }
}

const STEP: f64 = 0.05;
const SAMPLES: usize = 48;

#[derive(Clone, Copy)]
struct Response {
    accents: f32,
    smoothing: f32,
    decay: f32,
    link: f32,
}

#[derive(Default)]
struct Envelope {
    baseline: [f32; 5],
    peak: [f32; 5],
    rise: [f32; 5],
    levels: [f32; 5],
}

impl Envelope {
    fn advance(&mut self, dt: f32, input: [f32; 5], response: Response) {
        let follow = 1. - (-dt / 0.16).exp();
        let release = (-dt / response.decay).exp();
        let t = 2. * dt / response.smoothing;
        let smooth = (-t).exp();
        for (i, v) in input.into_iter().enumerate() {
            // Compare against a slower baseline so sustained notes don't
            // keep retriggering the impulse. Retain some of their energy.
            let onset = (v - self.baseline[i]).max(0.);
            self.baseline[i] += (v - self.baseline[i]) * follow;
            let attack = (0.25 * v + 2.2 * onset).min(1.);
            let drive = v + (attack - v) * response.accents;
            self.peak[i] = drive.max(self.peak[i] * release);
        }
        // Combine energy across bands so repeated hi-hats don't mask the
        // downbeat. Every line follows this same envelope at 100% link.
        let shared = self
            .peak
            .iter()
            .zip([0.4, 0.2, 0.15, 0.15, 0.1])
            .map(|(level, weight)| level * level * weight)
            .sum::<f32>()
            .sqrt();
        for (i, peak) in self.peak.into_iter().enumerate() {
            let target = peak + (shared - peak) * response.link;
            // Exact step of two cascaded low-pass filters. A sudden change
            // of target keeps both the displacement and its velocity smooth.
            let delta = self.rise[i] - target;
            self.rise[i] = target + delta * smooth;
            self.levels[i] = target + (self.levels[i] - target + t * delta) * smooth;
        }
    }
}

pub(super) struct Lab {
    input: Input,
    drift: drift::Drift,
    curves: motion::Motion,
    // Independent of the meter, which is detached while buffering.
    play_mix: Live<f32>,
    fill: Live<f32>,
    glow_env: Envelope,
    glow: Live<[f32; 4]>,
    preview: RowMask,
    envelope: Envelope,
    pub motion: Cell<bool>,
    pub sample_time: Option<f64>,
    previous: Option<(f64, bool)>,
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
            curves: Default::default(),
            play_mix: Live::new(1.),
            fill: Live::new(1.),
            glow_env: Default::default(),
            glow: Live::new([0.; 4]),
            preview: RowMask::new(0.),
            envelope: Envelope::default(),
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
    pub fn live_input(&self) -> bool {
        self.input == Input::Live
    }

    pub fn track_changed(&mut self, m: &Model<Pixels>) {
        if m.view != View::Visualizers || self.live_input() {
            self.reset();
            self.transition(0., m.buffering || m.recovering, m.buffer_progress());
        }
    }

    // The same shader stays mounted through opening, stalls and playback.
    // Interpolate the actual fill readings, never extrapolate from elapsed time.
    fn transition(&self, now: f64, waiting: bool, fraction: Option<f32>) {
        let target = if waiting { 0. } else { 1. };
        let progress = if waiting { fraction.unwrap_or(0.) } else { 1. };
        let Some((previous, _)) = self.previous else {
            self.play_mix.set(target);
            self.fill.set(progress);
            return;
        };
        let dt = (now - previous).clamp(0., 0.25) as f32;
        let delta = dt / if waiting { 0.22 } else { 0.48 };
        self.play_mix
            .set(target.clamp(self.play_mix.get() - delta, self.play_mix.get() + delta));
        let fill = self.fill.get();
        self.fill
            .set(fill + (progress - fill) * (1. - (-dt / 0.085).exp()));
    }

    fn reset_comparison(&mut self) {
        self.curves.reset();
        self.glow_env = Envelope::default();
        self.glow.set([0.; 4]);
    }

    pub fn reset(&mut self) {
        self.sample_time = None;
        if self.previous.take().is_some() {
            self.phase = 0.;
            self.envelope = Envelope::default();
            self.reset_comparison();
            self.levels.set([0.; 4]);
            self.high_phase.set([0.; 2]);
            for group in &self.history {
                group.set([0.; 4]);
            }
        }
    }

    fn advance(&mut self, now: f64, target: [f32; 5], library: bool) {
        let Some((previous, was_library)) = self.previous.replace((now, library)) else {
            return;
        };
        // Demo and isolated bands must never carry over into real playback.
        if was_library != library {
            self.reset_comparison();
        }
        let dt = (now - previous).clamp(0., 0.25);
        if dt == 0. {
            return;
        }
        if library || self.drift.compare {
            let input = match self.drift.solo.filter(|_| !library) {
                Some(i) => {
                    let mut isolated = [0.; 5];
                    isolated[i] = target[i];
                    isolated
                }
                None => target,
            };
            if !library || self.waves_in_library() {
                self.curves.advance(dt as f32, input, self.drift.tuning);
            }
            if !library || !self.waves_in_library() {
                self.glow_env.advance(
                    dt as f32,
                    input,
                    Response {
                        accents: 0.54,
                        smoothing: self.drift.glow[1] * 0.001,
                        decay: self.drift.glow[2] * 0.001,
                        link: 0.,
                    },
                );
                let [bass, low, mid, high, treble] = self.glow_env.levels;
                self.glow.set([
                    bass.max(low * 0.52),
                    mid.max(low * 0.76),
                    treble.max(high * 0.85),
                    0.,
                ]);
            }
            return;
        }
        self.drift.advance(dt);
        let response = self.drift.response();
        // Split slow frames at sample boundaries so a late frame still
        // writes distinct points along the decay, not copies of its end.
        let mut remaining = dt;
        while remaining > 0. {
            let step = remaining.min((1. - self.phase) * STEP);
            self.envelope.advance(step as f32, target, response);
            remaining -= step;
            self.phase += step / STEP;
            if self.phase >= 1. - 1e-9 {
                self.phase = 0.;
                let mut carry = pack(self.envelope.levels);
                for group in &self.history {
                    let [a, b, c, d] = group.get();
                    group.set([carry, a, b, c]);
                    carry = d;
                }
            }
        }
        let [a, b, c, d, e] = self.envelope.levels;
        self.levels.set([a, b, c, d]);
        self.high_phase.set([e, self.phase as f32]);
    }

    fn shader(&self, mode: usize, primary: f32) -> ElementShader {
        let mut shader = ElementShader::new(&*SHADER)
            .live_vec4(&self.levels)
            .live_vec2(&self.high_phase)
            .uniform_f32(mode as f32)
            .uniform_f32(primary)
            .clock(self.motion.get());
        for group in &self.history {
            shader = shader.live_vec4(group);
        }
        shader
    }
}

impl Music {
    // Live uniforms update the retained shaders without rebuilding the list.
    pub(super) fn poll_visualizers(&mut self, now: f64, tx: &mut Tx) -> bool {
        let library = self.m.view != View::Visualizers;
        if !self.lab.motion.get()
            || !tx.window_visible()
            || (library && self.waves.borrow().is_empty())
        {
            self.lab.reset();
            return false;
        }
        let input = if library { Input::Live } else { self.lab.input };
        let waiting = input == Input::Live && (self.m.buffering || self.m.recovering);
        self.lab.transition(now, waiting, self.m.buffer_progress());
        let target = match input {
            Input::Demo => demo(now as f32),
            Input::Live
                if !waiting
                    && self.meter.get()
                    && self.lab.sample_time.is_some_and(|t| now - t < 0.2) =>
            {
                let [a, b, c, d] = self.bands.get();
                [a, b, c, d, self.treble.get()]
            }
            _ => [0.; 5],
        };
        self.lab.advance(now, target, library);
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
                Input::Silence => "No audio input",
                Input::Live if !self.m.meter_available => "Live analysis unavailable · try Demo",
                Input::Live if !self.m.playing => "Play a track or try Demo",
                Input::Live if self.m.buffering || self.m.recovering => "Waiting for audio…",
                Input::Live => "Playing audio · five bands",
            }
        };
        let title = col()
            .min_w(0.)
            .grow(1.)
            .child(lab.drift.title())
            .child(label(status, 12., DIM));
        let header = if l.main < 500. {
            col().gap(8.).child(title).child(line().child(controls))
        } else {
            line().gap(8.).child(title).child(controls)
        };
        col()
            .grow(1.)
            .min_h(0.)
            .on_visible(|s: &mut Music, _, tx| s.visible = tx.window_visible())
            .pt(TOP + 8.)
            .pb(PLAYER)
            .child(header.px(16.).pb(10.))
            .child(lab.drift_panel(l.main, height, self.m.now.as_ref(), self.playing_palette()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_glow_separates_frequencies_and_fades_without_samples() {
        for (band, pool) in [(0, 0), (2, 1), (4, 2)] {
            let mut lab = Lab::default();
            lab.drift.solo = Some(1);
            let mut hit = [0.; 5];
            hit[band] = 1.;
            lab.advance(0., [0.; 5], true);
            lab.advance(0.06, hit, true);
            // A short hit should rise gently rather than flash at full strength.
            assert!((0.05..0.25).contains(&lab.glow.get()[pool]));
            lab.advance(0.20, [0.; 5], true);
            let mut levels = lab.glow.get();
            let peak = levels[pool];
            assert!(peak > 0.4);
            levels[pool] = 0.;
            assert_eq!(levels, [0.; 4]);
            lab.advance(0.45, [0.; 5], true);
            lab.advance(0.70, [0.; 5], true);
            let tail = lab.glow.get()[pool];
            assert!(tail > 0. && tail < peak);
            lab.reset();
            assert_eq!(lab.glow.get(), [0.; 4]);
        }
    }

    #[test]
    fn waiting_has_no_invented_progress_and_resumes_smoothly() {
        let mut lab = Lab::default();
        for i in 0..10 {
            let time = i as f64 * 0.1;
            lab.transition(time, true, None);
            lab.advance(time, [0.; 5], true);
            assert_eq!(lab.play_mix.get(), 0.);
            assert_eq!(lab.fill.get(), 0.);
        }
        for i in 10..16 {
            let time = i as f64 * 0.1;
            lab.transition(time, true, Some(0.4));
            lab.advance(time, [0.; 5], true);
            assert!(lab.fill.get() <= 0.4);
        }
        assert!(lab.fill.get() > 0.39);
        lab.transition(1.7, false, None);
        lab.advance(1.7, [0.; 5], true);
        assert!((0.3..0.5).contains(&lab.play_mix.get()));
        lab.transition(1.8, true, Some(0.2));
        lab.advance(1.8, [0.; 5], true);
        assert_eq!(lab.play_mix.get(), 0.);
        for t in [2., 2.2, 2.4] {
            lab.transition(t, false, None);
            lab.advance(t, [0.; 5], true);
        }
        assert_eq!(lab.play_mix.get(), 1.);
        assert!(lab.fill.get() > 0.99);
    }

    #[test]
    fn response_controls_shape_and_link_the_impulse() {
        let response = Lab::default().drift.response();
        let kick = [1., 0., 0., 0., 0.];
        let mut pulse = Envelope::default();
        let mut soft = Envelope::default();
        let mut long = Envelope::default();
        let mut linked = Envelope::default();
        pulse.advance(0.02, kick, response);
        soft.advance(
            0.02,
            kick,
            Response {
                smoothing: 0.15,
                ..response
            },
        );
        long.advance(
            0.02,
            kick,
            Response {
                decay: 0.8,
                ..response
            },
        );
        linked.advance(
            0.02,
            kick,
            Response {
                link: 1.,
                ..response
            },
        );
        assert!(soft.levels[0] > 0. && soft.levels[0] < pulse.levels[0]);
        assert_eq!(pulse.levels[4], 0.);
        assert!(linked.levels[4] > 0.);
        assert!((linked.levels[4] - linked.levels[0]).abs() < 1e-6);
        for _ in 0..30 {
            pulse.advance(0.02, [0.; 5], response);
            long.advance(
                0.02,
                [0.; 5],
                Response {
                    decay: 0.8,
                    ..response
                },
            );
        }
        assert!(long.levels[0] > 2. * pulse.levels[0]);
    }

    #[test]
    fn history_shifts_at_fixed_intervals_and_silence_fades() {
        let mut lab = Lab::default();
        lab.drift.compare = false;
        assert_eq!(pack([1.; 5]), 16_777_215.);
        lab.advance(0., [0.; 5], false);
        lab.advance(0.051, [1.; 5], false);
        let first = lab.history[0].get()[0];
        assert!(first > 0.);
        lab.advance(0.075, [0.; 5], false);
        assert_eq!(lab.history[0].get(), [first, 0., 0., 0.]);
        lab.advance(0.101, [0.; 5], false);
        let [next, old, _, _] = lab.history[0].get();
        assert_eq!(old, first);
        assert!(next > first, "the impulse should have a rounded attack");
        lab.advance(0.35, [0.; 5], false);
        let [a, b, c, d] = lab.history[0].get();
        assert!(
            a < b && b < c && c < d,
            "late frame should contain a decaying tail"
        );
        for i in 8..=96 {
            lab.advance(i as f64 * STEP, [0.; 5], false);
        }
        assert!(lab.history.iter().all(|v| v.get() == [0.; 4]));
    }
}
