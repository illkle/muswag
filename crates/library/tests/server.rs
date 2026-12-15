use anyhow::Result;
use muswag_library::*;
use std::env;

/// Use only with a disposable fixture server. This test creates and removes a playlist.
#[test]
#[ignore = "requires a disposable local Subsonic fixture"]
fn server() -> Result<()> {
    let url = env::var("MUSWAG_TEST_URL")?;
    assert!(url.starts_with("http://localhost:") || url.starts_with("http://127.0.0.1:"));
    let client = Client::new(Credentials::new(
        &url,
        &env::var("MUSWAG_TEST_USER")?,
        &env::var("MUSWAG_TEST_PASSWORD")?,
    )?)?;
    client.ping()?;
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    db.login(client.credentials())?;
    let data = client.sync(|_| {})?;
    println!(
        "{} artists, {} albums, {} songs",
        data.artists.len(),
        data.albums.len(),
        data.songs.len()
    );
    assert!(data.songs.len() > 2 && !data.albums.is_empty() && !data.artists.is_empty());
    db.replace(&data)?;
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
    mpv.load(&client.stream(&long.id)?, 1.)?;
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
    let song = &data.songs[0].id;
    let mut p = Playlist {
        name: format!("muswag-test-{}", rand::random::<u64>()),
        songs: vec![song.clone(), song.clone()],
        ..Default::default()
    };
    client.apply(&Change {
        base: None,
        local: Some(p.clone()),
        attempted: false,
    })?;
    let created = client
        .playlists()?
        .into_iter()
        .find(|x| x.name == p.name)
        .unwrap();
    assert_eq!(created.songs, p.songs);
    p.id = created.id.clone();
    p.songs[0] = data.songs[1].id.clone();
    p.name.push_str("-edited");
    let lost = Change {
        base: Some(created.clone()),
        local: Some(p.clone()),
        attempted: true,
    };
    client.apply(&Change {
        base: Some(created),
        local: Some(p.clone()),
        attempted: false,
    })?;
    let saved = client
        .playlists()?
        .into_iter()
        .find(|x| x.id == p.id)
        .unwrap();
    assert_eq!(saved, p);
    let reconciled = client.reconcile(lost)?;
    assert_eq!(reconciled.iter().find(|v| v.id == p.id), Some(&p));
    client.apply(&Change {
        base: Some(saved),
        local: None,
        attempted: false,
    })?;
    assert!(!client.playlists()?.iter().any(|x| x.id == p.id));
    Ok(())
}
