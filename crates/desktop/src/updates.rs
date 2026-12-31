//! Local builds never consult the feed or replace an executable.
use super::{Music, Tx};
use anyhow::{Context, Result, ensure};
use ring::{digest, signature};
use semver::Version;
#[cfg(any(windows, target_os = "macos"))]
use std::path::Path;
use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub const INSTALLED_VERSION: Option<&str> = match option_env!("MUSWAG_RELEASE_VERSION") {
    Some(version) => Some(version),
    None => option_env!("MUSWAG_NIGHTLY_VERSION"),
};
const LATEST: &str = "https://api.github.com/repos/illkle/muswag/releases/latest";
const RELEASES: &str = "https://api.github.com/repos/illkle/muswag/releases?per_page=30";
const DOWNLOAD: &str = "https://github.com/illkle/muswag/releases/download";

pub enum Status {
    Local,
    Checking,
    Downloading {
        version: String,
        received: u64,
        total: Option<u64>,
    },
    Verifying(String),
    Current,
    Failed(String),
    Ready(String, Option<Package>),
}

impl Status {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Ready(..))
    }

    pub fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Verifying(_)
        )
    }
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
    draft: bool,
}

fn newest(feed: &[Release], installed: &Version) -> Option<Version> {
    let nightly = !installed.pre.is_empty();
    feed.iter()
        .filter(|r| !r.draft && r.prerelease == nightly)
        .filter_map(|r| Version::parse(r.tag_name.strip_prefix('v')?).ok())
        .filter(|v| v.build.is_empty() && v > installed)
        .filter(|v| {
            if nightly {
                v.pre.starts_with("nightly.")
            } else {
                v.pre.is_empty()
            }
        })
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

fn download(
    body: &mut ureq::Body,
    version: &str,
    report: &mut impl FnMut(Status),
) -> Result<Vec<u8>> {
    const LIMIT: u64 = 128 * 1024 * 1024;
    let total = body.content_length().filter(|&n| n > 0);
    ensure!(total.is_none_or(|n| n <= LIMIT), "Update exceeds 128 MB");
    let mut reader = body.with_config().limit(LIMIT).reader();
    let mut bytes = Vec::with_capacity(total.unwrap_or_default() as usize);
    let mut buffer = [0; 64 * 1024];
    let mut progress = |received| {
        report(Status::Downloading {
            version: version.into(),
            received,
            total,
        })
    };
    progress(0);
    let mut last = Instant::now();
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
        // A fast connection can deliver thousands of chunks per second.
        if last.elapsed() >= Duration::from_millis(50) {
            progress(bytes.len() as u64);
            last = Instant::now();
        }
    }
    ensure!(
        total.is_none_or(|n| n == bytes.len() as u64),
        "Incomplete update download"
    );
    progress(bytes.len() as u64);
    Ok(bytes)
}

fn check(installed: &str, mut report: impl FnMut(Status)) -> Result<Option<(String, Package)>> {
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let installed = Version::parse(installed)?;
    // A long stretch of nightlies can push stable off the first page.
    let feed: Vec<Release> = if installed.pre.is_empty() {
        vec![serde_json::from_slice(&get(&agent, LATEST, 2_000_000)?)?]
    } else {
        serde_json::from_slice(&get(&agent, RELEASES, 2_000_000)?)?
    };
    let Some(version) = newest(&feed, &installed) else {
        return Ok(None);
    };
    let base = format!("{DOWNLOAD}/v{version}");
    let name = filename(&version);
    let sums = get(&agent, &format!("{base}/SHA256SUMS"), 16384)?;
    let sig = get(&agent, &format!("{base}/SHA256SUMS.sig"), 1024)?;
    let hash = authenticated_hash(&name, &sums, &sig)?;
    let version = version.to_string();
    report(Status::Downloading {
        version: version.clone(),
        received: 0,
        total: None,
    });
    let mut response = agent
        .get(format!("{base}/{name}"))
        .header("User-Agent", "muswag-desktop")
        .call()?;
    let bytes = download(response.body_mut(), &version, &mut report)?;
    report(Status::Verifying(version.clone()));
    let package = stage(&name, &bytes, hash)?;
    Ok(Some((version, package)))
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

#[cfg(windows)]
fn update_root() -> PathBuf {
    std::env::temp_dir().join("muswag-updates")
}

#[cfg(windows)]
fn local_directory(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}

/// The marker singles out the installer handed to NSIS. Another instance
/// may still be verifying an unmarked package or waiting for exit.
#[cfg(windows)]
fn clean_installers(root: &Path) -> std::io::Result<bool> {
    if !local_directory(root) {
        return Ok(false);
    }
    let mut busy = false;
    for dir in fs::read_dir(root)?.flatten() {
        let path = dir.path();
        if !local_directory(&path) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let marker = entry.path();
            let Some(name) = marker.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if marker.extension().is_none_or(|ext| ext != "launched")
                || !name.starts_with("muswag-Setup-")
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            // Windows denies deletion while NSIS is running. Leave the marker
            // in that case, including on a fast --force-run restart.
            if let Err(e) = fs::remove_file(marker.with_extension("exe"))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                busy = true;
                continue;
            }
            let _ = fs::remove_file(marker);
            let _ = fs::remove_dir(&path);
        }
    }
    Ok(busy)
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
    let dir = {
        let root = update_root();
        fs::create_dir_all(&root)?;
        ensure!(local_directory(&root), "Invalid update directory");
        TempDir::new_in(root)?
    };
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
            // Prevent a concurrent launch from cleaning up between marking
            // this package and NSIS acquiring its own executable handle.
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
            let _guard = fs::File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&self.file)?;
            fs::File::create_new(self.file.with_extension("launched"))?;
            installer.spawn()?;
            // NSIS must outlive the exiting process.
            let _ = self.dir.keep();
        }
        #[cfg(target_os = "linux")]
        if let Some(target) = self.target {
            fs::rename(&self.file, &target)?;
            if restart {
                // Rune's default relaunch uses current_exe(), which is inside the
                // old AppImage mount. Start the new image with Rune's exit barrier.
                Command::new(target)
                    .env_remove("APPDIR")
                    .env_remove("APPIMAGE")
                    .env_remove("RUNE_INSTANCE_HANDED")
                    .env_remove("RUNE_INSPECT_SOCKET")
                    .env_remove("RUNE_INSPECT_BACKGROUND")
                    .env("RUNE_RELAUNCH_AFTER", std::process::id().to_string())
                    .spawn()?;
            }
        } else if restart {
            Command::new("xdg-open").arg(&self.file).spawn()?;
            let _ = self.dir.keep();
        }
        Ok(())
    }
}

impl Music {
    pub fn check_updates(&mut self) {
        let Some(installed) = INSTALLED_VERSION else {
            return;
        };
        self.updates = Status::Checking;
        let handle = self.handle.clone();
        let worker = std::thread::Builder::new()
            .name("muswag-update".into())
            .spawn(move || {
                let publish = |status| {
                    handle.update_if(move |s, tx| {
                        s.updates = status;
                        // Only the ready notification reaches the library sidebar.
                        if s.m.settings.is_none() && !s.updates.ready() {
                            return false;
                        }
                        tx.instant();
                        true
                    });
                };
                #[cfg(windows)]
                for _ in 0..10 {
                    if !clean_installers(&update_root()).unwrap_or(false) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
                let result = check(installed, &publish);
                publish(match result {
                    Ok(None) => Status::Current,
                    Err(error) => Status::Failed(error.to_string()),
                    Ok(Some((version, package))) => Status::Ready(version, Some(package)),
                });
            });
        if let Err(error) = worker {
            self.updates = Status::Failed(error.to_string());
        }
    }
    pub fn update_now(&mut self, tx: &mut Tx) {
        if let Status::Ready(_, pending) = &mut self.updates {
            let Some(package) = pending.take() else {
                return;
            };
            match package.install(true) {
                Ok(()) => {
                    #[cfg(target_os = "macos")]
                    tx.relaunch();
                    #[cfg(not(target_os = "macos"))]
                    tx.quit();
                }
                Err(error) => self.updates = Status::Failed(error.to_string()),
            }
        } else if !self.updates.busy() {
            self.check_updates()
        }
    }
    pub fn install_on_quit(&mut self, _: &mut Tx) {
        if let Status::Ready(_, pending) = &mut self.updates
            && let Some(package) = pending.take()
            && let Err(error) = package.install(false)
        {
            eprintln!("Update install failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_reports_actual_bytes_with_or_without_a_content_length() -> Result<()> {
        let payload = vec![42_u8; 160_000];
        for (mut body, expected) in [
            (ureq::Body::builder().data(payload.clone()), Some(160_000)),
            (
                ureq::Body::builder().reader(std::io::Cursor::new(payload.clone())),
                None,
            ),
        ] {
            let mut reports = vec![];
            let bytes = download(&mut body, "preview", &mut |status| {
                let Status::Downloading {
                    version,
                    received,
                    total,
                } = status
                else {
                    panic!()
                };
                assert_eq!(version, "preview");
                assert_eq!(total, expected);
                reports.push(received);
            })?;
            assert_eq!(bytes, payload);
            assert_eq!(reports.first(), Some(&0));
            assert_eq!(reports.last(), Some(&160_000));
            assert!(reports.is_sorted());
        }
        let mut partial = ureq::Body::builder().limit(120_000).data("truncated");
        assert!(download(&mut partial, "preview", &mut |_| {}).is_err());
        let mut oversized = ureq::Body::builder()
            .limit(128 * 1024 * 1024 + 1)
            .data("small");
        assert!(download(&mut oversized, "preview", &mut |_| panic!()).is_err());
        Ok(())
    }

    #[test]
    fn stable_rejects_drafts_prereleases_and_downgrades() -> Result<()> {
        let stable = |tag: &str| Release {
            tag_name: tag.into(),
            prerelease: false,
            draft: false,
        };
        let feed = [
            stable("v0.5.2"),
            stable("v0.6.1"),
            stable("v0.7.0-nightly.1"),
            stable("v0.7.0+local"),
            Release {
                prerelease: true,
                ..stable("v0.7.0")
            },
            Release {
                draft: true,
                ..stable("v0.8.0")
            },
        ];
        let latest = Version::parse("0.6.1")?;
        assert_eq!(
            newest(&feed, &Version::parse("0.6.0")?),
            Some(latest.clone())
        );
        assert_eq!(newest(&feed, &latest), None);
        assert_eq!(newest(&feed, &Version::parse("0.6.0-nightly.1")?), None);
        Ok(())
    }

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
            Release {
                prerelease: false,
                ..release("v0.7.0-nightly.1")
            },
            release("v0.7.0-nightly.2+local"),
            release("vbroken"),
            release("v0.7.0-canary.2"),
            release("v0.7.0"),
        ];
        let latest = newest(&feed, &Version::parse("0.5.2-nightly.20261212.74").unwrap()).unwrap();
        assert_eq!(latest.to_string(), "0.6.0-nightly.20261218.10");
        assert_eq!(newest(&feed, &latest), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a downloaded signed release in MUSWAG_UPDATE_FIXTURE"]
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
        let mut body = ureq::Body::builder().data(fs::read(&zip)?);
        let mut last = None;
        let bytes = download(&mut body, name, &mut |status| last = Some(status))?;
        assert!(
            matches!(last, Some(Status::Downloading { received, total: Some(total), .. })
            if received == total && total == bytes.len() as u64)
        );
        verify_digest(&bytes, hash)?;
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
    #[cfg(windows)]
    fn setup_cleanup_respects_running_pending_and_unrelated_files() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir()?;
        let stage = tempfile::tempdir_in(root.path())?;
        let setup = stage.path().join("muswag-Setup-0.6.0-nightly.1.exe");
        let marker = setup.with_extension("launched");
        let pending = stage.path().join("muswag-Setup-0.6.0-nightly.2.exe");
        let other = stage.path().join("other.exe");
        for file in [&setup, &pending, &other] {
            fs::write(file, "fixture")?;
        }
        fs::write(&marker, "")?;
        fs::write(other.with_extension("launched"), "")?;
        let running = fs::File::options().read(true).share_mode(3).open(&setup)?;
        assert!(clean_installers(root.path())?);
        assert!(setup.exists() && marker.exists());
        drop(running);
        assert!(!clean_installers(root.path())?);
        assert!(!setup.exists() && !marker.exists());
        assert!(pending.is_file() && other.is_file());
        assert!(other.with_extension("launched").is_file());
        Ok(())
    }

    #[test]
    fn unsigned_or_corrupt_updates_never_reach_installation() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        verify_digest(b"abc", hash).unwrap();
        let sums = format!("{hash}  muswag");
        assert!(authenticated_hash("muswag", sums.as_bytes(), &[0; 256]).is_err());
        let error = stage("muswag", b"tampered", hash)
            .err()
            .expect("bad digest accepted");
        assert_eq!(error.to_string(), "Invalid update checksum");
    }
}
