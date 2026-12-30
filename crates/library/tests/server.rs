use anyhow::Result;
use muswag_library::{playlists::Plan, *};
use std::env;
#[path = "server/fixture.rs"]
mod fixture;

/// Use only with a disposable fixture server. This test creates and removes a playlist.
#[test]
#[ignore = "requires a disposable local Subsonic fixture"]
fn server() -> Result<()> {
    let (_fixture, client) = if let Ok(server) = env::var("MUSWAG_TEST_SERVER") {
        let (container, client, _) = fixture::start(&server)?;
        (Some(container), client)
    } else {
        let url = env::var("MUSWAG_TEST_URL")?;
        assert!(url.starts_with("http://localhost:") || url.starts_with("http://127.0.0.1:"));
        (
            None,
            Client::new(Credentials::new(
                &url,
                &env::var("MUSWAG_TEST_USER")?,
                &env::var("MUSWAG_TEST_PASSWORD")?,
            )?)?,
        )
    };
    let features = client.server_features()?;
    if let Ok(server) = env::var("MUSWAG_TEST_SERVER") {
        assert_eq!(features.playlist_comments, server != "lms");
    }
    // Mimic a first launch from a signed login, without accessing a user's profile.
    let old = tempfile::tempdir()?;
    let mut legacy = Library::open(old.path(), None)?;
    legacy.login(client.credentials())?;
    legacy.save("preferences", &"legacy")?;
    drop(legacy);
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), Some(&old.path().join("muswag.db")))?;
    assert!(db.load::<String>("preferences")?.is_empty());
    let client = Client::new(db.credentials()?.expect("signed login imported"))?;
    client.ping()?;
    let data = client.sync(|_| {})?;
    println!(
        "{} artists, {} albums, {} songs",
        data.artists.len(),
        data.albums.len(),
        data.songs.len()
    );
    assert!(data.songs.len() > 2 && !data.albums.is_empty() && !data.artists.is_empty());
    let mut writer = db.sync_connection()?;
    assert!(writer.sync_from(&client, |_| {})?);
    let read_all = std::cell::Cell::new(false);
    let changed = writer.sync_from(&client, |message| {
        if message.starts_with("Reading songs") {
            read_all.set(true);
        }
    })?;
    if let Ok(server) = env::var("MUSWAG_TEST_SERVER") {
        assert!(!changed, "unchanged catalog was republished");
        assert_eq!(read_all.get(), server != "navidrome");
    }
    let page = db
        .song_page(SongOrder::parse("title"), FromSong::Offset(0), 100, true)?
        .unwrap();
    assert_eq!(page.total.unwrap() as usize, data.songs.len());
    assert!(!db.search(&page.songs[0].title)?.is_empty());
    let art = data.albums.iter().find(|r| !r.cover.is_empty()).unwrap();
    assert!(!client.cover(&art.cover, 96)?.is_empty());
    let long = data
        .songs
        .iter()
        .find(|r| r.duration > 10.)
        .expect("fixture with a long song");
    let (send, recv) = std::sync::mpsc::channel();
    let mut mpv = player::Player::start("null", move |u| {
        let _ = send.send(u);
    })?;
    let audio = audio::AudioCache::open(dir.path())?;
    audio.resize(100_000_000)?;
    let source = audio.source(&client, &long.id, true)?;
    mpv.load(&source.url, 1.)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    let mut seek = false;
    loop {
        use player::Update;
        match recv.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))? {
            Update::Position(p) if p >= 4. && seek => break,
            Update::Position(p) if p >= 1. && !seek => {
                mpv.pause(true)?;
                mpv.seek(4.)?;
                mpv.pause(false)?;
                seek = true;
            }
            Update::Error | Update::Exited | Update::Ended => {
                anyhow::bail!("mpv did not play the server stream")
            }
            _ => (),
        }
    }
    drop(mpv);
    if _fixture.is_some() {
        let progress = source.progress();
        while !progress.finished() {
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "audio did not finish caching"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(progress.fraction(), Some(1.));
        assert!(
            dir.path()
                .join("audio")
                .read_dir()?
                .flatten()
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "media"))
        );
        annotations(&mut db, &client, &data)?;
    }
    let song = &data.songs[0].id;
    let mut p = Playlist {
        id: "local-fixture".into(),
        name: format!("muswag-test-{}", rand::random::<u64>()),
        comment: if features.playlist_comments {
            "test creation metadata".into()
        } else {
            String::new()
        },
        songs: vec![song.clone(), song.clone()],
        ..Default::default()
    };
    let created = roundtrip(&mut db, &client, None, Some(p.clone()), true)?.unwrap();
    assert_eq!(created.songs, p.songs);
    assert_eq!(created.comment, p.comment);
    assert!(!created.public);
    p = created.clone();
    p.songs[0] = data.songs[1].id.clone();
    p.name.push_str("-edited");
    let saved = roundtrip(&mut db, &client, Some(created), Some(p.clone()), false)?.unwrap();
    assert_eq!(saved, p);
    p.songs.push(song.clone());
    let appended = roundtrip(&mut db, &client, Some(saved), Some(p.clone()), true)?.unwrap();
    assert_eq!(appended, p);
    let removed = playlists::RemovedTracks::new(&appended, &[0]);
    p.songs.remove(0);
    let trimmed = roundtrip(
        &mut db,
        &client,
        Some(appended.clone()),
        Some(p.clone()),
        false,
    )?
    .unwrap();
    assert_eq!(trimmed, p);
    db.restore_tracks(&trimmed, removed)?;
    let restored = flush_playlist(&mut db, &client, true)?.unwrap();
    assert_eq!(restored, appended);
    assert!(roundtrip(&mut db, &client, Some(restored), None, true)?.is_none());
    assert!(!client.playlists()?.iter().any(|x| x.id == p.id));
    Ok(())
}

// Simulate the worker and crash after a successful write, before recording
// its response. The next inspection must not create a duplicate or append twice.
fn roundtrip(
    db: &mut Library,
    client: &Client,
    base: Option<Playlist>,
    local: Option<Playlist>,
    lose_reply: bool,
) -> Result<Option<Playlist>> {
    db.enqueue_edit(
        Change {
            base,
            local,
            attempted: false,
        },
        None,
    )?;
    flush_playlist(db, client, lose_reply)
}

fn flush_playlist(db: &mut Library, client: &Client, lose_reply: bool) -> Result<Option<Playlist>> {
    for pass in 0..3 {
        let pending = db.pending()?;
        assert_eq!(pending.len(), 1);
        let id = pending[0].id();
        let mut outbox = db.outbox(id)?.unwrap();
        let remote = client.inspect_playlist(&outbox)?;
        match outbox.plan(remote)? {
            Plan::Write(write) => {
                if pass != 0 {
                    let before = write.base.as_ref().unwrap();
                    let after = write.local.as_ref().unwrap();
                    assert_eq!(before.songs, after.songs, "repeated an entry write");
                    assert_eq!(before.name, after.name);
                }
                db.finish_edit(id, outbox.change.base.as_ref(), Some(&outbox))?;
                let created_id = client.write_playlist(&write)?;
                if pass != 0 || !lose_reply {
                    outbox.confirmed(created_id)?;
                    db.save_outbox(outbox.change.id(), &outbox)?;
                }
            }
            Plan::Complete(p) => {
                db.finish_edit(id, p.as_ref(), None)?;
                assert!(db.pending()?.is_empty());
                return Ok(p);
            }
        }
    }
    anyhow::bail!("Playlist sync did not converge")
}

// Only run writes against a disposable container created by this test.
fn annotations(db: &mut Library, client: &Client, data: &Snapshot) -> Result<()> {
    use personal::{Media, Resource};
    let song = &data.songs[0];
    let ids = [
        (Media::Artist, &data.artists[0].id),
        (Media::Album, &song.album_id),
        (Media::Song, &song.id),
    ];
    for wanted in [true, false] {
        for (kind, id) in ids {
            client.set_star(kind, id, wanted)?;
        }
        // An album and artist refresh must reflect edits made by a second client.
        for r in [
            Resource::Artist(data.artists[0].id.clone()),
            Resource::Album(song.album_id.clone()),
        ] {
            db.apply_personal(&r, client.personal(&r)?, 99)?;
        }
        for (kind, id) in ids {
            assert_eq!(db.is_starred(kind, id)?, wanted, "detail {kind:?}");
        }
        let r = Resource::Favorites;
        db.apply_personal(&r, client.personal(&r)?, 100)?;
        let stars = db.stars()?;
        for (kind, id) in ids {
            assert_eq!(
                stars.get(&kind).is_some_and(|s| s.contains(id)),
                wanted,
                "{kind:?}"
            );
            assert_eq!(db.favorite_page(kind, 0, 10)?.1, usize::from(wanted));
        }
    }
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    db.log_listen(&song.id, time - 60000, 40.)?;
    let listen = db.claim_listen()?.unwrap();
    client.scrobble(&listen)?;
    db.finish_listen(listen.seq, true)?;
    let dir = tempfile::tempdir()?;
    let mut observer = Library::open(dir.path(), None)?;
    for r in [
        Resource::Artist(data.artists[0].id.clone()),
        Resource::Album(song.album_id.clone()),
        Resource::Recent,
        Resource::Frequent,
    ] {
        observer.apply_personal(&r, client.personal(&r)?, 200)?;
    }
    for key in ["recent", "frequent"] {
        assert!(
            observer
                .load::<Vec<Record>>(key)?
                .iter()
                .any(|a| a.id == song.album_id),
            "{key}"
        );
    }
    assert_eq!(observer.counts()?[&Media::Song][&song.id], 1);
    Ok(())
}
