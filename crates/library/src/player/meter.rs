//! mpv's audio output stays on the first branch. Only the analysis branch
//! is downmixed and resampled. It sends five RMS readings every 40 ms.
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    thread,
};

pub(super) const TAP: &str = concat!(
    "@meter:lavfi=[asplit=2[out][s];[s]",
    "aformat=channel_layouts=mono,aresample=24000,asetnsamples=n=960:p=0,",
    "acrossover=split=125 400 1500 5000:order=4th[b0][b1][b2][b3][b4];",
    "[b0][b1][b2][b3][b4]join=inputs=5:channel_layout=5.0:",
    "map=0.0-FL|1.0-FR|2.0-FC|3.0-BL|4.0-BR,",
    "astats=metadata=1:reset=1:measure_perchannel=RMS_level:measure_overall=none,",
    "ametadata=mode=print:direct=1:file=-,anullsink]:o=[threads=1]"
);

// Probe the actual graph on a short synthetic tone during engine discovery.
// A build missing a filter must still be usable for ordinary playback.
pub(crate) fn supported(path: &Path) -> bool {
    let mut cmd = Command::new(path);
    cmd.args([
        "--no-config",
        "--no-terminal",
        "--no-video",
        "--no-ytdl",
        "--audio-display=no",
        "--ao=null",
        "--ao-null-untimed=yes",
        "--untimed",
    ])
    .arg(format!("--af={TAP}"))
    .arg("av://lavfi:sine=frequency=900:duration=0.25");
    let mut parser = Parser::default();
    crate::engine::output(cmd).is_ok_and(|out| {
        out.lines()
            .filter_map(|line| parser.line(line))
            .any(|f| f.levels[2] > 0.)
    })
}

#[derive(Default, Clone, Copy)]
struct Frame {
    pts: f64,
    levels: [f32; 5],
}

#[derive(Default)]
struct Parser {
    frame: Frame,
    seen: u8,
}

impl Parser {
    fn line(&mut self, line: &str) -> Option<Frame> {
        if line.starts_with("frame:") {
            self.seen = 0;
            let pts = line
                .split_once("pts_time:")?
                .1
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()?;
            if pts.is_finite() {
                self.frame.pts = pts;
                self.seen = 1;
            }
            return None;
        }
        let (channel, db) = line
            .strip_prefix("lavfi.astats.")?
            .split_once(".RMS_level=")?;
        let channel = channel
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=5).contains(n))?;
        let i = channel - 1;
        let db = db.trim().parse::<f32>().ok()?;
        self.frame.levels[i] = if db.is_finite() {
            ((db + 55. + 2. * i as f32) / 52.).clamp(0., 1.)
        } else {
            0.
        };
        self.seen |= 1 << channel;
        if self.seen == 0b111111 {
            self.seen = 0;
            return Some(self.frame);
        }
        None
    }
}

// The audio driver can buffer hundreds of milliseconds. Present the frame
// at time-pos, never the newest decoded one. Bound memory even on a stall.
#[derive(Default)]
struct Timeline(VecDeque<Frame>);

impl Timeline {
    fn push(&mut self, mut frame: Frame) {
        if let Some(last) = self.0.back() {
            if frame.pts <= last.pts || frame.pts - last.pts > 0.1 {
                self.0.clear();
            } else {
                for (value, prev) in frame.levels.iter_mut().zip(last.levels) {
                    *value = value.max(prev * 0.74);
                }
            }
        }
        if self.0.len() == 64 {
            self.0.pop_front();
        }
        self.0.push_back(frame);
    }

    fn at(&self, pos: f64) -> [f32; 5] {
        let n = self.0.partition_point(|f| f.pts <= pos);
        if n == 0 {
            return [0.; 5];
        }
        let a = self.0[n - 1];
        let age = pos - a.pts;
        if age > 0.1 {
            return [0.; 5];
        }
        let Some(b) = self.0.get(n) else {
            return a.levels;
        };
        let t = (age / (b.pts - a.pts)) as f32;
        std::array::from_fn(|i| a.levels[i] + t * (b.levels[i] - a.levels[i]))
    }
}

#[derive(Default)]
pub(super) struct Meter {
    frames: Arc<Mutex<Option<Timeline>>>,
    pub enabled: bool,
}

impl Meter {
    pub fn drain(input: impl Read + Send + 'static) -> Self {
        let meter = Self::default();
        let frames = meter.frames.clone();
        // Always drain stdout independently of IPC and UI to avoid blocking mpv.
        thread::spawn(move || {
            let mut parser = Parser::default();
            let mut reader = BufReader::new(input);
            let mut line = Vec::new();
            while let Ok(1..) = reader.read_until(b'\n', &mut line) {
                if let Ok(text) = std::str::from_utf8(&line)
                    && let Some(frame) = parser.line(text)
                    && let Some(timeline) = frames.lock().unwrap().as_mut()
                {
                    timeline.push(frame);
                }
                line.clear();
            }
        });
        meter
    }

    pub fn reset(&self) {
        *self.frames.lock().unwrap() = self.enabled.then(Timeline::default);
    }

    pub fn at(&self, pos: f64) -> [f32; 5] {
        if !self.enabled {
            return [0.; 5];
        }
        self.frames
            .lock()
            .unwrap()
            .as_ref()
            .map_or([0.; 5], |t| t.at(pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_frames_and_finite_levels() {
        let mut p = Parser::default();
        p.line("frame:2 pts:960 pts_time:0.04");
        p.line("lavfi.astats.5.RMS_level=0");
        p.line("frame:3 pts:1920 pts_time:0.08");
        for (i, db) in ["-inf", "nan", "-20", "0"].iter().enumerate() {
            assert!(
                p.line(&format!("lavfi.astats.{}.RMS_level={db}", i + 1))
                    .is_none()
            );
        }
        let f = p.line("lavfi.astats.5.RMS_level=-90").unwrap();
        assert_eq!(f.pts, 0.08);
        assert_eq!(f.levels, [0., 0., 39. / 52., 1., 0.]);
    }

    #[test]
    fn follows_clock_expires_and_resets_on_discontinuities() {
        let mut t = Timeline::default();
        let frame = |pts, level| Frame {
            pts,
            levels: [level; 5],
        };
        t.push(frame(0., 0.));
        t.push(frame(0.04, 1.));
        t.push(frame(0.08, 0.));
        assert_eq!(t.at(0.02), [0.5; 5]);
        assert_eq!(t.at(0.08), [0.74; 5]);
        assert_eq!(t.at(0.3), [0.; 5]);
        t.push(frame(5., 0.));
        assert_eq!(t.at(5.), [0.; 5]);
        t.push(frame(0., 1.));
        assert_eq!(t.0.len(), 1);
        for n in 1..100 {
            t.push(frame(n as f64 * 0.04, 1.));
        }
        assert_eq!(t.0.len(), 64);
        assert_eq!(t.at(0.), [0.; 5]);
    }
}
