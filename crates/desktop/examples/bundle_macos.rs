//! Package the adjacent executable. CI signs the separate canary app after bundling.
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
    let (name, channel, version, build) = match option_env!("MUSWAG_CANARY_VERSION") {
        Some(canary) => {
            ensure!(!cfg!(debug_assertions), "Canaries require a release build");
            let (version, build) = canary
                .split_once("-canary.")
                .context("Invalid canary version")?;
            build.parse::<u32>()?;
            ("muswag Canary", "canary", version, build)
        }
        None => (
            "muswag",
            "preview",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_VERSION"),
        ),
    };
    let bundle = target.join(format!("{name}.app/Contents"));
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
            .replace("@NAME@", name)
            .replace("@CHANNEL@", channel)
            .replace("@VERSION@", version)
            .replace("@BUILD@", build),
    )?;
    fs::copy(source, bin.join("muswag.new"))?;
    fs::rename(bin.join("muswag.new"), bin.join("muswag"))?;
    println!("{}", bundle.parent().unwrap().display());
    Ok(())
}
