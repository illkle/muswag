//! Exercise the real desktop process against a disposable music library.
mod driver;
#[path = "../../library/tests/server/fixture.rs"]
mod fixture;
mod network;

use anyhow::{Result, ensure};
use driver::{App, until};
use network::Network;
use std::{path::Path, sync::atomic::Ordering::SeqCst, time::Instant};

fn main() -> Result<()> {
    let start = Instant::now();
    let server = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "navidrome".into());
    if server == "--bundle-smoke" {
        return bundle_smoke();
    }
    let (_container, client, password) = fixture::start(&server)?;
    let network = Network::new(&client.credentials().url)?;
    let profile = tempfile::tempdir()?;
    println!("fixture {server} {:.2}s", start.elapsed().as_secs_f32());
    let songs = client.sync(|_| {})?.songs;
    let ui_start = Instant::now();
    let order = |numbers: &[usize]| -> Result<bool> {
        let lists = client.playlists()?;
        Ok(lists.len() == 1
            && lists[0].name == "Mix"
            && lists[0]
                .songs
                .iter()
                .map(String::as_str)
                .eq(numbers.iter().map(|n| {
                    songs
                        .iter()
                        .find(|r| r.title == format!("Song {n}"))
                        .unwrap()
                        .id
                        .as_str()
                })))
    };
    let mut app = App::launch(profile.path(), None)?;
    for (i, value) in [
        network.url(),
        client.credentials().username.clone(),
        password,
    ]
    .iter()
    .enumerate()
    {
        app.click(&format!("field-{i}"))?;
        app.send(&format!("type {value}"))?;
    }
    app.click("connect")?;
    app.wait("id:song-3")?;
    println!("login and sync");
    album(&mut app)?;
    picture(&mut app, profile.path(), "dark")?;
    println!("album");
    network.faults.fail_stream.store(true, SeqCst);
    app.click("play-album")?;
    app.wait("id:play-status-0 label:Playing")?;
    ensure!(!network.faults.fail_stream.load(SeqCst));
    println!("play");
    app.send("click label:'Playback position'")?;
    let db = rusqlite::Connection::open_with_flags(
        profile.path().join("muswag.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    until("seek to midpoint", || {
        Ok(db
            .query_row(
                "SELECT CAST(value AS REAL) BETWEEN 6 AND 8 FROM state WHERE key='position'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(false))
    })?;
    app.click("control-3")?;
    app.wait("id:play-status-1 label:Playing")?;
    app.click("control-2")?;
    app.wait("id:play-status-1 label:Paused")?;
    println!("next");
    app.send("click id:song-0 right")?;
    app.click("add-queue")?;
    app.click("song-0")?;
    app.send("click id:song-2 mods=shift")?;
    app.send("click id:song-0 right")?;
    app.click("new-from-selection")?;
    app.wait("id:field-0")?;
    app.send("type Mix")?;
    app.click("submit")?;
    until("playlist on server", || order(&[1, 2, 3]))?;
    println!("playlist created");
    app.click("playlist-0")?;
    app.wait("id:delete")?;
    app.wait("id:song-2")?;
    let first = app.wait("id:song-0")?;
    let bounds = &first["bounds"];
    let x = bounds["x"].as_f64().unwrap() + bounds["width"].as_f64().unwrap() * 0.5;
    let y = bounds["y"].as_f64().unwrap() + bounds["height"].as_f64().unwrap() * 0.2;
    app.send(&format!("drag id:song-2 {x} {y} steps=10"))?;
    until("dragged order on server", || order(&[3, 1, 2]))?;
    println!("dragged");
    let pending = || db.query_row("SELECT count(*) FROM edits", [], |r| r.get::<_, i64>(0));
    until("server acknowledgement", || Ok(pending()? == 0))?;
    let faults = &network.faults;
    let before = faults.rejected.load(SeqCst);
    faults.offline.store(true, SeqCst);
    app.send("click id:song-1 right")?;
    app.click("remove-tracks")?;
    until("offline edit", || {
        Ok(pending()? == 1 && faults.rejected.load(SeqCst) > before)
    })?;
    ensure!(order(&[3, 1, 2])?);
    app.quit()?;
    println!("offline restart");
    let covers = faults.covers.load(SeqCst);
    ensure!(covers > 0);
    let mut app = App::launch(profile.path(), None)?;
    app.wait("id:now-playing label:'Song 2 by Local Artist'")?;
    app.click("playlist-0")?;
    app.wait("id:delete")?;
    app.wait("id:song-1 label:'Song 2 by Local Artist'")?;
    album(&mut app)?;
    picture(&mut app, profile.path(), "light")?;
    ensure!(
        covers == faults.covers.load(SeqCst),
        "cover downloaded again"
    );
    faults.offline.store(false, SeqCst);
    app.click("control-3")?;
    app.wait("id:now-playing label:'Song 1 by Local Artist'")?;
    until("offline edit reconciled", || {
        Ok(pending()? == 0 && order(&[3, 2])?)
    })?;
    println!("reconciled and queue restored");
    app.quit()?;

    let imported = tempfile::tempdir()?;
    let legacy = profile.path().join("muswag.db");
    let launch = || App::launch(imported.path(), Some(&legacy));
    let mut app = launch()?;
    app.wait("id:song-3")?;
    ensure!(app.find("id:now-playing")?.is_none());
    app.click("server")?;
    app.click("logout")?;
    app.click("submit")?;
    app.wait("id:connect")?;
    app.quit()?;
    let mut app = launch()?;
    app.wait("id:connect")?;
    app.quit()?;
    println!("import and logout");

    println!(
        "{server} UI {:.2}s, including fixture {:.2}s",
        ui_start.elapsed().as_secs_f32(),
        start.elapsed().as_secs_f32()
    );
    Ok(())
}

fn album(app: &mut App) -> Result<()> {
    app.click("search")?;
    app.send("type Fixture")?;
    app.click("hit-0")?;
    app.wait("id:play-album")?;
    app.wait("id:song-3")?;
    Ok(())
}

fn picture(app: &mut App, dir: &Path, mode: &str) -> Result<()> {
    app.click("server")?;
    app.click(mode)?;
    app.send("key escape")?;
    if mode == "light" {
        app.send("resize 960 660")?;
    }
    let file = dir.join(format!("{mode}.png"));
    until("rendered album artwork and theme", || {
        app.send(&format!("screenshot '{}'", file.display()))?;
        let image = image::open(&file)?.into_rgb8();
        let mut blue = 0;
        let mut surface = 0;
        for pixel in image.pixels() {
            let [r, g, b] = pixel.0;
            if b > 180 && g < 70 && r < 70 {
                blue += 1;
            }
            if if mode == "light" { r > 195 } else { r < 60 } {
                surface += 1;
            }
        }
        let area = image.width() * image.height();
        Ok(blue > area / 100 && surface > area / 2)
    })
}

// Run the packaged executable and exercise AppKit keyboard and pasteboard integration.
fn bundle_smoke() -> Result<()> {
    ensure!(cfg!(target_os = "macos"));
    let profile = tempfile::tempdir()?;
    let bundle = std::env::current_exe()?
        .with_file_name("muswag.app")
        .join("Contents/MacOS/muswag");
    let mut app = App::start(&bundle, profile.path(), None)?;
    app.click("field-0")?;
    app.send("type placeholder")?;
    app.send("key cmd-a")?;
    app.send("type example.invalid")?;
    ensure!(
        app.wait("label:'Server URL'")?["value"] == "example.invalid",
        "Select All did not replace the input"
    );
    // Don't overwrite a developer's clipboard.
    if std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted") {
        app.send("key cmd-a cmd-c")?;
        let copy = std::process::Command::new("pbpaste").output()?;
        ensure!(
            copy.status.success() && copy.stdout == b"example.invalid",
            "Copy did not reach the pasteboard"
        );
    }
    app.quit()
}
