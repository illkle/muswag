//! Exercise the real desktop process against a disposable music library.
mod driver;
#[path = "../../library/tests/server/fixture.rs"]
mod fixture;
mod network;

use anyhow::{Context, Result, ensure};
use driver::{App, until};
use muswag_library::Client;
use network::{Faults, Network};
use std::{path::Path, sync::atomic::Ordering::SeqCst, time::Instant};

fn main() -> Result<()> {
    let start = Instant::now();
    let server = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "navidrome".into());
    if server == "--bundle-smoke" {
        return bundle_smoke();
    }
    let (container, client, password) = fixture::start(&server)?;
    let network = Network::new(&client.credentials().url)?;
    let profile = tempfile::tempdir()?;
    println!(
        "{server} fixture ready in {:.2}s",
        start.elapsed().as_secs_f32()
    );
    let ui_start = Instant::now();
    let mut app = App::launch(profile.path(), None)?;
    login(
        &mut app,
        &network.url(),
        &client.credentials().username,
        &password,
    )?;
    album(&mut app)?;
    picture(&mut app, profile.path(), "dark")?;
    playback(&mut app, &network.faults).context("playback after a failed stream")?;
    playlists(app, profile.path(), &network.faults, &client)
        .context("playlist sync and queue restoration")?;
    import_and_logout(profile.path()).context("first launch from a signed login")?;
    let ui = ui_start.elapsed();
    drop(container);
    println!(
        "{server} UI {:.2}s, including fixture and cleanup {:.2}s",
        ui.as_secs_f32(),
        start.elapsed().as_secs_f32()
    );
    Ok(())
}

fn login(app: &mut App, url: &str, username: &str, password: &str) -> Result<()> {
    for (field, value) in [
        ("Server URL", url),
        ("Username", username),
        ("Password", password),
    ] {
        let selector = format!("label:'{field}'");
        app.wait(&selector)?;
        app.send(&format!("click {selector}"))?;
        app.send(&format!("type {value}"))?;
    }
    app.click("connect")?;
    app.wait("id:song-3")?;
    Ok(())
}

fn playback(app: &mut App, faults: &Faults) -> Result<()> {
    faults.fail_stream.store(true, SeqCst);
    app.click("play-album")?;
    app.wait("id:play-status-0 label:Playing")?;
    ensure!(
        !faults.fail_stream.load(SeqCst),
        "stream failure was never exercised"
    );

    app.click("control-2")?;
    app.wait("id:play-status-0 label:Paused")?;
    app.send("click label:'Playback position'")?;
    // Seek while paused. Waiting for the playhead to reach the midpoint
    // while playing would also pass if the slider ignored the click.
    until("paused seek to midpoint", || {
        let clock = app.find("id:elapsed")?;
        Ok(clock.is_some_and(|c| matches!(c["value"].as_str(), Some("0:06" | "0:07"))))
    })?;
    app.click("control-2")?;
    app.wait("id:play-status-0 label:Playing")?;
    app.click("control-3")?;
    app.wait("id:play-status-1 label:Playing")?;
    app.click("control-2")?;
    app.wait("id:play-status-1 label:Paused")?;
    println!("Passed login, search, artwork, stream retry, seek and next");
    Ok(())
}

fn playlists(mut app: App, profile: &Path, faults: &Faults, client: &Client) -> Result<()> {
    // Query the server directly, independent of the app's local and pending edits.
    let mut songs = client.sync(|_| {})?.songs;
    songs.sort_by_key(|song| song.track);
    ensure!(songs.len() == 4, "incomplete fixture");
    let order = |numbers: &[usize]| -> Result<bool> {
        let lists = client.playlists()?;
        let [mix] = lists.as_slice() else {
            return Ok(false);
        };
        Ok(mix.name == "Mix"
            && mix
                .songs
                .iter()
                .eq(numbers.iter().map(|n| &songs[n - 1].id)))
    };

    // Put Song 1 ahead of the album's natural successor (Song 3).
    app.send("click id:song-0 right")?;
    app.click("add-queue")?;
    app.click("song-0")?;
    app.send("click id:song-2 mods=shift")?;
    app.send("click id:song-0 right")?;
    app.click("new-from-selection")?;
    app.wait("label:Name")?;
    app.send("type Mix")?;
    app.click("submit")?;
    until("playlist on server", || order(&[1, 2, 3]))?;
    app.click("playlist-0")?;
    app.wait("id:delete")?;
    app.wait("id:song-2")?;
    let first = app.wait("id:song-0 label:'Song 1 by Local Artist'")?;
    // Drop above the first row midpoint, independent of row height or column layout.
    let bounds = &first["bounds"];
    let coord = |key: &str| bounds[key].as_f64().context("missing track bounds");
    let x = coord("x")? + coord("width")? * 0.5;
    let y = coord("y")? + coord("height")? * 0.2;
    app.send(&format!("drag id:song-2 {x} {y} steps=10"))?;
    until("dragged order on server", || order(&[3, 1, 2]))?;
    println!("Passed playlist creation and drag reorder");
    let pending = "label:'Changes pending'";
    until("server acknowledgement", || {
        Ok(app.find(pending)?.is_none())
    })?;
    let before = faults.rejected.load(SeqCst);
    faults.offline.store(true, SeqCst);
    app.send("click id:song-1 right")?;
    app.click("remove-tracks")?;
    until("offline edit", || {
        Ok(app.find(pending)?.is_some() && faults.rejected.load(SeqCst) > before)
    })?;
    ensure!(order(&[3, 1, 2])?, "server changed during outage");
    app.quit()?;

    let covers = faults.covers.load(SeqCst);
    ensure!(covers > 0, "expected a cold artwork request");
    let mut app = App::launch(profile, None)?;
    app.wait("id:now-playing label:'Song 2 by Local Artist'")?;
    app.click("playlist-0")?;
    app.wait("id:delete")?;
    app.wait("id:song-1 label:'Song 2 by Local Artist'")?;
    album(&mut app)?;
    picture(&mut app, profile, "light")?;
    ensure!(
        covers == faults.covers.load(SeqCst),
        "cover downloaded again"
    );
    faults.offline.store(false, SeqCst);
    app.click("control-3")?;
    app.wait("id:now-playing label:'Song 1 by Local Artist'")?;
    until("offline edit reconciled", || {
        Ok(app.find(pending)?.is_none() && order(&[3, 2])?)
    })?;
    println!("Passed offline restart, cached artwork, queue and reconciliation");
    app.quit()
}

fn import_and_logout(profile: &Path) -> Result<()> {
    let imported = tempfile::tempdir()?;
    let legacy = profile.join("muswag.db");
    let launch = || App::launch(imported.path(), Some(&legacy));
    let mut app = launch()?;
    app.wait("id:song-3")?;
    ensure!(
        app.find("id:now-playing")?.is_none(),
        "import copied the queue"
    );
    app.click("server")?;
    app.click("logout")?;
    app.click("submit")?;
    app.wait("id:connect")?;
    app.quit()?;
    let mut app = launch()?;
    app.wait("id:connect")?;
    app.quit()?;
    println!("Passed credential import, resync and logout");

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
    // The fixture is solid blue. Require a real album-sized cover (thumbnails
    // alone are too small) and a broadly light/dark surface, ignoring fonts.
    until("rendered album artwork and theme", || {
        let (image, scale) = app.capture(&file)?;
        if mode == "light" && f64::from(image.width()) / scale > 1000. {
            return Ok(false);
        }
        let mut blue = 0;
        let mut surface = 0;
        const STRIDE: usize = 16;
        for pixel in image.pixels().step_by(STRIDE) {
            let [r, g, b] = pixel.0;
            if b > 180 && g < 70 && r < 70 {
                blue += 1;
            }
            if mode == "light" && r > 195 || mode == "dark" && r < 60 {
                surface += 1;
            }
        }
        let area = image.width() * image.height() / STRIDE as u32;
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
    app.wait("id:connect")?;
    app.send("resize 900 600")?;
    let file = profile.path().join("login.png");
    let field_image = |app: &mut App| -> Result<_> {
        let field = app.wait("label:'Server URL'")?;
        let (image, scale) = app.capture(&file)?;
        let px = |key: &str| (field["bounds"][key].as_f64().unwrap_or_default() * scale) as u32;
        Ok(
            image::imageops::crop_imm(&image, px("x"), px("y"), px("width"), px("height"))
                .to_image(),
        )
    };
    app.click("field-0")?;
    app.send("type placeholder")?;
    let before = field_image(&mut app)?;
    app.send("key cmd-a")?;
    app.send("type example.invalid")?;
    ensure!(
        app.wait("label:'Server URL'")?["value"] == "example.invalid",
        "Select All did not replace the input"
    );
    // Compare the rendered input with itself on this machine. A blinking
    // caret alone can only change a couple of columns.
    let after = field_image(&mut app)?;
    let changed = before
        .pixels()
        .zip(after.pixels())
        .filter(|(a, b)| a != b)
        .count();
    ensure!(
        changed > 6 * after.height() as usize,
        "login text did not visibly change"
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
