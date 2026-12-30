//! mpv discovery runs on a worker. Playback uses the exact executable we checked.
mod install;
use anyhow::{Context, Result, bail, ensure};
pub use install::{Installers, Manager};
use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Engine {
    pub path: PathBuf,
    pub version: String,
    pub source: &'static str,
    #[cfg(windows)]
    pub media_controls: bool,
}

impl Engine {
    /// Run separately from discovery so this optional check never delays playback.
    pub fn supports_meter(&self) -> bool {
        crate::player::meter::supported(&self.path)
    }
}

fn version(output: &str) -> Result<String> {
    let v = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("mpv ")?.split_whitespace().next())
        .context("The selected program did not report an mpv version")?
        .trim_start_matches('v');
    let parts = v
        .split(['-', '+'])
        .next()
        .unwrap_or_default()
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        parts.len() == 3 && parts.as_slice() >= [0, 38, 0].as_slice(),
        "Install mpv 0.38.0 or newer"
    );
    Ok(v.to_owned())
}

pub(crate) fn output(mut cmd: Command) -> Result<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start the program")?;
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.by_ref().take(65536).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "The program failed its version check");
            break;
        }
        if started.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("The program did not respond within five seconds")
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    while !reader.is_finished() {
        ensure!(
            started.elapsed() < Duration::from_secs(5),
            "Timed out reading the version"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    reader
        .join()
        .map_err(|_| anyhow::anyhow!("Could not read the version"))
}

pub fn check(path: &Path, source: &'static str) -> Result<Engine> {
    let path = if path.extension().is_some_and(|s| s == "app") {
        path.join("Contents/MacOS/mpv")
    } else {
        path.to_owned()
    };
    let mut cmd = Command::new(&path);
    cmd.arg("--version");
    let version = version(&output(cmd)?)?;
    // Probe once during discovery. Older Windows builds reject this option,
    // and starting playback should never have to wait for a second process.
    #[cfg(windows)]
    let media_controls = {
        let mut probe = Command::new(&path);
        probe.args(["--no-config", "--media-controls=no", "--version"]);
        output(probe).is_ok()
    };
    Ok(Engine {
        version,
        path,
        source,
        #[cfg(windows)]
        media_controls,
    })
}

fn locations() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(target_os = "macos")]
    {
        paths.extend(
            [
                "/opt/homebrew/bin/mpv",
                "/usr/local/bin/mpv",
                "/opt/local/bin/mpv",
                "/Applications/mpv.app/Contents/MacOS/mpv",
            ]
            .map(PathBuf::from),
        );
        if let Some(home) = env::home_dir() {
            paths.push(home.join("Applications/mpv.app/Contents/MacOS/mpv"))
        }
    }
    #[cfg(target_os = "linux")]
    {
        paths.extend(["/usr/bin/mpv", "/usr/local/bin/mpv"].map(PathBuf::from));
        if let Some(home) = env::home_dir() {
            paths.push(home.join(".local/bin/mpv"))
        }
    }
    #[cfg(windows)]
    {
        if let Some(home) = env::home_dir() {
            paths.push(home.join("scoop/shims/mpv.exe"))
        }
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            let winget = PathBuf::from(local).join("Microsoft/WinGet");
            paths.push(winget.join("Links/mpv.exe"));
            paths.push(winget.join(
                "Packages/mpv-player.mpv-CI.MSVC_Microsoft.Winget.Source_8wekyb3d8bbwe/mpv.exe",
            ));
        }
        let base =
            PathBuf::from(env::var_os("ProgramFiles").unwrap_or_else(|| "C:/Program Files".into()));
        paths.extend([
            base.join("mpv/mpv.exe"),
            base.join("MPV Player/mpv.exe"),
            PathBuf::from("C:/ProgramData/chocolatey/bin/mpv.exe"),
        ]);
    }
    paths
}

fn override_path() -> Option<std::ffi::OsString> {
    ["MUSWAG_MPV_PATH", "MUSWAG_MPV"]
        .iter()
        .filter_map(env::var_os)
        .find(|v| !v.is_empty())
}
pub fn has_override() -> bool {
    override_path().is_some()
}
pub fn discover(manual: &str, cached: &str) -> Result<Engine> {
    if let Some(path) = override_path() {
        return check(Path::new(&path), "Environment override");
    }
    if !manual.is_empty() {
        return check(Path::new(manual), "Chosen manually");
    }
    let mut candidates = vec![];
    if !cached.is_empty() {
        candidates.push((PathBuf::from(cached), "Previously detected"))
    }
    if let Some(path) = env::var_os("PATH") {
        candidates.extend(
            env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .map(|p| {
                    (
                        p.join(if cfg!(windows) { "mpv.exe" } else { "mpv" }),
                        "Found on PATH",
                    )
                }),
        );
    }
    candidates.extend(
        locations()
            .into_iter()
            .map(|p| (p, "Detected automatically")),
    );
    let mut failure = None;
    let mut seen = std::collections::HashSet::new();
    for (p, source) in candidates {
        if p.is_file() && seen.insert(p.clone()) {
            match check(&p, source) {
                Ok(e) => return Ok(e),
                Err(err) => failure = Some(err),
            }
        }
    }
    // A running app may predate a package manager's change to PATH.
    #[cfg(unix)]
    {
        let mut shell = Command::new(env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
        shell.args(["-lc", "command -v mpv"]);
        if let Ok(result) = output(shell)
            && let Some(p) = result
                .lines()
                .rev()
                .map(Path::new)
                .find(|p| p.is_absolute() && p.is_file())
        {
            return check(p, "Found on login PATH");
        }
    }
    Err(failure.unwrap_or_else(|| anyhow::anyhow!("mpv was not found")))
}

#[test]
fn accepts_version_suffixes_and_rejects_incompatible_players() {
    assert_eq!(version("mpv v0.42.0-rc1 Copyright").unwrap(), "0.42.0-rc1");
    assert!(version("mpv 0.37.9").is_err());
    assert!(version("other 0.42.0").is_err());
}
