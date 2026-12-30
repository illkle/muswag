use super::*;
use crate::{Kind, Record, Snapshot};

fn track(id: &str, title: &str, artist: &str) -> Record {
    Record {
        id: id.into(),
        title: title.into(),
        artist: artist.into(),
        ..Default::default()
    }
}

fn search_ids(db: &mut Library, query: &str) -> Result<Vec<String>> {
    Ok(db.search(query)?.into_iter().map(|h| h.record.id).collect())
}

fn ranking_snapshot() -> Snapshot {
    let mut songs: Vec<_> = (0..35)
        .map(|i| track(&i.to_string(), "Rising sun", "Artist"))
        .collect();
    songs.extend([
        track("exact", "Sún", ""),
        track("prefix", "Sunrise", ""),
        track("words", "Blue", "Moon"),
        track("fuzzy", "Sail under night", ""),
        track("unicode", "青い夜", ""),
    ]);
    Snapshot {
        songs,
        albums: vec![track("album", "Sun", "Artist")],
        artists: vec![track("artist", "Sun", "")],
        playlists: vec![Playlist {
            id: "playlist".into(),
            name: "Sun".into(),
            ..Default::default()
        }],
    }
}

#[test]
fn full_search_pages_filter_all_types_and_reject_obsolete_rowids() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut data = ranking_snapshot();
    let mut bonus = track("bonus", "Closing credits", "Artist");
    bonus.album_id = "album".into();
    bonus.album = "Sun".into();
    data.songs.push(bonus);
    db.replace(&data)?;
    let results = db.search_all("sun", data.playlists.clone().into())?;
    let (page, total) = results.page(&db, None, 0, LIMIT)?;
    assert!(total > LIMIT);
    assert_eq!(
        page.iter().map(|h| &h.record.id).collect::<Vec<_>>(),
        search_ids(&mut db, "sun")?.iter().collect::<Vec<_>>()
    );
    for kind in [Kind::Album, Kind::Artist, Kind::Playlist, Kind::Song] {
        let (first, count) = results.page(&db, Some(kind), 0, LIMIT)?;
        assert!(first.iter().all(|h| h.kind == kind));
        if kind == Kind::Song {
            assert_eq!(count, total - 3);
            let (last, _) = results.page(&db, Some(kind), LIMIT, usize::MAX)?;
            assert_eq!(first.len() + last.len(), count);
            assert!(last.iter().any(|h| h.record.id == "bonus"));
        } else {
            assert_eq!(count, 1);
        }
    }
    data.songs.remove(0);
    db.replace(&data)?;
    assert!(results.page(&db, None, 0, 1).is_err());
    Ok(())
}

#[test]
fn ranked_results_preserve_stable_ties_and_all_match_types() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&ranking_snapshot())?;
    db.prepare_search();
    let ids = search_ids(&mut db, " SUN ")?;
    assert_eq!(ids.len(), LIMIT);
    assert_eq!(
        &ids[..6],
        ["album", "playlist", "artist", "exact", "prefix", "0"]
    );
    assert_eq!(ids[19], "14");
    for (text, id) in [
        ("moon blue", "words"),
        ("moon", "words"),
        ("sln", "fuzzy"),
        ("青夜", "unicode"),
    ] {
        assert!(db.search(text)?.iter().any(|h| h.record.id == id));
    }
    Ok(())
}

#[test]
fn unrelated_playlists_do_not_reorder_matching_titles() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut data = ranking_snapshot();
    db.replace(&data)?;
    let before = search_ids(&mut db, "sun")?;
    assert_eq!(before.len(), LIMIT);
    data.playlists.extend((0..1000).map(|i| Playlist {
        id: format!("p{i}"),
        name: format!("Chill {i}"),
        ..Default::default()
    }));
    db.replace(&data)?;
    assert_eq!(search_ids(&mut db, "sun")?, before);
    Ok(())
}

#[test]
fn exact_time_stays_first_when_unrelated_tracks_are_added() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut data = Snapshot {
        songs: vec![track("time", "Time", "")],
        albums: vec![track("long", "Time After Time", "")],
        ..Default::default()
    };
    db.replace(&data)?;
    assert_eq!(search_ids(&mut db, "time")?, ["time", "long"]);
    data.songs
        .extend((0..500).map(|i| track(&i.to_string(), &format!("Other {i}"), "")));
    db.replace(&data)?;
    assert_eq!(search_ids(&mut db, "time")?, ["time", "long"]);
    Ok(())
}

#[test]
fn literal_song_beats_transliterated_album() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![track("direct", "Kino", "")],
        albums: vec![track("translit", "Кино", "")],
        ..Default::default()
    })?;
    assert_eq!(search_ids(&mut db, "kino")?, ["direct", "translit"]);
    Ok(())
}

#[test]
fn literal_prefix_beats_album_with_a_typo() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![track("direct", "Radiohead Live", "")],
        albums: vec![track("typo", "Radiohed", "")],
        ..Default::default()
    })?;
    assert_eq!(search_ids(&mut db, "radiohead")?, ["direct", "typo"]);
    Ok(())
}

#[test]
fn word_prefixes_beat_album_substrings_before_the_cutoff() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        artists: vec![track("artist", "Radiohead", "")],
        songs: vec![track("song", "Video Killed the Radio Star", "Studio")],
        albums: (0..LIMIT)
            .map(|i| track(&i.to_string(), &format!("Paradise {i}"), "Studio"))
            .collect(),
        ..Default::default()
    })?;
    let ids = search_ids(&mut db, "radi")?;
    assert_eq!(ids.len(), LIMIT);
    assert_eq!(&ids[..3], ["artist", "song", "0"]);
    assert_eq!(search_ids(&mut db, "studio radi")?[0], "song");
    Ok(())
}

#[test]
fn years_are_literal_even_alongside_misspelled_words() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut time = track("time", "Time", "Pink Floyd");
    time.release = "1973-03-01".into();
    db.replace(&Snapshot {
        songs: vec![time],
        albums: (0..LIMIT)
            .map(|i| {
                let mut album = track(&i.to_string(), &format!("Concert {i}"), "Pink Floyd");
                album.release = "1972".into();
                album
            })
            .collect(),
        ..Default::default()
    })?;
    for q in ["1973", "pink floyd 1973", "pink flyod 1973"] {
        assert_eq!(search_ids(&mut db, q)?, ["time"], "{q}");
    }
    assert!(db.search("pink floyd 1974")?.is_empty());
    assert_eq!(db.search("197")?.len(), LIMIT);
    Ok(())
}

#[test]
fn each_word_can_use_its_own_layout_or_transliteration() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        albums: vec![
            track("live", "Live in Moscow", "Кино"),
            track("studio", "Группа крови", "Кино"),
        ],
        songs: vec![track("song", "Группа крови (Live)", "Кино")],
        ..Default::default()
    })?;
    for q in [
        "kino live",
        "rbyj live",
        "кино live",
        "kino-live",
        "kino.live",
    ] {
        assert_eq!(search_ids(&mut db, q)?, ["live", "song"], "{q}");
    }
    for q in [
        "gruppa krovi live",
        "rbyj gruppa крови live",
        "kino uheggf live",
    ] {
        assert_eq!(search_ids(&mut db, q)?, ["song"], "{q}");
    }
    assert!(db.search("kino live missing")?.is_empty());
    Ok(())
}

#[test]
fn keyboard_alternatives_preserve_single_letters_and_punctuation_keys() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        albums: vec![
            track("king", "Live", "Король и Шут"),
            track("beaver", "Live", "Бобр"),
        ],
        ..Default::default()
    })?;
    // On the Russian layout comma is Б and B is И.
    for q in ["korol i shut live", "rjhjkm b ien live"] {
        assert_eq!(search_ids(&mut db, q)?, ["king"], "{q}");
    }
    assert_eq!(search_ids(&mut db, ",j,h live")?, ["beaver"]);
    Ok(())
}

#[test]
fn initials_coexist_with_literal_matches_in_both_indexes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        artists: vec![
            track("artist", "Red Hot Chili Peppers", ""),
            track("king", "Король и Шут", ""),
        ],
        songs: vec![
            track("live", "RHCP Live", ""),
            track("other", "Киш Live", ""),
        ],
        playlists: vec![Playlist {
            id: "list".into(),
            name: "Rock, House, Chill & Pop".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    assert_eq!(search_ids(&mut db, "rhcp")?, ["live", "list", "artist"]);
    assert_eq!(search_ids(&mut db, "КиШ")?, ["other", "king"]);
    Ok(())
}

#[test]
fn albums_outrank_shorter_songs_before_the_result_limit() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut songs: Vec<_> = (0..LIMIT)
        .map(|i| track(&i.to_string(), "Sunrise", "Air"))
        .collect();
    songs.push(track("exact", "Sun", "Air"));
    db.replace(&Snapshot {
        songs,
        albums: vec![track("album", "Sun over the mountains", "Air")],
        ..Default::default()
    })?;
    let hits = db.search("sun")?;
    assert_eq!(hits[0].record.id, "exact");
    assert_eq!(hits[1].record.id, "album");
    assert_eq!(hits[2].record.id, "0");
    assert_eq!(db.search("air")?[0].record.id, "album");
    Ok(())
}

#[test]
fn search_mixes_album_artist_year_and_tolerates_typos() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut song = track("1", "Everything", "Radiohead");
    song.album = "Kid A".into();
    song.album_id = "hidden-identifier".into();
    song.release = "2000-10-02".into();
    db.replace(&Snapshot {
        songs: vec![song],
        ..Default::default()
    })?;
    let mut reader = db.search_reader()?;
    for query in [
        "kid everything 2000",
        "2000",
        "radiohed",
        "everyhting",
        "everythingg",
        "everythang",
    ] {
        assert_eq!(reader.search(query)?.len(), 1, "{query}");
    }
    assert!(reader.search("hidden-identifier")?.is_empty());
    assert!(reader.search("evrythung")?.is_empty());
    Ok(())
}

#[test]
fn replacing_catalog_discards_cached_rowids() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![track("one", "Before", "")],
        ..Default::default()
    })?;
    db.prepare_search();
    db.replace(&Snapshot {
        songs: vec![track("two", "After", "")],
        ..Default::default()
    })?;
    assert!(db.search("before")?.is_empty());
    assert_eq!(db.search("after")?[0].record.id, "two");
    Ok(())
}

#[test]
fn album_priority_survives_candidate_cutoff_and_does_not_repeat_the_tracklist() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let album = track("moon", "The Dark Side of the Moon", "Pink Floyd");
    let mut songs: Vec<_> = (0..200)
        .map(|i| track(&i.to_string(), &format!("Dark Side {i}"), "Other"))
        .collect();
    for title in ["Time", "Money", "On the Run"] {
        let mut song = track(title, title, "Pink Floyd");
        song.album.clone_from(&album.title);
        song.album_id.clone_from(&album.id);
        songs.push(song);
    }
    db.replace(&Snapshot {
        songs,
        albums: vec![album],
        ..Default::default()
    })?;
    for q in [
        "dark side",
        "dark   si",
        "dark-side",
        "pink floyd dark sdie",
    ] {
        let hits = db.search(q)?;
        assert_eq!(hits[0].record.id, "moon", "{q}");
        assert!(!hits.iter().any(|h| h.record.album_id == "moon"));
    }
    assert_eq!(db.search("pink floyd time")?[0].record.id, "Time");
    Ok(())
}

#[test]
fn query_variants_are_literal_and_work_across_fields() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        artists: vec![
            track("rock", "AC/DC", ""),
            track("cinema", "Кино", ""),
            track("kinoko", "Kinoko", ""),
            track("tsoi", "Виктор Цой", ""),
            track("pink", "Pink Floyd", ""),
        ],
        albums: vec![
            track("blood", "Группа крови", "Кино"),
            track("mix", "Hybrid Theory", "Linkin Park"),
            track("moon", "夜空的星", ""),
            track("other", "青い夜", ""),
        ],
        songs: vec![
            track("sun", "Солнце", "Земфира"),
            track("name", "O’Connor", ""),
            track("latin", "Moskva", ""),
        ],
        ..Default::default()
    })?;
    for (q, id) in [
        ("AC/DC", "rock"),
        ("ac dc", "rock"),
        ("acdc", "rock"),
        ("ac:dc", "rock"),
        ("o'connor", "name"),
        ("oconnor", "name"),
        ("rbyj", "cinema"),
        ("kino", "cinema"),
        ("viktor tsoy", "tsoi"),
        ("viktor tsoi", "tsoi"),
        ("зштл адщнв", "pink"),
        ("Москва", "latin"),
        ("kino gruppa krovi", "blood"),
        ("групап кроив", "blood"),
        ("zemfira solntse", "sun"),
        ("Lnikin Prak hybird theroy", "mix"),
        ("空的", "moon"),
        ("青夜", "other"),
    ] {
        let hits = db.search(q)?;
        assert_eq!(hits.first().map(|h| h.record.id.as_str()), Some(id), "{q}");
    }
    for q in [
        " ",
        "*",
        "\"",
        "[]",
        "::",
        "AND NOT *",
        "artist:missing",
        "+.{}()|",
        "\\",
    ] {
        assert!(db.search(q)?.is_empty(), "{q}");
    }
    Ok(())
}

#[test]
fn live_playlists_are_not_part_of_the_disk_cache() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![track("shared", "Кино", "")],
        ..Default::default()
    })?;
    let mut reader = db.search_reader()?;
    reader.prepare_search();
    let mut lists = [Playlist {
        id: "shared".into(),
        name: "Кино".into(),
        songs: vec!["s".into()],
        ..Default::default()
    }];
    let hits = reader.search_with_playlists("rbyj", &lists)?;
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].kind, Kind::Playlist);
    assert_eq!(hits[0].record.count, 1);
    lists[0].name = "Chill-Out Nights".into();
    assert_eq!(reader.search_with_playlists("Кино", &lists)?.len(), 1);
    for q in ["chillout", "chill out", "chill nihts"] {
        let hits = reader.search_with_playlists(q, &lists)?;
        assert_eq!(hits.first().map(|h| h.kind), Some(Kind::Playlist), "{q}");
    }
    Ok(())
}

#[test]
fn older_search_schema_is_retired_without_changing_the_catalog() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        artists: vec![track("artist", "Red Hot Chili Peppers", "")],
        songs: vec![track("live", "RHCP Live", "")],
        ..Default::default()
    })?;
    let generation = db.load::<i64>("search_generation")?;
    let old = root.path().join(format!("search-v2-{generation}"));
    std::fs::create_dir(&old)?;
    std::fs::write(old.join(".managed.json"), "[]")?;
    drop(db);

    let mut db = Library::open(root.path(), None)?;
    assert!(!old.exists());
    assert_eq!(db.load::<i64>("search_generation")?, generation);
    assert_eq!(search_ids(&mut db, "rhcp")?, ["live", "artist"]);
    assert!(cache_path(&db.db)?.unwrap().join("meta.json").is_file());
    Ok(())
}

#[test]
fn disk_index_reopens_recovers_and_tracks_publication_across_readers() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut data = Snapshot {
        songs: vec![track("a", "Before", "")],
        ..Default::default()
    };
    db.replace(&data)?;
    let path = cache_path(&db.db)?.unwrap();
    db.search_reader()?.prepare_search();
    assert!(path.join("meta.json").is_file());
    std::fs::write(path.join("marker"), "keep")?;
    db.replace(&data)?;
    let mut reader = Library::open(root.path(), None)?.search_reader()?;
    assert_eq!(reader.search("before")?[0].record.id, "a");
    assert!(path.join("marker").exists());
    drop(reader);
    std::fs::write(path.join("meta.json"), "{")?;
    let mut reader = db.search_reader()?;
    assert_eq!(reader.search("before")?[0].record.id, "a");
    assert!(!path.join("marker").exists());
    data.songs[0] = track("b", "After", "");
    db.sync_connection()?.replace(&data)?;
    assert!(reader.search("before")?.is_empty());
    assert_eq!(reader.search("after")?[0].record.id, "b");
    let new_path = cache_path(&db.db)?.unwrap();
    assert_ne!(path, new_path);
    db.logout()?;
    assert!(reader.search("after")?.is_empty());
    assert!(!new_path.join("meta.json").exists());
    Ok(())
}

#[test]
fn album_refresh_retires_the_search_index_only_after_a_catalog_change() -> Result<()> {
    use crate::personal::{Media, Resource, Update};

    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    // The first write after signing back in can be getAlbum, before the scan.
    db.logout()?;
    let page = Resource::Album("a".into());
    let update = |title: &str, plays: i64| -> Result<Update> {
        let mut data = Update::default();
        data.album(
            "a",
            &serde_json::json!({
                "id": "a", "name": "Collection", "songCount": 1,
                "song": [{"id": "s", "title": title, "playCount": plays}]
            }),
        )?;
        Ok(data)
    };
    db.apply_personal(&page, update("Horizon", 1)?, 1)?;
    let mut reader = db.search_reader()?;
    assert_eq!(search_ids(&mut reader, "horizon")?, ["s"]);
    let original = cache_path(&db.db)?.unwrap();
    let meta = original.join("meta.json");
    assert!(meta.is_file());

    let stats = db.apply_personal(&page, update("Horizon", 2)?, 2)?;
    assert!(!stats.catalog_changed);
    assert_eq!(stats.counts[&Media::Song]["s"], 2);
    assert_eq!(cache_path(&db.db)?.as_ref(), Some(&original));
    assert!(meta.is_file());

    let mut stale = update("Stale", 2)?;
    stale.expected_version = Some(db.favorite_version()?);
    db.want_star(Media::Song, "s", true)?;
    db.confirm_star(&db.next_star()?.unwrap())?;
    assert!(db.apply_personal(&page, stale, 3)?.superseded);
    assert_eq!(cache_path(&db.db)?.as_ref(), Some(&original));
    assert!(meta.is_file());

    db.apply_personal(&page, update("Orchard", 2)?, 4)?;
    assert!(!meta.exists());
    assert!(reader.search("horizon")?.is_empty());
    assert_eq!(search_ids(&mut reader, "orchard")?, ["s"]);
    Ok(())
}

#[test]
fn metadata_cannot_crowd_out_titles_or_leave_the_page_half_empty() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut songs: Vec<_> = (0..100)
        .map(|i| {
            let mut s = track(&format!("t{i}"), &format!("Track {i}"), "Muse");
            s.album_id = "live".into();
            s.album = "Live".into();
            s
        })
        .collect();
    songs.push(track("museum", "Museum", "Other"));
    songs.extend((0..30).map(|i| track(&format!("s{i}"), "Solo", "Muse")));
    db.replace(&Snapshot {
        artists: vec![track("m", "Muse", "")],
        albums: vec![track("live", "Live", "Muse")],
        songs,
        ..Default::default()
    })?;
    let hits = db.search("muse")?;
    assert_eq!(hits.len(), LIMIT);
    assert_eq!(hits[0].record.id, "m");
    assert_eq!(hits[1].record.id, "museum");
    assert!(hits.iter().any(|h| h.record.id == "live"));
    assert!(!hits.iter().any(|h| h.record.album_id == "live"));
    Ok(())
}

#[test]
fn substring_and_exact_alternatives_survive_competing_prefixes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let mut songs: Vec<_> = (0..80)
        .map(|i| track(&i.to_string(), &format!("Kinoko {i}"), ""))
        .collect();
    songs.extend([
        track("a", "Sunshine", ""),
        track("b", "Shine On", ""),
        track("c", "Headlights", ""),
        track("d", "夜空的星", ""),
        track("e", "Creep", "Radiohead"),
    ]);
    db.replace(&Snapshot {
        songs,
        albums: vec![
            track("blood", "Группа крови", "Кино"),
            track("night", "青い夜", ""),
        ],
        artists: vec![track("rh", "Radiohead", ""), track("kino", "Кино", "")],
        ..Default::default()
    })?;
    for (q, id) in [
        ("head", "rh"),
        ("shine", "a"),
        ("夜", "night"),
        ("head creep", "e"),
        ("Группа kino", "blood"),
        ("Кино gruppa krovi", "blood"),
    ] {
        assert!(db.search(q)?.iter().any(|h| h.record.id == id), "{q}");
    }
    assert_eq!(db.search("kino")?[0].record.id, "kino");
    Ok(())
}

#[test]
fn legacy_sql_writes_invalidate_even_when_rowids_do_not_change() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![track("a", "Sunshine", "")],
        ..Default::default()
    })?;
    db.prepare_search();
    let old = cache_path(&db.db)?.unwrap();
    drop(db);
    let legacy = Connection::open(root.path().join("muswag.db"))?;
    legacy.execute(
        "UPDATE songs SET data=json_set(data,'$.title','Midnight'),title_key='midnight'",
        [],
    )?;
    drop(legacy);
    let mut db = Library::open(root.path(), None)?;
    assert!(!old.exists());
    assert!(db.search("sunshine")?.is_empty());
    assert_eq!(db.search("midnight")?[0].record.title, "Midnight");
    let path = cache_path(&db.db)?;
    db.db.execute_batch("BEGIN; DELETE FROM songs; ROLLBACK;")?;
    assert_eq!(cache_path(&db.db)?, path);
    Ok(())
}

#[test]
fn interrupted_builds_are_cleaned_up_without_touching_live_writers() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let stage = tempfile::Builder::new()
        .prefix(".search-")
        .tempdir_in(root.path())?
        .keep();
    std::fs::write(stage.join("partial.idx"), "partial")?;
    std::fs::write(stage.join(".managed.json"), "[]")?;
    let unrelated = root.path().join(".search-backup");
    std::fs::create_dir(&unrelated)?;
    std::fs::write(unrelated.join("keep"), "keep")?;
    let writer = std::fs::File::create(root.path().join("search.lock"))?;
    writer.lock()?;
    cleanup(&db.db);
    assert!(stage.exists());
    drop(writer);
    drop(Library::open(root.path(), None)?);
    assert!(!stage.exists());
    std::fs::create_dir(&stage)?;
    db.logout()?;
    assert!(!stage.exists());
    assert!(unrelated.exists());
    db.replace(&Snapshot {
        songs: vec![track("new", "Return", "")],
        ..Default::default()
    })?;
    assert_eq!(db.search("return")?[0].record.id, "new");
    Ok(())
}

#[test]
fn long_literal_titles_do_not_depend_on_regex_limits() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    let title = "а".repeat(256);
    db.replace(&Snapshot {
        songs: vec![track("long", &title, "")],
        ..Default::default()
    })?;
    assert_eq!(db.search(&title)?[0].record.id, "long");
    assert!(db.search(&"x".repeat(513))?.is_empty());
    Ok(())
}

#[test]
fn only_cold_builds_need_a_helper_and_failure_falls_back() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Library::open(root.path(), None)?;
    db.replace(&Snapshot {
        songs: vec![track("old", "Sunrise", "")],
        ..Default::default()
    })?;
    let mut reader = db.search_reader()?;
    let mut called = false;
    reader.prepare_search_with(|path| {
        called = true;
        Library::build_search_index(path).unwrap();
    });
    assert!(called);
    assert_eq!(reader.search("sunrise")?[0].record.id, "old");
    let mut reader = db.search_reader()?;
    reader.prepare_search_with(|_| panic!("a warm index must never launch a helper"));
    db.replace(&Snapshot {
        songs: vec![track("new", "Sunset", "")],
        ..Default::default()
    })?;
    reader.prepare_search_with(|_| {});
    assert_eq!(reader.search("sunset")?[0].record.id, "new");
    assert!(reader.search("sunrise")?.is_empty());
    assert!(Library::build_search_index(&root.path().join("missing.db")).is_err());
    assert!(!root.path().join("missing.db").exists());
    Ok(())
}

#[test]
fn query_limits_use_normalized_words_and_bytes() {
    assert_eq!(search_limit(&"song   ".repeat(32)), None);
    assert_eq!(
        search_limit(&"song ".repeat(33)),
        Some(SearchLimit::Words(32))
    );
    assert_eq!(search_limit(&"я".repeat(256)), None);
    assert_eq!(
        search_limit(&"я".repeat(257)),
        Some(SearchLimit::Bytes(512))
    );
}

#[test]
fn upgrade_preserves_index_for_cover_changes_but_reindexes_year_and_parent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let mut data = Snapshot {
        songs: vec![track("s", "Orbit", "Moon")],
        albums: vec![track("a", "Collection", "Moon")],
        ..Default::default()
    };
    db.replace(&data)?;
    db.prepare_search();
    let path = cache_path(&db.db)?.unwrap();
    db.save("server_scan", &"previous")?;
    db.db.execute_batch(
        "PRAGMA user_version=9;
        DROP TRIGGER search_songs_update;
        CREATE TRIGGER search_songs_update AFTER UPDATE ON songs BEGIN
        UPDATE state SET value=random() WHERE key='search_generation'; END;",
    )?;
    drop(db);
    let mut db = Library::open(dir.path(), None)?;
    assert!(db.load::<Option<String>>("server_scan")?.is_none());
    data.songs[0].cover = "other".into();
    data.albums[0].duration = 75.;
    db.sync_connection()?.replace(&data)?;
    assert_eq!(cache_path(&db.db)?.as_ref(), Some(&path));
    assert!(path.join("meta.json").exists());
    assert_eq!(db.search("Orbit")?[0].record.cover, "other");
    data.songs[0].release = "2022".into();
    db.replace(&data)?;
    assert!(!path.exists());
    assert_eq!(search_ids(&mut db, "2022")?, ["s"]);
    let before = cache_path(&db.db)?;
    data.songs[0].album_id = "a".into();
    db.replace(&data)?;
    assert_ne!(before, cache_path(&db.db)?);
    Ok(())
}
