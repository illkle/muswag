//! Rune's debug-only inspector over the child process's standard streams.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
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
        cmd.env_remove("WAYLAND_DISPLAY");
        let mut process = cmd
            .env("MUSWAG_HOME", home)
            .env("MUSWAG_AUDIO_DEVICE", "null")
            .args(["--inspect-socket", "stdin", "--inspect-background"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("build the debug muswag executable first")?;
        let stdout = process.stdout.take().unwrap();
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(reply) = serde_json::from_str::<Value>(&line)
                    && reply["jsonrpc"] == "2.0"
                    && reply["id"] == 1
                    && tx.send(reply).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self { process, replies })
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        // Only one request in flight. Input and inspector responses may contain credentials.
        let req = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        writeln!(self.process.stdin.as_mut().unwrap(), "{req}")?;
        let reply = self
            .replies
            .recv_timeout(Duration::from_secs(25))
            .with_context(|| format!("no response to {method}"))?;
        ensure!(
            reply.get("result").is_some(),
            "Rune rejected {method} ({})",
            reply["error"]["code"]
        );
        Ok(reply["result"].clone())
    }
    pub fn input(&mut self, events: Value) -> Result<()> {
        self.rpc("input", json!({"events":events}))?;
        Ok(())
    }
    pub fn type_text(&mut self, value: &str) -> Result<()> {
        self.input(json!([{"type":"type","text":value,"every":0.0}]))
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.rpc("window.resize", json!({ "width":width,"height":height }))?;
        Ok(())
    }
    pub fn find(&mut self, selector: &str) -> Result<Option<Value>> {
        let mut query = json!({});
        let (key, label) = selector.split_once("label:").unwrap_or((selector, ""));
        if let Some(key) = key.trim().strip_prefix("id:") {
            query["key"] = key.into()
        }
        let label = label.trim_matches('\'');
        if !label.is_empty() {
            query["label"] = label.into()
        }
        // Background windows may defer presentation. Await a fresh frame so the
        // query observes asynchronous server events. Park the pointer outside controls.
        self.input(json!([{"type":"move","x":1,"y":1}]))?;
        let reply = self.rpc("find", query)?;
        ensure!(reply["ambiguous"] == false, "ambiguous {selector}");
        let el = &reply["match"];
        Ok(
            (el["inert"] == false && (label.is_empty() || el["label"] == label))
                .then(|| el.clone()),
        )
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
        self.input(json!([{"type":"tap","key":id}]))
            .with_context(|| format!("clicking {id}"))?;
        Ok(())
    }

    pub fn capture(&mut self, file: &Path) -> Result<(image::RgbImage, f64)> {
        if file.exists() {
            std::fs::remove_file(file)?;
        }
        let reply = self.rpc("snap", json!({"path":file}))?;
        let scale = reply["scale"]
            .as_f64()
            .context("missing screenshot scale")?;
        Ok((image::open(file)?.into_rgb8(), scale))
    }

    pub fn quit(mut self) -> Result<()> {
        // Rune can exit before its inspector thread flushes the reply.
        // Send a JSON-RPC notification and require a clean process exit.
        let quit = json!({"jsonrpc":"2.0","method":"quit","params":{"confirm":true}});
        writeln!(self.process.stdin.as_mut().unwrap(), "{quit}")?;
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
