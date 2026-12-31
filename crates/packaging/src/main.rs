//! Package a prebuilt x64 binary without rebuilding the desktop or using release keys.
mod feed;

use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use std::{env, fs, path::Path, process::Command};

const ICON: &str = "crates/desktop/icons/icon.png";

fn run(dir: &Path, program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
        .with_context(|| format!("starting {program}"))?;
    ensure!(status.success(), "{program} failed ({status})");
    Ok(())
}

fn windows(dir: &Path, input: &Path, version: &Version) -> Result<()> {
    fs::copy(input.join("muswag.exe"), dir.join("muswag.exe"))?;
    fs::copy("crates/desktop/icons/muswag.ico", dir.join("muswag.ico"))?;
    fs::write(dir.join("installer.nsi"), include_str!("../installer.nsi"))?;
    let switch = if cfg!(windows) { "/" } else { "-" };
    run(
        dir,
        "makensis",
        &[
            &format!("{switch}V2"),
            &format!("{switch}DVERSION={version}"),
            "installer.nsi",
        ],
    )?;

    let exe = format!("muswag-Setup-{version}.exe");
    feed::write(dir, version, ".yml", &[&exe])
}

fn linux(dir: &Path, input: &Path, version: &Version) -> Result<()> {
    let binary = input.join("muswag");
    let desktop = include_str!("../muswag.desktop");
    let deb = format!("muswag-{version}-amd64.deb");
    let root = dir.join("deb");
    for path in [
        "DEBIAN",
        "opt/muswag",
        "usr/share/applications",
        "usr/share/icons/hicolor/1024x1024/apps",
    ] {
        fs::create_dir_all(root.join(path))?;
    }
    fs::copy(&binary, root.join("opt/muswag/muswag"))?;
    fs::copy(
        ICON,
        root.join("usr/share/icons/hicolor/1024x1024/apps/muswag.png"),
    )?;
    fs::write(
        root.join("usr/share/applications/muswag.desktop"),
        desktop.replace("Exec=muswag", "Exec=/opt/muswag/muswag"),
    )?;
    // A nightly must sort before the corresponding stable Debian release.
    fs::write(
        root.join("DEBIAN/control"),
        include_str!("../control").replace("@VERSION@", &version.to_string().replacen('-', "~", 1)),
    )?;
    for (name, script) in [
        ("postinst", include_str!("../postinst")),
        ("prerm", include_str!("../prerm")),
    ] {
        fs::write(root.join("DEBIAN").join(name), script)?;
    }
    run(
        dir,
        "chmod",
        &["755", "deb/DEBIAN/postinst", "deb/DEBIAN/prerm"],
    )?;
    run(
        dir,
        "dpkg-deb",
        &["--build", "--root-owner-group", "deb", &deb],
    )?;

    run(dir, "dpkg-deb", &["-x", &deb, "check"])?;
    run(
        dir,
        "cmp",
        &["deb/opt/muswag/muswag", "check/opt/muswag/muswag"],
    )?;

    let image = format!("muswag-{version}-x86_64.AppImage");
    appimage(dir, &binary, desktop, &image)?;
    feed::write(dir, version, "-linux.yml", &[&image, &deb])
}

fn appimage(dir: &Path, binary: &Path, desktop: &str, image: &str) -> Result<()> {
    let app = dir.join("AppDir");
    fs::create_dir(&app)?;
    fs::copy(binary, app.join("muswag"))?;
    fs::copy(ICON, app.join("muswag.png"))?;
    fs::write(app.join("muswag.desktop"), desktop)?;
    run(&app, "ln", &["-s", "muswag", "AppRun"])?;
    run(&app, "ln", &["-s", "muswag.png", ".DirIcon"])?;
    run(
        dir,
        "mksquashfs",
        &[
            "AppDir",
            "payload",
            "-noappend",
            "-all-root",
            "-no-progress",
            "-comp",
            "zstd",
        ],
    )?;
    let path = dir.join(image);
    fs::copy("target/packaging/runtime-x86_64", &path)?;
    std::io::copy(
        &mut fs::File::open(dir.join("payload"))?,
        &mut fs::OpenOptions::new().append(true).open(&path)?,
    )?;
    run(dir, "chmod", &["755", image])
}

fn main() -> Result<()> {
    let version = Version::parse(
        &env::var("MUSWAG_RELEASE_VERSION").or_else(|_| env::var("MUSWAG_NIGHTLY_VERSION"))?,
    )?;
    ensure!(
        (version.pre.is_empty() || version.pre.starts_with("nightly.")) && version.build.is_empty(),
        "expected a stable or nightly version"
    );
    let args: Vec<_> = env::args().skip(1).collect();
    let [platform, input] = args.as_slice() else {
        bail!("usage: muswag-package <windows|linux|macos> <input-directory>");
    };
    if platform == "macos" {
        let zip = format!("muswag-{version}-arm64-mac.zip");
        let dmg = format!("muswag-{version}-arm64.dmg");
        let mut files = vec![zip.as_str()];
        if version.pre.is_empty() {
            files.push(&dmg);
        }
        return feed::write(Path::new(input), &version, "-mac.yml", &files);
    }
    fs::create_dir_all("target/packaging/dist")?;
    let stage = tempfile::tempdir_in("target/packaging")?;
    match platform.as_str() {
        "windows" => windows(stage.path(), Path::new(input), &version),
        "linux" => linux(stage.path(), Path::new(input), &version),
        _ => bail!("unsupported platform {platform}"),
    }?;
    for entry in fs::read_dir(stage.path())? {
        let entry = entry?;
        let filename = entry.file_name();
        let name = filename.to_string_lossy();
        if name.starts_with("muswag-") || name.ends_with(".yml") {
            fs::rename(
                entry.path(),
                Path::new("target/packaging/dist").join(filename),
            )?;
        }
    }
    Ok(())
}
