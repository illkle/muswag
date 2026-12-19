//! Blend sustained swells and brief local impacts once per frame. The lab
//! and the playing row use the same three curves with different shading.
use super::*;
use std::f32::consts::{PI, TAU};

const POINTS: usize = 18;
const LINES: usize = 3;
// Thirteen full vec4s and a final pair leave two slots for the credit mask.
const GROUPS: usize = POINTS * LINES / 4;
type Curves = [[f32; POINTS]; LINES];

#[derive(Default)]
struct Band {
    level: f32,
    baseline: f32,
    elapsed: f32,
    sounding: bool,
    strikes: usize,
}

#[derive(Clone, Copy, Default)]
struct Strike {
    position: f32,
    force: f32,
    age: f32,
    band: usize,
}

impl Band {
    fn update(&mut self, i: usize, v: f32, dt: f32) -> Option<Strike> {
        // Compare fast changes to the local mean. A long note sustains the
        // liquid motion but shouldn't trigger repeated impacts.
        let rise = v - self.baseline;
        self.baseline += rise * (1. - (-dt / 0.11).exp());
        let tau = if v > self.level { 0.045 } else { 0.18 };
        self.level += (v - self.level) * (1. - (-dt / tau).exp());
        self.elapsed += dt;
        if rise < 0.015 {
            self.sounding = false;
        }
        if self.sounding || rise <= 0.036 || (self.strikes > 0 && self.elapsed < 0.115) {
            return None;
        }
        self.sounding = true;
        // Alternate the direction and position of the ripple on
        // successive attacks, including when a single band is isolated.
        let sign = if (self.strikes + i).is_multiple_of(2) {
            1.
        } else {
            -1.
        };
        let position = 0.5 + 0.32 * (i as f32 * 2.4 + self.strikes as f32 * 2.16 + 0.5).sin();
        self.elapsed = 0.;
        self.strikes += 1;
        Some(Strike {
            position,
            force: sign * (1. - (-5. * rise).exp()),
            band: i,
            age: 0.,
        })
    }
}

#[derive(Default)]
struct Liquid {
    phase: [f32; 5],
    heights: [f32; 5],
}

impl Liquid {
    fn step(&mut self, dt: f32, speed: f32, decay: f32, bands: &[Band; 5], curves: &mut Curves) {
        for (i, band) in bands.iter().enumerate() {
            let tau = if band.level > self.heights[i] {
                0.09
            } else {
                decay
            };
            self.heights[i] += (band.level - self.heights[i]) * (1. - (-dt / tau).exp());
            let h = self.heights[i];
            let t = (self.phase[i] + speed * dt * (0.55 + 0.21 * i as f32 + 3.8 * h)) % (TAU * 10.);
            self.phase[i] = t;
            let phase = t + 2.4 * i as f32;
            // Each band lifts a broad patch of surface. The neighbouring
            // strands have different orbits, so crests divide and merge.
            for (line, path) in curves.iter_mut().enumerate() {
                let a = phase + 0.92 * line as f32;
                let center = 0.5 + 0.36 * (0.7 * a).sin();
                let width = 0.21 - 0.018 * i as f32 + 0.04 * (1.3 * a).cos();
                for (p, point) in path.iter_mut().enumerate() {
                    let x = p as f32 / (POINTS - 1) as f32;
                    let u = (x - center) / width;
                    let bell = (-0.5 * u * u).exp();
                    *point += h * bell * (a.sin() + u * (0.6 * a).cos()) * (PI * x).sin();
                }
            }
        }
    }
}

#[derive(Default)]
struct Beats {
    impacts: [Strike; 10],
    next: usize,
}

impl Beats {
    fn strike(&mut self, hit: Strike) {
        self.impacts[self.next] = hit;
        self.next = (self.next + 1) % self.impacts.len();
    }

    fn step(&mut self, dt: f32, speed: f32, decay: f32, curves: &mut Curves) {
        for hit in &mut self.impacts {
            if hit.force == 0. {
                continue;
            }
            hit.age += dt;
            if hit.age > decay * 5. {
                hit.force = 0.;
                continue;
            }
            // A narrow attack with two smaller shoulders. Each strand
            // responds a few milliseconds later than the previous one.
            for (line, path) in curves.iter_mut().enumerate() {
                let age = (hit.age - 0.026 * line as f32).max(0.);
                let t = age * speed;
                let amp =
                    hit.force * (1. - (-t * 52.).exp()) * (-age / decay).exp() * (t * 16.).cos();
                let width = 0.062 - 0.006 * hit.band as f32 + 0.13 * t;
                let center = hit.position + (line as f32 - 1.) * (0.028 + t * 0.13);
                for (p, point) in path.iter_mut().enumerate() {
                    let x = p as f32 / (POINTS - 1) as f32;
                    let r = ((x - center) / width).powi(2);
                    *point += amp * (1. - r) * (-0.5 * r).exp();
                }
            }
        }
    }
}

#[derive(Default)]
struct Simulation {
    bands: [Band; 5],
    liquid: Liquid,
    beats: Beats,
    time: f32,
}

pub(super) struct Motion {
    simulation: Simulation,
    points: [Live<[f32; 4]>; GROUPS],
    tail: Live<[f32; 2]>,
    energy: Live<f32>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            simulation: Simulation::default(),
            points: std::array::from_fn(|_| Live::new([0.; 4])),
            tail: Live::new([0.; 2]),
            energy: Live::new(0.),
        }
    }
}

impl Motion {
    pub(super) fn reset(&mut self) {
        self.simulation = Simulation::default();
        for group in &self.points {
            group.set([0.; 4]);
        }
        self.tail.set([0.; 2]);
        self.energy.set(0.);
    }

    pub(super) fn advance(&mut self, dt: f32, input: [f32; 5], settings: [f32; 6]) {
        let [mix, gain, speed, idle, spread, decay] = settings;
        let sim = &mut self.simulation;
        for (i, band) in sim.bands.iter_mut().enumerate() {
            if let Some(hit) = band.update(i, input[i], dt) {
                sim.beats.strike(hit);
            }
        }
        self.energy
            .set(sim.bands.iter().map(|b| b.level).fold(0., f32::max));
        sim.time = (sim.time + dt) % (TAU * 10.);

        // Keep both models running at the endpoints so dragging the mix
        // never restarts a swell or loses a recent attack. The original
        // envelopes decay in 440 ms and 180 ms at the default setting.
        let mut paths = Curves::default();
        let mut hits = Curves::default();
        sim.liquid
            .step(dt, speed, decay * 0.001, &sim.bands, &mut paths);
        sim.beats
            .step(dt, speed, decay * 0.001 * (180. / 440.), &mut hits);
        let (beat, liquid) = (mix * PI / 200.).sin_cos();
        for (line, path) in paths.iter_mut().enumerate() {
            let f = line as f32 - 1.;
            for (p, y) in path.iter_mut().enumerate() {
                let x = p as f32 / (POINTS - 1) as f32;
                let rest = (PI * x).sin()
                    * (TAU * x * (1.3 + 0.2 * f) + f * 2.1).sin()
                    * (sim.time * (1.2 + 0.2 * f) + f).cos();
                let signal = 1.1 * liquid * *y + 1.7 * beat * hits[line][p];
                let v = signal * gain * 0.01 + rest * idle * 0.01;
                *y = 0.43 * (v + f * spread * 0.005).tanh();
            }
        }
        let (groups, tail) = paths.as_flattened().as_chunks::<4>();
        for (group, points) in self.points.iter().zip(groups) {
            group.set(*points);
        }
        self.tail.set([tail[0], tail[1]]);
    }

    pub(super) fn shader(
        &self,
        style: usize,
        finish: [f32; 3],
        colors: palette::Palette,
        mask: Option<&RowMask>,
        motion: bool,
    ) -> ElementShader {
        // The three integer percentages fit one exact 24-bit slot.
        let [blur, glow, brightness] = finish.map(|v| v as u32);
        let packed = (blur << 16) | (glow << 8) | brightness;
        let [a, b, c] = colors.accents.map(|v| v as f32);
        let mut shader = ElementShader::new(&*SHADER)
            .live_f32(&self.energy)
            .uniform_f32(packed as f32)
            .uniform_vec2([b, c]);
        shader = match mask {
            Some(m) => shader.live_f32(&m.title_end),
            None => shader.uniform_f32(-1.),
        };
        shader = shader
            .uniform_f32(if theme::color(BG) == BG { 0. } else { 1. })
            .uniform_f32(6. + style as f32)
            .uniform_f32(a)
            .clock(motion);
        // The last group has two heights. Use the two remaining slots
        // for the start and measured width of the artist/album column.
        for group in &self.points {
            shader = shader.live_vec4(group);
        }
        shader = shader.live_vec2(&self.tail);
        if let Some(m) = mask.filter(|m| m.column > 0.) {
            shader = shader.uniform_f32(m.column).live_f32(&m.credit_width);
        }
        shader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(lab: &Lab) -> Curves {
        std::array::from_fn(|line| {
            std::array::from_fn(|point| {
                let i = line * POINTS + point;
                if i / 4 < lab.curves.points.len() {
                    lab.curves.points[i / 4].get()[i % 4]
                } else {
                    lab.curves.tail.get()[i % 4]
                }
            })
        })
    }

    #[test]
    fn one_band_drives_three_distinct_curves_then_settles() {
        let mut lab = Lab::default();
        lab.drift.tuning[3] = 0.;
        lab.drift.tuning[4] = 0.;
        lab.drift.solo = Some(1);
        lab.advance(0., [0.; 5], false);
        lab.advance(0.1, [1., 0., 1., 1., 1.], false);
        assert_eq!(paths(&lab), Curves::default());
        for i in 1..=12 {
            lab.advance(0.1 + i as f64 * 0.01, [0.8; 5], false);
        }
        let start = paths(&lab);
        for i in 13..=60 {
            lab.advance(0.1 + i as f64 * 0.01, [0.8; 5], false);
        }
        let later = paths(&lab);
        assert_eq!(lab.curves.simulation.bands[1].strikes, 1);
        for i in 0..LINES {
            let distance = |path: &[f32; POINTS]| {
                start[i]
                    .iter()
                    .zip(path)
                    .map(|(x, y)| (x - y).abs())
                    .sum::<f32>()
            };
            assert!(distance(&start[(i + 1) % LINES]) > 0.02);
            assert!(distance(&later[i]) > 0.02);
        }
        for i in 1..=80 {
            lab.advance(0.7 + i as f64 * 0.1, [0.; 5], false);
        }
        assert!(paths(&lab).iter().flatten().all(|v| v.abs() < 1e-5));
    }

    #[test]
    fn mix_traces_both_models_and_the_library_ignores_solo() {
        let sample = |mix| {
            let mut lab = Lab::default();
            lab.drift.library = true;
            lab.drift.selected = 0;
            lab.drift.tuning[0] = mix;
            lab.drift.solo = Some(4);
            lab.advance(0., [0.; 5], true);
            for i in 1..=6 {
                lab.advance(i as f64 * 0.01, [1., 0., 0., 0., 0.], true);
            }
            assert!(lab.curves.energy.get() > 0.);
            paths(&lab)
        };
        let liquid = sample(0.);
        let beats = sample(100.);
        let blend = sample(25.);
        for source in [liquid, beats] {
            assert!(
                source
                    .iter()
                    .flatten()
                    .zip(blend.iter().flatten())
                    .any(|(x, y)| (x - y).abs() > 0.05)
            );
        }
    }
}
