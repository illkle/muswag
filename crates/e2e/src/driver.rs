//! The unmodified GPUI Kit stdin protocol. No app state or test RPCs.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

pub fn until(label: &str, mut check: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check()? {
        ensure!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(75));
    }
    Ok(())
}

pub struct App {
    process: Child,
    replies: Receiver<Value>,
}

impl App {
    pub fn launch(home: &Path, import: Option<&Path>) -> Result<Self> {
        let binary =
            env::current_exe()?.with_file_name(format!("muswag{}", env::consts::EXE_SUFFIX));
        Self::start(binary.as_path(), home, import)
    }

    pub fn start(binary: &Path, home: &Path, import: Option<&Path>) -> Result<Self> {
        let mut cmd = Command::new(binary);
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().starts_with("MUSWAG_") {
                cmd.env_remove(key);
            }
        }
        if let Some(path) = import {
            cmd.env("MUSWAG_IMPORT_DB", path);
        }
        #[cfg(target_os = "linux")]
        cmd.env_remove("WAYLAND_DISPLAY")
            .env("GPUI_X11_SCALE_FACTOR", "1");
        let mut process = cmd
            .env("MUSWAG_HOME", home)
            .env("MUSWAG_AUDIO_DEVICE", "null")
            .env("GPUI_KIT_DRIVER", "stdin")
            .env("GPUI_KIT_DRIVER_SIZE", "1180x760")
            .env_remove("GPUI_KIT_DRIVER_FOREGROUND")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("build muswag with --features driver first")?;
        let stdout = process.stdout.take().unwrap();
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(reply) = serde_json::from_str::<Value>(&line)
                    && reply["ok"].is_boolean()
                    && tx.send(reply).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self { process, replies })
    }

    pub fn send(&mut self, command: &str) -> Result<Value> {
        // Commands may contain a password. Never log the arguments or replies.
        writeln!(self.process.stdin.as_mut().unwrap(), "{command}")?;
        let verb = command.split_whitespace().next().unwrap();
        let reply = self
            .replies
            .recv_timeout(Duration::from_secs(25))
            .with_context(|| {
                format!("no driver response to {verb} (check display and driver build)")
            })?;
        ensure!(reply["ok"] == true, "driver rejected {verb}");
        Ok(reply)
    }

    pub fn find(&mut self, selector: &str) -> Result<Option<Value>> {
        let result = self.send(&format!("find {selector}"))?;
        ensure!(
            result["count"] == 0 || result["count"] == 1,
            "ambiguous {selector}"
        );
        Ok((result["elements"][0]["visible"] == true).then(|| result["elements"][0].clone()))
    }

    pub fn wait(&mut self, selector: &str) -> Result<Value> {
        let mut element = None;
        until(selector, || {
            element = self.find(selector)?;
            Ok(element.is_some())
        })?;
        element.context("missing control")
    }

    pub fn click(&mut self, id: &str) -> Result<()> {
        self.wait(&format!("id:{id}"))?;
        self.send(&format!("click id:{id}"))
            .with_context(|| format!("clicking {id}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn capture(&mut self, file: &Path) -> Result<(image::RgbImage, f64)> {
        let reply = self.send(&format!("screenshot {}", serde_json::to_string(file)?))?;
        let scale = reply["scale"]
            .as_f64()
            .context("missing screenshot scale")?;
        Ok((image::open(file)?.into_rgb8(), scale))
    }

    // GPUI 0.3 implements offscreen capture for Metal but not native X11
    // windows. Read only the test process's own window in 24-bit Xvfb.
    #[cfg(target_os = "linux")]
    pub fn capture(&mut self, _file: &Path) -> Result<(image::RgbImage, f64)> {
        use x11rb::{
            connection::Connection,
            protocol::xproto::{AtomEnum, ConnectionExt, ImageFormat},
        };
        let (x, screen) = x11rb::connect(None)?;
        let root = x.setup().roots[screen].root;
        let pid = x.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
        for window in x.query_tree(root)?.reply()?.children {
            let owner = x
                .get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1)?
                .reply()?;
            if owner.value32().and_then(|mut values| values.next()) != Some(self.process.id()) {
                continue;
            }
            let size = x.get_geometry(window)?.reply()?;
            let frame = x
                .get_image(
                    ImageFormat::Z_PIXMAP,
                    window,
                    0,
                    0,
                    size.width,
                    size.height,
                    u32::MAX,
                )?
                .reply()?;
            let mut image =
                image::RgbaImage::from_raw(size.width.into(), size.height.into(), frame.data)
                    .context("expected Xvfb BGRX pixels")?;
            for p in image.pixels_mut() {
                p.0.swap(0, 2);
            }
            return Ok((image::DynamicImage::ImageRgba8(image).into_rgb8(), 1.));
        }
        anyhow::bail!("no Muswag X11 window, run with xvfb-run -a")
    }

    pub fn quit(mut self) -> Result<()> {
        self.send("quit")?;
        until("clean exit", || {
            let Some(status) = self.process.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "app exited with {status}");
            Ok(true)
        })
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
