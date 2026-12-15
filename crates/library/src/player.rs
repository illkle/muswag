//! mpv's IPC stream carries the authenticated URL privately, never in argv.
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
type Pipe = std::fs::File;

#[derive(Debug)]
pub enum Update {
    Position(f64),
    Duration(f64),
    Pause(bool),
    Ended,
    Error,
    Exited,
}
pub struct Player {
    child: Child,
    pipe: Pipe,
}

#[cfg(unix)]
fn spawn(cmd: &mut Command) -> Result<(Child, Pipe)> {
    let (parent, child) = Pipe::pair()?;
    let fd: std::os::fd::OwnedFd = child.into();
    let process = cmd
        .stdin(Stdio::from(fd))
        .arg("--input-ipc-client=fd://0")
        .spawn()?;
    Ok((process, parent))
}
#[cfg(windows)]
fn spawn(cmd: &mut Command) -> Result<(Child, Pipe)> {
    use std::{fs::OpenOptions, os::windows::process::CommandExt, time::Duration};
    let pipe = format!(r"\\.\pipe\muswag-{:032x}", rand::random::<u128>());
    let mut child = cmd
        .creation_flags(0x08000000)
        .arg(format!("--input-ipc-server={pipe}"))
        .spawn()?;
    for _ in 0..100 {
        if let Ok(file) = OpenOptions::new().read(true).write(true).open(&pipe) {
            return Ok((child, file));
        }
        if child.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    let _ = child.kill();
    let _ = child.wait();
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
        let path = std::env::var_os("MUSWAG_MPV").unwrap_or_else(|| {
            if !executable.is_empty() {
                return executable.into();
            }
            #[cfg(target_os = "macos")]
            for p in ["/opt/homebrew/bin/mpv", "/usr/local/bin/mpv"] {
                if std::path::Path::new(p).exists() {
                    return p.into();
                }
            }
            "mpv".into()
        });
        let mut cmd = Command::new(path);
        cmd.args([
            "--no-config",
            "--idle=yes",
            "--no-video",
            "--no-terminal",
            "--no-ytdl",
            "--audio-display=no",
            "--gapless-audio=weak",
            "--prefetch-playlist=yes",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        if audio == "null" {
            cmd.arg("--ao=null");
        } else if !audio.is_empty() {
            cmd.arg(format!("--audio-device={audio}"));
        }
        let (child, pipe) =
            spawn(&mut cmd).context("Could not start mpv. Install mpv or set MUSWAG_MPV")?;
        let mut player = Self { child, pipe };
        let reader = BufReader::new(player.pipe.try_clone()?);
        thread::spawn(move || {
            for line in reader.lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let data = &v["data"];
                if v["error"].as_str().is_some_and(|e| e != "success") && v["request_id"] == 1 {
                    notify(Update::Error);
                    continue;
                }
                match v["event"].as_str() {
                    Some("property-change") => match v["name"].as_str() {
                        Some("time-pos") => {
                            if let Some(pos) = data.as_f64() {
                                notify(Update::Position(pos))
                            }
                        }
                        Some("duration") => {
                            if let Some(n) = data.as_f64() {
                                notify(Update::Duration(n))
                            }
                        }
                        Some("pause") => {
                            if let Some(p) = data.as_bool() {
                                notify(Update::Pause(p))
                            }
                        }
                        _ => (),
                    },
                    Some("end-file") => match v["reason"].as_str() {
                        Some("eof") => notify(Update::Ended),
                        Some("error") => notify(Update::Error),
                        _ => (),
                    },
                    _ => (),
                }
            }
            notify(Update::Exited);
        });
        for (n, key) in ["time-pos", "duration", "pause"].iter().enumerate() {
            player.command(json!(["observe_property", n, key]))?;
        }
        Ok(player)
    }
    fn command(&mut self, cmd: Value) -> Result<()> {
        writeln!(self.pipe, "{}", json!({"command":cmd})).context("mpv disconnected")
    }
    pub fn load(&mut self, url: &str, start: f64) -> Result<()> {
        if !start.is_finite() || start < 0. {
            bail!("Invalid playback position")
        }
        let request = json!({"request_id":1,"command":["loadfile",url,"replace",-1,{"start":start.to_string()}]});
        writeln!(self.pipe, "{request}").context("mpv disconnected")?;
        self.pause(false)
    }
    /// Keep a single successor in mpv. On EOF it opens this stream itself.
    pub fn prefetch(&mut self, url: Option<&str>) -> Result<()> {
        self.command(json!(["playlist-clear"]))?;
        if let Some(url) = url {
            self.command(json!(["loadfile", url, "append"]))?
        }
        Ok(())
    }
    pub fn pause(&mut self, paused: bool) -> Result<()> {
        self.command(json!(["set_property", "pause", paused]))
    }
    pub fn seek(&mut self, seconds: f64) -> Result<()> {
        self.command(json!(["seek", seconds, "absolute+exact"]))
    }
    pub fn volume(&mut self, percent: u8, muted: bool) -> Result<()> {
        self.command(json!(["set_property", "volume", percent.min(100)]))?;
        self.command(json!(["set_property", "mute", muted]))
    }
    pub fn stop(&mut self) -> Result<()> {
        self.command(json!(["stop"]))
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
                    ended += 1;
                    if ended == 2 {
                        break;
                    }
                }
                Update::Error | Update::Exited => bail!("mpv failed to play generated audio"),
                _ => (),
            }
        }
        assert!(playing);
        Ok(())
    }
}
