use super::*;
fn snapshot(rows: Value) -> Result<Update> {
    let rows: Starred = serde_json::from_value(rows)?;
    let mut data = Update::default();
    data.favorites(Media::Song, rows.song);
    data.favorites(Media::Album, rows.album);
    data.favorites(Media::Artist, rows.artist);
    Ok(data)
}

#[test]
fn favorite_dates_sort_effective_stars_by_instant_and_keep_unknown_dates_last() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let stars = snapshot(serde_json::json!({"song":[
        {"id":"a", "title":"First", "starred":"2024-07-26T01:00:00+02:00"},
        {"id":"b", "title":"Zoë", "starred":"2024-07-25T23:00:00.010Z"},
        {"id":"c", "title":"Other", "starred":"2024-07-25T23:00:00.010Z"},
        {"id":"d", "title":"Undated"},
        {"id":"e", "title":"Last", "starred":"2024-07-29"},
        {"id":"f", "title":"Partial date", "starred":"2024"}
    ]}))?;
    db.apply_personal(&Resource::Favorites, stars, 1)?;
    let sorted = |descending| {
        db.favorite_index(
            FavoriteOrder::SongsByDate { descending },
            db.filtered_revision()?,
        )
    };
    let newest = sorted(true)?;
    assert_eq!(newest.ids(), ["e", "b", "c", "a", "d", "f"]);
    assert_eq!(newest.position("zoe"), 1);
    assert_eq!(newest.position("missing"), newest.ids().len());
    assert_eq!(sorted(false)?.ids(), ["a", "b", "c", "e", "d", "f"]);
    let records = db.favorite_records(Media::Song, newest.ids())?;
    assert_eq!(records[0].1.as_deref(), Some("2024-07-29"));
    assert!(records[4..].iter().all(|(_, date)| date.is_none()));
    db.want_star(Media::Song, "b", false)?;
    db.want_star(Media::Song, "pending", true)?;
    assert!(!newest.matches(
        FavoriteOrder::SongsByDate { descending: true },
        db.filtered_revision()?
    ));
    assert_eq!(sorted(true)?.ids(), ["pending", "e", "c", "a", "d", "f"]);
    Ok(())
}

#[test]
fn mixed_favorites_keep_catalog_keys_and_the_order_of_unavailable_items() -> Result<()> {
    use crate::{AlbumOrder, SongField, SongOrder};
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![Record {
            id: "local".into(),
            title: "Alpha".into(),
            artist: "Zulu".into(),
            album: "Last".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let stars = snapshot(serde_json::json!({
        "song":[
            {"id":"local","title":"Old title","artist":"Alpha","starred":"2026-03-01"},
            {"id":"remote","title":"Café \"Север\"","artist":"Beta","album":"First","starred":"2026-03-02"}
        ],
        "album":[{"id":"release","name":"First","artist":"Beta","starred":"2026-01-01"}]
    }))?;
    db.apply_personal(&Resource::Favorites, stars, 1)?;
    for kind in ["song", "album"] {
        for (id, date) in [
            ("a", "2026-01-01"),
            ("c", "2026-02-01"),
            ("b", "2026-02-01"),
        ] {
            db.db
                .execute("INSERT INTO favorites VALUES (?1,?2,?3)", [kind, id, date])?;
        }
    }
    let revision = db.filtered_revision()?;
    for field in [SongField::Title, SongField::Artist, SongField::Album] {
        for descending in [false, true] {
            let order = FavoriteOrder::Songs(SongOrder { field, descending });
            let index = db.favorite_index(order, revision)?;
            let local_first = (field == SongField::Title) != descending;
            let expected = if local_first {
                ["local", "remote"]
            } else {
                ["remote", "local"]
            };
            assert_eq!(index.ids()[..2], expected);
            assert_eq!(index.ids()[2..], ["b", "c", "a"]);
            if field == SongField::Title {
                assert_eq!(index.position("cafe \"сев"), usize::from(local_first));
            }
        }
    }
    let date = db.favorite_index(FavoriteOrder::SongsByDate { descending: true }, revision)?;
    assert_eq!(date.ids(), ["remote", "local", "b", "c", "a"]);
    assert_eq!(date.position("alpha"), 1);
    let albums = db.favorite_index(FavoriteOrder::Albums(AlbumOrder::Artist), revision)?;
    assert_eq!(albums.ids(), ["release", "b", "c", "a"]);
    Ok(())
}

#[test]
fn oldest_favorite_edit_only_counts_outstanding_revisions() -> Result<()> {
    use std::time::{Duration, UNIX_EPOCH};
    let dir = tempfile::tempdir()?;
    let db = Library::open(dir.path(), None)?;
    db.want_star(Media::Song, "a", true)?;
    db.db.execute(
        "UPDATE favorite_edits SET changed='2025-01-01T00:00:00.250Z'",
        [],
    )?;
    db.want_star(Media::Album, "b", true)?;
    let first = UNIX_EPOCH + Duration::from_millis(1_735_689_600_250);
    assert_eq!(db.personal_pending()?.oldest_edit, Some(first));
    db.want_star(Media::Song, "a", false)?;
    assert!(db.personal_pending()?.oldest_edit.unwrap() > first);
    db.want_star(Media::Album, "b", false)?;
    db.reconcile_stars()?;
    assert!(db.personal_pending()?.oldest_edit.is_none());
    Ok(())
}

#[test]
fn delayed_album_cannot_undo_a_new_scan_or_resurrect_a_deletion() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let mut writer = db.sync_connection()?;
    let r = Resource::Album("a".into());
    let delayed = || -> Result<Update> {
        let mut u = Update {
            requested_at: crate::sync::request_time(),
            ..Default::default()
        };
        u.album("a",&serde_json::json!({"id":"a","songCount":1,"song":[{"id":"old","starred":"2026","playCount":9}]}))?;
        Ok(u)
    };
    let old = delayed()?;
    writer.replace(&Snapshot {
        albums: vec![Record {
            id: "a".into(),
            ..Default::default()
        }],
        songs: vec![Record {
            id: "new".into(),
            album_id: "a".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    assert!(db.apply_personal(&r, old, 10)?.outdated);
    assert_eq!(db.album_song_ids("a")?, ["new"]);
    assert!(!db.fresh(&r, 1, 11)?);
    assert!(!db.is_starred(Media::Song, "old")?);
    assert!(db.counts()?.is_empty());
    let old = delayed()?;
    writer.replace(&Snapshot::default())?;
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    assert!(db.apply_personal(&r, old, 12)?.outdated);
    assert!(db.album_info("a")?.is_none());
    assert!(!db.fresh(&r, 1, 13)?);
    Ok(())
}

#[test]
fn catalogued_favorites_do_not_invalidate_playlists() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![Record {
            id: "s".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let data = snapshot(serde_json::json!({"song":[{"id":"s","title":"Known"}]}))?;
    assert!(
        !db.apply_personal(&Resource::Favorites, data, 1)?
            .fallback_tracks_changed
    );
    db.want_star(Media::Song, "s", false)?;
    assert!(!db.confirm_star(&db.next_star()?.unwrap())?);
    assert_eq!(db.tracks(["s"])?.len(), 1);
    Ok(())
}

#[test]
fn uncatalogued_tracks_work_in_playlists_and_pending_recent_until_removed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let data = snapshot(serde_json::json!({
        "song":[{"id":"s","title":"New","albumId":"a","duration":36}],
        "album":[{"id":"a","name":"Album","songCount":1}]
    }))?;
    assert!(
        db.apply_personal(&Resource::Favorites, data, 1)?
            .fallback_tracks_changed
    );
    let playlist = crate::Playlist {
        songs: vec!["s".into(), "missing".into(), "s".into()],
        ..Default::default()
    };
    let layout = db.playlist_layout(&playlist)?;
    assert_eq!(layout.positions, [0, 2]);
    assert_eq!(layout.seconds, 72.);
    db.log_listen("s", 100, 35.)?;
    let mut recent = Update::default();
    db.include_pending_albums(&mut recent, None)?;
    db.apply_personal(&Resource::Recent, recent, 2)?;
    assert_eq!(db.load::<Vec<Record>>("recent")?[0].id, "a");
    assert!(
        db.apply_personal(&Resource::Favorites, Update::default(), 3)?
            .fallback_tracks_changed
    );
    db.replace(&Snapshot::default())?;
    assert!(db.tracks(["s"])?.is_empty());
    assert!(db.playlist_layout(&playlist)?.positions.is_empty());
    Ok(())
}

#[test]
fn unstar_preserves_tracks_in_playlists_edits_and_the_saved_queue() -> Result<()> {
    for local in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let ids = ["playlist", "draft", "now", "later", "unsaved"];
        let data = snapshot(serde_json::json!({
            "song":ids.map(|id| serde_json::json!({"id":id,"title":id,"duration":37}))
        }))?;
        db.apply_personal(&Resource::Favorites, data, 1)?;
        let playlist = |id: &str| crate::Playlist {
            id: id.into(),
            name: id.into(),
            songs: vec![id.into(), id.into()],
            ..Default::default()
        };
        let saved = playlist("playlist");
        db.replace_playlists(std::slice::from_ref(&saved))?;
        db.enqueue_edit(
            crate::Change {
                base: None,
                local: Some(playlist("draft")),
                attempted: false,
            },
            None,
        )?;
        let mut queue = crate::Queue::default();
        queue.start(vec!["now".into(), "later".into()], Some(0));
        db.save_queue(&mut queue, 0., (80, false))?;
        if local {
            for id in ids {
                db.want_star(Media::Song, id, false)?;
                assert_eq!(db.confirm_star(&db.next_star()?.unwrap())?, id == "unsaved");
            }
        } else {
            let removed = db.apply_personal(&Resource::Favorites, Update::default(), 2)?;
            assert!(removed.fallback_tracks_changed);
        }
        assert!(db.stars()?.is_empty());
        assert!(db.tracks(["unsaved"])?.is_empty());
        let catalog = Snapshot {
            playlists: vec![saved],
            ..Default::default()
        };
        db.replace(&catalog)?;
        drop(db);
        let mut db = Library::open(dir.path(), None)?;
        assert_eq!(db.tracks(ids)?.len(), 4);
        for p in db.playlists()? {
            let layout = db.playlist_layout(&p)?;
            assert_eq!(layout.positions, [0, 1]);
            assert_eq!(layout.seconds, 74.);
        }
        db.finish_edit("draft", None, None)?;
        queue.start(vec!["other".into()], Some(0));
        db.save_queue(&mut queue, 0., (80, false))?;
        db.replace(&Snapshot::default())?;
        assert!(db.tracks(ids)?.is_empty());
    }
    Ok(())
}

#[test]
fn saved_source_retains_unloaded_tracks_until_the_queue_is_replaced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let data = snapshot(serde_json::json!({"song":[{"id":"a"},{"id":"b"}]}))?;
    db.apply_personal(&Resource::Favorites, data, 1)?;
    let mut queue = crate::Queue::default();
    queue.start(vec!["a".into()], Some(0));
    let mut window =
        crate::SourceWindow::saved(crate::SourceRef::Favorites, db.snapshot_favorites()?);
    window.end = 1;
    window.last = Some("a".into());
    window.next = Some("b".into());
    window.has_more = true;
    queue.window = Some(window);
    db.save_queue(&mut queue, 0., (80, false))?;
    let removed = db.apply_personal(&Resource::Favorites, Update::default(), 2)?;
    assert!(!removed.fallback_tracks_changed);
    assert_eq!(db.tracks(["b"])?.len(), 1);
    queue.start(vec!["a".into()], Some(0));
    db.save_queue(&mut queue, 0., (80, false))?;
    db.replace(&Snapshot::default())?;
    assert!(db.tracks(["b"])?.is_empty());
    assert_eq!(db.tracks(["a"])?.len(), 1);
    Ok(())
}

#[test]
fn unsent_listen_survives_detail_refresh_then_retry_counts_it_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let r = Resource::Album("a".into());
    let response = || -> Result<Update> {
        let mut u = Update::default();
        u.album("a",&serde_json::json!({"id":"a","playCount":0,"songCount":1,"song":[{"id":"s","playCount":0}]}))?;
        Ok(u)
    };
    db.apply_personal(&r, response()?, 1)?;
    db.log_listen("s", 1, 35.)?;
    let listen = db.claim_listen()?.unwrap();
    db.fail_listen(listen.seq, ListenFailure::worker_unavailable())?;
    db.apply_personal(&r, response()?, 2)?;
    assert!(db.personal_pending()?.is_empty());
    let retry = db.claim_listen()?.unwrap();
    assert_eq!(retry.seq, listen.seq);
    db.finish_listen(retry.seq, true)?;
    let counts = db.counts()?;
    assert_eq!(counts[&Media::Song]["s"], 1);
    assert_eq!(counts[&Media::Album]["a"], 1);
    assert!(db.claim_listen()?.is_none());
    Ok(())
}

#[test]
fn concurrent_details_merge_unrelated_hearts_but_reject_conflicts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.begin_personal_session()?;
    let version = db.favorite_version()?;
    let detail = |id: &str| -> Result<Update> {
        let mut u = Update {
            expected_version: Some(version),
            ..Default::default()
        };
        u.add(
            Media::Song,
            &serde_json::json!({"id":id,"starred":"2026-03-01"}),
        )?;
        Ok(u)
    };
    for id in ["a", "b"] {
        let r = Resource::Album(id.to_owned());
        assert!(!db.apply_personal(&r, detail(id)?, 1)?.superseded);
        assert!(db.is_starred(Media::Song, id)?);
        assert!(db.fresh(&r, 1, 1)?);
    }
    let r = Resource::Album("overlap".into());
    let mut delayed = detail("a")?;
    delayed.expected_version = Some(db.favorite_version()?);
    db.want_star(Media::Song, "a", false)?;
    db.confirm_star(&db.next_star()?.unwrap())?;
    assert!(db.apply_personal(&r, delayed, 2)?.superseded);
    assert!(!db.is_starred(Media::Song, "a")?);
    assert!(!db.fresh(&r, 1, 2)?);
    let delayed = detail("c")?;
    db.apply_personal(&Resource::Favorites, Update::default(), 3)?;
    assert!(db.apply_personal(&r, delayed, 4)?.superseded);
    assert!(!db.fresh(&r, 1, 4)?);
    Ok(())
}

#[test]
fn refresh_replaces_only_the_complete_album_and_its_credits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let refresh = |db: &mut Library, id: &str, songs: Value| -> Result<bool> {
        let mut data = Update::default();
        data.album(
            id,
            &serde_json::json!({"id":id,"songCount":songs.as_array().unwrap().len(),"song":songs}),
        )?;
        Ok(db
            .apply_personal(&Resource::Album(id.to_owned()), data, 1)?
            .catalog_changed)
    };
    refresh(&mut db, "other", serde_json::json!([{"id":"other-song"}]))?;
    refresh(
        &mut db,
        "a",
        serde_json::json!([{"id":"gone","artists":[{"id":"old"}]},{"id":"kept","track":1}]),
    )?;
    db.want_star(Media::Song, "gone", true)?;
    let songs = serde_json::json!([{"id":"kept","track":2,"title":"Updated"},{"id":"new","track":1,"artists":[{"id":"guest"}]}]);
    assert!(refresh(&mut db, "a", songs.clone())?);
    assert!(!refresh(&mut db, "a", songs)?);
    assert_eq!(db.album_song_ids("a")?, ["new", "kept"]);
    assert_eq!(db.album("a")?.1[1].title, "Updated");
    assert!(db.artist("old")?.is_empty());
    assert_eq!(db.artist("guest")?[0].id, "new");
    assert_eq!(db.album_song_ids("other")?, ["other-song"]);
    assert_eq!(db.next_star()?.unwrap().id, "gone");
    for bad in [
        serde_json::json!({"id":"a"}),
        serde_json::json!({"id":"a","song":[{"id":"part"}]}),
        serde_json::json!({"id":"a","songCount":2,"song":[{"id":"part"}]}),
        serde_json::json!({"id":"a","songCount":2,"song":[{"id":"same"},{"id":"same"}]}),
    ] {
        assert!(Update::default().album("a", &bad).is_err());
    }
    refresh(&mut db, "a", serde_json::json!([]))?;
    assert!(db.album_song_ids("a")?.is_empty());
    Ok(())
}

#[test]
fn scrobble_distinguishes_denied_access_from_rejected_items() -> Result<()> {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let client = Client::new(crate::Credentials::new(
        &format!("http://{}", server.server_addr()),
        "fixture",
        "fixture",
    )?)?;
    let mock = std::thread::spawn(move || {
        for (status, code) in [(200, 40), (401, 0), (403, 0), (200, 70), (503, 0)] {
            let body =
                serde_json::json!({"subsonic-response":{"status":"failed","error":{"code":code}}});
            let req = server
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap();
            req.respond(
                tiny_http::Response::from_string(body.to_string()).with_status_code(status),
            )
            .unwrap();
        }
    });
    let send = || {
        client
            .scrobble(&Listen {
                seq: 1,
                song: "s".into(),
                started: 1,
            })
            .unwrap_err()
    };
    for _ in 0..3 {
        assert!(matches!(
            send().downcast_ref::<ListenRefused>(),
            Some(refused) if refused.access_denied()
        ));
    }
    assert!(matches!(
        send().downcast_ref::<ListenRefused>(),
        Some(ListenRefused::Subsonic(70))
    ));
    assert!(!send().is::<ListenRefused>());
    mock.join().unwrap();
    Ok(())
}

#[test]
fn date_only_changes_and_uncatalogued_items_are_visible() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let make = |date| {
        snapshot(serde_json::json!({
            "song":[{"id":"a","title":"Alpha","starred":"2026-03-01"},{"id":"b","title":"Beta","starred":date}],
            "artist":[{"id":"abc","name":"Artist"}],"album":[{"id":"xyz","name":"Album"}]
        }))
    };
    let r = Resource::Favorites;
    db.apply_personal(&r, make("2026-02-01")?, 1)?;
    assert_eq!(db.favorite_range(Media::Song, 0..10)?, ["a", "b"]);
    assert_eq!(db.tracks(["b"])?[0].title, "Beta");
    assert_eq!(db.album_info("xyz")?.unwrap().title, "Album");
    assert_eq!(db.artist_info("abc")?.unwrap().title, "Artist");
    let applied = db.apply_personal(&r, make("2026-04-01")?, 2)?;
    assert_eq!(applied.changed, [(Media::Song, "b".into(), true)]);
    assert_eq!(db.favorite_range(Media::Song, 1..2)?, ["a"]);
    assert_eq!(db.favorite_page(Media::Song, 0, 1)?.0[0].title, "Beta");
    assert!(
        db.apply_personal(&r, make("2026-04-01")?, 3)?
            .changed
            .is_empty()
    );
    let mut delayed = make("2026-04-01")?;
    delayed.expected_version = Some(db.favorite_version()?);
    db.logout()?;
    assert!(db.apply_personal(&r, delayed, 4)?.superseded);
    assert!(db.tracks(["b"])?.is_empty());
    assert_eq!(db.favorite_page(Media::Song, 0, 1)?.1, 0);
    Ok(())
}

#[test]
fn detail_favorites_preserve_edits_and_rejection_does_not_block_other_items() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    for id in ["a", "b"] {
        db.want_star(Media::Song, id, true)?;
    }
    let first = db.next_star()?.unwrap();
    db.fail_star(first.revision, true)?;
    let second = db.next_star()?.unwrap();
    assert_eq!(second.id, "b");
    db.confirm_star(&second)?;
    db.retry_transient()?;
    assert!(db.next_star()?.is_none());
    let mut data = Update::default();
    for id in ["a", "b"] {
        data.add(Media::Song, &serde_json::json!({"id":id}))?;
    }
    data.add(
        Media::Album,
        &serde_json::json!({"id":"z","starred":"2026-01-01"}),
    )?;
    db.apply_personal(&Resource::Album("z".into()), data, 1)?;
    assert_eq!(db.favorite_range(Media::Song, 0..3)?, ["a"]);
    assert!(db.is_starred(Media::Album, "z")?);
    let pending = db.personal_pending()?;
    assert_eq!(pending.issues.len(), 1);
    assert!(db.logout().is_err());
    db.resolve_issue(&pending.issues[0], true)?;
    assert_eq!(db.next_star()?.unwrap().revision, first.revision);
    db.fail_star(first.revision, true)?;
    db.resolve_issue(&pending.issues[0], false)?;
    assert!(!db.is_starred(Media::Song, "a")?);
    for wanted in [true, false, true, true] {
        db.want_star(Media::Song, "a", wanted)?;
        assert_eq!(db.favorite_page(Media::Song, 0, 5)?.1, usize::from(wanted));
    }
    assert!(db.logout_all(&[], &pending).is_err());
    Ok(())
}

#[test]
#[ignore = "large SQLite fixture for local timing"]
fn large_favorite_pages() -> Result<()> {
    use std::time::Instant;
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    for pass in 0..2 {
        let mut data = Update::default();
        for index in 0..50_000 {
            let id = format!("{index:05}");
            data.add(
                Media::Song,
                &serde_json::json!({"id":id,"starred":"2026-01-01","playCount":3}),
            )?;
            data.metadata.push(serde_json::to_string(&Record {
                id,
                title: "Example".into(),
                ..Default::default()
            })?);
        }
        let start = Instant::now();
        let result = db.apply_personal(&Resource::Favorites, data, pass)?;
        eprintln!(
            "50k refresh {pass} {:?}, {} changes",
            start.elapsed(),
            result.changed.len()
        );
        assert_eq!(result.changed.len(), if pass == 0 { 50_000 } else { 0 });
    }
    let start = Instant::now();
    let key = db.snapshot_favorites()?;
    eprintln!("50k freeze {:?}", start.elapsed());
    let start = Instant::now();
    for _ in 0..100 {
        assert_eq!(db.snapshot_favorites()?, key);
        assert_eq!(db.queued_source(key, 49_900..50_000)?.len(), 100);
    }
    eprintln!("reuse and page 100 IDs, mean {:?}", start.elapsed() / 100);
    for descending in [true, false] {
        let start = Instant::now();
        let index = db.favorite_index(
            FavoriteOrder::SongsByDate { descending },
            db.filtered_revision()?,
        )?;
        assert_eq!(index.ids().len(), 50_000);
        let last = db.favorite_records(Media::Song, &index.ids()[49_900..])?;
        assert_eq!(last[99].0.id, "49999");
        assert_eq!(last[99].1.as_deref(), Some("2026-01-01"));
        eprintln!(
            "50k sort by favorite date and read last page {:?}",
            start.elapsed()
        );
    }
    for offset in [0, 25_000, 49_900] {
        let start = Instant::now();
        for _ in 0..20 {
            let (rows, total) = db.favorite_page(Media::Song, offset, 100)?;
            assert_eq!((total, rows.len()), (50_000, 100));
            assert_eq!(rows[0].id, format!("{offset:05}"));
        }
        eprintln!(
            "100 items, offset {offset}, mean {:?}",
            start.elapsed() / 20
        );
    }
    Ok(())
}

#[test]
fn fresh_only_after_success_and_only_for_that_resource() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let r = Resource::Artist("1".into());
    assert!(!db.fresh(&r, 1, 100)?);
    db.apply_personal(&r, Update::default(), 100)?;
    drop(db);
    let db = Library::open(dir.path(), None)?;
    assert!(db.fresh(&r, 1, 159)?);
    assert!(!db.fresh(&r, 1, 160)?);
    assert!(!db.fresh(&r, 0, 100)?);
    assert!(!db.fresh(&Resource::Album("1".into()), 1, 101)?);
    assert!(!db.fresh(&Resource::Artist("2".into()), 1, 101)?);
    Ok(())
}

#[test]
fn favorites_merge_remote_removals_and_keep_newer_edits_across_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let mut snapshot = Update::default();
    for kind in [Media::Song, Media::Album, Media::Artist] {
        snapshot.add(kind, &serde_json::json!({"id":1}))?;
    }
    db.apply_personal(&Resource::Favorites, snapshot, 0)?;
    assert_eq!(db.stars()?.len(), 3);
    db.want_star(Media::Song, "1", false)?;
    let old = db.next_star()?.unwrap();
    db.want_star(Media::Song, "1", true)?;
    db.confirm_star(&old)?;
    db.apply_personal(&Resource::Favorites, Update::default(), 1)?;
    let catalog = Snapshot {
        songs: vec![Record {
            id: "1".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    db.replace(&catalog)?;
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    assert_eq!(db.stars()?.len(), 1);
    assert_eq!(db.favorite_range(Media::Song, 0..10)?, ["1"]);
    assert!(db.next_star()?.unwrap().wanted);
    let mut remote = Update::default();
    remote.add(Media::Song, &serde_json::json!({"id":"1"}))?;
    db.apply_personal(&Resource::Favorites, remote, 2)?;
    db.reconcile_stars()?;
    assert!(db.next_star()?.is_none());
    db.logout()?;
    assert!(db.stars()?.is_empty());
    assert!(!db.fresh(&Resource::Favorites, 1, 3)?);
    Ok(())
}
#[test]
fn detail_can_correct_counts_after_a_listen_is_confirmed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let album = Resource::Album("a".into());
    let refresh = |db: &mut Library, preserve| -> Result<i64> {
        let mut data = Update {
            preserve_local_counts: preserve,
            ..Default::default()
        };
        data.add(Media::Song, &serde_json::json!({"id":"song","playCount":0}))?;
        db.apply_personal(&album, data, 1)?;
        Ok(db.counts()?[&Media::Song]["song"])
    };
    db.log_listen("song", 1, 45.)?;
    assert_eq!(refresh(&mut db, false)?, 1);
    let sending = db.claim_listen()?.unwrap();
    db.finish_listen(sending.seq, true)?;
    assert_eq!(refresh(&mut db, true)?, 1);
    assert_eq!(refresh(&mut db, false)?, 0);
    Ok(())
}

#[test]
fn recent_keeps_pending_and_in_flight_albums_only_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let album = |id: &str| Record {
        id: id.to_owned(),
        ..Default::default()
    };
    db.replace(&Snapshot {
        songs: vec![
            Record {
                album_id: "a".into(),
                ..album("1")
            },
            Record {
                album_id: "b".into(),
                ..album("2")
            },
        ],
        albums: vec![album("a"), album("b")],
        ..Default::default()
    })?;
    db.log_listen("1", 1, 31.)?;
    let sending = db.claim_listen()?.unwrap();
    db.log_listen("2", 2, 31.)?;
    let mut recent = Update {
        albums: vec![album("c"), album("b")],
        ..Default::default()
    };
    db.include_pending_albums(&mut recent, Some(sending.seq))?;
    assert_eq!(
        recent
            .albums
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "a", "c"]
    );
    Ok(())
}

#[test]
fn upgraded_outbox_skips_the_completed_listening_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Library::open(dir.path(), None)?;
    db.db.execute_batch(
        "PRAGMA user_version=8;
         DROP INDEX IF EXISTS queued_listens;
         CREATE INDEX IF NOT EXISTS unsent_listens ON listens(seq) WHERE delivery='pending';
         CREATE INDEX IF NOT EXISTS uncertain_listens ON listens(seq) WHERE delivery='uncertain';
         CREATE INDEX IF NOT EXISTS rejected_listens ON listens(seq) WHERE delivery='rejected';
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10000)
         INSERT INTO listens SELECT i,'s','a',i,35,'confirmed' FROM n;
         INSERT INTO listens(song,album,started,seconds,delivery) VALUES
            ('a','a',1,35,'uncertain'), ('b','a',2,35,'pending'),
            ('c','a',3,35,'rejected'), ('d','a',4,35,'local');",
    )?;
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    assert!(db.personal_pending()?.is_empty());
    assert_eq!(db.queued_listens()?, 1);
    let diagnostics = db.diagnostics()?;
    assert_eq!(diagnostics.len(), 2);
    assert!(
        diagnostics
            .iter()
            .all(|d| d.recorded.is_none() && d.status == ListenStatus::Local)
    );
    {
        let mut stmt = db
            .db
            .prepare("SELECT seq FROM listens WHERE delivery='pending' ORDER BY seq LIMIT 1")?;
        let next = stmt.query_row([], |r| r.get::<_, i64>(0))?;
        assert_eq!(next, 10002);
        assert_eq!(stmt.get_status(rusqlite::StatementStatus::FullscanStep), 0);
    }
    assert_eq!(db.claim_listen()?.unwrap().song, "b");
    Ok(())
}

#[test]
fn listen_diagnostics_upgrade_once_keep_favorites_and_never_block_logout() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Library::open(dir.path(), None)?;
    db.want_star(Media::Song, "fav", true)?;
    db.db.execute_batch(
        "PRAGMA user_version=10;
         DROP TABLE listen_diagnostics;
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<120)
         INSERT INTO listens SELECT i,'s','a',i,35,'uncertain' FROM n;
         INSERT INTO listens VALUES (121,'r','a',121,35,'rejected'), (122,'p','a',122,35,'pending');",
    )?;
    drop(db);
    for _ in 0..2 {
        let mut db = Library::open(dir.path(), None)?;
        db.recover_listens()?;
        let rows = db.diagnostics()?;
        assert_eq!(rows.len(), 100);
        assert_eq!(
            db.diagnostic_stats()?,
            DiagnosticStats {
                total: 121,
                last_24h: 0
            }
        );
        assert!(rows[0].reason.contains("rejected"));
        assert_eq!(rows[0].recorded, None);
        assert_eq!(db.personal_pending()?.edits, 1);
        assert!(db.logout().is_err());
    }
    let mut db = Library::open(dir.path(), None)?;
    assert_eq!(db.claim_listen()?.unwrap().seq, 122);
    db.confirm_star(&db.next_star()?.unwrap())?;
    db.logout()?;
    assert!(db.diagnostics()?.is_empty());
    assert_eq!(db.diagnostic_stats()?, DiagnosticStats::default());
    assert!(db.claim_listen()?.is_none());
    Ok(())
}

#[test]
fn diagnostic_stats_use_a_rolling_day_and_survive_an_existing_trimmed_log() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.log_listen("s", 1, 35.)?;
    db.db.execute_batch(
        "PRAGMA user_version=11;
         DROP TRIGGER count_listen_error;
         DROP TABLE listen_error_counts;
         INSERT INTO listen_diagnostics(id,listen,occurred_at,reason) VALUES
            (21,1,NULL,'legacy'),(22,1,unixepoch()-86400,'expired'),
            (23,1,unixepoch()-86300,'yesterday'),(24,1,unixepoch(),'recent'),
            (25,1,unixepoch(),'same second');",
    )?;
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    assert_eq!(
        db.diagnostic_stats()?,
        DiagnosticStats {
            total: 25,
            last_24h: 3
        }
    );
    // Let the earlier failure age out without writing any new events.
    db.db.execute(
        "UPDATE listen_error_counts SET occurred_at=unixepoch()-86410
                   WHERE occurred_at>0 AND errors=1",
        [],
    )?;
    assert_eq!(
        db.diagnostic_stats()?,
        DiagnosticStats {
            total: 25,
            last_24h: 2
        }
    );
    let seq = db.claim_listen()?.unwrap().seq;
    db.fail_listen(seq, ListenFailure::shutdown())?;
    assert_eq!(
        db.diagnostic_stats()?,
        DiagnosticStats {
            total: 26,
            last_24h: 3
        }
    );
    assert_eq!(
        db.db.query_row(
            "SELECT errors FROM listen_error_counts WHERE occurred_at=0",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        23
    );
    db.clear_diagnostics()?;
    assert_eq!(db.diagnostic_stats()?, DiagnosticStats::default());
    Ok(())
}

#[test]
fn diagnostics_are_bounded_safe_and_independent_of_delivery() -> Result<()> {
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.log_listen("private-id", 1, 35.)?;
    let error = anyhow::Error::from(ureq::Error::Io(std::io::Error::new(
        std::io::ErrorKind::ConnectionRefused,
        "private-error-details",
    )))
    .context("private-request");
    for ms in 1..=103 {
        let seq = db.claim_listen()?.unwrap().seq;
        db.fail_listen(
            seq,
            ListenFailure::request(&error, Duration::from_millis(ms)),
        )?;
    }
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    let rows = db.diagnostics()?;
    assert_eq!(rows.len(), 100);
    assert_eq!(
        db.diagnostic_stats()?,
        DiagnosticStats {
            total: 103,
            last_24h: 103
        }
    );
    assert_eq!(rows[0].elapsed_ms, Some(103));
    assert_eq!(rows[99].elapsed_ms, Some(4));
    assert!(rows[0].recorded.is_some());
    assert!(rows[0].reason.contains("refused"));
    assert_eq!(rows[0].status, ListenStatus::Queued);
    assert!(!format!("{rows:?}").contains("private-"));
    let seq = db.claim_listen()?.unwrap().seq;
    db.finish_listen(seq, true)?;
    assert_eq!(db.diagnostics()?[0].status, ListenStatus::Recovered);
    assert_eq!(db.diagnostic_stats()?.total, 103);
    db.log_listen("next", 2, 35.)?;
    db.clear_diagnostics()?;
    assert!(db.diagnostics()?.is_empty());
    assert_eq!(db.diagnostic_stats()?, DiagnosticStats::default());
    assert_eq!(db.claim_listen()?.unwrap().song, "next");
    assert_eq!(db.counts()?[&Media::Song]["private-id"], 1);
    Ok(())
}

#[test]
fn offline_listens_resume_but_ambiguous_submissions_do_not() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.log_listen("a", 123, 31.)?;
    db.log_listen("b", 456, 45.)?;
    let first = db.claim_listen()?.unwrap();
    assert_eq!(first.song, "a");
    db.finish_listen(first.seq, false)?;
    assert_eq!(db.claim_listen()?.unwrap().seq, first.seq);
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    let second = db.claim_listen()?.unwrap();
    assert_eq!(second.started, 456);
    db.finish_listen(second.seq, true)?;
    assert!(db.claim_listen()?.is_none());
    assert_eq!(db.counts()?[&Media::Song]["a"], 1);
    assert!(db.diagnostics()?.is_empty());
    db.recover_listens()?;
    db.recover_listens()?;
    let rows = db.diagnostics()?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].reason.contains("Previous session"));
    assert_eq!(rows[0].status, ListenStatus::Local);
    assert!(db.personal_pending()?.is_empty());
    db.logout()?;
    assert!(db.diagnostics()?.is_empty());
    assert!(db.counts()?.is_empty());
    Ok(())
}

#[test]
fn an_unchanged_reply_also_confirms_the_current_favorite_state() -> Result<()> {
    for full_first in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let mut writer = db.sync_connection()?;
        db.begin_personal_session()?;
        let version = db.favorite_version()?;
        let favorites = Resource::Favorites;
        let detail = Resource::Album("a".into());
        let (first, late) = if full_first {
            (&favorites, &detail)
        } else {
            (&detail, &favorites)
        };
        let mut old = snapshot(serde_json::json!({"song":[{"id":"s","starred":"2026"}]}))?;
        old.expected_version = Some(version);
        let mut clean = Update::default();
        if !full_first {
            clean.add(Media::Song, &serde_json::json!({"id":"s"}))?;
        }
        let result = writer.apply_personal(first, clean, 1)?;
        assert!(result.changed.is_empty());
        assert!(db.apply_personal(late, old, 2)?.superseded);
        assert!(!db.is_starred(Media::Song, "s")?);
        assert!(!db.fresh(late, 1, 3)?);
    }
    Ok(())
}

#[test]
fn unrelated_details_do_not_force_another_unpaginated_favorites_read() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.begin_personal_session()?;
    let mut list = snapshot(serde_json::json!({"song":[{"id":"s","starred":"2026"}]}))?;
    list.expected_version = Some(db.favorite_version()?);
    let mut detail = Update::default();
    detail.add(Media::Song, &serde_json::json!({"id":"other"}))?;
    db.apply_personal(&Resource::Album("a".into()), detail, 1)?;
    assert!(!db.apply_personal(&Resource::Favorites, list, 2)?.superseded);
    assert!(db.is_starred(Media::Song, "s")?);
    Ok(())
}

#[test]
fn filtered_favorites_include_remote_records_and_reorder_after_a_rename() -> Result<()> {
    use crate::{AlbumOrder, SongOrder};
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let remote = |name| {
        snapshot(serde_json::json!({
            "song":[{"id":"s","title":name,"starred":"2026"},{"id":"t","title":"Echo","starred":"2025"}],
            "artist":[{"id":"b","name":"Beta","starred":"2026"},{"id":"a","name":"Alpha","starred":"2025"}],
            "album":[{"id":"r","name":"Release","artist":"Zero","starred":"2026"},{"id":"q","name":"Other","artist":"Beta","starred":"2025"}]
        }))
    };
    db.apply_personal(&Resource::Favorites, remote("Zoë")?, 1)?;
    let revision = db.filtered_revision()?;
    let order = FavoriteOrder::Songs(SongOrder::default());
    let first = db.favorite_index(order, revision)?;
    assert_eq!(first.ids(), ["t", "s"]);
    assert_eq!(first.position("zoe"), 1);
    assert_eq!(
        db.favorite_records(Media::Song, first.ids())?[1].0.title,
        "Zoë"
    );
    assert_eq!(
        db.favorite_artists()?
            .into_iter()
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(
        db.favorite_index(FavoriteOrder::Albums(AlbumOrder::Artist), revision)?
            .ids(),
        ["q", "r"]
    );
    db.apply_personal(&Resource::Favorites, remote("Able")?, 2)?;
    let next = db.filtered_revision()?;
    assert!(!first.matches(order, next));
    assert_eq!(db.favorite_index(order, next)?.ids(), ["s", "t"]);
    Ok(())
}
