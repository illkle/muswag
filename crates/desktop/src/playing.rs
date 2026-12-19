//! One live indicator shared by visible occurrences of the current track.
use super::*;
use muswag_library::player::Spectrum;
use rune::{ElementShader, Live, ShaderSpec};
use std::sync::LazyLock;

pub(super) static SHADER: LazyLock<ShaderSpec> =
    LazyLock::new(|| ShaderSpec::new(include_str!("playing.wgsl")));

const TURN_SECONDS: f32 = 24.;

// Two cascaded low-pass filters, integrated exactly for a constant target.
// Retaining the intermediate value keeps velocity continuous on reversal.
fn ease(value: f32, lead: &mut f32, target: f32, step: f32) -> f32 {
    let decay = (-step).exp();
    let delta = *lead - target;
    *lead = target + delta * decay;
    target + (value - target + step * delta) * decay
}

#[derive(Default)]
struct Envelope {
    baseline: Spectrum,
    dots: Spectrum,
    peak: [f32; 3],
    rise: [f32; 3],
    pools: [f32; 3],
}

impl Envelope {
    fn advance(&mut self, dt: f32, input: Spectrum) {
        let follow = 1. - (-dt / 0.16).exp();
        let attack = 1. - (-dt / 0.035).exp();
        let release = 1. - (-dt / 0.115).exp();
        let mut energy = [0_f32; 3];
        for (i, level) in input.into_iter().enumerate() {
            let onset = (level - self.baseline[i]).max(0.);
            self.baseline[i] += (level - self.baseline[i]) * follow;
            // Keep sustained notes visible and give each band its own attack
            // and release. A kick must never push the treble dots out.
            let strength = level * level * (3. - 2. * level);
            let target = (0.85 * strength + 1.25 * onset).min(1.);
            let delta = target - self.dots[i];
            self.dots[i] += delta * if delta > 0. { attack } else { release };

            // Only the background pools share levels, four bands per colour.
            let hit = (0.25 * level + 2.2 * onset).min(1.);
            energy[i / 4] = energy[i / 4].max(level + (hit - level) * 0.54);
        }
        let decay = (-dt / 0.42).exp();
        for (i, level) in energy.into_iter().enumerate() {
            self.peak[i] = level.max(self.peak[i] * decay);
            self.pools[i] = ease(
                self.pools[i],
                &mut self.rise[i],
                self.peak[i],
                2. * dt / 0.13,
            );
        }
    }
}

pub(super) struct Indicator {
    pub sample: Cell<Option<(f64, Spectrum)>>,
    pub running: Cell<bool>,
    previous: Option<f64>,
    envelope: Envelope,
    rotation: f32,
    // Three glow levels and the clockwise rotation in turns.
    signal: Live<[f32; 4]>,
    dots: [Live<[f32; 4]>; 3],
    pause_lead: f32,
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
            rotation: 0.,
            signal: Live::new([0.; 4]),
            dots: std::array::from_fn(|_| Live::new([0.; 4])),
            pause_lead: 0.,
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
            let mut shader = shader.live_vec4(&self.signal).live_vec4(&self.transport);
            for group in &self.dots {
                shader = shader.live_vec4(group);
            }
            shader.clock(true)
        } else {
            // Reduced motion and settled pauses keep the artwork, without a clock.
            shader
                .uniform_vec4([0., 0., 0., self.rotation])
                .uniform_vec4([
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
        if self.previous.take().is_some() {
            self.envelope = Envelope::default();
            self.publish();
        }
        if !playing {
            self.pause_lead = 1.;
            self.transport.set([self.transport.get()[0], 1., 1., 1.]);
        }
    }

    pub fn new_track(&mut self, playing: bool) {
        self.suspend(playing);
        if playing {
            self.pause_lead = 0.;
            self.transport.set([self.transport.get()[0], 0., 0., 0.]);
        }
    }

    pub fn start_buffering(&mut self, now: f64) {
        let mut state = self.transport.get();
        state[1] = 0.;
        self.transport.set(state);
        self.previous = Some(now);
    }

    fn publish(&self) {
        let [bass, mid, treble] = self.envelope.pools;
        self.signal.set([bass, mid, treble, self.rotation]);
        for (group, levels) in self.dots.iter().zip(self.envelope.dots.as_chunks::<4>().0) {
            group.set(*levels);
        }
    }

    fn advance(&mut self, now: f64, playing: bool, waiting: bool, fraction: Option<f32>) {
        let Some(previous) = self.previous.replace(now) else {
            return;
        };
        let dt = (now - previous).clamp(0., 0.25) as f32;
        let [time, fill, mix, pause] = self.transport.get();
        let target = if playing { 0. } else { 1. };
        let mut pause = ease(pause, &mut self.pause_lead, target, 2. * dt / 0.095);
        // End the asymptotic tail at sub-pixel precision so Rune can sleep.
        if (target - pause).abs() < 0.001 && (target - self.pause_lead).abs() < 0.001 {
            self.pause_lead = target;
            pause = target;
        }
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
        // Morph directly from the last spectrum. Releasing every band here
        // would pull the dots to the centre before they reached their bars.
        if !playing {
            return;
        }
        // Keep each dot assigned to the same bar until the pause morph has
        // fully reversed. The loading highlight runs on its own clock.
        if pause == 0. {
            self.rotation = (self.rotation + dt * mix / TURN_SECONDS).fract();
        }
        let input = self
            .sample
            .get()
            .filter(|(t, _)| !waiting && now - t < 0.2)
            .map_or(Spectrum::default(), |(_, bands)| bands);
        self.envelope.advance(dt, input);
        self.publish();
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
    fn each_band_moves_one_dot_and_its_pool_fades_more_slowly() {
        for band in 0..muswag_library::player::BAND_COUNT {
            let pool = band / 4;
            let mut env = Envelope::default();
            let mut hit = Spectrum::default();
            hit[band] = 1.;
            env.advance(0.06, hit);
            assert!((0.05..0.25).contains(&env.pools[pool]));
            let first = env.dots[band];
            assert!(first > 0.75);
            assert_eq!(env.dots.iter().filter(|&&v| v > 0.).count(), 1);
            env.advance(0.14, Spectrum::default());
            let peak = env.pools[pool];
            assert!(peak > 0.4);
            assert!(env.dots[band] < first);
            assert_eq!(env.pools.iter().filter(|&&v| v > 0.).count(), 1);
            env.advance(0.25, Spectrum::default());
            env.advance(0.25, Spectrum::default());
            assert!(env.pools[pool] > 0. && env.pools[pool] < peak);
            assert!(env.dots[band] < 0.02);
        }
    }

    #[test]
    fn ring_turns_once_in_24_seconds_and_waits_for_the_pause_morph() {
        let mut indicator = Indicator::default();
        indicator.advance(0., true, false, None);
        for i in 1..=97 {
            indicator.advance(i as f64 * 0.25, true, false, None);
            assert!((indicator.rotation - (i as f32 / 96.).fract()).abs() < 1e-5);
        }
        let angle = indicator.rotation;
        indicator.advance(24.4, false, false, None);
        indicator.advance(24.5, true, false, None);
        assert_eq!(indicator.rotation, angle);
        indicator.advance(24.75, true, false, None);
        indicator.advance(25., true, false, None);
        assert!(indicator.rotation > angle);
    }

    #[test]
    fn instant_loads_still_sweep_for_300_ms() {
        let mut indicator = Indicator::default();
        indicator.new_track(true);
        for (time, fraction) in [(0., 0.), (0.15, 0.5), (0.29, 0.29 / 0.30), (0.30, 1.)] {
            indicator.advance(time, true, false, None);
            assert!((indicator.transport.get()[1] - fraction).abs() < 1e-5);
        }
        indicator.start_buffering(4.);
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
    fn pause_eases_from_the_last_spectrum_and_reverses_smoothly() {
        let mut indicator = Indicator::default();
        indicator.advance(0., true, false, None);
        let mut input = Spectrum::default();
        input[2] = 1.;
        indicator.sample.set(Some((0.05, input)));
        indicator.advance(0.05, true, false, None);
        let initial = indicator.envelope.dots;
        assert!(initial[2] > 0.5);
        let mut previous = 0.;
        let mut steps = Vec::new();
        for tick in 1..=6 {
            indicator.advance(0.05 + tick as f64 * 0.04, false, false, None);
            assert_eq!(indicator.envelope.dots, initial);
            let pause = indicator.transport.get()[3];
            steps.push(pause - previous);
            previous = pause;
        }
        assert!(steps[0] < steps[1] && steps[1] > steps[5] * 5.);
        indicator.advance(0.31, true, false, None);
        assert!(indicator.transport.get()[3] < previous);
        for t in [0.51, 0.71, 0.91] {
            indicator.advance(t, false, false, None);
        }
        assert!(indicator.paused());
        let frozen = indicator.transport.get();
        indicator.suspend(false);
        indicator.advance(60., true, false, None);
        assert_eq!(indicator.transport.get(), frozen);
        indicator.advance(60.08, true, false, None);
        let [time, fill, _, pause] = indicator.transport.get();
        assert!(time > frozen[0] && time < frozen[0] + 0.08);
        assert_eq!(fill, 1.);
        assert!((0.3..0.7).contains(&pause));
    }
}
