//! One live indicator shared by visible occurrences of the current track.
use super::*;
use rune::{ElementShader, Live, ShaderSpec};
use std::sync::LazyLock;

pub(super) static SHADER: LazyLock<ShaderSpec> =
    LazyLock::new(|| ShaderSpec::new(include_str!("playing.wgsl")));

#[derive(Default)]
struct Envelope {
    baseline: [f32; 5],
    peak: [f32; 5],
    rise: [f32; 5],
    levels: [f32; 5],
    beat: f32,
}

impl Envelope {
    fn advance(&mut self, dt: f32, input: [f32; 5]) -> [f32; 4] {
        let follow = 1. - (-dt / 0.16).exp();
        let release = (-dt / 0.42).exp();
        let t = 2. * dt / 0.13;
        let smooth = (-t).exp();
        let mut hit = 0_f32;
        for (i, v) in input.into_iter().enumerate() {
            // Compare against a slower baseline so sustained notes don't
            // keep retriggering the impulse. Retain some of their energy.
            let onset = (v - self.baseline[i]).max(0.);
            self.baseline[i] += (v - self.baseline[i]) * follow;
            let attack = (0.25 * v + 2.2 * onset).min(1.);
            hit = hit.max(attack * [1., 0.9, 0.74, 0.58, 0.5][i]);
            let drive = v + (attack - v) * 0.54;
            let peak = drive.max(self.peak[i] * release);
            self.peak[i] = peak;
            // Two cascaded low-pass filters keep the large pools gentle.
            let delta = self.rise[i] - peak;
            self.rise[i] = peak + delta * smooth;
            self.levels[i] = peak + (self.levels[i] - peak + t * delta) * smooth;
        }
        // The small ring can follow transients faster than the background.
        let tau = if hit > self.beat { 0.035 } else { 0.15 };
        self.beat += (hit - self.beat) * (1. - (-dt / tau).exp());
        let [bass, low, mid, high, treble] = self.levels;
        [
            bass.max(low * 0.52),
            mid.max(low * 0.76),
            treble.max(high * 0.85),
            self.beat,
        ]
    }
}

pub(super) struct Indicator {
    pub sample: Cell<Option<(f64, [f32; 5])>>,
    pub running: Cell<bool>,
    previous: Option<f64>,
    envelope: Envelope,
    signal: Live<[f32; 4]>,
    // Orbit time, loading sweep, spinner-to-ring blend, pause blend.
    transport: Live<[f32; 4]>,
}

impl Default for Indicator {
    fn default() -> Self {
        Self {
            sample: Cell::new(None),
            running: Cell::new(false),
            previous: None,
            envelope: Envelope::default(),
            signal: Live::new([0.; 4]),
            transport: Live::new([0., 1., 1., 0.]),
        }
    }
}

impl Indicator {
    pub fn shader(&self, colors: palette::Palette, playing: bool) -> ElementShader {
        let [a, b, c] = colors.accents.map(|v| v as f32);
        let light = if theme::color(BG) == BG { 0. } else { 1. };
        let shader = ElementShader::new(&*SHADER).uniform_vec4([a, b, c, light]);
        if self.running.get() {
            shader
                .live_vec4(&self.signal)
                .live_vec4(&self.transport)
                .clock(true)
        } else {
            // Reduced motion and settled pauses keep the artwork, without a clock.
            shader.uniform_vec4([0.; 4]).uniform_vec4([
                self.transport.get()[0],
                1.,
                1.,
                if playing { 0. } else { 1. },
            ])
        }
    }

    pub fn paused(&self) -> bool {
        self.transport.get()[3] == 1.
    }

    pub fn suspend(&mut self, playing: bool) {
        self.sample.set(None);
        self.previous = None;
        self.envelope = Envelope::default();
        self.signal.set([0.; 4]);
        if !playing && !self.paused() {
            self.transport.set([self.transport.get()[0], 1., 1., 1.]);
        }
    }

    pub fn new_track(&mut self, playing: bool) {
        self.suspend(playing);
        if playing {
            self.transport.set([self.transport.get()[0], 0., 0., 0.]);
        }
    }

    pub fn start_buffering(&mut self) {
        let mut state = self.transport.get();
        state[1] = 0.;
        self.transport.set(state);
        self.previous = None;
    }

    fn advance(&mut self, now: f64, playing: bool, waiting: bool, fraction: Option<f32>) {
        let Some(previous) = self.previous.replace(now) else {
            return;
        };
        let dt = (now - previous).clamp(0., 0.25) as f32;
        let [time, fill, mix, pause] = self.transport.get();
        let pause = if playing {
            (pause - dt / 0.32).max(0.)
        } else {
            (pause + dt / 0.32).min(1.)
        };
        // Limit the speed of the reveal, never the player. A cache hit and
        // a slow download share the same path, even if mpv is already playing.
        let progress = if waiting { fraction.unwrap_or(0.) } else { 1. };
        let fill = progress.clamp(fill - dt / 0.30, fill + dt / 0.30);
        let mix = if waiting {
            (mix - dt / 0.22).max(0.)
        } else {
            (mix + dt / 0.48).min(1.)
        };
        self.transport
            .set([time + dt * (1. - pause), fill, mix, pause]);
        let input = self
            .sample
            .get()
            .filter(|(t, _)| playing && !waiting && now - t < 0.2)
            .map_or([0.; 5], |(_, bands)| bands);
        self.signal.set(self.envelope.advance(dt, input));
    }
}

impl Music {
    pub(super) fn poll_indicator(&mut self, now: f64, tx: &mut Tx) -> bool {
        if !self.indicator.running.get()
            || !tx.window_visible()
            || self.playing_rows.borrow().is_empty()
        {
            self.indicator.suspend(self.m.playing);
            return false;
        }
        let waiting = self.m.playing && (self.m.buffering || self.m.recovering);
        self.indicator
            .advance(now, self.m.playing, waiting, self.m.buffer_progress());
        // Live uniforms update the retained row. Rebuild once to disarm the
        // shader clock when the dots have finished forming the pause bars.
        !self.m.playing && self.indicator.paused()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_follows_attacks_and_pools_fade_more_slowly() {
        for (band, pool) in [(0, 0), (2, 1), (4, 2)] {
            let mut env = Envelope::default();
            let mut hit = [0.; 5];
            hit[band] = 1.;
            let first = env.advance(0.06, hit);
            assert!((0.05..0.25).contains(&first[pool]));
            assert!(first[3] > first[pool]);
            let mut peak = env.advance(0.14, [0.; 5]);
            assert!(peak[pool] > 0.4);
            assert!(peak[3] < first[3]);
            env.advance(0.25, [0.; 5]);
            let tail = env.advance(0.25, [0.; 5]);
            assert!(tail[pool] > 0. && tail[pool] < peak[pool]);
            assert!(tail[3] < 0.02);
            peak[pool] = 0.;
            assert_eq!(peak[..3], [0.; 3]);
        }
    }

    #[test]
    fn instant_loads_still_sweep_for_300_ms() {
        let mut indicator = Indicator::default();
        indicator.new_track(true);
        for (time, fraction) in [(0., 0.), (0.15, 0.5), (0.29, 0.29 / 0.30), (0.30, 1.)] {
            indicator.advance(time, true, false, None);
            assert!((indicator.transport.get()[1] - fraction).abs() < 1e-5);
        }
        indicator.start_buffering();
        indicator.advance(4., true, false, None);
        indicator.advance(4.06, true, false, None);
        assert!((indicator.transport.get()[1] - 0.2).abs() < 1e-5);
    }

    #[test]
    fn waiting_has_no_invented_progress() {
        let mut indicator = Indicator::default();
        indicator.new_track(true);
        for i in 0..10 {
            indicator.advance(i as f64 * 0.1, true, true, None);
            assert_eq!(indicator.transport.get()[1..3], [0., 0.]);
        }
        for i in 10..16 {
            indicator.advance(i as f64 * 0.1, true, true, Some(0.4));
            assert!(indicator.transport.get()[1] <= 0.4);
        }
        assert_eq!(indicator.transport.get()[1], 0.4);
        indicator.advance(1.7, true, false, None);
        assert!((0.3..0.5).contains(&indicator.transport.get()[2]));
        indicator.advance(1.8, true, true, Some(0.2));
        assert_eq!(indicator.transport.get()[2], 0.);
        for t in [2., 2.2, 2.4] {
            indicator.advance(t, true, false, None);
        }
        assert_eq!(indicator.transport.get()[1..3], [1., 1.]);
    }

    #[test]
    fn pause_can_reverse_without_restarting_the_orbit_or_loading() {
        let mut indicator = Indicator::default();
        indicator.advance(0., true, false, None);
        indicator.advance(0.16, false, false, None);
        assert_eq!(indicator.transport.get()[3], 0.5);
        indicator.advance(0.24, true, false, None);
        assert_eq!(indicator.transport.get()[3], 0.25);
        indicator.advance(0.49, false, false, None);
        assert!(indicator.paused());
        let frozen = indicator.transport.get();
        indicator.suspend(false);
        indicator.advance(60., true, false, None);
        assert_eq!(indicator.transport.get(), frozen);
        indicator.advance(60.08, true, false, None);
        let [time, fill, _, pause] = indicator.transport.get();
        assert!(time > frozen[0] && time < frozen[0] + 0.08);
        assert_eq!(fill, 1.);
        assert_eq!(pause, 0.75);
    }
}
