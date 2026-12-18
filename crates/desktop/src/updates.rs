//! Nightlies only. Local builds never consult the feed or replace an executable.
use super::{Ctx, Music};
use anyhow::{Context, Result, ensure};
use ring::{digest, signature};
use semver::Version;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::{cell::RefCell, fs, path::PathBuf, process::Command, rc::Rc, time::Duration};
use tempfile::TempDir;

pub const NIGHTLY: Option<&str> = option_env!("MUSWAG_NIGHTLY_VERSION");
const RELEASES: &str = "https://api.github.com/repos/illkle/muswag/releases?per_page=30";
const DOWNLOAD: &str = "https://github.com/illkle/muswag/releases/download";

pub enum Status {
    Local,
    Checking,
    Current,
    Failed(String),
    Ready(String, Rc<RefCell<Option<Package>>>),
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
    draft: bool,
}

fn newest(feed: &[Release], installed: &Version) -> Option<Version> {
    feed.iter()
        .filter(|r| r.prerelease && !r.draft)
        .filter_map(|r| Version::parse(r.tag_name.strip_prefix('v')?).ok())
        .filter(|v| v.pre.as_str().starts_with("nightly.") && v.build.is_empty() && v > installed)
        .max()
}

fn get(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>> {
    Ok(agent
        .get(url)
        .header("User-Agent", "muswag-desktop")
        .call()?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

fn check(installed: &str) -> Result<Option<(String, Package)>> {
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let feed: Vec<Release> = serde_json::from_slice(&get(&agent, RELEASES, 2_000_000)?)?;
    let Some(version) = newest(&feed, &Version::parse(installed)?) else {
        return Ok(None);
    };
    let base = format!("{DOWNLOAD}/v{version}");
    let sums = get(&agent, &format!("{base}/SHA256SUMS"), 16384)?;
    let sig = get(&agent, &format!("{base}/SHA256SUMS.sig"), 1024)?;
    let name = filename(&version);
    let hash = authenticated_hash(&name, &sums, &sig)?;
    let bytes = get(&agent, &format!("{base}/{name}"), 128 * 1024 * 1024)?;
    let package = stage(&name, &bytes, hash)?;
    Ok(Some((version.to_string(), package)))
}

// The RSA public key is from the certificate pinned in the macOS update requirement.
// Match the entire versioned filename so a signed older release cannot be replayed.
fn authenticated_hash<'a>(name: &str, sums: &'a [u8], sig: &[u8]) -> Result<&'a str> {
    signature::UnparsedPublicKey::new(
        &signature::RSA_PKCS1_2048_8192_SHA256,
        include_bytes!("../nightly-rsa.der"),
    )
    .verify(sums, sig)
    .map_err(|_| anyhow::anyhow!("Invalid update signature"))?;
    std::str::from_utf8(sums)?
        .lines()
        .filter_map(|line| line.split_once("  "))
        .find_map(|(hash, file)| (file == name).then_some(hash))
        .context("Missing signed package")
}

fn filename(version: &Version) -> String {
    #[cfg(target_os = "macos")]
    return format!("muswag-{version}-arm64-mac.zip");
    #[cfg(windows)]
    return format!("muswag-Setup-{version}.exe");
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_some() {
        format!("muswag-{version}-x86_64.AppImage")
    } else {
        format!("muswag-{version}-amd64.deb")
    }
}

pub struct Package {
    dir: TempDir,
    file: PathBuf,
    #[cfg(unix)]
    target: Option<PathBuf>,
}

fn verify_digest(bytes: &[u8], hash: &str) -> Result<()> {
    let actual = digest::digest(&digest::SHA256, bytes);
    let actual = actual
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    ensure!(hash == actual, "Invalid update checksum");
    Ok(())
}

fn stage(name: &str, bytes: &[u8], hash: &str) -> Result<Package> {
    verify_digest(bytes, hash)?;

    #[cfg(target_os = "macos")]
    let target = {
        let exe = std::env::current_exe()?;
        ensure!(
            exe.ends_with("Contents/MacOS/muswag"),
            "Install muswag.app first"
        );
        let app = exe.ancestors().nth(3).context("No app bundle")?;
        ensure!(app.extension().is_some_and(|s| s == "app"), "No app bundle");
        Some(app.to_owned())
    };
    #[cfg(target_os = "linux")]
    let target = if let Some(path) = std::env::var_os("APPIMAGE") {
        let mount = std::env::var_os("APPDIR").context("Missing AppImage mount")?;
        ensure!(
            std::env::current_exe()?.starts_with(mount),
            "Unexpected AppImage mount"
        );
        let file = PathBuf::from(path);
        ensure!(file.is_file(), "Missing installed AppImage");
        Some(file)
    } else {
        None
    };
    #[cfg(unix)]
    let dir = {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = tempfile::Builder::new();
        builder
            .prefix(".muswag-")
            .permissions(fs::Permissions::from_mode(0o700));
        match &target {
            Some(path) => {
                ensure!(
                    path.is_absolute() && !path.is_symlink(),
                    "Invalid install path"
                );
                builder.tempdir_in(path.parent().context("No install directory")?)?
            }
            None => builder.tempdir()?,
        }
    };
    #[cfg(windows)]
    let dir = tempfile::tempdir()?;
    let file = dir.path().join(name);
    fs::write(&file, bytes)?;
    #[cfg(target_os = "macos")]
    let file = extract_mac(&file, dir.path())?;
    #[cfg(target_os = "linux")]
    if target.is_some() {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
    }
    Ok(Package {
        dir,
        file,
        #[cfg(unix)]
        target,
    })
}

#[cfg(target_os = "macos")]
fn extract_mac(zip: &Path, dir: &Path) -> Result<PathBuf> {
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(zip)
            .arg(dir)
            .status()?
            .success(),
        "Could not unpack update"
    );
    let app = dir.join("muswag.app");
    ensure!(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict",
        r#"-R=identifier "com.muswag.desktop" and certificate leaf = H"7341bdee4bfd60d3f17072be8f6a2038c67808f1""#])
        .arg(&app).status()?.success(), "Unexpected app signature");
    Ok(app)
}

#[cfg(target_os = "macos")]
fn swap_bundle(from: &Path, to: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths live through the call. Atomic exchange keeps the installed
    // app intact on failure and moves the previous bundle into the temporary dir.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

impl Package {
    fn install(self, restart: bool) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            swap_bundle(&self.file, self.target.as_ref().context("Missing bundle")?)?;
            self.dir.close().ok();
            let _ = restart;
        }
        #[cfg(windows)]
        {
            let mut installer = Command::new(&self.file);
            installer.args(["--updated", "/S"]);
            if restart {
                installer.arg("--force-run");
            }
            installer.spawn()?;
            // NSIS must outlive the exiting process.
            let _ = self.dir.keep();
        }
        #[cfg(target_os = "linux")]
        if let Some(target) = self.target {
            fs::rename(&self.file, target)?;
        } else if restart {
            Command::new("xdg-open").arg(&self.file).spawn()?;
            let _ = self.dir.keep();
        }
        Ok(())
    }
}

impl Music {
    pub fn check_updates(cx: &mut Ctx) -> Status {
        let Some(installed) = NIGHTLY else {
            return Status::Local;
        };
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(check(installed));
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Check interrupted")));
            let _ = this.update(cx, |s, cx| {
                s.updates = match result {
                    Ok(None) => Status::Current,
                    Err(error) => Status::Failed(error.to_string()),
                    Ok(Some((version, package))) => {
                        let ready = Rc::new(RefCell::new(Some(package)));
                        let pending = ready.clone();
                        // The window can close before the app quit notification.
                        gpui::App::on_app_quit(cx, move |_| {
                            if let Some(package) = pending.borrow_mut().take()
                                && let Err(error) = package.install(false)
                            {
                                eprintln!("Nightly install failed: {error}");
                            }
                            async {}
                        })
                        .detach();
                        Status::Ready(version, ready)
                    }
                };
                cx.notify()
            });
        })
        .detach();
        Status::Checking
    }

    pub fn update_now(&mut self, cx: &mut Ctx) {
        if let Status::Ready(_, pending) = &self.updates {
            let Some(package) = pending.borrow_mut().take() else {
                return;
            };
            #[cfg(unix)]
            let target = package.target.clone();
            match package.install(true) {
                Ok(()) => {
                    #[cfg(unix)]
                    if let Some(path) = target {
                        cx.set_restart_path(path);
                        cx.restart();
                        return;
                    }
                    cx.quit();
                }
                Err(error) => self.updates = Status::Failed(error.to_string()),
            }
        } else if !matches!(self.updates, Status::Checking) {
            self.updates = Self::check_updates(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_published_nightlies_are_eligible() {
        let release = |tag: &str| Release {
            tag_name: tag.into(),
            prerelease: true,
            draft: false,
        };
        let feed = [
            release("v0.6.0-nightly.20261218.9"),
            release("v0.6.0-nightly.20261218.10"),
            Release {
                draft: true,
                ..release("v0.6.0-nightly.20261219.11")
            },
            release("v0.7.0-canary.2"),
            release("v0.7.0"),
        ];
        let latest = newest(&feed, &Version::parse("0.5.2-nightly.20261212.74").unwrap()).unwrap();
        assert_eq!(latest.to_string(), "0.6.0-nightly.20261218.10");
        assert_eq!(newest(&feed, &latest), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a downloaded signed nightly in MUSWAG_UPDATE_FIXTURE"]
    fn signed_nightly_replaces_only_the_fixture() -> Result<()> {
        let root =
            PathBuf::from(std::env::var_os("MUSWAG_UPDATE_FIXTURE").context("Missing fixture")?);
        let sums = fs::read(root.join("SHA256SUMS"))?;
        let sig = fs::read(root.join("SHA256SUMS.sig"))?;
        let name = std::str::from_utf8(&sums)?
            .lines()
            .find_map(|line| {
                line.split_once("  ")
                    .map(|(_, file)| file)
                    .filter(|f| f.ends_with("-arm64-mac.zip"))
            })
            .context("Missing Mac ZIP")?;
        let hash = authenticated_hash(name, &sums, &sig)?;
        let zip = root.join(name);
        verify_digest(&fs::read(&zip)?, hash)?;
        let sandbox = tempfile::tempdir()?;
        let installed = sandbox.path().join("muswag.app");
        fs::create_dir(&installed)?;
        fs::write(installed.join("previous"), "fixture")?;
        let staging = tempfile::tempdir_in(sandbox.path())?;
        let downloaded = extract_mac(&zip, staging.path())?;
        swap_bundle(&downloaded, &installed)?;
        assert!(installed.join("Contents/MacOS/muswag").is_file());
        assert!(downloaded.join("previous").is_file());
        assert!(authenticated_hash("muswag-0.1.0-arm64-mac.zip", &sums, &sig).is_err());
        Ok(())
    }

    #[test]
    fn unsigned_or_corrupt_updates_never_reach_installation() {
        assert!(authenticated_hash("muswag", b"deadbeef  muswag", &[0; 256]).is_err());
        assert!(stage("muswag", b"tampered", "bad").is_err());
    }
}
