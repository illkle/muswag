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
        Ok(element.unwrap())
    }

    pub fn click(&mut self, id: &str) -> Result<()> {
        self.wait(&format!("id:{id}"))?;
        self.send(&format!("click id:{id}"))
            .with_context(|| format!("clicking {id}"))?;
        Ok(())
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
