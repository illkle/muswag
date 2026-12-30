//! mpv receives the local playback URL over IPC, never in argv.
#[cfg(windows)]
mod job;
pub(crate) mod meter;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    thread,
};

#[cfg(unix)]
type Pipe = std::os::unix::net::UnixStream;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
use pipe::Pipe;

pub const BAND_COUNT: usize = 12;
/// Normalized RMS levels from low to high, measured on the analysis branch.
pub type Spectrum = [f32; BAND_COUNT];

/// Media buttons affect the player session, even while a file is being replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remote {
    Next,
    Previous,
    Toggle,
    SetPlaying(bool),
}

const MEDIA_KEYS: &[(&str, Remote)] = &[
    ("NEXT", Remote::Next),
    ("PREV", Remote::Previous),
    ("PLAY", Remote::Toggle),
    ("PAUSE", Remote::Toggle),
    ("PLAYPAUSE", Remote::Toggle),
    ("PLAYONLY", Remote::SetPlaying(true)),
    ("PAUSEONLY", Remote::SetPlaying(false)),
    ("STOP", Remote::SetPlaying(false)),
];

#[derive(Debug)]
pub enum Update {
    Position(f64),
    SeekResult(bool),
    Duration(f64),
    Pause(bool),
    Loaded,
    Buffering(bool),
    CacheFill(u8),
    /// Seekable time intervals, in seconds, for streams with no local length.
    Buffered(Vec<(f64, f64)>),
    Remote(Remote),
    Ended,
    Error,
    Exited,
}
pub struct Player {
    process: Process,
    meter: meter::Meter,
    pipe: Pipe,
    buffer: Vec<u8>,
    generation: u64,
}

struct Process {
    child: Child,
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A replacement can acknowledge before mpv finishes announcing the old
/// file's end. Keep the two streams of events separate. A prefetched successor
/// belongs to the same load generation but has its own mpv playlist entry.
#[derive(Default)]
struct Decoder {
    generation: u64,
    expected: Option<i64>,
    current: Option<i64>,
    stalled: bool,
    seeking: bool,
}
impl Decoder {
    fn decode(&mut self, message: &Value) -> Option<Update> {
        let data = &message["data"];
        // Positive request IDs select a new load generation. Seek replies
        // delimit older time-pos events without changing the current file.
        if message["request_id"] == -1 {
            return Some(Update::SeekResult(message["error"] == "success"));
        }
        if let Some(request) = message["request_id"].as_u64().filter(|n| *n > 0) {
            self.generation = request;
            self.expected = data["playlist_entry_id"].as_i64();
            self.current = None;
            self.stalled = false;
            self.seeking = false;
            return (message["error"] != "success").then_some(Update::Error);
        }
        let entry = message["playlist_entry_id"].as_i64();
        match message["event"].as_str()? {
            "client-message" => match message["args"].as_array()?.as_slice() {
                [name, key] if name == "muswag-key" => MEDIA_KEYS
                    .iter()
                    .find(|(k, _)| key == k)
                    .map(|&(_, action)| Update::Remote(action)),
                _ => None,
            },
            "start-file" if self.expected.is_none() || self.expected == entry => {
                self.expected = None;
                self.current = entry;
                self.stalled = false;
                self.seeking = false;
                Some(Update::Buffering(true))
            }
            "end-file" if entry.is_some() && self.current == entry => {
                self.current = None;
                match message["reason"].as_str()? {
                    "eof" => Some(Update::Ended),
                    "error" => Some(Update::Error),
                    _ => None,
                }
            }
            _ if self.current.is_none() => None,
            "file-loaded" => Some(Update::Loaded),
            "playback-restart" => {
                self.seeking = false;
                Some(Update::Buffering(self.stalled))
            }
            "property-change" => match message["name"].as_str()? {
                "time-pos" => data
                    .as_f64()
                    .filter(|p| p.is_finite() && *p >= 0.)
                    .map(Update::Position),
                "duration" => data
                    .as_f64()
                    .filter(|d| d.is_finite() && *d > 0.)
                    .map(Update::Duration),
                "pause" => data.as_bool().map(Update::Pause),
                "demuxer-cache-state" => {
                    let ranges = data["seekable-ranges"].as_array()?;
                    Some(Update::Buffered(
                        ranges
                            .iter()
                            .filter_map(|r| {
                                let start = r["start"].as_f64()?.max(0.);
                                let end = r["end"].as_f64()?;
                                (start < end).then_some((start, end))
                            })
                            .collect(),
                    ))
                }
                "cache-buffering-state" => data
                    .as_u64()
                    .filter(|value| *value <= 100)
                    .map(|value| Update::CacheFill(value as u8)),
                "paused-for-cache" | "seeking" => {
                    let before = self.stalled || self.seeking;
                    if message["name"] == "paused-for-cache" {
                        self.stalled = data.as_bool().unwrap_or(false);
                    } else {
                        self.seeking = data.as_bool().unwrap_or(false);
                    }
                    let buffering = self.stalled || self.seeking;
                    (before != buffering).then_some(Update::Buffering(buffering))
                }
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(unix)]
fn spawn(cmd: &mut Command) -> Result<(Process, Pipe)> {
    let (parent, child) = Pipe::pair()?;
    // A stalled child must not indefinitely block the library worker or quit.
    parent.set_write_timeout(Some(std::time::Duration::from_secs(2)))?;
    let fd: std::os::fd::OwnedFd = child.into();
    let child = cmd
        .stdin(Stdio::from(fd))
        .arg("--input-ipc-client=fd://0")
        .spawn()?;
    Ok((Process { child }, parent))
}
#[cfg(windows)]
fn spawn(cmd: &mut Command) -> Result<(Process, Pipe)> {
    use std::{os::windows::process::CommandExt, time::Duration};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let pipe = format!(r"\\.\pipe\muswag-{:032x}", rand::random::<u128>());
    let job = job::create()?;
    let child = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .arg(format!("--input-ipc-server={pipe}"))
        .spawn()?;
    let mut process = Process { child, job };
    job::assign(&process.job, &process.child)?;
    for _ in 0..100 {
        if let Ok(file) = Pipe::connect(&pipe) {
            return Ok((process, file));
        }
        if process.child.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    bail!("mpv did not open its control pipe")
}
impl Player {
    pub fn start(audio: &str, notify: impl Fn(Update) + Send + 'static) -> Result<Self> {
        Self::with_path("", audio, notify)
    }
    pub fn with_path(
        executable: &str,
        audio: &str,
        notify: impl Fn(Update) + Send + 'static,
    ) -> Result<Self> {
        Self::with_path_scoped(executable, audio, move |_, update| notify(update))
    }
    pub fn with_path_scoped(
        executable: &str,
        audio: &str,
        notify: impl Fn(u64, Update) + Send + 'static,
    ) -> Result<Self> {
        let path = if executable.is_empty() {
            crate::engine::discover("", "")?.path
        } else {
            std::path::PathBuf::from(executable)
        };
        Self::launch(Command::new(path), audio, notify)
    }

    /// When the host owns a system media session, it also owns the remote
    /// buttons. Two sessions would compete for the same headset controls.
    pub fn with_engine(
        engine: &crate::engine::Engine,
        audio: &str,
        system_controls: bool,
        notify: impl Fn(u64, Update) + Send + 'static,
    ) -> Result<Self> {
        let mut cmd = Command::new(&engine.path);
        if system_controls {
            cmd.arg("--input-media-keys=no");
            #[cfg(windows)]
            if engine.media_controls {
                cmd.arg("--media-controls=no");
            }
        }
        Self::launch(cmd, audio, notify)
    }

    fn launch(
        mut cmd: Command,
        audio: &str,
        notify: impl Fn(u64, Update) + Send + 'static,
    ) -> Result<Self> {
        cmd.args([
            "--no-config",
            "--idle=yes",
            "--no-video",
            "--no-terminal",
            "--no-ytdl",
            "--network-timeout=120",
            "--audio-display=no",
            // Audio-only playback. Avoid reading megabytes to discover
            // streams before decoding the first packet of e.g. a WAV.
            "--demuxer-lavf-probesize=65536",
            // End an interrupted local response promptly. Keeping its socket
            // alive hides a short read until the 120 second network timeout.
            "--http-header-fields=Connection: close",
            "--gapless-audio=weak",
            "--prefetch-playlist=yes",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        if audio == "null" {
            cmd.arg("--ao=null");
        } else if !audio.is_empty() {
            cmd.arg(format!("--audio-device={audio}"));
        }
        let (mut process, pipe) =
            spawn(&mut cmd).context("Could not start mpv. Install mpv or set MUSWAG_MPV")?;
        let mut player = Self {
            meter: meter::Meter::drain(process.child.stdout.take().context("Missing mpv output")?)
                .context("Cannot start mpv output reader")?,
            process,
            pipe,
            buffer: Vec::with_capacity(512),
            generation: 0,
        };
        let reader = BufReader::new(player.pipe.try_clone()?);
        thread::Builder::new()
            .name("mpv-events".into())
            .spawn(move || {
                let mut decoder = Decoder::default();
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(message) = serde_json::from_str::<Value>(&line)
                        && let Some(update) = decoder.decode(&message)
                    {
                        notify(decoder.generation, update);
                    }
                }
                notify(decoder.generation, Update::Exited);
            })
            .context("Cannot start mpv event reader")?;
        let observers = [
            "time-pos",
            "duration",
            "pause",
            "paused-for-cache",
            "cache-buffering-state",
            "demuxer-cache-state",
            "seeking",
        ]
        .iter()
        .enumerate()
        .map(|(n, key)| json!({"command":["observe_property", n, key]}));
        // macOS delivers remote commands to mpv as NEXT/PREV. Its private
        // playlist only has the gapless successor, not our history or queue.
        // Send all transport buttons through the same ordered channel. A
        // pause applied to the outgoing file would be lost between two skips.
        let bindings = MEDIA_KEYS.iter().map(|(key, _)| {
            json!({"command":["keybind",key,format!("script-message muswag-key {key}")]})
        });
        player.send(bindings.chain(observers))?;
        Ok(player)
    }
    // Each IPC message is newline-delimited. Batch related commands in order
    // so a slider move or track switch needs only one write to the pipe.
    fn send(&mut self, messages: impl IntoIterator<Item = Value>) -> Result<()> {
        self.buffer.clear();
        for message in messages {
            serde_json::to_writer(&mut self.buffer, &message)?;
            self.buffer.push(b'\n');
        }
        if let Err(error) = self.pipe.write_all(&self.buffer) {
            // A partial line cannot safely be followed by the next command.
            // Closing the child triggers the normal generation-aware recovery.
            let _ = self.process.child.kill();
            return Err(error).context("mpv disconnected");
        }
        Ok(())
    }

    fn command(&mut self, cmd: Value) -> Result<()> {
        self.send([json!({"command":cmd})])
    }
    /// Enable only after the selected engine has passed its meter probe.
    pub fn set_meter(&mut self, enabled: bool) -> Result<()> {
        if self.meter.enabled != enabled {
            self.command(if enabled {
                json!(["af", "add", meter::TAP])
            } else {
                json!(["af", "remove", "@meter"])
            })?;
            self.meter.enabled = enabled;
            self.meter.reset();
        }
        Ok(())
    }
    pub fn bands(&self, seconds: f64) -> Spectrum {
        self.meter.at(seconds)
    }
    pub fn load(&mut self, url: &str, start: f64) -> Result<()> {
        self.load_at(url, start, false)
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn load_at(&mut self, url: &str, start: f64, paused: bool) -> Result<()> {
        if !start.is_finite() || start < 0. {
            bail!("Invalid playback position")
        }
        self.meter.reset();
        self.generation += 1;
        // An explicit start=0 can cause an unnecessary seek after probing.
        let command = if start > 0. {
            json!(["loadfile",url,"replace",-1,{"start":start.to_string()}])
        } else {
            json!(["loadfile", url, "replace"])
        };
        let request = json!({"request_id":self.generation,"command":command});
        let pause = json!({"command":["set_property","pause",paused]});
        if paused {
            self.send([pause, request])
        } else {
            self.send([request, pause])
        }
    }
    /// Keep a single successor in mpv. On EOF it opens this stream itself.
    pub fn prefetch(&mut self, url: Option<&str>) -> Result<()> {
        let clear = json!({"command":["playlist-clear"]});
        if let Some(url) = url {
            self.send([clear, json!({"command":["loadfile",url,"append"]})])
        } else {
            self.send([clear])
        }
    }
    pub fn pause(&mut self, paused: bool) -> Result<()> {
        self.command(json!(["set_property", "pause", paused]))
    }
    pub fn seek(&mut self, seconds: f64) -> Result<()> {
        self.meter.reset();
        let request = json!({"request_id":-1,"command":["seek", seconds, "absolute+exact"]});
        self.send([request])
    }
    pub fn volume(&mut self, percent: u8, muted: bool) -> Result<()> {
        self.send([
            json!({"command":["set_property", "volume", percent.min(100)]}),
            json!({"command":["set_property", "mute", muted]}),
        ])
    }
    pub fn stop(&mut self) -> Result<()> {
        self.command(json!(["stop"]))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires mpv with lavfi"]
    fn live_meter_can_detach_resume_seek_and_advance() -> Result<()> {
        use std::{
            sync::mpsc,
            time::{Duration, Instant},
        };
        let engine = crate::engine::discover("", "")?;
        assert!(
            engine.supports_meter(),
            "mpv did not pass the live audio probe"
        );
        let (send, recv) = mpsc::channel();
        let mut p = Player::with_path(engine.path.to_str().unwrap(), "null", move |event| {
            let _ = send.send(event);
        })?;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("tones.wav");
        let mut wav = b"RIFF".to_vec();
        let rate = 24000_u32;
        let size = 8 * rate;
        wav.extend((size + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(rate.to_le_bytes());
        wav.extend((2 * rate).to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(size.to_le_bytes());
        for i in 0..size / 2 {
            let hz = if i < 2 * rate { 900. } else { 75. };
            let sample = (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
            wav.extend(((sample * 16000.) as i16).to_le_bytes());
        }
        std::fs::write(&file, wav)?;
        p.load(file.to_str().unwrap(), 0.)?;
        p.prefetch(Some("av://lavfi:sine=frequency=3000:duration=2"))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut stage = 0;
        let mut seek_accepted = false;
        loop {
            let event = recv.recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            match event {
                Update::SeekResult(success) => {
                    assert!(success);
                    seek_accepted = true;
                }
                Update::Position(pos) => {
                    let levels = p.bands(pos);
                    match stage {
                        0 if pos > 0.05 => {
                            assert_eq!(levels, Spectrum::default());
                            p.set_meter(true)?;
                            stage = 1;
                        }
                        1 if levels[6] > 0.7 => {
                            p.set_meter(false)?;
                            assert_eq!(p.bands(pos), Spectrum::default());
                            stage = 2;
                        }
                        2 if pos > 0.8 => {
                            assert_eq!(levels, Spectrum::default());
                            p.set_meter(true)?;
                            stage = 3;
                        }
                        3 if levels[6] > 0.7 => {
                            p.seek(3.)?;
                            assert_eq!(p.bands(pos), Spectrum::default());
                            stage = 4;
                        }
                        4 if pos >= 3. && levels[1] > 0.7 => {
                            assert!(seek_accepted);
                            assert!(levels[6] < 0.3);
                            stage = 5;
                        }
                        6 if levels[9] > 0.5 => {
                            assert!(levels[1] < 0.3);
                            return Ok(());
                        }
                        _ => (),
                    }
                }
                Update::Ended if stage == 5 => stage = 6,
                Update::Error | Update::Exited | Update::Ended => {
                    bail!("Unexpected end at meter stage {stage}")
                }
                _ => (),
            }
        }
    }

    #[test]
    fn remote_commands_are_delivered_even_during_a_replacement() {
        let mut d = Decoder::default();
        d.decode(&json!({"request_id":3,"error":"success","data":{"playlist_entry_id":7}}));
        let remote = |key| json!({"event":"client-message","args":["muswag-key", key]});
        for &(key, expected) in MEDIA_KEYS {
            assert!(
                matches!(d.decode(&remote(key)), Some(Update::Remote(action)) if action == expected)
            );
        }
        assert!(
            d.decode(&json!({"event":"client-message","args":["other","NEXT"]}))
                .is_none()
        );
        assert!(d.decode(&remote("other")).is_none());
        assert!(
            d.decode(&json!({"event":"client-message","args":[]}))
                .is_none()
        );
        assert_eq!(d.generation, 3);
        assert_eq!(d.expected, Some(7));
    }

    #[test]
    #[ignore = "requires mpv"]
    fn media_keys_request_queue_navigation_without_advancing_the_prefetch() -> Result<()> {
        use std::time::{Duration, Instant};
        let (send, recv) = std::sync::mpsc::channel();
        let mut p = Player::start("null", move |event| {
            let _ = send.send(event);
        })?;
        p.load_at("av://lavfi:anullsrc=d=30", 0., true)?;
        p.prefetch(Some("av://lavfi:anullsrc=d=20"))?;
        let deadline = Instant::now() + Duration::from_secs(8);
        let next = || recv.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        while !matches!(next()?, Update::Loaded) {}
        let keys = [
            "NEXT",
            "NEXT",
            "PREV",
            "PLAYONLY",
            "PAUSEONLY",
            "PLAY",
            "STOP",
        ];
        for key in keys {
            p.command(json!(["keypress", key]))?;
        }
        let mut commands = Vec::new();
        while commands.len() < keys.len() {
            match next()? {
                Update::Remote(key) => commands.push(key),
                Update::Loaded | Update::Ended | Update::Exited | Update::Error => {
                    bail!("Unexpected file change while handling a media key")
                }
                _ => (),
            }
        }
        assert_eq!(
            commands,
            [
                Remote::Next,
                Remote::Next,
                Remote::Previous,
                Remote::SetPlaying(true),
                Remote::SetPlaying(false),
                Remote::Toggle,
                Remote::SetPlaying(false),
            ]
        );
        Ok(())
    }

    #[test]
    fn old_stream_events_cannot_advance_replacement_and_stalls_overlap() {
        let mut d = Decoder::default();
        for entry in [1, 2] {
            d.decode(
                &json!({"request_id":entry,"error":"success","data":{"playlist_entry_id":entry}}),
            );
            assert!(
                d.decode(&json!({"event":"end-file","reason":"eof","playlist_entry_id":1}))
                    .is_none()
            );
            assert!(matches!(
                d.decode(&json!({"event":"start-file","playlist_entry_id":entry})),
                Some(Update::Buffering(true))
            ));
        }
        let fill = |n| json!({"event":"property-change","name":"cache-buffering-state","data":n});
        assert!(matches!(d.decode(&fill(42)), Some(Update::CacheFill(42))));
        assert!(d.decode(&fill(101)).is_none());
        let change = |name, data| json!({"event":"property-change","name":name,"data":data});
        assert!(matches!(
            d.decode(&change("seeking", true)),
            Some(Update::Buffering(true))
        ));
        assert!(d.decode(&change("paused-for-cache", true)).is_none());
        assert!(d.decode(&change("seeking", false)).is_none());
        assert!(matches!(
            d.decode(&change("paused-for-cache", false)),
            Some(Update::Buffering(false))
        ));
        let end = json!({"event":"end-file","playlist_entry_id":2,"reason":"eof"});
        assert!(matches!(d.decode(&end), Some(Update::Ended)));
        assert!(d.decode(&end).is_none());
        assert!(d.decode(&fill(90)).is_none());
    }
    #[test]
    #[ignore = "requires mpv"]
    fn replacing_an_opening_track_can_hold_the_successor_paused() -> Result<()> {
        let (send, recv) = std::sync::mpsc::channel();
        let mut player = Player::with_path_scoped("", "null", move |generation, update| {
            let _ = send.send((generation, update));
        })?;
        player.load("av://lavfi:sine=frequency=300:duration=2", 0.)?;
        player.load_at("av://lavfi:sine=frequency=400:duration=2", 0., true)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut loaded = false;
        let mut ready = false;
        let mut resumed = false;
        loop {
            let (generation, update) =
                recv.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))?;
            if generation != player.generation() {
                continue;
            }
            match update {
                Update::Loaded => loaded = true,
                Update::Buffering(false) if loaded && !ready => {
                    ready = true;
                    // The initial pause command preceded the load. Ask mpv for
                    // the current state once the replacement is ready.
                    player.command(json!(["observe_property", 100, "pause"]))?;
                }
                Update::Pause(paused) if ready && !resumed => {
                    assert!(paused, "replacement started playing before resume");
                    resumed = true;
                    player.pause(false)?;
                }
                Update::Position(pos) if pos > 0.1 => {
                    assert!(resumed);
                    return Ok(());
                }
                Update::Ended | Update::Error | Update::Exited => {
                    bail!("Replacement unexpectedly ended")
                }
                _ => (),
            }
        }
    }

    #[test]
    #[ignore = "requires mpv"]
    fn playback() -> Result<()> {
        let (send, recv) = std::sync::mpsc::channel();
        let mut p = Player::start("null", move |e| {
            let _ = send.send(e);
        })?;
        p.volume(20, true)?;
        p.load("av://lavfi:sine=frequency=300:duration=1", 0.)?;
        p.prefetch(Some("av://lavfi:sine=frequency=600:duration=1"))?;
        let mut ended = 0;
        let mut playing = false;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let update =
                recv.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))?;
            match update {
                Update::Position(pos) if pos > 0. => playing = true,
                Update::Ended => {
                    assert!(playing, "no progress for track {}", ended + 1);
                    playing = false;
                    ended += 1;
                    if ended == 1 {
                        p.prefetch(Some("av://lavfi:sine=frequency=900:duration=1"))?;
                    } else if ended == 3 {
                        break;
                    }
                }
                Update::Error | Update::Exited => bail!("mpv failed to play generated audio"),
                _ => (),
            }
        }
        Ok(())
    }
}
