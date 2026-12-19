//! Three different responses to the same five meter readings. All motion is
//! integrated in seconds and the GPU only interpolates the resulting curves.
use super::*;
use std::f32::consts::{PI, TAU};

const POINTS: usize = 18;
const HARMONICS: usize = 8;
const LINES: usize = 3;
// The shader has 16 vec4 slots. Two are reserved for input and mode.
const GROUPS: usize = (POINTS * LINES).div_ceil(4);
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
        // liquid motion but shouldn't pluck the string on every UI frame.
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
        // Alternate sides of the string and vary the contact point on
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

#[derive(Clone, Copy, Default)]
struct Resonance {
    displacement: f32,
    velocity: f32,
}

#[derive(Default)]
struct Strings([[Resonance; HARMONICS]; LINES]);

impl Strings {
    fn pluck(&mut self, hit: Strike) {
        for (line, modes) in self.0.iter_mut().enumerate() {
            let at = hit.position + (line as f32 - 1.) * 0.074;
            for (j, mode) in modes.iter_mut().enumerate() {
                let k = (j + 1) as f32;
                // Project the strike onto the natural modes of a string
                // pinned at both ends. Higher bands excite shorter bends.
                let brightness = 0.48 - 0.09 * hit.band as f32;
                let weight = (-brightness * (k - 1.)).exp() / k.sqrt();
                mode.velocity += hit.force * (k * PI * at).sin() * weight;
            }
        }
    }

    fn step(&mut self, dt: f32, speed: f32, decay: f32, curves: &mut Curves) {
        for (line, modes) in self.0.iter_mut().enumerate() {
            for (j, mode) in modes.iter_mut().enumerate() {
                let k = (j + 1) as f32;
                let angle = dt * TAU * speed * (0.77 + 0.18 * line as f32) * k;
                let (s, c) = angle.sin_cos();
                let fade = (-dt * (1. + 0.16 * k) / decay).exp();
                let Resonance {
                    displacement: y,
                    velocity: v,
                } = *mode;
                mode.displacement = fade * (y * c + v * s);
                mode.velocity = fade * (v * c - y * s);
                for (p, point) in curves[line].iter_mut().enumerate() {
                    let x = p as f32 / (POINTS - 1) as f32;
                    *point += mode.displacement * (k * PI * x).sin();
                }
            }
        }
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
    strings: Strings,
    liquid: Liquid,
    beats: Beats,
    time: f32,
}

pub(super) struct Motion {
    simulation: Simulation,
    points: [[Live<[f32; 4]>; GROUPS]; 3],
    energy: Live<f32>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            simulation: Simulation::default(),
            points: std::array::from_fn(|_| std::array::from_fn(|_| Live::new([0.; 4]))),
            energy: Live::new(0.),
        }
    }
}

impl Motion {
    pub(super) fn reset(&mut self) {
        self.simulation = Simulation::default();
        for group in self.points.iter().flatten() {
            group.set([0.; 4]);
        }
        self.energy.set(0.);
    }

    pub(super) fn advance(&mut self, dt: f32, input: [f32; 5], settings: &[[f32; 6]; 3]) {
        let sim = &mut self.simulation;
        for (i, band) in sim.bands.iter_mut().enumerate() {
            if let Some(hit) = band.update(i, input[i], dt) {
                sim.strings.pluck(hit);
                sim.beats.strike(hit);
            }
        }
        let energy = sim.bands.iter().map(|b| b.level).fold(0., f32::max);
        self.energy.set(energy);
        sim.time = (sim.time + dt) % (TAU * 10.);
        let mut curves = [Curves::default(); 3];
        let [a, b, c] = settings;
        sim.strings.step(dt, a[1], a[4] * 0.001, &mut curves[0]);
        sim.liquid
            .step(dt, b[1], b[4] * 0.001, &sim.bands, &mut curves[1]);
        sim.beats.step(dt, c[1], c[4] * 0.001, &mut curves[2]);
        for (i, paths) in curves.iter_mut().enumerate() {
            let [gain, _, spread, idle, _, _] = settings[i];
            for (line, path) in paths.iter_mut().enumerate() {
                let f = line as f32 - 1.;
                for (p, y) in path.iter_mut().enumerate() {
                    let x = p as f32 / (POINTS - 1) as f32;
                    let rest = (PI * x).sin()
                        * (TAU * x * (1.3 + 0.2 * f) + f * 2.1).sin()
                        * (sim.time * (1.2 + 0.2 * f) + f).cos();
                    let v = *y * gain * 0.01 + rest * idle * 0.01;
                    *y = 0.43 * (v + f * spread * 0.005).tanh();
                }
            }
            for (j, group) in self.points[i].iter().enumerate() {
                group.set(std::array::from_fn(|k| {
                    let n = 4 * j + k;
                    paths.as_flattened().get(n).copied().unwrap_or_default()
                }));
            }
        }
    }

    pub(super) fn shader(&self, style: usize, glow: f32, motion: bool) -> ElementShader {
        let mut shader = ElementShader::new(&*SHADER)
            .live_f32(&self.energy)
            .uniform_f32(glow * 0.01)
            .uniform_vec2([0.; 2])
            .uniform_vec4([0., 0., 6., 0.])
            .clock(motion);
        for group in &self.points[style] {
            shader = shader.live_vec4(group);
        }
        shader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(lab: &Lab) -> [Curves; 3] {
        std::array::from_fn(|style| {
            let groups = &lab.curves.points[style];
            std::array::from_fn(|line| {
                std::array::from_fn(|point| {
                    let i = line * POINTS + point;
                    groups[i / 4].get()[i % 4]
                })
            })
        })
    }

    #[test]
    fn one_band_drives_three_distinct_curves_then_settles() {
        let mut lab = Lab::default();
        for style in &mut lab.drift.tuning {
            style[3] = 0.; // no idle motion
        }
        lab.drift.solo = Some(1);
        lab.advance(0., [0.; 5]);
        lab.advance(0.1, [1., 0., 1., 1., 1.]);
        assert_eq!(paths(&lab), [Curves::default(); 3]);
        for i in 1..=12 {
            lab.advance(0.1 + i as f64 * 0.01, [0.8; 5]);
        }
        let attack = paths(&lab);
        for i in 13..=60 {
            lab.advance(0.1 + i as f64 * 0.01, [0.8; 5]);
        }
        assert_eq!(lab.curves.simulation.bands[1].strikes, 1);
        for (start, later) in attack.iter().zip(paths(&lab)) {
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
        }
        for i in 1..=80 {
            lab.advance(0.7 + i as f64 * 0.1, [0.; 5]);
        }
        assert!(
            paths(&lab)
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.abs() < 1e-5)
        );
    }
}
