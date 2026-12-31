//! Offline gallery of the real Rune view. Run with `make break-ui`.
use super::*;
use muswag_library::{Change, Hit, Kind, Playlist, Record, engine, personal::Issue};
use std::{fs, path::Path, time::SystemTime};

const SCENES: &[&str] = &[
    "Songs",
    "Favorites",
    "Queue",
    "Album",
    "Albums",
    "Album menu",
    "Home",
    "Artists",
    "Artist",
    "Playlist",
    "Read only",
    "Add to playlist",
    "Playlist menu",
    "Search",
    "Create",
    "Edit",
    "Delete",
    "Login",
    "Update login",
    "Setup",
    "General",
    "Playback",
    "Engine menu",
    "Server",
    "Intervals",
    "Pending",
    "Logout",
    "Reset",
    "Error",
    "Loading",
    "Last row",
    "Favorites + queue",
    "Playlist + queue",
    "Drag",
    "Invalid interval",
    "Search limit",
    "Favorite albums",
    "Favorite artists",
    "Artist credits",
    "Download",
    "Update ready",
    "Syncing",
    "Search results + queue",
    "Search actions",
    "Undo removal",
    "Song actions + queue",
    "Album actions",
    "Queue selection",
    "Diagnostics",
    "Error log",
    "Sidebar actions",
];
const CASES: &[(&str, usize)] = &[
    ("Demo data", 12),
    ("Worst case", 21),
    ("Empty", 0),
    ("One", 1),
    ("1,284 rows", 1284),
];
const SIZES: &[(&str, f32, f32, i8, Theme)] = &[
    ("1180 × 760", WIDTH, HEIGHT, 0, Theme::Dark),
    ("900 × 600", 900., 600., 0, Theme::Dark),
    ("320 × 640 · stress", 320., 640., 0, Theme::Dark),
    ("2560 × 1080", 2560., 1080., 0, Theme::Dark),
    ("1800 × 1080 · 200% stress", 1800., 1080., 10, Theme::Dark),
    ("1180 × 760 · light", WIDTH, HEIGHT, 0, Theme::Light),
    ("1350 × 900 · 150%", 1350., 900., 5, Theme::Dark),
];
const ARTISTS: &[&str] = &[
    "Aleksandra Wiśniewska-Kowalczyk",
    "王秀英",
    "نور الهدى عبد الرحمن",
    "Đặng Thị Ngọc Hân",
    "👩🏽‍💻 Priya",
    "J",
    "Ólafur Darri Ólafsson",
    "  Sam   Lee ",
    "Jo",
    "Seán O'Brien-Ó Súilleabháin",
    "Christopher Alexander Montgomery III",
    "🦊 Fox",
];
const LONG: &str = "The Complete Concert Recordings of the International Chamber Orchestra — September 2025 (Restored from the original master tapes)";
const QUERY: &str = "The Complete Live Concert Recordings of the International Chamber Orchestra and Guests on Tour in Europe during September with Bonus Tracks from the Original Studio Sessions and Previously Unreleased Alternate Takes and Interviews";
const MAIL: &str = "bartholomew.fitzgerald@northwind-industries-holdings.example.com";
const ERROR: &str = "The server could not complete the request. The music folder assigned to this account is no longer available. Ask the administrator of music.northwind-industries-holdings.example.com to verify access to the shared library and try again.";

fn song(i: usize, worst: bool) -> Item {
    let mut r = Record {
        id: format!("song-{i}"),
        title: format!("Evening session {}", i + 1),
        artist: "Jo Rivera".into(),
        artist_id: format!("artist-{i}"),
        album: format!("North Shore Vol. {}", i + 1),
        album_id: format!("album-{i}"),
        track: Some(i + 1),
        duration: 215.,
        release: "2025-09-28".into(),
        ..Default::default()
    };
    if worst {
        r.artist = ARTISTS[i % ARTISTS.len()].into();
        r.title = match i {
            0 | 1 => format!("{LONG} · Take {}", i + 1),
            2 => "ليلة في المدينة (Live)".into(),
            3 => "J".into(),
            4 => "夜の東京駅から雨の日の京都まで".into(),
            5 => "   ".into(),
            6 => "Side A\nSide B".into(),
            7 => "Rock &amp; Roll · **Live**".into(),
            8 => "🎻 Suite № 1 — Finale".into(),
            9 => "Konzertmitschnitt_Symphonieorchester_20250928_Abendvorstellung.flac".into(),
            _ => r.title,
        };
        match i {
            0 => {
                r.album = LONG.into();
                r.duration = 45296.;
            }
            1 => {
                r.duration = 3661.;
                r.track = Some(1284);
            }
            2 => {
                r.album.clear();
                r.album_id.clear();
                r.duration = 0.;
            }
            3 => {
                r.credit_names = ARTISTS.iter().map(|n| n.to_string()).collect();
                r.credits = (0..ARTISTS.len()).map(|j| format!("artist-{j}")).collect();
                r.artist = r.credit_names.join(", ");
            }
            4 => {
                r.artist = "Unknown artist".into();
                r.artist_id.clear();
            }
            5 => {
                r.album.clear();
                r.album_id.clear();
                r.release.clear();
            }
            6 => r.duration = 99. * 3600. + 59.,
            _ => (),
        }
        if i < 5 {
            r.cover = format!("art-{i}");
        }
    }
    Item {
        key: i as u64 + 1,
        date_added: match i {
            1 if worst => "",
            2 if worst => "1970-01-01",
            _ => "2025-09-28",
        }
        .into(),
        ..r.into()
    }
}

// Input to Event::Image, after the cover worker has fitted the longest side to 400.
// The circular mark makes unequal scaling visible in both orientations.
fn artwork(m: &mut Model<Pixels>, rows: &[Item]) {
    for (i, it) in rows.iter().take(4).enumerate() {
        let Some(key) = m.art.key(it, Art::FULL) else {
            continue;
        };
        let (w, h) = match i {
            0 => (400, 20),
            1 => (20, 400),
            _ => (96, 96),
        };
        let pic = (i != 2).then(|| {
            RgbaImage::from_fn(w, h, |x, y| {
                let d = x.abs_diff(w / 2).pow(2) + y.abs_diff(h / 2).pow(2);
                image::Rgba(if d < (w.min(h) * 2 / 5).pow(2) {
                    [18, 18, 18, 255]
                } else if i == 3 {
                    [0; 4]
                } else {
                    [235, 162, 94, 255]
                })
            })
        });
        m.update(Event::Image(key, pic), make);
    }
}

fn fixture(scene: &str, count: usize, worst: bool) -> Model<Pixels> {
    let with_queue = matches!(scene, "Queue" | "Queue selection") || scene.ends_with(" + queue");
    let scene = scene.trim_end_matches(" + queue");
    let mut songs: Vec<_> = (0..count).map(|i| song(i, worst)).collect();
    let mut m = Model::scene_fixture(vec![]);
    m.server = if worst {
        "music.eu-central.northwind-industries-holdings.example.com"
    } else {
        "music.example.com"
    }
    .into();
    m.url = format!("https://{}/users/shared/music-library/subsonic", m.server);
    m.username = if worst { MAIL } else { "Jo" }.into();
    m.synced_at = if count == 0 {
        0
    } else {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .saturating_sub(if worst { 12 * 86400 } else { 0 })
    };
    let readonly = scene == "Read only";
    let lists = if count == 0
        && matches!(
            scene,
            "Playlist" | "Read only" | "Edit" | "Delete" | "Playlist menu"
        ) {
        1
    } else if count > 1000 && matches!(scene, "Songs" | "Add to playlist") {
        count
    } else {
        count.min(6)
    };
    m.entries = (0..lists)
        .map(|i| Playlist {
            id: format!("list-{i}"),
            name: match i {
                0 if scene == "Search limit" => QUERY.into(),
                0 | 1 if worst => format!(
                    "Chamber Orchestra · European concert tour · September 2025 — Night {}",
                    i + 1
                ),
                2 if worst => "موسيقى المساء".into(),
                3 if worst => "J".into(),
                _ => format!("Evening mix {}", i + 1),
            },
            comment: if worst && i == 0 {
                (1..=40)
                    .map(|track| {
                        format!(
                            "Track {track:02} · {} — live at the Concert Hall, September 2025\n",
                            ARTISTS[(track - 1) % ARTISTS.len()]
                        )
                    })
                    .collect()
            } else {
                String::new()
            },
            readonly: (readonly && i == 0) || i == 4,
            public: worst,
            owner: m.username.clone(),
            songs: if i == 0 {
                songs.iter().map(|s| s.id.clone()).collect()
            } else {
                vec![]
            },
        })
        .collect();
    artwork(&mut m, &songs);
    let albums: Vec<_> = songs
        .iter()
        .enumerate()
        .map(|(i, s)| Item {
            id: format!("album-{i}"),
            credits: s.credits.clone(),
            artist: s.artist.clone(),
            artist_id: s.artist_id.clone(),
            cover: s.cover.clone(),
            year: s.year.clone(),
            release_info: "2025 September 28 • 1:15:03 • Contemporary classical".into(),
            ..Record {
                title: s.album.clone(),
                ..Default::default()
            }
            .into()
        })
        .collect();
    m.artists = songs
        .iter()
        .enumerate()
        .map(|(i, s)| Item {
            id: format!("artist-{i}"),
            title: s.artist.clone(),
            portrait: true,
            cover: s.cover.clone(),
            ..Default::default()
        })
        .collect();
    if scene == "Favorite artists" {
        m.favorite_artists = m.artists.clone();
    }
    m.home = std::array::from_fn(|_| albums.iter().take(20).cloned().collect());
    for (kind, items) in [(Media::Album, &albums), (Media::Song, &songs)] {
        for (i, it) in items.iter().enumerate() {
            if scene.starts_with("Favorite") || i == 0 {
                m.stars.entry(kind).or_default().insert(it.id.clone());
            }
            let n = if worst {
                *[1_000_000, 1284, 1, 0, 9999, 10_000, 200_000]
                    .get(i)
                    .unwrap_or(&5)
            } else if count == 1 {
                1
            } else {
                12
            };
            m.counts.entry(kind).or_default().insert(it.id.clone(), n);
        }
    }
    m.now = songs.first().cloned();
    if let Some(it) = &m.now {
        m.duration = it.seconds;
        m.pos = it.seconds * 0.94;
        m.volume = if worst { 1. } else { 0.6 };
        m.playing = true;
        m.source_name = it.album.clone();
    }
    m.prefs.queue_open = with_queue;
    if m.prefs.queue_open {
        m.upcoming = songs.iter().skip(1).take(100).cloned().collect();
        m.queue_keys = songs.iter().skip(1).map(|i| i.key).collect();
        m.manual_len = m.upcoming.len().min(2);
        m.shuffle = worst;
        m.buffering = worst;
    }
    let album = albums.first().cloned().unwrap_or_default();
    let artist = m.artists.first().cloned().unwrap_or_default();
    m.view = match scene {
        "Search results" => {
            for (i, row) in songs.iter_mut().enumerate() {
                if i == 0 {
                    *row = albums[i].clone();
                    row.search_kind = Some(Kind::Album);
                } else {
                    row.search_kind = Some(Kind::Song);
                }
            }
            View::Search {
                query: if worst { LONG } else { "Evening" }.into(),
                kind: None,
            }
        }
        "Home" => View::Home,
        "Favorites" => View::Songs(SongList::ByDateAdded { descending: true }),
        "Favorite albums" => View::Albums { favorites: true },
        "Favorite artists" if count == 0 => View::Artists { favorites: true },
        "Favorite artists" => artist.discography(true),
        "Albums" | "Album menu" | "Album actions" => View::Albums { favorites: false },
        "Artists" if count == 0 => View::Artists { favorites: false },
        "Artists" => artist.discography(false),
        "Artist" => View::Artist {
            id: artist.id.clone(),
            name: artist.title.clone(),
        },
        "Album" => View::Album {
            id: album.id.clone(),
            name: album.title.clone(),
        },
        "Playlist" | "Read only" => View::Playlist {
            id: m.entries[0].id.clone(),
            name: m.entries[0].name.clone(),
        },
        _ => View::songs(),
    };
    let noun = if count == 1 { "song" } else { "songs" };
    let duration = time(songs.iter().map(|s| s.seconds).sum());
    match scene {
        "Album" => {
            m.detail = Some(album);
            m.metadata =
                format!("2025 September 28 • {count} {noun} • {duration} • Contemporary classical");
        }
        "Artists" | "Favorite artists" => {
            m.releases = albums.iter().cloned().enumerate().step_by(5).collect();
        }
        "Artist" => {
            m.detail = Some(Item {
                own_albums: count,
                ..artist
            });
            m.metadata = match count {
                0 => "No albums in the synced local library.".into(),
                1 => "1 album".into(),
                _ => format!("{count} albums"),
            };
        }
        "Playlist" | "Read only" => {
            let p = &m.entries[0];
            let mut summary = format!("{count} {noun} • {duration}");
            if readonly {
                summary.push_str(&format!(" • by {} • read-only", p.owner));
            }
            if worst {
                songs[2] = Item {
                    title: "Unavailable song".into(),
                    unavailable: true,
                    id: songs[2].id.clone(),
                    ..Default::default()
                };
                summary.push_str(" • 1 unavailable");
            }
            m.detail = Some(Item {
                title: p.name.clone(),
                artist: summary,
                ..Default::default()
            });
            m.metadata = p.comment.clone();
            m.playlist_art = (0..count)
                .filter(|&i| !songs[i].unavailable)
                .take(4)
                .collect();
        }
        _ => (),
    }
    let rows = if m.view.tile_grid() { albums } else { songs };
    // Keep detail views contiguous. The catalog looks up each 100-row page separately.
    let page_size = if matches!(
        m.view,
        View::Songs(_) | View::Albums { .. } | View::Playlist { .. } | View::Search { .. }
    ) {
        100
    } else {
        count.max(1)
    };
    let mut page = Page {
        total: count,
        detail: m.detail.take(),
        metadata: std::mem::take(&mut m.metadata),
        releases: m.releases.drain().collect(),
        playlist_art: std::mem::take(&mut m.playlist_art),
        ..Default::default()
    };
    for start in (0..count.max(1)).step_by(page_size) {
        page.total = count;
        page.rows = rows[start..count.min(start + page_size)].to_vec();
        m.update(
            Event::Page(0, start, Box::new(std::mem::take(&mut page))),
            make,
        );
    }
    m
}

fn open(s: &mut Music, tx: &mut Tx, scene: &str, worst: bool) {
    let m = &mut s.m;
    let n = m.total;
    if worst {
        m.engine = Some(Err(
            "The selected file is not executable. Choose an installed copy of mpv and try again."
                .into(),
        ));
        m.prefs.mpv_path = "/Volumes/Studio archive/Applications/Universal media players/mpv-nightly-2025-09-28.app/Contents/MacOS/mpv".into();
        m.installers.methods = vec![engine::Manager::Brew];
        m.prefs.interval = 525600;
        m.prefs.album_minutes = u32::MAX;
        m.prefs.audio_cache_mb = u32::MAX;
        s.updates = updates::Status::Failed(
            "Could not check for updates. The connection to the release server timed out.".into(),
        );
    } else if n > 0 {
        m.engine = Some(Ok(engine::Engine {
            path: Default::default(),
            version: "0.41.0".into(),
            source: "Homebrew",
            #[cfg(windows)]
            media_controls: false,
        }));
    }
    match scene {
        "Sidebar actions" => {
            s.updates = updates::Status::Ready("next".into(), None);
            if worst {
                s.act(A::SyncLibrary, tx);
            }
        }
        "Album menu" => s.act(A::AlbumMenu, tx),
        "Album actions" if n > 0 => {
            let id = m.item(0).unwrap().id.clone();
            s.open_menu(
                Source::Album(id, Some(0)),
                rune::PointerPress { x: 353., y: 120. },
                tx,
            );
            s.playlist_menu = Some(Default::default());
        }
        "Queue selection" if n > 0 => {
            s.focus_queue();
            s.queue_key("a", false, true, tx);
        }
        "Add to playlist" if n > 0 => {
            m.selected.select(0, false, false);
            s.target = Source::Rows(0).into();
            s.playlist_menu = Some(Default::default());
            m.dialog = Some(Dialog::TrackMenu(345, 124));
        }
        "Playlist menu" => {
            s.target = Source::Playlist("list-0".into()).into();
            m.dialog = Some(Dialog::SidebarMenu(155, 350));
        }
        "Undo removal" => {
            let name = m.entries.first().map_or("queue", |p| &p.name);
            s.removal_feedback = Some((
                format!("Removed 2 songs from {name}"),
                true,
                tx.clock() + 7.,
            ));
        }
        "Search" | "Search actions" => {
            let query = if worst {
                "Chamber Orchestra"
            } else {
                "Evening"
            };
            s.search = TextEdit::new(query);
            m.search_changed(query.into());
            let mut hits = vec![];
            for p in m.entries.iter().take(if worst { 2 } else { 1 }) {
                hits.push(Hit {
                    kind: Kind::Playlist,
                    record: Record {
                        id: p.id.clone(),
                        title: p.name.clone(),
                        count: p.songs.len(),
                        ..Default::default()
                    },
                });
            }
            for i in 0..n.saturating_sub(hits.len()).min(20 - hits.len()) {
                let t = m.item(i).unwrap();
                if !t.title.contains(query) {
                    continue;
                }
                hits.push(Hit {
                    kind: Kind::Song,
                    record: Record {
                        id: t.id.clone(),
                        title: t.title.clone(),
                        artist: t.artist.clone(),
                        artist_id: t.artist_id.clone(),
                        album: t.album.clone(),
                        album_id: t.album_id.clone(),
                        ..Default::default()
                    },
                });
            }
            m.search.set(query.into(), hits);
            if scene == "Search actions"
                && let Some((index, hit)) =
                    m.search.hits.iter().enumerate().find(|(_, h)| h.is_song())
            {
                s.target = context_menu::Target::hit(&hit.item, index, true);
                m.search.cursor = Some(index);
                m.dialog = Some(Dialog::TrackMenu(600, 168));
                s.playlist_menu = Some(Default::default());
            }
        }
        "Create" => {
            s.act(A::Create, tx);
            if worst {
                s.fields[0] = TextEdit::new(&s.m.entries[0].name);
                s.fields[1] = TextEdit::new(&s.m.entries[0].comment);
            }
        }
        "Edit" => s.act(A::Edit("list-0".into()), tx),
        "Delete" => s.act(A::Delete("list-0".into()), tx),
        "Login" | "Update login" => {
            let address = m.url.clone();
            let user = m.username.clone();
            if scene == "Login" {
                m.url.clear();
                m.username.clear();
            }
            s.act(A::SignIn, tx);
            if worst {
                s.fields[0] = TextEdit::new(&address);
                s.fields[1] = TextEdit::new(&user);
                s.m.error = ERROR.into();
            }
        }
        "Diagnostics" | "Error log" => {
            use muswag_library::personal::{Diagnostic, DiagnosticStats, ListenStatus};
            s.act(A::Settings(Section::Diagnostics), tx);
            let recent = n.div_ceil(4);
            s.m.diagnostic_stats = Some(Ok(DiagnosticStats {
                total: n as i64,
                last_24h: recent as i64,
            }));
            if scene == "Error log" {
                s.act(A::OpenDiagnosticLog, tx);
                let rows = (0..n.min(100))
                    .map(|i| {
                        let (reason, status) = [
                            ("HTTP 502 · Bad Gateway", ListenStatus::Local),
                            ("Network I/O · connection refused", ListenStatus::Recovered),
                            ("Subsonic 40 · Access denied", ListenStatus::Queued),
                            (
                                "Previous session ended before saving a reply",
                                ListenStatus::Local,
                            ),
                        ][i % 4];
                        let day = if i < recent { 31 } else { 29 };
                        Diagnostic {
                            recorded: Some(format!("2026-12-{day} 10:{:02}:23", 59 - i % 56)),
                            started: format!("2026-12-{day} 10:{:02}:05", 56 - i % 56),
                            track: Some(s.m.item(i).unwrap().title.clone()),
                            reason: reason.into(),
                            elapsed_ms: (i % 4 != 3).then_some(if worst { 45_000 } else { 246 }),
                            status,
                        }
                    })
                    .collect();
                s.m.diagnostics = Some(Ok(rows));
            }
        }
        "Setup" => m.dialog = Some(Dialog::Setup),
        "Download" | "Update ready" | "Syncing" | "General" | "Reset" | "Playback"
        | "Engine menu" | "Server" | "Pending" | "Intervals" | "Invalid interval" | "Logout" => {
            if n > 0 && (worst || (n == 1 && scene != "Logout") || scene == "Pending") {
                m.personal_pending.edits = if worst { 1284 } else { 1 };
                for i in 0..if worst { 2 } else { 1 } {
                    m.personal_pending.issues.push(Issue {
                        revision: i as i64 + 1,
                        title: m.item(i).unwrap().title.clone(),
                    });
                }
                m.pending_changes.push(Change {
                    local: Some(m.entries[0].clone()),
                    base: None,
                    attempted: true,
                });
                m.playlist_issues.insert(
                    "list-0".into(),
                    PlaylistIssue {
                        message: "This playlist was changed on another device.".into(),
                        retrying: false,
                    },
                );
            }
            if scene == "Logout" && !worst && (n == 1 || n > 1000) {
                m.personal_pending.edits = n as i64;
                if n > 1000 {
                    for i in 0..50 {
                        m.personal_pending.issues.push(Issue {
                            revision: i as i64 + 1,
                            title: m.item(i).unwrap().title.clone(),
                        });
                    }
                }
            }
            let section = match scene {
                "Download" | "Update ready" | "General" | "Reset" => Section::General,
                "Playback" | "Engine menu" => Section::Playback,
                "Logout" => Section::Logout,
                _ => Section::ServerSync,
            };
            s.act(A::Settings(section), tx);
            s.m.server_reachable = (n > 0).then_some(!worst);
            let version = "0.6.0-nightly.20261230.123".to_owned();
            match scene {
                "Download" => {
                    s.updates = updates::Status::Downloading {
                        version,
                        received: 24_000_000,
                        total: (!worst).then_some(40_000_000),
                    }
                }
                "Update ready" => s.updates = updates::Status::Ready(version, None),
                "Syncing" => {
                    s.act(A::SyncLibrary, tx);
                    s.events(
                        vec![Event::CatalogProgress(CatalogProgress::AlbumTracks {
                            completed: 512,
                            total: 1284,
                        })],
                        tx,
                    );
                    if worst {
                        s.events(vec![Event::PlaylistsFinished(Err(ERROR.into()))], tx);
                    }
                }
                _ => (),
            }
            if scene == "Invalid interval" {
                let setting = NumericSetting::AutoSync;
                s.fields[setting.index()] = TextEdit::new(if worst { "525601" } else { "5" });
                s.custom_intervals.insert(setting);
            }
            if scene == "Reset" {
                s.act(A::ResetSettings, tx);
            }
        }
        "Error" => {
            m.error = if worst {
                ERROR
            } else {
                "Could not sync library."
            }
            .into()
        }
        "Loading" => {
            m.total = 0;
            m.loading = true;
            m.progress = if worst {
                "Syncing library · 1,284 of 1,000,000 songs"
            } else {
                "Syncing library…"
            }
            .into();
        }
        _ => (),
    }
    s.refresh_library();
}

fn render(scene: &'static str, case: usize, size: usize, path: &Path) {
    let (_, w, h, zoom, theme) = SIZES[size];
    let worst = case == 1;
    let n = CASES[case].1;
    // Exercise the real 32-word boundary before constructing the Rune runtime.
    let mut model = fixture(scene, n, worst);
    if scene == "Search limit" {
        let dir = tempfile::tempdir().unwrap();
        let mut db = muswag_library::Library::open(dir.path(), None).unwrap();
        let query = if worst {
            QUERY
        } else {
            QUERY.rsplit_once(' ').unwrap().0
        };
        model.search_changed(query.into());
        let hits = db.search_with_playlists(query, &model.entries).unwrap();
        model.search.set(query.into(), hits);
    }
    model.prefs.zoom_steps = zoom;
    model.prefs.theme = theme;
    let app = App::new(AppSpec::new(
        "muswag",
        (w, h),
        || unreachable!(),
        |s: &Music, cx| s.view(cx).key("capture"),
    ));
    let handle = app.handle();
    let mut rt = app
        .init(move || {
            let mut state = Music::from_model(model, handle);
            state.search = TextEdit::new(&state.m.search.text);
            state
        })
        .headless_runtime((w, h), Env::default());
    rt.set_system_reduced_motion(true);
    rt.update(|s, tx| open(s, tx, scene, worst));
    draw(&mut rt);
    rt.update(|s, tx| match scene {
        "Last row" => tx.scroll_to_instant("viewport", 0., 1e6),
        "Pending" => tx.scroll_key_to("pending-playlist-0", 0.),
        "Engine menu" => s.settings_menu = Some(preferences::Menu::Engine),
        "Intervals" => {
            s.settings_menu = Some(preferences::Menu::Interval(NumericSetting::AutoSync))
        }
        _ => (),
    });
    draw(&mut rt);
    if scene == "Artist credits" && worst {
        let (x, y) = rt.find("more-artists-row-3").unwrap();
        rt.pointer_move(x, y);
        draw(&mut rt);
        assert!(rt.presented("credit-menu").is_some());
    }
    if scene == "Song actions + queue" && n > 0 {
        let (x, y) = rt.find("more-row-0").unwrap();
        rt.pointer_move(x, y);
        draw(&mut rt);
        assert!(rt.presented("more-row-0").unwrap().1 > 0.);
    }
    if scene == "Drag" && n > 0 {
        let (x, y) = rt.find("row-0").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 18., y + 40.);
        draw(&mut rt);
    }
    if scene == "Last row" && n > 0 {
        assert!(rt.presented(&format!("row-{}", n - 1)).is_some());
    }
    let pixels = rt.capture_subtree_pixels("capture").unwrap();
    let (width, height) = pixels.size();
    image::save_buffer(path, &pixels.rgba(), width, height, image::ColorType::Rgba8).unwrap();
}

#[test]
fn diagnostics_empty_and_single_error_dialogs_fit_their_contents() {
    for n in [0, 1] {
        let mut rt = scene_size((900., 600.));
        rt.update(|s, tx| {
            s.m = fixture("Error log", n, false);
            open(s, tx, "Error log", false);
        });
        draw(&mut rt);
        let [_, y, _, h] = rt.presented("diagnostic-log").unwrap().0;
        assert!(h < 260.);
        let key = if n == 0 {
            "diagnostics-empty"
        } else {
            "diagnostic-0"
        };
        let [_, top, _, row] = rt.presented(key).unwrap().0;
        assert!(top > y && top + row < y + h);
        assert_eq!(rt.presented("clear-diagnostics").is_some(), n == 1);
        rt.click("close-log");
        draw(&mut rt);
        assert_eq!(rt.state.m.dialog, None);
        assert_eq!(rt.state.m.settings, Some(Section::Diagnostics));
    }
}

#[test]
fn diagnostics_log_scrolls_independently_and_returns_to_the_summary() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| {
        s.m = fixture("Error log", 1284, false);
        open(s, tx, "Error log", false);
    });
    draw(&mut rt);
    let controls = |rt: &Runtime<Music>| {
        ["clear-diagnostics", "close-log"].map(|key| rt.presented(key).unwrap().0)
    };
    let pinned = controls(&rt);
    let behind = rt.scroll_offset_f64("diagnostics-scroll");
    rt.update(|_, tx| tx.scroll_to_instant("log-scroll", 0., 1e6));
    draw(&mut rt);
    assert!(rt.scroll_offset_f64("log-scroll").unwrap().1 > 0.);
    assert_eq!(behind, rt.scroll_offset_f64("diagnostics-scroll"));
    assert_eq!(controls(&rt), pinned);
    let [_, y, _, h] = rt.presented("log-scroll").unwrap().0;
    let [_, last, _, row] = rt.presented("diagnostic-99").unwrap().0;
    assert!(last >= y && last + row <= y + h);
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.state.m.settings, Some(Section::Diagnostics));
    assert!(rt.state.m.diagnostics.is_none());
    assert!(rt.state.m.dialog.is_none());
    assert_eq!(rt.presented_focus_key(), Some("open-log"));
    let elements = rt.elements();
    for text in ["1,284", "321", "Total errors", "Last 24 hours"] {
        assert!(elements.iter().any(|e| e.text.as_deref() == Some(text)));
    }
}

#[test]
fn logout_keeps_the_decision_visible_while_reviewing_a_long_list() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| {
        s.m = fixture("Logout", 1284, false);
        open(s, tx, "Logout", false);
    });
    draw(&mut rt);
    let actions =
        |rt: &Runtime<Music>| ["cancel", "discard-logout"].map(|key| rt.presented(key).unwrap().0);
    let original = actions(&rt);
    let [_, y, _, h] = rt.presented("logout-details").unwrap().0;
    for [x, top, w, height] in original {
        assert!(x > 0. && x + w < 900. && top >= y + h && top + height < 600.);
    }
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("1,284 favorite changes pending"))
    );
    rt.update(|_, tx| tx.scroll_to_instant("logout-details", 0., 1e6));
    draw(&mut rt);
    assert!(rt.scroll_offset_f64("logout-details").unwrap().1 > 0.);
    assert_eq!(original, actions(&rt));
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.state.m.settings, Some(Section::ServerSync));
    assert_eq!(rt.presented_focus_key(), Some("logout"));
}

#[test]
fn catalog_page_boundaries() {
    for n in [100, 101, 1284] {
        let mut rt = scene();
        rt.update(|s, tx| {
            s.m = fixture("Last row", n, false);
            s.refresh_library();
            tx.scroll_to_instant("viewport", 0., 1e6);
        });
        draw(&mut rt);
        let last = n - 1;
        assert_eq!(rt.state.m.item(last).unwrap().id, format!("song-{last}"));
        assert!(rt.state.m.item(n).is_none());
        let [_, y, _, h] = rt.presented(&format!("row-{last}")).unwrap().0;
        assert!(y >= TOP && y + h <= rt.presented("player").unwrap().0[1]);
        assert!(rt.presented("row-0").is_none());
    }
}

#[test]
#[ignore = "writes the offline UI gallery"]
fn stress_gallery() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/break-ui");
    fs::create_dir_all(&out).unwrap();
    let mut jobs = vec![];
    for (size, _) in SIZES.iter().enumerate() {
        for (case, _) in CASES
            .iter()
            .enumerate()
            .take(if size == 0 { CASES.len() } else { 2 })
        {
            for (id, &scene) in SCENES.iter().enumerate() {
                jobs.push((
                    scene,
                    case,
                    size,
                    out.join(format!("{id}-{case}-{size}.png")),
                ));
            }
        }
    }
    std::thread::scope(|scope| {
        for lane in 0..4 {
            let jobs = &jobs;
            scope.spawn(move || {
                for (scene, case, size, path) in jobs.iter().skip(lane).step_by(4) {
                    render(scene, *case, *size, path);
                }
            });
        }
    });
    let html = include_str!("stress.html")
        .replace("SCENES_JSON", &serde_json::json!(SCENES).to_string())
        .replace(
            "CASES_JSON",
            &serde_json::json!(CASES.iter().map(|c| c.0).collect::<Vec<_>>()).to_string(),
        )
        .replace(
            "SIZES_JSON",
            &serde_json::json!(SIZES.iter().map(|s| s.0).collect::<Vec<_>>()).to_string(),
        );
    fs::write(out.join("index.html"), html).unwrap();
}

#[test]
fn hover_credits_and_open_last_artist() {
    for (key, queue) in [
        ("more-artists-row-3", false),
        ("more-artists-queue-2", true),
        ("more-artists-player", true),
    ] {
        let mut rt = scene_size((900., 600.));
        rt.update(|s, _| {
            s.m = fixture("Queue", 21, true);
            s.m.prefs.queue_open = queue;
            s.m.now = s.m.item(3).cloned();
            s.m.now.as_mut().unwrap().key = 42;
            s.refresh_library();
        });
        draw(&mut rt);
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        draw(&mut rt);
        let [left, top, w, h] = rt
            .presented("credit-menu")
            .unwrap_or_else(|| panic!("{key}"))
            .0;
        assert!(
            left >= 0. && top >= 0. && left + w <= 901. && top + h <= 601. && h >= 100.,
            "{key} {left} {top} {w} {h}"
        );
        rt.pointer_move(10., 10.);
        for _ in 0..15 {
            rt.frame(0.016);
        }
        assert!(
            rt.presented("credit-menu").is_none(),
            "{key} did not dismiss"
        );
        rt.pointer_move(x, y);
        draw(&mut rt);
        let (x, y) = rt.find("credit-option-0").unwrap();
        rt.pointer_move(x, y);
        for _ in 0..15 {
            rt.frame(0.016);
        }
        assert!(rt.presented("credit-menu").is_some());
        rt.update(|_, tx| tx.scroll_to_instant("credit-scroll", 0., 10000.));
        draw(&mut rt);
        let (x, y) = rt.find("credit-option-11").unwrap();
        assert!(
            y > top && y < top + h,
            "{key} last option {x},{y} menu top {top} height {h}"
        );
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        draw(&mut rt);
        assert!(
            matches!(&rt.state.m.view,View::Artist{id,..} if id=="artist-11"),
            "{key}"
        );
        assert!(rt.presented("credit-menu").is_none());
    }
}

#[test]
fn scrolling_description_stays_inside_editor() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| {
        s.m = fixture("Edit", 21, true);
        s.act(A::Edit("list-0".into()), tx);
    });
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("description-scroll").unwrap().0;
    let checkbox = rt.presented("public").unwrap().0;
    assert!(checkbox[1] >= y + h);
    rt.wheel(x + w / 2., y + h / 2., -170.);
    draw(&mut rt);
    assert!(rt.scroll_offset_f64("description-scroll").unwrap().1 > 0.);
    assert_eq!(checkbox, rt.presented("public").unwrap().0);
    rt.click("public");
    draw(&mut rt);
    assert!(!rt.state.m.form.public);
}

#[test]
fn long_playlist_lists_mount_only_the_visible_rows() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m = fixture("Songs", 1284, false);
        s.refresh_library();
    });
    draw(&mut rt);
    assert!(rt.presented("playlist-1283").is_none());
    rt.update(|_, tx| tx.scroll_to_instant("playlists", 0., 100000.));
    draw(&mut rt);
    assert!(rt.presented("playlist-1283").is_some());
    secondary(&mut rt, "row-1");
    assert!(rt.presented("add-list").is_none());
    let (x, y) = rt.find("add-to-playlist").unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    assert!(rt.presented("append-0").is_some());
    assert!(rt.presented("append-4").is_none());
    assert!(rt.presented("append-1283").is_none());
    rt.update(|_, tx| tx.scroll_to_instant("add-list", 0., 100000.));
    draw(&mut rt);
    assert!(rt.presented("append-1283").is_some());
    let (x, y) = rt.find("play-next").unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    assert!(rt.presented("add-list").is_some());
    rt.frame(0.35);
    draw(&mut rt);
    assert!(rt.presented("add-list").is_none());
    key(&mut rt, Key::Escape, false, false);
    rt.click("playlist-1283");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Playlist{id,..} if id=="list-1283"));
}

#[test]
fn playlist_submenu_fits_both_edges_and_leaves_the_keyboard_in_the_menu() {
    for (width, height, zoom) in [(900., 600., 5), (1180., 760., 0), (1350., 900., 5)] {
        for right in [true, false] {
            let mut rt = scene_size((width, height));
            rt.update(|s, _| {
                s.m = fixture("Songs", 1284, false);
                s.m.prefs.zoom_steps = zoom;
                s.refresh_library();
            });
            draw(&mut rt);
            let [x, y, w, h] = rt.presented("row-1").unwrap().0;
            let (x, y) = (x + if right { w - 12. } else { 12. }, y + h / 2.);
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            draw(&mut rt);
            let (x, y) = rt.find("add-to-playlist").unwrap();
            rt.pointer_move(x, y);
            draw(&mut rt);
            let [a, _, aw, _] = rt.presented("context-menu").unwrap().0;
            let [b, top, bw, bh] = rt.presented("playlist-picker").unwrap().0;
            assert!(a >= 0. && a + aw <= width && b >= 0. && b + bw <= width);
            assert!(top >= 0. && top + bh <= height);
            assert!(if right {
                b + bw <= a + 1.
            } else {
                a + aw <= b + 1.
            });
            assert_eq!(rt.presented_focus_key(), Some("playlist-filter"));
            key(&mut rt, Key::Text("mix 1284".into()), false, false);
            assert!(rt.presented("append-1283").is_some());
            assert!(rt.presented("append-0").is_none());
            key(&mut rt, Key::Escape, false, false);
            assert_eq!(rt.presented_focus_key(), Some("add-to-playlist"));
            key(&mut rt, Key::Right, false, false);
            assert_eq!(rt.presented_focus_key(), Some("playlist-filter"));
            key(&mut rt, Key::Left, false, false);
            assert!(rt.presented("playlist-picker").is_none());
            key(&mut rt, Key::Escape, false, false);
            assert!(rt.state.m.dialog.is_none());
        }
    }
}

#[test]
fn artist_menu_keyboard_and_escape() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m = fixture("Songs", 21, true);
        s.refresh_library();
    });
    draw(&mut rt);
    rt.update(|_, tx| tx.focus("more-artists-row-3", true));
    draw(&mut rt);
    key(&mut rt, Key::Enter, false, false);
    assert!(rt.presented("credit-menu").is_some());
    rt.update(|_, tx| assert!(tx.focus_within("credit-menu")));
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.presented("credit-menu").is_none());
    rt.update(|_, tx| assert_eq!(tx.focused(), Some("more-artists-row-3")));
    key(&mut rt, Key::Enter, false, false);
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Enter, false, false);
    assert!(matches!(&rt.state.m.view, View::Artist{id,..} if id=="artist-1"));
}

#[test]
fn login_errors_only_appear_in_the_form() {
    for count in [0, 21] {
        let mut rt = scene();
        rt.update(|s, tx| {
            s.m = fixture("Update login", count, true);
            open(s, tx, "Update login", true);
        });
        draw(&mut rt);
        assert!(rt.presented("form-error").is_some());
        assert!(rt.presented("error-message").is_none());
        assert!(rt.presented("status").is_none());
    }
}

#[test]
fn scrolling_the_credit_trigger_offscreen_closes_its_menu() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m = fixture("Songs", 100, true);
        s.refresh_library();
    });
    draw(&mut rt);
    let anchor = "more-artists-row-3";
    let (x, y) = rt.find(anchor).unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    assert!(rt.presented("credit-menu").is_some());

    // The row is still mounted in the virtual list. Its popup would move
    // under the stationary pointer and stay hovered after scrolling.
    rt.wheel(x, y, -410.);
    for _ in 0..15 {
        rt.frame(0.016);
    }
    assert!(rt.scroll_offset_f64("viewport").unwrap().1 > y as f64);
    assert!(rt.presented("credit-menu").is_none());
    assert!(rt.state.credit_menu.is_none());
}

#[test]
fn artist_menu_closes_when_playback_replaces_the_track() {
    for anchor in [
        "more-artists-player",
        "more-artists-now",
        "more-artists-queue-0",
    ] {
        let mut rt = scene();
        let transport = |next: bool| {
            let mut event = Event::Transport(Default::default());
            if let Event::Transport(t) = &mut event {
                let mut track = song(3, true);
                if next {
                    track.key += 1;
                    track.id = "next".into();
                    track.credits.reverse();
                }
                t.playing = true;
                if anchor == "more-artists-queue-0" {
                    t.now = Some(song(0, true));
                    t.queue_keys = vec![track.key].into();
                    t.upcoming = vec![track];
                } else {
                    t.now = Some(track);
                }
            }
            event
        };
        rt.update(|s, tx| {
            s.m.prefs.queue_open = true;
            s.events(vec![transport(false)], tx);
        });
        draw(&mut rt);
        let (x, y) = rt.find(anchor).unwrap();
        rt.pointer_move(x, y);
        draw(&mut rt);
        let (x, y) = rt.find("credit-option-1").unwrap();
        rt.pointer_move(x, y);
        draw(&mut rt);
        rt.update(|s, tx| s.events(vec![transport(false)], tx));
        draw(&mut rt);
        assert!(rt.presented("credit-menu").is_some(), "{anchor}");
        rt.update(|s, tx| s.events(vec![transport(true)], tx));
        draw(&mut rt);
        assert!(rt.presented("credit-menu").is_none(), "{anchor}");
        assert!(rt.state.credit_menu.is_none(), "{anchor}");
    }
}
