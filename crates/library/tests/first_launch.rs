use anyhow::{Context, Result};
use muswag_library::*;
use std::path::PathBuf;

/// Read an existing signed login and fetch a new library into a temporary directory.
/// No playlist writes or playback.
#[test]
#[ignore = "requires MUSWAG_IMPORT_DB and access to that account's server"]
fn resync() -> Result<()> {
    let source = PathBuf::from(std::env::var("MUSWAG_IMPORT_DB")?);
    let home = tempfile::tempdir()?;
    let mut db = Library::open(home.path(), Some(&source))?;
    let client = Client::new(db.credentials()?.context("No signed login")?)?;
    assert!(
        db.song_ids(SongOrder::parse("title"), vec![0..1, 1..2])?
            .is_empty()
    );
    let snapshot = client.sync(|_| {})?;
    db.replace(&snapshot)?;
    println!(
        "Fetched {} songs, {} albums, {} artists, {} playlists",
        snapshot.songs.len(),
        snapshot.albums.len(),
        snapshot.artists.len(),
        snapshot.playlists.len()
    );
    drop(db);
    let mut db = Library::open(home.path(), None)?;
    let page = db
        .song_page(SongOrder::parse("title"), FromSong::Offset(0), 100, true)?
        .unwrap();
    assert_eq!(page.total.unwrap() as usize, snapshot.songs.len());
    Ok(())
}
