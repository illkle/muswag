use super::*;
pub(super) fn state(dir: &std::path::Path) -> Result<(State, Receiver<Event>)> {
    let db = Library::open(dir, None)?;
    let (events, rx) = unbounded();
    Ok((State::new(db, events, unbounded().0, unbounded().0), rx))
}
#[test]
fn refresh_failures_do_not_discard_successful_parallel_results() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, events) = state(dir.path())?;
    let remote = Playlist {
        id: "p".into(),
        name: "New".into(),
        ..Default::default()
    };
    state.busy = true;
    state.reading_playlists = true;
    assert!(
        state
            .handle(Request::Synced(Err(anyhow::anyhow!("bad album"))))
            .is_err()
    );
    assert_eq!(state.last_sync, 0);
    assert!(state.reading_playlists);
    assert!(state.handle(Request::Logout).is_err());
    state.handle(Request::PlaylistsRefreshed(Ok(vec![remote.clone()])))?;
    assert!(!state.reading_playlists);
    assert_eq!(state.db.playlists()?, std::slice::from_ref(&remote));
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Library(..)))
    );

    state.busy = true;
    state.reading_playlists = true;
    assert!(
        state
            .handle(Request::PlaylistsRefreshed(Err(anyhow::anyhow!(
                "bad playlist"
            ))))
            .is_err()
    );
    assert!(state.busy);
    state.handle(Request::Synced(Ok(true)))?;
    assert!(state.last_sync > 0);
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Library(..))));
    assert_eq!(state.db.playlists()?, [remote]);
    Ok(())
}

#[test]
fn artist_profile_lists_albums_but_shuffles_tracks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = state(dir.path())?;
    let album = |id: &str, artist: &str| Record {
        id: id.into(),
        artist_id: artist.into(),
        ..Default::default()
    };
    let song = |id: &str, album: &str, artist: &str| Record {
        id: id.into(),
        album_id: album.into(),
        artist_id: artist.into(),
        ..Default::default()
    };
    state.db.replace(&Snapshot {
        albums: vec![album("a", "artist"), album("b", "other")],
        songs: vec![
            song("1", "a", "artist"),
            song("2", "b", "artist"),
            song("3", "b", "other"),
        ],
        ..Default::default()
    })?;
    let view = View::Artist {
        id: "artist".into(),
        name: "Credited name".into(),
    };
    let page = state.page(&view, 0)?;
    assert_eq!(page.metadata, "1 album • 1 appearance");
    let detail = page.detail.unwrap();
    assert_eq!(detail.title, "Credited name");
    assert_eq!(detail.own_albums, 1);
    assert_eq!(page.rows[1].id, "b");
    assert_eq!(
        state.artist_selection("artist", std::iter::once(1..2).collect())?,
        ["2", "3"]
    );
    state.start_source(view, None)?;
    let mut ids = std::iter::once(state.queue.current.as_ref().unwrap())
        .chain(state.queue.upcoming())
        .map(|song| song.id.as_str())
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["1", "2"]);
    Ok(())
}

#[test]
fn playlist_pages_keep_full_order_artwork_duration_and_pending_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, _events) = state(dir.path())?;
    let songs: Vec<_> = (0..205)
        .map(|i| Record {
            id: i.to_string(),
            album_id: format!("a{}", i / 60),
            duration: 2.,
            ..Default::default()
        })
        .collect();
    let mut ids: Vec<_> = songs.iter().map(|r| r.id.clone()).collect();
    ids.insert(100, "99".into());
    let mut playlist = Playlist {
        id: "mix".into(),
        name: "Mix".into(),
        songs: ids.clone(),
        ..Default::default()
    };
    playlist.songs.insert(1, "missing".into());
    s.db.replace(&Snapshot {
        songs,
        playlists: vec![playlist.clone()],
        ..Default::default()
    })?;
    s.library()?;
    let view = View::Playlist {
        id: "mix".into(),
        name: "Mix".into(),
    };
    let first = s.page(&view, 0)?;
    assert_eq!(first.total, 207);
    assert!(first.rows[1].unavailable);
    assert!(s.playlist_start("mix", Some(1)).is_err());
    assert_eq!(s.playlist_start("mix", Some(2))?, Some(1));
    assert_eq!(first.rows.len(), PAGE);
    assert_eq!(first.playlist_art, [0, 61, 122, 182]);
    assert_eq!(
        first.detail.unwrap().artist,
        "207 songs • 6:52 • 1 unavailable"
    );
    assert_eq!(s.page(&view, PAGE)?.rows[0].id, "99");
    assert_eq!(s.page(&view, 2 * PAGE)?.rows.len(), 7);
    assert_eq!(
        s.playlist_ids("mix", vec![100..102, 206..210])?,
        ["99", "99", "204"]
    );
    assert_eq!(
        s.playlist_ids("mix", std::iter::once(0..u32::MAX).collect())?,
        ids
    );
    let mut local = playlist.clone();
    local.songs.reverse();
    s.db.enqueue_edit(
        Change {
            base: Some(playlist),
            local: Some(local),
            attempted: false,
        },
        None,
    )?;
    s.playlists()?;
    assert_eq!(s.page(&view, 0)?.rows[0].id, "204");
    Ok(())
}

#[test]
fn song_count_is_shared_between_pages_and_reset_on_refresh() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, _events) = state(dir.path())?;
    let mut data = Snapshot::default();
    for n in 0..=PAGE {
        data.songs.push(Record {
            id: n.to_string(),
            ..Default::default()
        });
    }
    s.db.replace(&data)?;
    s.library()?;
    assert_eq!(s.page(&View::songs(), 0)?.total, PAGE + 1);
    assert_eq!(s.page(&View::songs(), PAGE)?.total, PAGE + 1);
    s.db.replace(&Snapshot::default())?;
    s.library()?;
    assert_eq!(s.page(&View::songs(), 0)?.total, 0);
    Ok(())
}
#[test]
fn manual_mpv_choice_survives_a_stale_preferences_write_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, events) = state(dir.path())?;
    let auth = Credentials::new("http://127.0.0.1:1", "fixture", "fixture")?;
    s.db.login(&auth)?;
    let stale = Preferences {
        interval: 0,
        ..Default::default()
    };
    s.db.save("preferences", &stale)?;
    // This profile has synced before and automatic refresh is off.
    s.db.save("synced_at", &1_u64)?;
    s.restore()?;
    assert!(!s.busy);
    while events.try_recv().is_ok() {}
    let path = dir.path().join("mpv");
    let choice = path.to_string_lossy().to_string();
    let engine = engine::Engine {
        path,
        version: "0.42.0".into(),
        source: "Chosen manually",
    };
    s.handle(Request::Discovered(0, Some(choice.clone()), Ok(engine)))?;
    assert!(matches!(events.try_recv(),Ok(Event::EnginePath(p)) if p==choice));
    assert!(matches!(events.try_recv(), Ok(Event::Engine(Some(Ok(_))))));
    s.handle(Request::Preferences(Preferences {
        queue_open: true,
        ..stale
    }))?;
    drop(s);
    let (mut restored, _) = state(dir.path())?;
    restored.restore()?;
    assert!(restored.prefs.setup_done && restored.prefs.queue_open);
    assert_eq!(restored.prefs.mpv_path, choice);
    assert!(!restored.busy);
    Ok(())
}

#[test]
fn seeking_updates_only_the_position() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, events) = state(dir.path())?;
    s.queue.start(vec!["track".into()], Some(0));
    let key = s.queue.current.as_ref().unwrap().key;
    s.control(Control::Seek(key, 7.5))?;
    assert!(matches!(events.try_recv(), Ok(Event::Position(7.5, _))));
    assert!(matches!(events.try_recv()?, Event::SeekHandled(k) if k == key));
    s.control(Control::Seek(key + 1, 42.))?;
    assert!(events.is_empty());
    assert_eq!(s.db.load::<f64>("position")?, 7.5);
    assert!(s.db.load::<Option<Queue>>("queue")?.is_none());
    Ok(())
}

#[test]
fn selected_rows_use_the_order_captured_before_the_worker_runs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, _) = state(dir.path())?;
    let albums = [("a", "2020"), ("b", "2022"), ("c", "2021")].map(|(id, release)| Record {
        id: id.into(),
        release: release.into(),
        ..Default::default()
    });
    let songs = albums
        .iter()
        .map(|album| Record {
            id: album.id.clone(),
            title: album.id.clone(),
            album_id: album.id.clone(),
            ..Default::default()
        })
        .collect();
    state.db.replace(&Snapshot {
        albums: albums.into(),
        songs,
        ..Default::default()
    })?;
    state.prefs.album_order = AlbumOrder::YearDesc;
    let ranges = vec![0..1, 2..3];
    assert_eq!(
        state.selected_ids(View::Albums, ranges.clone(), AlbumOrder::Year)?,
        ["a", "b"]
    );
    let order = SongOrder {
        field: SongField::Title,
        descending: true,
    };
    assert_eq!(
        state.selected_ids(View::Songs(order), ranges, AlbumOrder::Year)?,
        ["c", "a"]
    );
    Ok(())
}

#[test]
fn old_song_window_without_next_resumes_in_saved_descending_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, _) = state(dir.path())?;
    let songs = (0..60)
        .map(|i| Record {
            id: format!("{i:02}"),
            artist: format!("Artist {i:02}"),
            ..Default::default()
        })
        .collect();
    s.db.replace(&Snapshot {
        songs,
        ..Default::default()
    })?;
    let current = serde_json::json!({"key":1, "id":"59"});
    s.db.save("queue_items", &vec![&current])?;
    s.db.save("queue_live", &serde_json::json!({
        "serial":1, "cursor":1, "current":current, "custom_order":false,
        "shuffled":false, "source_name":"Songs",
        "window":{"source":{"Songs":"artist-desc"}, "start":0, "end":1, "last":"59", "has_more":true}
    }))?;
    s.restore()?;
    assert_eq!(s.queue.upcoming()[0].id, "58");
    assert_eq!(s.queue.window.as_ref().unwrap().next.as_deref(), Some("08"));
    s.persist()?;
    let saved: serde_json::Value = s.db.load("queue_live")?;
    assert_eq!(saved["window"]["source"]["Songs"], "artist-desc");
    Ok(())
}
