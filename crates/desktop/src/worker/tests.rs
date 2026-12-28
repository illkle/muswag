use super::*;
pub(super) fn state(dir: &std::path::Path) -> Result<(State, Receiver<Event>)> {
    let db = Library::open(dir, None)?;
    let (events, rx) = unbounded();
    Ok((State::new(db, events, unbounded().0, unbounded().0), rx))
}

#[test]
fn volume_drag_persists_only_the_final_value_without_echoing_moves() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, events) = state(dir.path())?;
    s.db.save("volume", &(70u8, true))?;
    for percent in [40, 51, 80] {
        s.control(Control::Volume {
            percent,
            muted: false,
            save: false,
        })?;
    }
    assert_eq!((s.volume, s.muted), (80, false));
    assert_eq!(s.db.load::<(u8, bool)>("volume")?, (70, true));
    s.control(Control::Volume {
        percent: 80,
        muted: false,
        save: true,
    })?;
    assert_eq!(s.db.load::<(u8, bool)>("volume")?, (80, false));
    assert!(events.is_empty());
    s.restore()?;
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|e| matches!(e, Event::Volume(80, false)))
    );
    Ok(())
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
        release: "2025".into(),
        duration: 183.,
        count: if id == "a" { 1 } else { 2 },
        genre: "Jazz".into(),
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
    let discography = state.page(
        &View::Discography {
            id: "artist".into(),
            name: "Credited name".into(),
            favorites: false,
        },
        0,
    )?;
    assert_eq!(discography.releases.len(), 2);
    for (_, release) in discography.releases {
        assert_eq!(release.release_info, "2025 • 3:03 • Jazz");
    }
    let release = state.page(
        &View::Album {
            id: "a".into(),
            name: "A".into(),
        },
        0,
    )?;
    assert_eq!(release.metadata, "2025 • 1 song • 3:03 • Jazz");
    state.select_groups(
        Media::Album,
        vec![page.rows[1].id.clone()],
        Destination::Add(None, QueueGap::Enqueue),
    )?;
    assert_eq!(
        state
            .queue
            .upcoming()
            .iter()
            .map(|o| o.id.as_str())
            .collect::<Vec<_>>(),
        ["2", "3"]
    );
    state.queue.clear();
    state.start_source(view, PlayFrom::Shuffle)?;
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
    assert_eq!(s.playlist_start("mix", 1)?, 1);
    assert_eq!(s.playlist_start("mix", 2)?, 1);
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
    // A background publication can commit before the worker gets Synced.
    // The total belongs to the current view until that notification.
    data.songs.push(Record {
        id: "new".into(),
        ..Default::default()
    });
    s.db.sync_connection()?.replace(&data)?;
    assert_eq!(s.page(&View::songs(), PAGE)?.total, PAGE + 1);
    s.handle(Request::Synced(Ok(true)))?;
    assert_eq!(s.page(&View::songs(), 0)?.total, PAGE + 2);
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
fn seek_checkpoints_progress_without_publishing_a_new_queue() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut s, events) = state(dir.path())?;
    s.queue.start(vec!["track".into(), "next".into()], Some(0));
    s.persist()?;
    // A progress checkpoint must not commit unrelated in-memory changes.
    s.queue.insert(vec!["unsaved".into()], QueueGap::Enqueue);
    let key = s.queue.current.as_ref().unwrap().key;
    s.control(Control::Seek(key, 7.5))?;
    assert!(matches!(events.try_recv(), Ok(Event::Position(7.5, _))));
    assert!(matches!(events.try_recv()?, Event::SeekHandled(k) if k == key));
    s.control(Control::Seek(key + 1, 42.))?;
    assert!(events.is_empty());
    drop(s);
    let db = Library::open(dir.path(), None)?;
    assert_eq!(db.load::<f64>("position")?, 7.5);
    let saved = db.load_queue()?;
    assert_eq!(saved.current.as_ref().unwrap().key, key);
    assert_eq!(saved.upcoming().len(), 1);
    assert_eq!(saved.upcoming()[0].id, "next");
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
        state
            .selected_groups(
                &View::Albums { favorites: false },
                ranges.clone(),
                AlbumOrder::Year
            )?
            .1,
        ["a", "b"]
    );
    let order = SongOrder {
        field: SongField::Title,
        descending: true,
    };
    assert_eq!(
        state
            .selected_groups(&View::Songs(SongList::All(order)), ranges, AlbumOrder::Year)?
            .1,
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

#[test]
fn visible_favorites_are_captured_before_the_worker_or_dialog_can_reorder_them() -> Result<()> {
    use crate::{Action, Model};
    let dir = tempfile::tempdir()?;
    let (mut state, _) = state(dir.path())?;
    state.client = Some(Client::new(Credentials::new(
        "http://127.0.0.1:1",
        "fixture",
        "fixture",
    )?)?);
    state.db.replace(&Snapshot {
        songs: ["a", "b"]
            .map(|id| Record {
                id: id.into(),
                ..Default::default()
            })
            .to_vec(),
        playlists: vec![Playlist {
            id: "mix".into(),
            name: "Mix".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    state.library()?;
    for id in ["a", "b"] {
        state.db.want_star(Media::Song, id, true)?;
    }
    let (worker, requests) = test_worker();
    let mut model = Model::<()>::with_worker(worker);
    model.online = true;
    model.view = View::Songs(SongList::Favorites(SongOrder::default()));
    model.set_page(0, state.page(&model.view, 0)?);
    let clicked = model.item(0).unwrap().id.clone();
    model.act(Action::Select(0, false, false));
    model.act(Action::Add);
    model.act(Action::Append("mix".into()));
    model.act(Action::CreateSelected);
    let writer = state.db.sync_connection()?;
    writer.want_star(Media::Song, &clicked, false)?;
    model.set_page(0, state.page(&model.view, 0)?);
    assert_ne!(model.item(0).unwrap().id, clicked);
    model.form.fields[0].1 = "From selection".into();
    model.act(Action::Submit);
    for _ in 0..3 {
        state.handle(requests.try_recv()?)?;
    }
    assert_eq!(state.queue.upcoming()[0].id, clicked);
    assert_eq!(state.playlists.len(), 2);
    for p in state.playlists.iter() {
        assert_eq!(p.songs, std::slice::from_ref(&clicked));
    }
    Ok(())
}

#[test]
fn unloaded_ranges_reject_a_changed_list_without_partial_additions() -> Result<()> {
    use crate::{Action, Model};
    let dir = tempfile::tempdir()?;
    let (mut state, _) = state(dir.path())?;
    let mut writer = state.db.sync_connection()?;
    for i in 0..=PAGE {
        writer.want_star(Media::Song, &i.to_string(), true)?;
    }
    let mut snapshot = Snapshot {
        songs: (0..=PAGE)
            .map(|i| Record {
                id: i.to_string(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    writer.replace(&snapshot)?;
    for v in [
        View::Songs(SongList::Favorites(SongOrder::default())),
        View::songs(),
    ] {
        let (worker, requests) = test_worker();
        let mut model = Model::<()>::with_worker(worker);
        model.online = true;
        model.view = v.clone();
        model.set_page(0, state.page(&model.view, 0)?);
        model.act(Action::Select(0, false, false));
        model.act(Action::Select(PAGE, true, false));
        model.act(Action::Add);
        if v.favorites() {
            writer.want_star(Media::Song, "new", true)?;
        } else {
            snapshot.songs[0].title = "reordered".into();
            writer.replace(&snapshot)?;
        }
        let e = state.handle(requests.try_recv()?).unwrap_err();
        assert!(e.to_string().contains("list changed"), "{e}");
        assert!(state.queue.upcoming().is_empty());
    }
    Ok(())
}

#[test]
fn filters_keep_catalog_order_across_pages_sort_changes_and_ranges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, events) = state(dir.path())?;
    let rows = (0..180)
        .map(|i| Record {
            id: format!("{i:03}"),
            title: format!("{} {:02}", if i % 2 == 0 { "Able" } else { "Écho" }, i % 17),
            album: format!("Record {}", i % 7),
            artist: format!("Artist {}", i % 5),
            album_id: format!("record-{}", i % 9),
            disc: Some(i % 2 + 1),
            track: Some(i % 4 + 1),
            added: format!("2026-03-{:02}", i % 28 + 1),
            release: if i % 10 == 0 {
                String::new()
            } else {
                format!("{}", 1980 + i % 38)
            },
            ..Default::default()
        })
        .collect::<Vec<_>>();
    state.db.replace(&Snapshot {
        songs: rows.clone(),
        albums: rows,
        ..Default::default()
    })?;
    let favorite = |id: &String| !id.ends_with('3');
    for i in 0..180 {
        let id = format!("{i:03}");
        if favorite(&id) {
            for kind in [Media::Song, Media::Album] {
                state.db.want_star(kind, &id, true)?;
            }
        }
    }
    let check = |s: &mut State, view: View, expected: Vec<String>| -> Result<()> {
        let second = s.page(&view, PAGE)?;
        assert_eq!(second.total, expected.len());
        assert_eq!(
            second.rows.into_iter().map(|r| r.id).collect::<Vec<_>>(),
            expected[PAGE..]
        );
        let at = PAGE as u32;
        let (_, selected) =
            s.selected_groups(&view, vec![1..4, at - 1..at + 2], s.prefs.album_order)?;
        assert_eq!(
            selected,
            [&expected[1..4], &expected[PAGE - 1..PAGE + 2]].concat()
        );
        Ok(())
    };
    for field in [SongField::Title, SongField::Artist, SongField::Album] {
        for descending in [true, false] {
            let order = SongOrder { field, descending };
            let all = state
                .db
                .song_ids(order, std::iter::once(0..180).collect())?;
            let start = state.db.song_position(order, "Echo")? as usize;
            let filtered = state
                .personal
                .filtered(&state.db, FavoriteOrder::Songs(order))?;
            assert_eq!(
                filtered.position("Echo"),
                all[..start].iter().filter(|s| favorite(s)).count()
            );
            check(
                &mut state,
                View::Songs(SongList::Favorites(order)),
                all.into_iter().filter(favorite).collect(),
            )?;
        }
    }
    // Local stars all use UTC timestamps. The database's favorite range
    // provides the expected newest-first sequence, including ties.
    let list = SongList::ByDateAdded { descending: true };
    let view = View::Songs(list);
    let latest = state.db.favorite_range(Media::Song, 0..180)?;
    let page = state.page(&view, 0)?;
    assert!(page.rows.iter().all(|row| row.date_added.len() == 10));
    let first_echo = page
        .rows
        .iter()
        .position(|r| r.title.starts_with("Écho"))
        .unwrap();
    state.handle(Request::Find(7, list, "echo".into()))?;
    assert!(matches!(events.try_recv(), Ok(Event::Jump(7, i)) if i == first_echo));
    check(&mut state, view.clone(), latest.clone())?;
    state.start_source(
        view,
        PlayFrom::Row {
            index: PAGE - 1,
            id: latest[PAGE - 1].clone(),
        },
    )?;
    assert_eq!(state.queue.current.as_ref().unwrap().id, latest[PAGE - 1]);
    assert_eq!(state.queue.upcoming()[0].id, latest[PAGE]);

    for order in [
        AlbumOrder::Artist,
        AlbumOrder::ArtistDesc,
        AlbumOrder::Added,
        AlbumOrder::Year,
        AlbumOrder::YearDesc,
    ] {
        state.prefs.album_order = order;
        let all = state.db.albums(order, 0, 180)?.0;
        check(
            &mut state,
            View::Albums { favorites: true },
            all.into_iter().map(|a| a.id).filter(favorite).collect(),
        )?;
    }
    Ok(())
}
