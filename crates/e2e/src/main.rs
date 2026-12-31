//! Exercise the real desktop process against a disposable music library.
mod driver;
#[path = "../../library/tests/server/fixture.rs"]
mod fixture;
mod network;

use anyhow::{Context, Result, ensure};
use driver::{App, until};
use muswag_library::Client;
use network::{Faults, Network};
use serde_json::json;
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
    favorites(&mut app, &network.faults, &client, profile.path())?;
    album(&mut app)?;
    picture(&mut app, profile.path(), "dark")?;
    playback(&mut app, &network.faults).context("playback after a failed stream")?;
    playlists(app, profile.path(), &network.faults, &client)
        .context("playlist sync and queue restoration")?;
    import_and_logout(profile.path()).context("first launch from a signed login")?;
    lost_replies(&client, &password).context("interrupted playlist and listen writes")?;
    let ui = ui_start.elapsed();
    drop(container);
    println!(
        "{server} UI {:.2}s, including fixture and cleanup {:.2}s",
        ui.as_secs_f32(),
        start.elapsed().as_secs_f32()
    );
    Ok(())
}

// Start with pending offline edits on disk, independent of the UI journey.
// Use the direct client to verify the server, bypassing the fault injector.
fn lost_replies(client: &Client, password: &str) -> Result<()> {
    use muswag_library::{
        Change, Credentials, Library, Playlist,
        personal::{Media, Resource},
    };
    use std::time::SystemTime;
    let network = Network::new(&client.credentials().url)?;
    let faults = &network.faults;
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.login(&Credentials::new(
        &network.url(),
        &client.credentials().username,
        password,
    )?)?;
    let data = client.sync(|_| {})?;
    let song = data
        .songs
        .iter()
        .find(|s| s.duration > 30.)
        .context("missing long track")?;
    db.replace(&data)?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?;
    db.save("synced_at", &now.as_secs())?;
    db.log_listen(&song.id, now.as_millis() as i64 - 3600000, 31.)?;
    let album = Resource::Album(song.album_id.clone());
    let observer = tempfile::tempdir()?;
    let mut reader = Library::open(observer.path(), None)?;
    let mut plays = || -> Result<i64> {
        reader.apply_personal(&album, client.personal(&album)?, 0)?;
        Ok(reader
            .counts()?
            .get(&Media::Song)
            .and_then(|v| v.get(&song.id))
            .copied()
            .unwrap_or_default())
    };
    let before = plays()?;
    let mut local = Playlist {
        id: "local-lost".into(),
        name: "Interrupted".into(),
        songs: vec![song.id.clone()],
        ..Default::default()
    };
    faults.lose_scrobble.store(true, SeqCst);
    for append in [false, true] {
        let base = append.then(|| local.clone());
        if append {
            // A second occurrence is intentional. A third would be a replay.
            local.songs.push(song.id.clone());
        }
        db.enqueue_edit(
            Change {
                base,
                local: Some(local.clone()),
                attempted: false,
            },
            None,
        )?;
        let lose = if append {
            &faults.lose_update
        } else {
            &faults.lose_create
        };
        let updates = faults.updates.load(SeqCst);
        lose.store(true, SeqCst);
        let app = App::launch(dir.path(), None)?;
        until("upstream writes completed", || {
            Ok(!lose.load(SeqCst) && !faults.lose_scrobble.load(SeqCst))
        })?;
        app.quit()?;
        let mut app = App::launch(dir.path(), None)?;
        app.wait("id:row-3")?;
        until("recovered playlist", || Ok(db.pending()?.is_empty()))?;
        app.quit()?;
        let mut matches = client
            .playlists()?
            .into_iter()
            .filter(|p| p.name == local.name);
        let saved = matches.next().context("missing recovered playlist")?;
        ensure!(
            matches.next().is_none() && saved.songs == local.songs,
            "duplicated playlist or entries"
        );
        if append {
            ensure!(
                saved.id == local.id && faults.updates.load(SeqCst) == updates + 1,
                "append retried"
            );
        }
        local = saved;
        ensure!(faults.creates.load(SeqCst) == 1, "creation retried");
        ensure!(
            db.personal_pending()?.is_empty(),
            "listen blocked user edits"
        );
        ensure!(db.diagnostics()?.len() == 1, "missing lost reply event");
        ensure!(
            faults.scrobbles.load(SeqCst) == 1 && plays()? == before + 1,
            "lost or repeated scrobble"
        );
    }
    // The exact same HTTP 502 may be generated on either side of the
    // mutation. Observe the actual play count directly on the origin.
    for (i, flag) in [&faults.gateway_before, &faults.gateway_after]
        .into_iter()
        .enumerate()
    {
        db.log_listen(
            &song.id,
            now.as_millis() as i64 - (2 - i as i64) * 1_200_000,
            31.,
        )?;
        flag.store(true, SeqCst);
        let app = App::launch(dir.path(), None)?;
        until("gateway diagnostics", || {
            let events = db.diagnostics()?;
            Ok(events.len() == i + 2 && events[0].reason == "HTTP 502 · Bad Gateway")
        })?;
        app.quit()?;
        ensure!(!flag.load(SeqCst), "missed fault injection");
        ensure!(
            faults.scrobbles.load(SeqCst) == i + 2,
            "retried 502 automatically"
        );
        ensure!(
            plays()? == before + 1 + i as i64,
            "unexpected count after 502"
        );
    }
    println!("Passed identical 502 responses before and after the origin counted a play");
    let mut app = App::launch(dir.path(), None)?;
    app.wait("id:row-3")?;
    app.click("server")?;
    app.click("diagnostics")?;
    app.wait("id:errors-day")?;
    let stats = db.diagnostic_stats()?;
    ensure!(
        stats.total == 3 && stats.last_24h == 3,
        "missing error counts"
    );
    app.click("open-log")?;
    app.wait("id:diagnostic-0")?;
    app.click("close-log")?;
    app.click("server-sync")?;
    app.click("logout")?;
    app.click("confirm-logout")?;
    app.wait("id:connect")?;
    app.quit()?;
    ensure!(
        db.credentials()?.is_none()
            && db.diagnostics()?.is_empty()
            && db.diagnostic_stats()?.total == 0,
        "logout did not clear the local session"
    );
    ensure!(
        faults.scrobbles.load(SeqCst) == 3 && plays()? == before + 2,
        "logout repeated a scrobble"
    );
    println!("Passed recovery, diagnostics and logout after lost replies");
    Ok(())
}

fn login(app: &mut App, url: &str, username: &str, password: &str) -> Result<()> {
    for (i, value) in [url, username, password].into_iter().enumerate() {
        let key = format!("field-{i}");
        let field = app.wait(&format!("id:{key}"))?;
        ensure!(
            field["secure"] == (i == 2),
            "unexpected credential field security"
        );
        app.click(&key)?;
        app.type_text(value)?;
    }
    app.click("connect")?;
    app.wait("id:row-3")?;
    Ok(())
}

fn wait_for_elapsed(
    app: &mut App,
    label: &str,
    seconds: impl std::ops::RangeBounds<u32>,
) -> Result<()> {
    until(label, || {
        // All fixture tracks are shorter than a minute.
        let elapsed = app.find("id:elapsed")?.and_then(|clock| {
            let text = clock["text"].as_str()?;
            text.strip_prefix("0:")?.parse::<u32>().ok()
        });
        Ok(elapsed.is_some_and(|t| seconds.contains(&t)))
    })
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
    app.click("seek")?;
    // Seek while paused. Waiting for the playhead to reach the midpoint
    // while playing would also pass if the slider ignored the click.
    wait_for_elapsed(app, "paused seek to midpoint", 6..=7)?;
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
    let db = muswag_library::Library::open(profile, None)?;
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

    // Put a quick hit ahead of the album's natural successor (Song 3).
    // After the offline restart the next button must still play Song 1.
    app.click("search-icon")?;
    app.type_text("Song 1")?;
    app.wait("id:hit-0")?;
    app.input(json!([{"type":"secondary-click","key":"hit-0"}]))?;
    app.click("play-next")?;
    app.input(json!([{"type":"key","name":"Escape"}]))?;
    app.click("row-0")?;
    app.input(json!([{"hold":"shift"},{"type":"tap","key":"row-2"},{"hold":"","t":0.1}]))?;
    app.input(json!([{"type":"secondary-click","key":"row-0"}]))?;
    app.click("add-to-playlist")?;
    app.click("new-from-selection")?;
    app.wait("label:Name")?;
    app.type_text("Mix")?;
    app.click("submit")?;
    until("playlist on server", || order(&[1, 2, 3]))?;
    until("created playlist acknowledgement", || {
        Ok(db.pending()?.is_empty())
    })?;
    app.click("playlist-0")?;
    app.wait("id:delete")?;
    let first = app.wait("id:row-0 label:'Song 1 by Local Artist'")?;
    let third = app.wait("id:row-2 label:'Song 3 by Local Artist'")?;
    // Drag from the title area. The row centre can be an album link.
    // Drop above the first row's midpoint to insert before it.
    let point = |node: &serde_json::Value, fraction: f64| -> Result<(f64, f64)> {
        let coord = |i: usize| node["rect"][i].as_f64().context("missing track bounds");
        Ok((
            coord(0)? + coord(2)? * 0.25,
            coord(1)? + coord(3)? * fraction,
        ))
    };
    let (x, y) = point(&third, 0.35)?;
    let (end_x, end_y) = point(&first, 0.2)?;
    app.input(json!([{"type":"drag","x":x,"y":y,"dx":end_x-x,"dy":end_y-y,"dur":0.2}]))?;
    app.wait("id:row-0 label:'Song 3 by Local Artist'")?;
    until("dragged order on server", || order(&[3, 1, 2]))?;
    println!("Passed playlist creation and drag reorder");
    until("server acknowledgement", || Ok(db.pending()?.is_empty()))?;
    // Undo must also work after the deletion has reached the server.
    app.wait("id:row-1 label:'Song 1 by Local Artist'")?;
    app.input(json!([{"type":"secondary-click","key":"row-1"}]))?;
    app.click("remove-tracks")?;
    until("synced removal", || {
        Ok(db.pending()?.is_empty() && order(&[3, 2])?)
    })?;
    app.click("undo-removal")?;
    until("synced undo", || {
        Ok(db.pending()?.is_empty() && order(&[3, 1, 2])?)
    })?;
    println!("Passed undo after playlist removal reached the server");
    // The server can acknowledge the edit before the refreshed page is presented.
    app.wait("id:row-1 label:'Song 1 by Local Artist'")?;
    let before = faults.rejected.load(SeqCst);
    faults.offline.store(true, SeqCst);
    app.input(json!([{"type":"secondary-click","key":"row-1"}]))?;
    app.click("remove-tracks")?;
    until("offline edit", || {
        Ok(!db.pending()?.is_empty() && faults.rejected.load(SeqCst) > before)
    })?;
    ensure!(
        app.find("id:pending-dot")?.is_none(),
        "fresh edits should be silent"
    );
    ensure!(order(&[3, 1, 2])?, "server changed during outage");
    app.quit()?;

    let covers = faults.covers.load(SeqCst);
    ensure!(covers > 0, "expected a cold artwork request");
    let mut app = App::launch(profile, None)?;
    app.wait("id:now-playing label:'Song 2 by Local Artist'")?;
    app.click("playlist-0")?;
    app.wait("id:delete")?;
    app.wait("id:row-1 label:'Song 2 by Local Artist'")?;
    album(&mut app)?;
    app.wait("id:saved-page")?;
    picture(&mut app, profile, "light")?;
    ensure!(
        covers == faults.covers.load(SeqCst),
        "cover downloaded again"
    );
    // Check the recording survives restart without any visualizer sidecars.
    let mut cached = false;
    for entry in std::fs::read_dir(profile.join("audio"))? {
        let path = entry?.path();
        ensure!(
            !path.extension().is_some_and(|ext| ext == "bands"),
            "unexpected spectrum"
        );
        cached |= path.extension().is_some_and(|ext| ext == "media");
    }
    ensure!(cached, "missing cached audio");
    app.click("control-3")?;
    app.wait("id:now-playing label:'Song 1 by Local Artist'")?;
    app.wait("id:play-status-0 label:Paused")
        .context("selecting Song 1 while paused offline")?;
    app.click("control-2")?;
    app.wait("id:play-status-0 label:Playing")?;
    // A slow inspector can skip 0:01 and next see that timestamp on Song 3.
    wait_for_elapsed(&mut app, "offline audio progress", 1..)?;
    // Keep Song 1 paused while the offline edit retries so we can start Song 4 explicitly.
    app.click("control-2")?;
    app.wait("id:play-status-0 label:Paused")
        .context("pausing Song 1 after offline playback")?;
    faults.offline.store(false, SeqCst);
    until("offline edit reconciled", || {
        Ok(db.pending()?.is_empty() && order(&[3, 2])?)
    })?;
    app.input(json!([{"type":"key","name":"r","cmd":true,"shift":true}]))?;
    until("fresh album after manual retry", || {
        Ok(app.find("id:saved-page")?.is_none())
    })?;
    app.click("server")?;
    app.click("playback-settings")?;
    app.click("field-5")?;
    app.input(json!([{"type":"key","name":"a","cmd":true}]))?;
    app.type_text("0")?;
    app.click("close-settings")?;
    until("clearing the cache from playback settings", || {
        Ok(std::fs::read_dir(profile.join("audio"))?.next().is_none())
    })?;
    println!(
        "Passed offline restart, cached audio and artwork, queue, reconciliation and cache clearing"
    );
    app.click("play-row-3")?;
    app.wait("id:play-status-3 label:Playing")?;
    // Check the music server independently of the optimistic local counter.
    use muswag_library::personal::{Media, Resource};
    let temp = tempfile::tempdir()?;
    let mut observer = muswag_library::Library::open(temp.path(), None)?;
    let album = Resource::Album(songs[3].album_id.clone());
    std::thread::sleep(std::time::Duration::from_secs(15));
    until("one scrobble on the server", || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        observer.apply_personal(&album, client.personal(&album)?, 0)?;
        let plays = observer
            .counts()?
            .get(&Media::Song)
            .and_then(|values| values.get(&songs[3].id))
            .copied()
            .unwrap_or_default();
        ensure!(plays <= 1, "duplicate scrobble");
        Ok(plays == 1)
    })?;
    app.click("Home")?;
    app.wait("id:home-0-0 label:Fixture")?;
    app.wait("id:home-1-0 label:Fixture")?;
    println!("Passed playback scrobble and both Home lists");
    let synced_at: u64 = db.load("synced_at")?;
    app.click("sidebar-sync")?;
    until("library sync from the sidebar", || {
        Ok(db.load::<u64>("synced_at")? > synced_at
            && app.find("id:sidebar-sync-spinner")?.is_none())
    })?;
    app.wait("id:home-0-0 label:Fixture")?;
    ensure!(app.find("id:settings")?.is_none(), "sync opened settings");
    println!("Passed sidebar sync without leaving Home");
    app.quit()
}

fn import_and_logout(profile: &Path) -> Result<()> {
    let imported = tempfile::tempdir()?;
    let legacy = profile.join("muswag.db");
    let launch = || App::launch(imported.path(), Some(&legacy));
    let mut app = launch()?;
    app.wait("id:row-3")?;
    ensure!(
        app.find("id:now-playing")?.is_none(),
        "import copied the queue"
    );
    app.click("server")?;
    app.click("server-sync")?;
    app.click("logout")?;
    app.click("confirm-logout")?;
    app.wait("id:connect")?;
    app.quit()?;
    let mut app = launch()?;
    app.wait("id:connect")?;
    app.quit()?;
    println!("Passed credential import, resync and logout");

    Ok(())
}

fn favorites(app: &mut App, faults: &Faults, client: &Client, profile: &Path) -> Result<()> {
    use muswag_library::personal::{Media, Resource};
    let db = muswag_library::Library::open(profile, None)?;
    let fresh = |r: &Resource| -> Result<bool> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        db.fresh(r, 1, now.as_secs() as i64)
    };
    until("initial favorites", || fresh(&Resource::Favorites))?;
    let scans = faults.catalog_reads.load(SeqCst);
    let lists = faults.album_lists.load(SeqCst);
    let favorites = faults.favorite_reads.load(SeqCst);
    let albums = faults.album_reads.load(SeqCst);
    let artists = faults.artist_reads.load(SeqCst);
    ensure!(scans > 0 && favorites > 0, "missing initial reads");

    app.click("track-star-0")?;
    app.wait("id:track-star-0 label:'Remove Song 1 from favorites'")?;
    until("song favorite saved", || {
        Ok(db.favorite_page(Media::Song, 0, 1)?.1 == 1 && db.personal_pending()?.is_empty())
    })?;
    app.click("Home")?;
    app.wait("id:search-field")?;
    until("Home refreshed", || {
        Ok(fresh(&Resource::Recent)? && fresh(&Resource::Frequent)?)
    })?;
    ensure!(
        faults.album_lists.load(SeqCst) == lists + 2,
        "unexpected Home requests"
    );
    app.click("favorite-Songs")?;
    app.wait("id:row-0 label:'Song 1 by Local Artist'")?;
    for _ in 0..2 {
        app.click("date-added")?;
        app.wait("id:favorite-date")?;
        app.wait("id:row-0 label:'Song 1 by Local Artist'")?;
    }
    app.click("track-star-0")?;
    until("song favorite removed", || {
        Ok(app.find("id:row-0")?.is_none() && db.personal_pending()?.is_empty())
    })?;

    // Changes from another client only appear after an explicit refresh while
    // the one-minute cache is valid. All three filters share a single response.
    let album = &db.albums("year", 0, 1)?.0[0].id;
    let artist = &db.artists()?[0].id;
    client.set_star(Media::Album, album, true)?;
    client.set_star(Media::Artist, artist, true)?;
    app.click("Albums")?;
    app.click("favorites-filter")?;
    ensure!(
        faults.favorite_reads.load(SeqCst) == favorites,
        "cache miss changing filters"
    );
    app.input(json!([{"type":"key","name":"r","cmd":true,"shift":true}]))?;
    app.wait("id:tile-star-0 label:'Remove Fixture from favorites'")?;
    app.click("tile-0")?;
    app.wait("id:album-star label:'Remove Fixture from favorites'")?;
    until("album detail", || fresh(&Resource::Album(album.clone())))?;
    app.click("album-star")?;
    until("album favorite removed", || {
        Ok(!db.is_starred(Media::Album, album)? && db.personal_pending()?.is_empty())
    })?;
    app.click("server")?;
    app.click("shortcut-Artists")?;
    app.click("close-settings")?;
    app.click("favorite-Artists")?;
    app.wait("id:artist-0")?;
    app.wait("id:artist-star label:'Remove Local Artist from favorites'")?;
    until("artist detail", || fresh(&Resource::Artist(artist.clone())))?;
    app.click("artist-star")?;
    until("artist favorite removed", || {
        Ok(!db.is_starred(Media::Artist, artist)? && db.personal_pending()?.is_empty())
    })?;
    ensure!(
        faults.favorite_reads.load(SeqCst) == favorites + 1,
        "duplicate favorites reads"
    );
    ensure!(
        faults.album_reads.load(SeqCst) == albums + 1
            && faults.artist_reads.load(SeqCst) == artists + 1,
        "duplicate detail reads"
    );
    app.click("Home")?;
    until("Home refreshed on reopen", || {
        Ok(faults.album_lists.load(SeqCst) >= lists + 4)
    })?;
    ensure!(
        faults.catalog_reads.load(SeqCst) == scans,
        "page refresh triggered a catalog scan"
    );
    app.click("Songs")?;
    app.wait("id:track-star-0 label:'Add Song 1 to favorites'")?;
    println!(
        "Passed Home, shared favorites cache, remote edits and detail refreshes without a scan"
    );
    Ok(())
}

fn album(app: &mut App) -> Result<()> {
    app.click("search-icon")?;
    ensure!(
        app.wait("id:search")?["focused"] == true,
        "magnifying glass did not focus the search field"
    );
    app.type_text("Fixture")?;
    app.wait("id:hit-0")?;
    app.type_text("zzzzzz")?;
    app.click("no-results")?;
    ensure!(
        app.wait("id:search")?["focused"] == true,
        "empty results stole search focus"
    );
    app.click("clear")?;
    app.type_text("Fixture")?;
    app.input(json!([{"type":"key","name":"Enter"}]))?;
    app.click("filter-albums")?;
    app.wait("id:result-count")?;
    app.click("row-0")?;
    app.wait("id:play-album")?;
    app.wait("id:row-3")?;
    Ok(())
}

fn picture(app: &mut App, dir: &Path, mode: &str) -> Result<()> {
    app.click("server")?;
    app.click(mode)?;
    app.input(json!([{"type":"key","name":"Escape"}]))?;
    if mode == "light" {
        app.resize(960, 660)?;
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
    app.resize(900, 600)?;
    let file = profile.path().join("login.png");
    let field_image = |app: &mut App| -> Result<_> {
        let field = app.wait("label:'Server URL'")?;
        let (image, scale) = app.capture(&file)?;
        let px = |key: usize| (field["rect"][key].as_f64().unwrap_or_default() * scale) as u32;
        Ok(image::imageops::crop_imm(&image, px(0), px(1), px(2), px(3)).to_image())
    };
    app.click("field-0")?;
    app.type_text("placeholder")?;
    let before = field_image(&mut app)?;
    app.input(json!([{"type":"key","name":"a","cmd":true}]))?;
    app.type_text("example.invalid")?;
    ensure!(
        app.wait("label:'Server URL'")?["text"] == "example.invalid",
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
        app.input(
            json!([{"type":"key","name":"a","cmd":true},{"type":"key","name":"c","cmd":true}]),
        )?;
        let copy = std::process::Command::new("pbpaste").output()?;
        ensure!(
            copy.status.success() && copy.stdout == b"example.invalid",
            "Copy did not reach the pasteboard"
        );
    }
    app.quit()
}
