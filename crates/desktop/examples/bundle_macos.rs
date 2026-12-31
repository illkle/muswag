//! Package the adjacent executable. Only the release workflow builds the production identity.
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::Path, process::Command};

fn main() -> Result<()> {
    ensure!(cfg!(target_os = "macos"), "This bundler requires macOS");
    let exe = env::current_exe()?;
    let target = exe
        .parent()
        .and_then(Path::parent)
        .context("Expected a Cargo example under target")?;
    let source = target.join("muswag");
    ensure!(source.is_file(), "Build muswag in this Cargo profile first");
    let (identifier, version, directory) =
        match option_env!("MUSWAG_RELEASE_VERSION").or(option_env!("MUSWAG_NIGHTLY_VERSION")) {
            Some(version) => {
                ensure!(
                    !cfg!(debug_assertions),
                    "Production bundles require a release build"
                );
                let parsed = semver::Version::parse(version)?;
                ensure!(
                    parsed.build.is_empty()
                        && (parsed.pre.is_empty() || parsed.pre.starts_with("nightly.")),
                    "Expected a stable or nightly version"
                );
                ("com.muswag.desktop", version, target.join("production"))
            }
            None => (
                "com.muswag.desktop.preview",
                env!("CARGO_PKG_VERSION"),
                target.to_owned(),
            ),
        };
    let bundle = directory.join("muswag.app/Contents");
    let resources = bundle.join("Resources");
    let bin = bundle.join("MacOS");
    fs::create_dir_all(&resources)?;
    fs::create_dir_all(&bin)?;
    let iconset = target.join("muswag.iconset");
    fs::create_dir_all(&iconset)?;
    let icon = image::load_from_memory(include_bytes!("../icons/icon.png"))?;
    for side in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            icon.resize_exact(
                side * scale,
                side * scale,
                image::imageops::FilterType::Lanczos3,
            )
            .save(iconset.join(format!("icon_{side}x{side}{suffix}.png")))?;
        }
    }
    ensure!(
        Command::new("iconutil")
            .args(["-c", "icns", "-o"])
            .arg(resources.join("muswag.icns"))
            .arg(iconset)
            .status()?
            .success(),
        "Could not build the app icon"
    );
    fs::write(
        bundle.join("Info.plist"),
        include_str!("../Info.plist")
            .replace("@IDENTIFIER@", identifier)
            .replace("@VERSION@", version),
    )?;
    fs::copy(source, bin.join("muswag.new"))?;
    fs::rename(bin.join("muswag.new"), bin.join("muswag"))?;
    println!("{}", bundle.parent().unwrap().display());
    Ok(())
}
