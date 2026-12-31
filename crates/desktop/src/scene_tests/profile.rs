//! Run real button handlers, worker requests and durable edits together.
//! Every test owns its profile and loopback server, including during retries.
use super::*;
use anyhow::{Context, Result, ensure};
use muswag_library::{Change, Credentials, Library, Playlist, ServerFeatures, personal::Resource};
use std::time::{Duration, Instant, SystemTime};
use tiny_http::{Response, Server};

struct Profile {
    dir: tempfile::TempDir,
    server: Server,
}

impl Profile {
    fn new() -> Result<(Self, Library)> {
        let server = Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?;
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        db.login(&Credentials::new(
            &format!("http://{}", server.server_addr()),
            "fixture",
            "fixture",
        )?)?;
        // Simulate a warm launch. Only the action under test should require HTTP.
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_secs();
        db.save("synced_at", &now)?;
        db.save(
            "server_features",
            &ServerFeatures {
                playlist_comments: true,
            },
        )?;
        db.save(
            "preferences",
            &Preferences {
                setup_done: true,
                queue_open: true,
                ..Default::default()
            },
        )?;
        db.apply_personal(&Resource::Favorites, Default::default(), now as i64)?;
        db.prepare_search();
        Ok((Self { dir, server }, db))
    }

    fn respond_to_ping(&self, success: bool) -> Result<()> {
        let ping = self
            .server
            .recv_timeout(Duration::from_secs(5))?
            .context("no connection check")?;
        ensure!(
            ping.url() == "/rest/ping.view",
            "unexpected connection check"
        );
        let body = if success {
            r#"{"subsonic-response":{"status":"ok"}}"#
        } else {
            r#"{"subsonic-response":{"status":"failed","error":{"code":40}}}"#
        };
        ping.respond(Response::from_string(body))?;
        Ok(())
    }

    fn opening(&self) -> (Runtime<Music>, async_channel::Receiver<Event>) {
        let (model, events) = Model::scene_profile(self.dir.path());
        // Mount the profile from the first frame so virtual rows never inherit
        // the disconnected fixture's cached layout and paint state.
        let app = desktop_app().recover_panics(false);
        let handle = app.handle();
        let rt = app
            .init(move || Music::from_model(model, handle))
            .on_visibility(Music::visibility)
            .on_key_capture(Music::key)
            .headless_runtime((WIDTH, 1200.), Env::default());
        (rt, events)
    }

    fn launch(&self) -> Result<(Runtime<Music>, async_channel::Receiver<Event>)> {
        let (mut rt, events) = self.opening();
        wait(&mut rt, &events, |m| m.online && !m.loading)?;
        Ok((rt, events))
    }
}

fn wait(
    rt: &mut Runtime<Music>,
    events: &async_channel::Receiver<Event>,
    ready: impl Fn(&Model<Pixels>) -> bool,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ready(&rt.state.m) {
        ensure!(
            Instant::now() < deadline,
            "worker did not reach expected state"
        );
        let batch: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        if batch.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        rt.update(|s, tx| s.events(batch, tx));
        draw(rt);
        ensure!(
            rt.state.m.error.is_empty() || ready(&rt.state.m),
            "worker reported an error"
        );
    }
    Ok(())
}

fn conflict(db: &mut Library) -> Result<(Playlist, Playlist)> {
    let remote = Playlist {
        id: "p".into(),
        name: "Mix".into(),
        songs: vec!["a".into()],
        public: true,
        ..Default::default()
    };
    let mut local = remote.clone();
    local.songs.push("b".into());
    db.replace_playlists(std::slice::from_ref(&remote))?;
    db.enqueue_edit(
        Change {
            base: Some(remote.clone()),
            local: Some(local.clone()),
            attempted: false,
        },
        None,
    )?;
    let mut draft = db.outbox("p")?.unwrap();
    draft.issue = Some("Playlist changed".into());
    db.save_outbox("p", &draft)?;
    Ok((remote, local))
}

#[test]
fn quitting_drains_the_focused_setting_before_releasing_the_profile() -> Result<()> {
    let (profile, db) = Profile::new()?;
    drop(db);
    let (mut rt, _events) = profile.launch()?;
    key(&mut rt, Key::Command(','), false, true);
    rt.click("playback-settings");
    draw(&mut rt);
    rt.click("field-5");
    key(&mut rt, Key::Command('a'), false, true);
    key(&mut rt, Key::Text("1234".into()), false, false);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 1000);
    rt.request_quit(rune::QuitReason::User);
    let deadline = Instant::now() + Duration::from_secs(8);
    while rt.quit_cleanup_status() == rune::QuitCleanupStatus::Waiting {
        ensure!(Instant::now() < deadline, "library did not finish shutdown");
        std::thread::sleep(Duration::from_millis(5));
        rt.frame(0.001);
    }
    assert_eq!(rt.quit_cleanup_status(), rune::QuitCleanupStatus::Completed);
    // Keep the runtime alive. Normal native exit never drops its model.
    let _session = Library::lock_session(profile.dir.path())?;
    let db = Library::open(profile.dir.path(), None)?;
    assert_eq!(db.load::<Preferences>("preferences")?.audio_cache_mb, 1234);
    Ok(())
}

#[test]
fn context_menu_creates_a_playlist_with_the_selected_tracks_in_display_order() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    db.replace(&Snapshot {
        songs: ["c", "a", "b"]
            .map(|id| Record {
                id: id.into(),
                title: id.into(),
                ..Default::default()
            })
            .to_vec(),
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    wait(&mut rt, &events, |m| m.item(2).is_some())?;
    let selected = [0, 1].map(|i| rt.state.m.item(i).unwrap().id.clone());
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Down, true, false);
    secondary(&mut rt, "row-0");
    rt.click("add-to-playlist");
    draw(&mut rt);
    rt.click("new-from-selection");
    draw(&mut rt);
    rt.click("field-0");
    key(&mut rt, Key::Text("Selection".into()), false, false);
    rt.click("submit");
    wait(&mut rt, &events, |m| !m.pending_changes.is_empty())?;
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    let pending = db.pending()?;
    let playlist = pending[0].local.as_ref().unwrap();
    assert_eq!(playlist.name, "Selection");
    assert_eq!(playlist.songs, selected);
    Ok(())
}

#[test]
fn scrolled_append_menu_skips_read_only_playlists() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    db.replace(&Snapshot {
        songs: vec![Record {
            id: "track".into(),
            title: "Song".into(),
            ..Default::default()
        }],
        playlists: (0..32)
            .map(|i| Playlist {
                id: format!("list-{i}"),
                name: format!("Night {i:02}"),
                readonly: i % 2 == 0,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    wait(&mut rt, &events, |m| {
        m.item(0).is_some() && m.entries.len() == 32
    })?;
    let (i, playlist) = rt
        .state
        .m
        .entries
        .iter()
        .enumerate()
        .rfind(|(_, p)| !p.readonly)
        .unwrap();
    let target = playlist.id.clone();
    secondary(&mut rt, "row-0");
    rt.click("add-to-playlist");
    draw(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant("add-list", 0., 10000.));
    draw(&mut rt);
    rt.click(&format!("append-{i}"));
    wait(&mut rt, &events, |m| !m.pending_changes.is_empty())?;
    let pending = &rt.state.m.pending_changes;
    assert_eq!(pending.len(), 1);
    let saved = pending[0].local.as_ref().unwrap();
    assert_eq!(saved.id, target);
    assert_eq!(saved.songs, ["track"]);
    Ok(())
}

#[test]
fn dropping_a_song_adds_it_only_to_the_highlighted_playlist() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    db.replace(&Snapshot {
        songs: vec![Record {
            id: "track".into(),
            title: "Song".into(),
            ..Default::default()
        }],
        playlists: ["A", "B"]
            .map(|name| Playlist {
                id: name.into(),
                name: name.into(),
                ..Default::default()
            })
            .to_vec(),
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    wait(&mut rt, &events, |m| {
        m.item(0).is_some() && m.entries.len() == 2
    })?;
    let target = rt.state.m.entries[1].id.clone();
    let (x, y) = rt.find("row-0").unwrap();
    rt.pointer_down(x, y);
    for id in ["playlist-0", "playlist-1"] {
        let (x, y) = rt.find(id).unwrap();
        rt.pointer_move(x, y);
        draw(&mut rt);
        assert_eq!(
            rt.presented("playlist-drop").unwrap().0,
            rt.presented(id).unwrap().0
        );
    }
    let (x, y) = rt.find("playlist-1").unwrap();
    rt.pointer_up(x, y);
    draw(&mut rt);
    assert!(rt.presented("playlist-drop").is_none());
    assert!(rt.presented("playlist-added").is_none());
    // The local playlist snapshot and its acknowledgement may arrive in separate frames.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        ensure!(Instant::now() < deadline, "missing append acknowledgement");
        let Ok(event) = events.try_recv() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let confirmed = matches!(&event, Event::PlaylistAppended(id) if *id == target);
        rt.update(|s, tx| s.events(vec![event], tx));
        draw(&mut rt);
        if confirmed {
            break;
        }
    }
    assert!(!rt.state.m.pending_changes.is_empty());
    let (rect, alpha) = rt.presented("playlist-added").unwrap();
    assert_eq!(rect, rt.presented("playlist-1").unwrap().0);
    assert!(alpha > 0., "missing confirmation");
    rt.frame(0.10);
    let mid = rt.presented("playlist-added").unwrap().1;
    assert!(mid > 0. && mid < alpha, "confirmation {alpha} -> {mid}");
    rt.frame(0.20);
    assert!(rt.presented("playlist-added").is_none());
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    let pending = db.pending()?;
    assert_eq!(pending.len(), 1);
    let saved = pending[0].local.as_ref().unwrap();
    assert_eq!(saved.id, target);
    assert_eq!(saved.songs, ["track"]);
    Ok(())
}

#[test]
fn connection_check_can_recover_without_a_library_sync() -> Result<()> {
    let (profile, db) = Profile::new()?;
    drop(db);
    let (mut rt, events) = profile.launch()?;
    let synced_at = rt.state.m.synced_at;
    rt.update(|s, tx| s.act(A::Settings(Section::ServerSync), tx));
    draw(&mut rt);
    profile.respond_to_ping(false)?;
    wait(&mut rt, &events, |m| m.server_reachable == Some(false))?;
    rt.click("server-status");
    draw(&mut rt);
    assert!(rt.state.m.server_reachable.is_none());
    profile.respond_to_ping(true)?;
    wait(&mut rt, &events, |m| m.server_reachable == Some(true))?;
    assert_eq!(rt.state.m.synced_at, synced_at);
    Ok(())
}

#[test]
fn legacy_accent_choice_is_ignored_without_resetting_other_preferences() -> Result<()> {
    let (profile, db) = Profile::new()?;
    db.save(
        "preferences",
        &serde_json::json!({
            "setup_done": true, "theme": "Light", "album_glow": false, "zoom_steps": 1
        }),
    )?;
    drop(db);
    let (mut rt, _) = profile.launch()?;
    assert_eq!(rt.state.m.prefs.theme, Theme::Light);
    assert_eq!(rt.state.m.prefs.zoom_steps, 1);
    rt.click("server");
    draw(&mut rt);
    assert!(rt.presented("monochrome").is_none());
    assert!(rt.presented("album-glow").is_none());
    rt.click("dark");
    draw(&mut rt);
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    let saved: serde_json::Value = db.load("preferences")?;
    assert_eq!(saved["theme"], "Dark");
    assert_eq!(saved["zoom_steps"], 1);
    assert!(saved.get("album_glow").is_none());
    Ok(())
}

#[test]
fn favorite_shortcuts_survive_restart_and_reset_to_the_default() -> Result<()> {
    let (profile, db) = Profile::new()?;
    db.save("preferences", &serde_json::json!({"setup_done": true}))?;
    drop(db);
    let (mut rt, _) = profile.launch()?;
    let links = |rt: &Runtime<Music>| {
        Preferences::FAVORITE_LINKS.map(|(kind, _, _)| rt.state.m.prefs.favorite_link(kind))
    };
    assert_eq!(links(&rt), [false, false, true]);
    rt.click("server");
    draw(&mut rt);
    for (_, section, _) in Preferences::FAVORITE_LINKS {
        rt.click(&format!("shortcut-{section}"));
        draw(&mut rt);
    }
    drop(rt);
    let (mut rt, _) = profile.launch()?;
    assert_eq!(links(&rt), [true, true, false]);
    rt.click("server");
    draw(&mut rt);
    rt.click("reset-settings");
    draw(&mut rt);
    rt.update(|s, tx| s.act(A::Submit, tx));
    draw(&mut rt);
    assert_eq!(links(&rt), [false, false, true]);
    Ok(())
}

#[test]
fn page_cache_settings_survive_restart() -> Result<()> {
    let (profile, db) = Profile::new()?;
    drop(db);
    let (mut rt, _) = profile.launch()?;
    rt.update(|s, tx| s.act(A::Settings(Section::ServerSync), tx));
    draw(&mut rt);
    for i in 1..=4 {
        rt.click(&format!("interval-{i}"));
        draw(&mut rt);
        rt.click("custom");
        draw(&mut rt);
        key(&mut rt, Key::Command('a'), false, true);
        key(&mut rt, Key::Text((i * 3).to_string()), false, false);
    }
    key(&mut rt, Key::Enter, false, false);
    assert_eq!(rt.state.m.settings, Some(Section::ServerSync));
    drop(rt);
    let (rt, _) = profile.launch()?;
    let p = &rt.state.m.prefs;
    assert_eq!(
        [
            p.album_minutes,
            p.artist_minutes,
            p.home_minutes,
            p.favorites_minutes
        ],
        [3, 6, 9, 12]
    );
    Ok(())
}

#[test]
fn logout_with_an_unconfirmed_listen_never_displays_or_resends_it() -> Result<()> {
    let (profile, mut db) = Profile::new()?;
    db.log_listen("track", 1_767_225_600_000, 35.)?;
    assert!(db.claim_listen()?.is_some());
    drop(db);

    let (mut rt, events) = profile.launch()?;
    rt.update(|s, tx| s.act(A::Settings(Section::ServerSync), tx));
    profile.respond_to_ping(true)?;
    wait(&mut rt, &events, |m| m.server_reachable == Some(true))?;
    assert!(rt.presented("pending-changes").is_none());
    assert!(rt.presented("diagnostic-0").is_none());
    rt.click("logout");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("cancel"));
    for key in [
        "sync-now",
        "pending-changes",
        "discard-logout",
        "sync-logout",
        "unconfirmed-listens",
        "logout-error",
    ] {
        assert!(rt.presented(key).is_none(), "{key}");
    }
    rt.click("confirm-logout");
    wait(&mut rt, &events, |m| m.url.is_empty())?;
    assert!(profile.server.try_recv()?.is_none());
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    assert!(db.credentials()?.is_none());
    assert!(db.diagnostics()?.is_empty());
    Ok(())
}

#[test]
fn logout_does_not_wait_for_a_listen_or_a_queued_backlog() -> Result<()> {
    let (profile, mut db) = Profile::new()?;
    db.log_listen("sending", 1, 35.)?;
    db.log_listen("queued", 2, 35.)?;
    let (mut rt, events) = profile.launch()?;
    let request = profile
        .server
        .recv_timeout(Duration::from_secs(5))?
        .context("no listen")?;
    ensure!(request.url() == "/rest/scrobble.view", "unexpected method");
    rt.update(|s, tx| s.act(A::Settings(Section::Logout), tx));
    profile.respond_to_ping(true)?;
    wait(&mut rt, &events, |m| m.server_reachable == Some(true))?;
    assert!(rt.presented("sync-logout").is_none());
    rt.click("confirm-logout");
    wait(&mut rt, &events, |m| m.url.is_empty())?;
    assert!(db.credentials()?.is_none());
    request.respond(Response::empty(502))?;
    drop(rt);
    assert_eq!(db.queued_listens()?, 0);
    assert!(db.diagnostics()?.is_empty());
    assert!(profile.server.try_recv()?.is_none());
    Ok(())
}

#[test]
fn diagnostics_show_live_failures_only_on_request_and_clear_without_erasing_plays() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    db.replace(&Snapshot {
        songs: vec![Record {
            id: "song".into(),
            title: "Ночной поезд".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    db.prepare_search();
    db.log_listen("song", 1_767_225_600_000, 35.)?;
    let (mut rt, events) = profile.launch()?;
    let request = profile
        .server
        .recv_timeout(Duration::from_secs(5))?
        .context("no listen")?;
    ensure!(request.url() == "/rest/scrobble.view", "unexpected method");
    rt.click("server");
    draw(&mut rt);
    profile.respond_to_ping(true)?;
    rt.click("diagnostics");
    wait(&mut rt, &events, |m| {
        m.diagnostic_stats == Some(Ok(Default::default()))
    })?;
    assert!(rt.presented("open-log").is_some());
    assert!(rt.state.m.diagnostics.is_none());
    request.respond(Response::from_string("private server message").with_status_code(502))?;
    wait(
        &mut rt,
        &events,
        |m| matches!(m.diagnostic_stats, Some(Ok(stats)) if stats.total == 1 && stats.last_24h == 1),
    )?;
    assert!(rt.state.m.diagnostics.is_none());
    assert!(rt.presented("diagnostic-0").is_none());
    assert!(rt.presented("clear-diagnostics").is_none());
    rt.click("open-log");
    wait(
        &mut rt,
        &events,
        |m| matches!(&m.diagnostics, Some(Ok(rows)) if rows.len()==1),
    )?;
    assert!(rt.state.m.error.is_empty());
    assert!(rt.presented("diagnostic-0").is_some());
    let elements = rt.elements();
    let text = elements
        .iter()
        .filter_map(|e| e.text.as_deref())
        .collect::<Vec<_>>();
    assert!(text.contains(&"HTTP 502 · Bad Gateway"));
    assert!(text.contains(&"Kept locally"));
    assert!(text.iter().any(|t| t.contains("Ночной поезд")));
    assert!(!text.iter().any(|t| t.contains("private server message")));
    assert_eq!(rt.presented_focus_key(), Some("close-log"));
    rt.click("close-log");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("open-log"));
    assert!(rt.state.m.diagnostics.is_none());
    rt.click("server-sync");
    draw(&mut rt);
    assert!(rt.presented("pending-changes").is_none());
    assert!(rt.presented("diagnostic-0").is_none());
    assert!(rt.presented("logout").is_some());
    rt.click("diagnostics");
    draw(&mut rt);
    rt.click("open-log");
    wait(
        &mut rt,
        &events,
        |m| matches!(&m.diagnostics, Some(Ok(rows)) if rows.len()==1),
    )?;
    rt.click("clear-diagnostics");
    wait(&mut rt, &events, |m| {
        matches!(&m.diagnostics, Some(Ok(rows)) if rows.is_empty())
            && m.diagnostic_stats == Some(Ok(Default::default()))
    })?;
    assert!(rt.presented("diagnostics-empty").is_some());
    assert_eq!(rt.state.m.dialog, Some(Dialog::DiagnosticLog));
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.state.m.settings, Some(Section::Diagnostics));
    assert_eq!(rt.presented_focus_key(), Some("open-log"));
    assert!(db.diagnostics()?.is_empty());
    assert_eq!(db.counts()?[&Media::Song]["song"], 1);
    assert!(db.claim_listen()?.is_none());
    assert!(profile.server.try_recv()?.is_none());
    Ok(())
}

#[test]
fn logout_preserves_all_unsynced_changes_until_explicit_discard() -> Result<()> {
    let (profile, mut db) = Profile::new()?;
    conflict(&mut db)?;
    db.want_star(Media::Song, "track", true)?;
    db.fail_star(db.next_star()?.unwrap().revision, true)?;
    db.log_listen("track", 1, 35.)?;
    // The app exited before receiving an acknowledgement.
    assert!(db.claim_listen()?.is_some());
    drop(db);
    for discard in [false, true] {
        let (mut rt, events) = profile.launch()?;
        assert_eq!(rt.state.m.pending_changes.len(), 1);
        assert_eq!(rt.state.m.personal_pending.issues.len(), 1);
        rt.update(|s, tx| s.act(A::Settings(Section::Logout), tx));
        draw(&mut rt);
        assert!(rt.presented("sync-logout").is_none());
        for key in [
            "retry-favorite-0",
            "resolve-personal-0",
            "copy-0",
            "retry-0",
            "discard-0",
        ] {
            assert!(rt.presented(key).is_some(), "{key}");
        }
        if discard {
            rt.click("discard-logout");
            wait(&mut rt, &events, |m| m.url.is_empty())?;
        } else {
            rt.click("cancel");
            draw(&mut rt);
            assert_eq!(rt.state.m.settings, Some(Section::ServerSync));
            assert_eq!(rt.presented_focus_key(), Some("logout"));
            assert!(!rt.state.m.url.is_empty());
        }
        drop(rt);
        let db = Library::open(profile.dir.path(), None)?;
        assert_eq!(db.credentials()?.is_none(), discard);
        assert_eq!(db.pending()?.len(), usize::from(!discard));
        let pending = db.personal_pending()?;
        assert_eq!(
            (pending.edits, db.diagnostics()?.len()),
            if discard { (0, 0) } else { (1, 1) }
        );
    }
    Ok(())
}

#[test]
fn logout_resolves_conflicts_in_place_and_syncs_the_remaining_favorite() -> Result<()> {
    let (profile, mut db) = Profile::new()?;
    conflict(&mut db)?;
    db.want_star(Media::Song, "track", true)?;
    db.fail_star(db.next_star()?.unwrap().revision, true)?;
    db.log_listen("earlier", 1, 35.)?;
    db.claim_listen()?.unwrap();
    drop(db);

    let (mut rt, events) = profile.launch()?;
    rt.update(|s, tx| s.act(A::Settings(Section::Logout), tx));
    profile.respond_to_ping(true)?;
    wait(&mut rt, &events, |m| m.server_reachable == Some(true))?;
    rt.click("discard-0");
    wait(&mut rt, &events, |m| m.pending_changes.is_empty())?;
    assert!(rt.presented("sync-logout").is_none());
    rt.click("retry-favorite-0");
    wait(&mut rt, &events, |m| !m.logout_needs_review())?;
    assert_eq!(rt.state.m.settings, Some(Section::Logout));
    let request = profile
        .server
        .recv_timeout(Duration::from_secs(5))?
        .context("no retry")?;
    ensure!(request.url() == "/rest/star.view", "unexpected method");
    rt.click("sync-logout");
    request.respond(Response::from_string(
        r#"{"subsonic-response":{"status":"ok"}}"#,
    ))?;
    wait(&mut rt, &events, |m| m.url.is_empty())?;
    assert!(profile.server.try_recv()?.is_none());
    Ok(())
}

#[test]
fn discard_cannot_erase_a_favorite_added_after_the_logout_prompt() -> Result<()> {
    let (profile, mut db) = Profile::new()?;
    conflict(&mut db)?;
    let (mut rt, events) = profile.launch()?;
    rt.update(|s, tx| s.act(A::Settings(Section::Logout), tx));
    draw(&mut rt);

    // The local favorite edit has committed before the window received it.
    db.want_star(Media::Song, "track", true)?;
    rt.click("discard-logout");
    wait(&mut rt, &events, |m| {
        !m.error.is_empty() || m.url.is_empty()
    })?;
    assert!(!rt.state.m.url.is_empty());
    assert!(rt.presented("logout-error").is_some());
    assert!(rt.presented("cancel").is_some());
    assert_eq!(rt.state.m.personal_pending.edits, 1);
    drop(rt);
    assert!(db.credentials()?.is_some());
    assert_eq!(db.pending()?.len(), 1);
    assert_eq!(db.personal_pending()?.edits, 1);
    Ok(())
}

#[test]
fn conflict_buttons_preserve_the_server_playlist_and_only_copy_on_request() -> Result<()> {
    for copy in [false, true] {
        let (profile, mut db) = Profile::new()?;
        let (remote, local) = conflict(&mut db)?;
        let mut draft = db.outbox("p")?.unwrap();
        draft.queued_at = SystemTime::now() - Duration::from_secs(75);
        db.save_outbox("p", &draft)?;
        drop(db);

        let (mut rt, events) = profile.launch()?;
        assert_eq!(rt.state.m.pending_changes.len(), 1);
        assert!(rt.presented("pending-dot").is_some());
        rt.update(|s, tx| s.act(A::Settings(Section::ServerSync), tx));
        draw(&mut rt);
        rt.click(if copy { "copy-0" } else { "discard-0" });
        wait(&mut rt, &events, |m| {
            m.pending_changes.iter().all(|c| c.id() != "p")
        })?;
        rt.click("back-to-library");
        draw(&mut rt);
        assert!(rt.presented("pending-dot").is_none());
        drop(rt);
        let db = Library::open(profile.dir.path(), None)?;
        assert!(db.playlists()?.contains(&remote));
        let pending = db.pending()?;
        assert_eq!(pending.len(), usize::from(copy));
        if copy {
            let new = pending[0].local.as_ref().unwrap();
            assert_ne!(new.id, remote.id);
            assert!(!new.public);
            assert_eq!(new.songs, local.songs);
        }
    }
    Ok(())
}

#[test]
fn rejected_favorite_can_be_retried_or_discarded() -> Result<()> {
    for retry in [false, true] {
        let (profile, db) = Profile::new()?;
        db.want_star(Media::Song, "track", true)?;
        db.fail_star(db.next_star()?.unwrap().revision, true)?;
        drop(db);
        let (mut rt, events) = profile.launch()?;
        assert!(rt.state.m.starred(Media::Song, "track"));
        rt.update(|s, tx| s.act(A::Settings(Section::ServerSync), tx));
        draw(&mut rt);
        profile.respond_to_ping(true)?;
        wait(&mut rt, &events, |m| m.server_reachable == Some(true))?;
        rt.click(if retry {
            "retry-favorite-0"
        } else {
            "resolve-personal-0"
        });
        if retry {
            let mut req = profile
                .server
                .recv_timeout(Duration::from_secs(5))?
                .context("no retry")?;
            ensure!(req.url() == "/rest/star.view", "unexpected method");
            let mut body = String::new();
            req.as_reader().read_to_string(&mut body)?;
            ensure!(body.split('&').any(|p| p == "id=track"), "wrong favorite");
            req.respond(Response::from_string(
                r#"{"subsonic-response":{"status":"ok"}}"#,
            ))?;
        }
        wait(&mut rt, &events, |m| m.personal_pending.is_empty())?;
        assert_eq!(rt.state.m.starred(Media::Song, "track"), retry);
        drop(rt);
        let db = Library::open(profile.dir.path(), None)?;
        assert_eq!(db.is_starred(Media::Song, "track")?, retry);
        assert!(db.personal_pending()?.is_empty());
    }
    Ok(())
}

#[test]
fn dragging_duplicate_occurrences_across_pages_survives_restart() -> Result<()> {
    let (profile, db) = Profile::new()?;
    let mut queue = muswag_library::Queue::default();
    let mut ids: Vec<_> = (0..125).map(|i| i.to_string()).collect();
    ids[99] = ids[98].clone();
    queue.start(ids, Some(0));
    db.save_queue(&mut queue, 0., (70, false))?;
    let keys: Vec<_> = queue.upcoming().iter().map(|o| o.key).collect();
    drop(db);

    for cancel in [true, false] {
        let (mut rt, events) = profile.launch()?;
        assert_eq!(&*rt.state.m.queue_keys, keys);
        rt.update(|_, tx| tx.scroll_to_instant("queue-scroll", 0., 94. * ROW));
        draw(&mut rt);
        wait(&mut rt, &events, |m| m.queue_item(104).is_some())?;
        let source = format!("q-{}", keys[97]);
        let target = format!("q-{}", keys[104]);
        let (x, y) = rt.find(&source).unwrap();
        let [left, top, width, height] = rt.presented(&target).unwrap().0;
        let (to_x, to_y) = (left + width / 2., top + height / 4.);
        rt.click(&source);
        key(&mut rt, Key::Down, true, false);
        assert_eq!(rt.state.queue_keys(keys[97]).keys, keys[97..99]);
        rt.pointer_down(x, y);
        rt.pointer_move(to_x, to_y);
        draw(&mut rt);
        assert!(rt.presented("drag-preview").is_some());
        if cancel {
            key(&mut rt, Key::Escape, false, false);
            rt.frame(0.5);
            assert!(rt.presented("drag-preview").is_none());
        }
        rt.pointer_up(to_x, to_y);
        draw(&mut rt);
        if cancel {
            // Shutdown drains pending requests. Reopening also catches an
            // accidental drop that was committed without notifying the view.
            continue;
        }
        let mut expected = keys.clone();
        expected[97..104].rotate_left(2);
        wait(&mut rt, &events, |m| *m.queue_keys != keys)?;
        assert_eq!(&*rt.state.m.queue_keys, expected);
        drop(rt);
        let mut saved = Library::open(profile.dir.path(), None)?.load_queue()?;
        assert!(saved.upcoming().iter().map(|o| o.key).eq(expected));
        assert!(saved.select(keys[97]));
        assert!(saved.advance());
        assert_eq!(saved.current.as_ref().unwrap().key, keys[98]);
        assert!(saved.previous());
        assert_eq!(saved.current.as_ref().unwrap().key, keys[97]);
    }
    Ok(())
}

#[test]
fn divider_sizes_survive_restart() -> Result<()> {
    let (profile, db) = Profile::new()?;
    drop(db);
    let (mut rt, _) = profile.launch()?;
    panels::drag(&mut rt, "resize-sidebar", 24.);
    panels::drag(&mut rt, "resize-queue", -30.);
    drop(rt);
    let (rt, _) = profile.launch()?;
    assert_eq!(rt.state.layout.get().nav, NAV + 24.);
    assert_eq!(rt.state.layout.get().queue, QUEUE + 30.);
    Ok(())
}

#[test]
fn cancelling_a_resize_keeps_the_saved_width_when_zoom_changes() -> Result<()> {
    let (profile, db) = Profile::new()?;
    drop(db);
    let (mut rt, _) = profile.launch()?;
    let (x, y) = rt.find("resize-sidebar").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 25., y);
    draw(&mut rt);
    assert_eq!(rt.state.layout.get().nav, NAV + 25.);
    // Zoom saves all preferences while the divider is still captured.
    key(&mut rt, Key::Command('='), false, true);
    key(&mut rt, Key::Escape, false, false);
    rt.pointer_up(x + 25., y);
    draw(&mut rt);
    assert_eq!(rt.state.layout.get().nav, NAV);
    drop(rt);
    let (rt, _) = profile.launch()?;
    assert_eq!(rt.state.m.prefs.zoom_steps, 1);
    assert_eq!(rt.state.layout.get().nav, NAV);
    Ok(())
}

fn searchable_playlists(names: &[&str]) -> Result<Profile> {
    let (profile, mut db) = Profile::new()?;
    let playlists = names
        .iter()
        .map(|&name| Playlist {
            id: name.into(),
            name: name.into(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    db.replace_playlists(&playlists)?;
    db.prepare_search();
    Ok(profile)
}

fn open_playlist_hit(
    rt: &mut Runtime<Music>,
    events: &async_channel::Receiver<Event>,
    name: &str,
) -> Result<()> {
    rt.click("search");
    key(rt, Key::Text(name.into()), false, false);
    wait(rt, events, |m| {
        m.search.visible() && m.search.hits.len() == 1
    })?;
    rt.click("hit-0");
    draw(rt);
    wait(rt, events, |m| {
        matches!(&m.view, View::Playlist { id, .. } if id == name) && !m.loading
    })
}

#[test]
fn search_history_skips_deleted_playlist_results() -> Result<()> {
    let profile = searchable_playlists(&["Zephyr"])?;
    let (mut rt, events) = profile.launch()?;
    open_playlist_hit(&mut rt, &events, "Zephyr")?;
    secondary(&mut rt, "playlist-0");
    rt.click("delete-list");
    draw(&mut rt);
    rt.click("submit");
    wait(&mut rt, &events, |m| m.entries.is_empty())?;
    rt.click("history-CaretLeftFill");
    draw(&mut rt);
    assert!(rt.state.m.search.hits.is_empty());
    wait(&mut rt, &events, |m| {
        m.search.visible() && m.search.current()
    })?;
    assert_eq!(rt.state.m.search.text, "Zephyr");
    assert!(rt.state.m.search.hits.is_empty());
    assert_eq!(rt.state.m.search.cursor, None);
    key(&mut rt, Key::Enter, false, false);
    assert!(!matches!(rt.state.m.view, View::Playlist { .. }));
    Ok(())
}

#[test]
fn search_history_keeps_each_query_across_back_and_forward() -> Result<()> {
    let profile = searchable_playlists(&["Zephyr", "Orchid"])?;
    let (mut rt, events) = profile.launch()?;
    open_playlist_hit(&mut rt, &events, "Zephyr")?;
    open_playlist_hit(&mut rt, &events, "Orchid")?;
    for (button, query) in [
        ("history-CaretLeftFill", "Orchid"),
        ("history-CaretLeftFill", "Zephyr"),
        ("history-CaretRightFill", "Orchid"),
    ] {
        rt.click(button);
        draw(&mut rt);
        assert_eq!(rt.state.search.text.as_str(), query);
        assert_eq!(rt.presented_focus_key(), Some("search"));
        wait(&mut rt, &events, |m| {
            m.search.current() && m.search.visible()
        })?;
        assert_eq!(rt.state.m.search.cursor, Some(0));
        assert_eq!(rt.state.m.search.hits[0].item.id, query);
    }
    rt.click("history-CaretRightFill");
    draw(&mut rt);
    assert!(rt.state.m.search.text.is_empty());
    assert!(matches!(&rt.state.m.view, View::Playlist { id, .. } if id == "Orchid"));
    Ok(())
}

#[test]
fn full_search_filters_scrolls_and_opens_hits_beyond_the_quick_limit() -> Result<()> {
    use muswag_library::{Kind, Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let record = |id: String| Record {
        title: format!("Polar {id}"),
        id,
        ..Default::default()
    };
    db.replace(&Snapshot {
        songs: (0..243).map(|i| record(format!("{i:03}"))).collect(),
        albums: vec![record("album".into())],
        artists: vec![record("artist".into())],
        playlists: vec![Playlist {
            id: "p".into(),
            name: "Polar picks".into(),
            ..Default::default()
        }],
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("search");
    key(&mut rt, Key::Text("Polar".into()), false, false);
    wait(&mut rt, &events, |m| m.search.hits.len() == 20)?;
    assert!(rt.presented("all-results").is_some());
    key(&mut rt, Key::Enter, false, false);
    wait(&mut rt, &events, |m| m.view.is_search() && !m.loading)?;
    assert_eq!(rt.state.m.total, 246);
    assert!(!rt.state.m.search.focused);
    assert!(rt.presented("row-242").is_none());
    for (name, kind, count) in [
        ("albums", Some(Kind::Album), 1),
        ("artists", Some(Kind::Artist), 1),
        ("playlists", Some(Kind::Playlist), 1),
        ("all", None, 246),
        ("songs", Some(Kind::Song), 243),
    ] {
        rt.click(&format!("filter-{name}"));
        draw(&mut rt);
        wait(&mut rt, &events, |m| !m.loading)?;
        assert_eq!(
            rt.state.m.view,
            View::Search {
                query: "Polar".into(),
                kind
            }
        );
        assert_eq!(rt.state.m.total, count);
        if kind.is_some() {
            assert_eq!(rt.state.m.item(0).unwrap().search_kind, kind);
        }
    }
    key(&mut rt, Key::End, false, false);
    wait(&mut rt, &events, |m| m.item(242).is_some())?;
    assert!(rt.presented("row-242").is_some());
    assert!(rt.presented("filter-artists").is_some());
    let song = rt.state.m.item(242).unwrap().id.clone();
    key(&mut rt, Key::Function(10), true, false);
    assert!(rt.presented("play-next").is_some());
    assert!(rt.presented("menu-open").is_none());
    rt.click("add-to-playlist");
    draw(&mut rt);
    rt.click("append-0");
    draw(&mut rt);
    wait(&mut rt, &events, |m| {
        !m.pending_changes.is_empty() && !m.loading && m.item(242).is_some()
    })?;
    assert_eq!(rt.state.m.entries[0].songs, [song.as_str()]);
    assert!(rt.presented("row-242").is_some());
    assert_eq!(rt.state.m.selected.cursor, Some(242));
    key(&mut rt, Key::Enter, false, false);
    wait(&mut rt, &events, |m| {
        matches!(m.view, View::Songs(_))
            && m.selected
                .cursor
                .and_then(|i| m.item(i))
                .is_some_and(|it| it.id == song)
    })?;
    rt.click("history-CaretLeftFill");
    draw(&mut rt);
    wait(&mut rt, &events, |m| {
        m.view.is_search() && !m.loading && m.item(242).is_some()
    })?;
    assert_eq!(
        rt.state.m.view,
        View::Search {
            query: "Polar".into(),
            kind: Some(Kind::Song)
        }
    );
    assert!(rt.presented("row-242").is_some());
    key(&mut rt, Key::Command('f'), false, true);
    assert_eq!(rt.state.search.text, "Polar");
    key(&mut rt, Key::Text("picks".into()), false, false);
    assert_eq!(rt.state.m.search.text, "picks");
    key(&mut rt, Key::Enter, false, false);
    wait(&mut rt, &events, |m| !m.loading && m.total == 1)?;
    assert_eq!(
        rt.state.m.item(0).unwrap().search_kind,
        Some(Kind::Playlist)
    );
    rt.click("search");
    draw(&mut rt);
    assert_eq!(rt.state.search.text, "picks");
    rt.click("clear");
    draw(&mut rt);
    assert!(rt.state.search.text.is_empty());
    Ok(())
}

#[test]
fn search_reveals_an_albumless_song_beyond_the_first_page() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    db.replace(&Snapshot {
        songs: (0..125)
            .map(|i| Record {
                id: i.to_string(),
                title: if i == 124 {
                    "Zephyr".into()
                } else {
                    format!("Song {i}")
                },
                artist_id: "artist".into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("search");
    key(&mut rt, Key::Text("Zephyr".into()), false, false);
    wait(&mut rt, &events, |m| {
        m.search.visible() && m.search.hits.len() == 1
    })?;
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Enter, false, false);
    wait(&mut rt, &events, |m| {
        m.selected.cursor == Some(124) && m.item(124).is_some()
    })?;
    assert_eq!(rt.state.m.item(124).unwrap().title, "Zephyr");
    assert!(rt.presented("row-124").is_some());
    rt.click("history-CaretLeftFill");
    draw(&mut rt);
    wait(&mut rt, &events, |m| m.search.visible())?;
    assert_eq!(rt.state.search.text.as_str(), "Zephyr");
    assert_eq!(rt.state.m.search.cursor, Some(0));
    Ok(())
}

#[test]
fn album_menu_and_drag_use_all_selected_releases_in_grid_order() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let albums = ["A", "B", "C"].map(|name| Record {
        id: name.into(),
        title: name.into(),
        count: 1,
        ..Default::default()
    });
    db.replace(&Snapshot {
        albums: albums.to_vec(),
        songs: albums
            .iter()
            .map(|album| Record {
                id: format!("song-{}", album.id),
                album_id: album.id.clone(),
                title: album.title.clone(),
                ..Default::default()
            })
            .collect(),
        playlists: vec![Playlist {
            id: "mix".into(),
            name: "Mix".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("Albums");
    draw(&mut rt);
    wait(&mut rt, &events, |m| {
        m.view.tile_grid() && m.item(2).is_some()
    })?;
    key(&mut rt, Key::Right, false, false);
    key(&mut rt, Key::Right, true, false);
    let expected = [0, 1].map(|i| format!("song-{}", rt.state.m.item(i).unwrap().id));
    key(&mut rt, Key::Function(10), true, false);
    for _ in 0..3 {
        if rt.presented_focus_key() == Some("add-album") {
            break;
        }
        key(&mut rt, Key::Tab, false, false);
    }
    assert_eq!(rt.presented_focus_key(), Some("add-album"));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Add 2 albums to queue"))
    );
    key(&mut rt, Key::Enter, false, false);
    assert!(rt.state.m.dialog.is_none());
    wait(&mut rt, &events, |m| !m.upcoming.is_empty()).context("queue selected albums")?;
    assert_eq!(
        rt.state
            .m
            .upcoming
            .iter()
            .map(|it| &it.id)
            .collect::<Vec<_>>(),
        expected.each_ref()
    );
    let (x, y) = rt.find("tile-0").unwrap();
    let (to_x, to_y) = rt.find("playlist-0").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(to_x, to_y);
    draw(&mut rt);
    assert_eq!(
        rt.presented("playlist-drop").unwrap().0,
        rt.presented("playlist-0").unwrap().0
    );
    rt.pointer_up(to_x, to_y);
    // Let Rune resolve the drop hit before waiting on worker events.
    draw(&mut rt);
    wait(&mut rt, &events, |m| !m.pending_changes.is_empty())
        .context("drop selected albums on playlist")?;
    assert_eq!(
        rt.state.m.pending_changes[0].local.as_ref().unwrap().songs,
        expected
    );
    Ok(())
}

#[test]
fn repeated_backspace_in_the_queue_never_edits_the_playlist() -> Result<()> {
    use muswag_library::{Queue, QueueGap, Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let ids = (0..6).map(|i| i.to_string()).collect::<Vec<_>>();
    db.replace(&Snapshot {
        songs: ids
            .iter()
            .map(|id| Record {
                id: id.clone(),
                title: format!("Song {id}"),
                ..Default::default()
            })
            .collect(),
        playlists: vec![Playlist {
            id: "p".into(),
            name: "Mix".into(),
            songs: ids.clone(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    db.prepare_search();
    let mut queue = Queue::default();
    queue.insert(ids[2..].to_vec(), QueueGap::Enqueue);
    db.save_queue(&mut queue, 0., (70, false))?;
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("playlist-0");
    draw(&mut rt);
    wait(&mut rt, &events, |m| {
        m.current_playlist().is_some() && m.item(5).is_some() && m.upcoming.len() == 4
    })?;
    rt.click("row-0");
    draw(&mut rt);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [0, 1]);
    for _ in 0..80 {
        key(&mut rt, Key::Tab, false, false);
        if rt.presented_focus_key() == Some("remove-0") {
            break;
        }
    }
    assert_eq!(rt.presented_focus_key(), Some("remove-0"));
    assert!(rt.state.queue_selection.focused);
    assert!(rt.state.m.selected.is_empty());
    key(&mut rt, Key::Delete, false, false);
    key(&mut rt, Key::Backspace, false, false);
    rt.click("row-0");
    draw(&mut rt);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [0, 1]);
    let k = rt.state.m.queue_keys[1];
    rt.click(&format!("q-{k}"));
    draw(&mut rt);
    assert_eq!(rt.state.queue_selection.cursor, Some(k));
    assert!(rt.state.m.selected.is_empty());
    let next = rt.state.m.queue_keys[2];
    key(&mut rt, Key::Backspace, false, false);
    key(&mut rt, Key::Backspace, false, false);
    wait(&mut rt, &events, |m| m.queue_keys.len() == 3)?;
    assert!(!rt.state.m.queue_keys.contains(&k));
    assert_eq!(rt.state.queue_selection.cursor, Some(next));
    assert!(!rt.state.queue_selection.contains(next));
    key(&mut rt, Key::Backspace, false, false);
    assert!(rt.state.m.selected.is_empty());
    assert!(rt.state.m.selected.cursor.is_none());

    // Select all still belongs to the queue, even with no selected row.
    key(&mut rt, Key::Command('a'), false, true);
    assert_eq!(
        rt.state
            .pending_selection(rt.state.m.queue_keys[0])
            .keys
            .len(),
        3
    );
    key(&mut rt, Key::Delete, false, false);
    wait(&mut rt, &events, |m| m.queue_keys.is_empty())?;
    assert!(rt.state.m.now.is_none());
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Backspace, false, false);
    assert!(rt.state.m.selected.cursor.is_none());
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    assert!(db.load_queue()?.upcoming().is_empty());
    assert!(db.pending()?.is_empty());
    assert_eq!(db.playlists()?[0].songs, ids);
    Ok(())
}

#[test]
fn retry_a_broken_first_page_without_restarting_the_session() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let catalog = |duration| Snapshot {
        songs: vec![Record {
            id: "first".into(),
            title: "First song".into(),
            duration,
            ..Default::default()
        }],
        ..Default::default()
    };
    // JSON encodes the non-finite duration as null, so the first row fails to decode.
    db.replace(&catalog(f64::NAN))?;
    db.prepare_search();
    let (mut rt, events) = profile.opening();
    wait(&mut rt, &events, |m| m.online && m.can_retry_library()).context("initial read")?;
    assert!(rt.presented("retry-library").is_some());

    let generation = rt.state.m.generation;
    rt.state.focus_queue();
    rt.click("retry-library");
    draw(&mut rt);
    assert_ne!(rt.state.m.generation, generation);
    wait(&mut rt, &events, |m| m.can_retry_library()).context("click retry")?;
    assert!(!rt.state.m.search.focused && !rt.state.queue_selection.focused);

    db.replace(&catalog(120.0))?;
    key(&mut rt, Key::Enter, false, false);
    wait(&mut rt, &events, |m| m.total == 1 && !m.loading).context("keyboard retry")?;
    assert!(rt.state.m.error.is_empty() && rt.state.m.online);
    assert!(rt.presented("retry-library").is_none());
    assert!(rt.presented("row-0").is_some());
    assert!(profile.server.try_recv()?.is_none());
    Ok(())
}

#[test]
fn retry_library_after_another_instance_exits_and_a_saved_value_is_repaired() -> Result<()> {
    let (profile, db) = Profile::new()?;
    let lock = Library::lock_session(profile.dir.path())?;
    db.save("listen_clock", &"invalid clock")?;
    let (mut rt, events) = profile.opening();
    wait(&mut rt, &events, |m| !m.error.is_empty())?;
    assert!(!rt.state.m.online);
    assert!(rt.state.m.error.contains("already running"));
    assert!(rt.presented("retry-library").is_some());
    assert!(!profile.dir.path().join("audio.sqlite").exists());
    drop(lock);
    rt.click("retry-library");
    draw(&mut rt);
    wait(&mut rt, &events, |m| m.error.contains("listen_clock"))?;
    assert!(!rt.state.m.online);
    assert_eq!(db.load::<String>("listen_clock")?, "invalid clock");
    assert!(profile.server.try_recv()?.is_none());
    db.save(
        "listen_clock",
        &serde_json::json!({"key":null,"started":0,"heard":0.0,"duration":0.0,"sent":false}),
    )?;
    rt.click("retry-library");
    draw(&mut rt);
    wait(&mut rt, &events, |m| m.online && !m.loading)?;
    assert!(rt.state.m.error.is_empty());
    assert!(rt.presented("retry-library").is_none());
    assert!(Library::lock_session(profile.dir.path()).is_err());
    drop(rt);
    let _next = Library::lock_session(profile.dir.path())?;
    Ok(())
}

#[test]
fn settings_keep_catalog_progress_visible_when_playlist_sync_fails() -> Result<()> {
    let (profile, db) = Profile::new()?;
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.update(|s, tx| s.act(A::Settings(Section::ServerSync), tx));
    draw(&mut rt);
    profile.respond_to_ping(true)?;
    wait(&mut rt, &events, |m| m.server_reachable == Some(true))?;
    rt.click("sync-now");
    draw(&mut rt);
    // Let playlists fail while the catalog is still waiting for the artist list.
    let receive = || {
        profile
            .server
            .recv_timeout(Duration::from_secs(5))?
            .context("missing refresh request")
    };
    let mut artists = None;
    for _ in 0..3 {
        let req = receive()?;
        match req.url() {
            "/rest/getScanStatus.view" => req.respond(Response::from_string(
                r#"{"subsonic-response":{"status":"ok"}}"#,
            ))?,
            "/rest/getPlaylists.view" => req.respond(Response::empty(503))?,
            "/rest/getArtists.view" => artists = Some(req),
            _ => anyhow::bail!("unexpected refresh request"),
        }
    }
    wait(&mut rt, &events, |m| {
        m.sync.playlist_error.is_some()
            && m.sync.catalog.as_ref().and_then(|scan| scan.stage) == Some(CatalogProgress::Artists)
    })?;
    assert!(rt.presented("sync-spinner").is_some());
    assert!(rt.state.m.error.is_empty());
    artists
        .context("no artist request")?
        .respond(Response::from_string(
            r#"{"subsonic-response":{"status":"ok","artists":{}}}"#,
        ))?;
    receive()?.respond(Response::from_string(
        r#"{"subsonic-response":{"status":"ok","albumList2":{}}}"#,
    ))?;
    receive()?.respond(Response::from_string(
        r#"{"subsonic-response":{"status":"ok","searchResult3":{}}}"#,
    ))?;
    wait(&mut rt, &events, |m| !m.sync.active())?;
    assert!(rt.state.m.sync.catalog_error.is_none());
    assert!(rt.elements().iter().any(|e| {
        e.path.contains("sync-errors")
            && e.text.as_deref() == Some("Playlists · Server unavailable (HTTP 503).")
    }));
    assert!(rt.presented("sync-spinner").is_none());
    assert!(
        rt.elements().iter().any(
            |e| e.path.contains("library-sync") && e.text.as_deref() == Some("Sync incomplete")
        )
    );
    Ok(())
}

#[test]
fn slow_limit_input_does_not_evict_cached_audio() -> Result<()> {
    use muswag_library::{Client, audio::AudioCache};
    let (profile, db) = Profile::new()?;
    let client = Client::new(db.credentials()?.unwrap())?;
    drop(db);
    let count = || {
        std::fs::read_dir(profile.dir.path().join("audio"))
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|s| s == "media"))
            .count()
    };
    {
        let cache = AudioCache::open(profile.dir.path())?;
        cache.resize(1_000_000_000)?;
        let source = cache.source(&client, "dummy", true)?;
        profile
            .server
            .recv_timeout(Duration::from_secs(5))?
            .unwrap()
            .respond(Response::from_data(vec![0u8; 3_000_000]))?;
        let start = Instant::now();
        while !source.progress().finished() || count() != 1 {
            ensure!(
                start.elapsed() < Duration::from_secs(5),
                "fixture not ready"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let (mut rt, _) = profile.launch()?;
    key(&mut rt, Key::Command(','), false, true);
    rt.click("playback-settings");
    draw(&mut rt);
    rt.click("field-5");
    assert_eq!(count(), 1);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 1000);
    key(&mut rt, Key::Command('a'), false, true);
    key(&mut rt, Key::Text("2".into()), false, false);
    rt.frame(0.6);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 1000);
    key(&mut rt, Key::Text("000".into()), false, false);
    key(&mut rt, Key::Enter, false, false);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 2000);
    drop(rt);
    assert_eq!(count(), 1);
    Ok(())
}

#[test]
fn songs_select_all_enqueues_unmounted_pages_in_display_order() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let songs = (0..243)
        .rev()
        .map(|i| Record {
            id: i.to_string(),
            title: format!("Song {i:03}"),
            ..Default::default()
        })
        .collect();
    db.replace(&Snapshot {
        songs,
        ..Default::default()
    })?;
    let expected = db.song_ids(SongOrder::default(), std::iter::once(0..243).collect())?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("row-0");
    draw(&mut rt);
    key(&mut rt, Key::Command('a'), false, true);
    assert_eq!(rt.state.m.selected.len(), expected.len());
    assert!(rt.presented("row-242").is_none());
    key(&mut rt, Key::Enter, true, true);
    wait(&mut rt, &events, |m| m.manual_len == 243)?;
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    let saved = db.load_queue()?;
    assert!(saved.upcoming().iter().map(|o| &o.id).eq(expected.iter()));
    Ok(())
}

#[test]
fn undo_restores_duplicate_playlist_rows_across_pages() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let ids = (0..206).map(|i| i.to_string()).collect::<Vec<_>>();
    db.replace(&Snapshot {
        songs: ids
            .iter()
            .map(|id| Record {
                id: id.clone(),
                title: format!("Song {id}"),
                ..Default::default()
            })
            .collect(),
        playlists: vec![Playlist {
            id: "p".into(),
            name: "Mix".into(),
            songs: ids.iter().chain(ids.iter()).cloned().collect(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("playlist-0");
    draw(&mut rt);
    wait(&mut rt, &events, |m| {
        m.current_playlist().is_some() && m.item(5).is_some()
    })?;
    rt.click("row-0");
    draw(&mut rt);
    key(&mut rt, Key::Command('a'), false, true);
    assert_eq!(rt.state.m.selected.len(), 412);
    key(&mut rt, Key::Backspace, false, false);
    wait(&mut rt, &events, |m| {
        m.current_playlist().is_some_and(|p| p.songs.is_empty())
    })?;
    assert!(rt.state.m.dialog.is_none());
    key(&mut rt, Key::Command('z'), false, true);
    wait(&mut rt, &events, |m| m.total == 412)?;
    let expected = ids.iter().chain(ids.iter()).cloned().collect::<Vec<_>>();
    assert_eq!(rt.state.m.current_playlist().unwrap().songs, expected);
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    assert_eq!(db.playlists()?[0].songs, expected);
    assert!(db.pending()?.is_empty());
    Ok(())
}

#[test]
fn select_all_reaches_unloaded_queue_and_undo_restores_continuation() -> Result<()> {
    use muswag_library::{Queue, Record, Snapshot, SourceRef, SourceWindow};
    let (profile, mut db) = Profile::new()?;
    let ids = (0..200).map(|i| format!("{i:03}")).collect::<Vec<_>>();
    db.replace(&Snapshot {
        songs: ids
            .iter()
            .map(|id| Record {
                id: id.clone(),
                title: format!("Song {id}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    })?;
    db.prepare_search();
    let mut queue = Queue::default();
    let order = SongOrder::default();
    let window = SourceWindow::saved(SourceRef::Songs(order), db.snapshot_songs(order)?);
    queue.start_source(&db, window, None, None)?;
    queue.source_name = "Songs".into();
    db.save_queue(&mut queue, 43., (70, false))?;
    drop(db);
    let (mut rt, events) = profile.launch()?;
    wait(&mut rt, &events, |m| {
        m.queue_keys.len() == 50 && m.total == 200
    })?;
    let first = rt.state.m.queue_keys[0];
    rt.click(&format!("q-{first}"));
    draw(&mut rt);
    key(&mut rt, Key::Command('a'), false, true);
    assert!(rt.state.pending_selection(first).remaining.is_some());
    assert_eq!(rt.state.pending_selection(first).len(), 199);
    assert_eq!(rt.state.queue_keys(first).len(), 200);
    assert!(rt.presented("queue-selected").is_some());
    key(&mut rt, Key::Delete, false, false);
    wait(&mut rt, &events, |m| m.queue_keys.is_empty())?;
    assert_eq!(rt.state.m.queue_tail.count, 0);
    assert_eq!(rt.state.m.now.as_ref().unwrap().id, "000");
    assert_eq!(rt.state.m.pos, 43.);
    rt.click("undo-removal");
    wait(&mut rt, &events, |m| {
        m.queue_keys.len() == 50 && m.queue_tail.count == 149
    })?;
    assert_eq!(rt.state.m.queue_keys[0], first);
    let playing = rt.state.m.now.as_ref().unwrap().key;
    secondary(&mut rt, &format!("q-{playing}"));
    rt.click("clear-upcoming");
    wait(&mut rt, &events, |m| m.queue_keys.is_empty())?;
    assert_eq!(rt.state.m.now.as_ref().unwrap().key, playing);
    key(&mut rt, Key::Command('z'), false, true);
    wait(&mut rt, &events, |m| {
        m.queue_keys.len() == 50 && m.queue_tail.count == 149
    })?;
    drop(rt);
    let db = Library::open(profile.dir.path(), None)?;
    let saved = db.load_queue()?;
    assert_eq!(saved.current.as_ref().unwrap().id, "000");
    assert_eq!(saved.upcoming().len(), 50);
    let w = saved.window.unwrap();
    assert_eq!(w.next.as_deref(), Some("051"));
    assert_eq!(w.read(&db, w.end..200)?, ids[51..]);
    Ok(())
}

#[test]
fn quick_menu_plays_next_ahead_of_manual_tracks_and_filters_playlist_destinations() -> Result<()> {
    use muswag_library::{Queue, Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    let ids = ["first", "second", "later"];
    db.replace(&Snapshot {
        albums: vec![Record {
            id: "album".into(),
            title: "Lighthouse".into(),
            count: 2,
            ..Default::default()
        }],
        songs: ids
            .iter()
            .enumerate()
            .map(|(i, id)| Record {
                id: id.to_string(),
                title: ["Cirrus", "Breeze", "Finisher"][i].into(),
                album_id: if i < 2 { "album".into() } else { String::new() },
                album: if i < 2 {
                    "Lighthouse".into()
                } else {
                    String::new()
                },
                track: Some(i + 1),
                ..Default::default()
            })
            .collect(),
        playlists: vec![
            Playlist {
                id: "readonly".into(),
                name: "Evening (shared)".into(),
                readonly: true,
                ..Default::default()
            },
            Playlist {
                id: "day".into(),
                name: "Afternoon".into(),
                ..Default::default()
            },
            Playlist {
                id: "night".into(),
                name: "Evening mix".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    })?;
    db.prepare_search();
    let mut queue = Queue::default();
    queue.insert(vec!["later".into()], QueueGap::Enqueue);
    db.save_queue(&mut queue, 0., (70, false))?;
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("search");
    key(&mut rt, Key::Text("Cirrus".into()), false, false);
    wait(&mut rt, &events, |m| {
        m.search.current() && m.search.hits.len() == 1
    })?;
    secondary(&mut rt, "hit-0");
    assert!(rt.presented("play-next").is_some());
    assert!(rt.presented("menu-favorite").is_some());
    assert!(rt.presented("menu-open").is_some());
    assert!(rt.presented("results").is_some());
    rt.click("play-next");
    draw(&mut rt);
    wait(&mut rt, &events, |m| m.upcoming.len() == 2)?;
    assert_eq!(
        rt.state
            .m
            .upcoming
            .iter()
            .map(|it| it.id.as_str())
            .collect::<Vec<_>>(),
        ["first", "later"]
    );
    assert_eq!(rt.presented_focus_key(), Some("search"));
    assert!(rt.state.m.search.visible());
    assert_eq!(rt.state.m.search.cursor, Some(0));
    assert!(rt.presented("all-results-enter").is_none());
    key(&mut rt, Key::Function(10), true, false);
    assert!(rt.presented("add-to-playlist").is_some());
    key(&mut rt, Key::Escape, false, false);
    key(&mut rt, Key::Enter, true, true);
    wait(&mut rt, &events, |m| m.upcoming.len() == 3)?;
    assert_eq!(rt.state.m.upcoming[2].id, "first");
    assert!(rt.state.m.search.visible());
    rt.click("clear");
    key(&mut rt, Key::Text("Lighthouse".into()), false, false);
    wait(&mut rt, &events, |m| {
        m.search.current() && m.search.hits.first().is_some_and(|h| h.item.id == "album")
    })?;
    let (x, y) = rt.find("more-hit-0").unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    rt.click("more-hit-0");
    draw(&mut rt);
    assert!(rt.presented("add-album").is_some());
    assert!(rt.presented("playlist-picker").is_none());
    let (x, y) = rt.find("add-to-playlist").unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("playlist-filter"));
    key(&mut rt, Key::Text("eVeNiNg".into()), false, false);
    assert_eq!(rt.state.m.search.text, "Lighthouse");
    for (i, p) in rt.state.m.entries.iter().enumerate() {
        assert_eq!(
            rt.presented(&format!("append-{i}")).is_some(),
            p.id == "night"
        );
    }
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Enter, false, false);
    wait(&mut rt, &events, |m| !m.pending_changes.is_empty())?;
    let saved = rt.state.m.pending_changes[0].local.as_ref().unwrap();
    assert_eq!(saved.id, "night");
    assert_eq!(saved.songs, ["first", "second"]);
    assert_eq!(rt.presented_focus_key(), Some("search"));
    assert!(rt.state.m.dialog.is_none());
    Ok(())
}

#[test]
fn album_more_button_can_seed_a_new_playlist_in_track_order() -> Result<()> {
    use muswag_library::{Record, Snapshot};
    let (profile, mut db) = Profile::new()?;
    db.replace(&Snapshot {
        albums: vec![Record {
            id: "a".into(),
            title: "Arc".into(),
            count: 3,
            ..Default::default()
        }],
        songs: [3, 1, 2]
            .map(|i| Record {
                id: i.to_string(),
                title: format!("Track {i}"),
                track: Some(i),
                album_id: "a".into(),
                ..Default::default()
            })
            .to_vec(),
        ..Default::default()
    })?;
    db.prepare_search();
    drop(db);
    let (mut rt, events) = profile.launch()?;
    rt.click("Albums");
    draw(&mut rt);
    wait(&mut rt, &events, |m| {
        m.view.tile_grid() && m.item(0).is_some()
    })?;
    let (x, y) = rt.find("more-tile-0").unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    rt.click("more-tile-0");
    draw(&mut rt);
    assert!(rt.state.m.view.tile_grid());
    rt.click("add-to-playlist");
    draw(&mut rt);
    assert!(rt.presented("no-playlists").is_some());
    rt.click("new-from-selection");
    draw(&mut rt);
    assert_eq!(rt.state.m.dialog, Some(Dialog::Create));
    rt.click("field-0");
    key(&mut rt, Key::Text("Album order".into()), false, false);
    rt.click("submit");
    wait(&mut rt, &events, |m| !m.pending_changes.is_empty())?;
    let local = rt.state.m.pending_changes[0].local.as_ref().unwrap();
    assert_eq!(local.songs, ["1", "2", "3"]);
    Ok(())
}
