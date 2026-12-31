//! Headless Rune interactions. Most scenes use a disconnected model.
mod interactions;
mod panels;
mod profile;
mod stress;
use super::*;
use muswag_library::player::{BAND_COUNT, Update};
use rune::{Env, Mods, Runtime};

fn scene() -> Runtime<Music> {
    scene_size((WIDTH, HEIGHT))
}
fn scene_size(size: (f32, f32)) -> Runtime<Music> {
    // Let unexpected panics fail the test directly.
    scene_with_app(desktop_app().recover_panics(false), size)
}
fn scene_with_app(app: App<Music>, size: (f32, f32)) -> Runtime<Music> {
    let handle = app.handle();
    let mut rt = app
        .init(move || {
            let rows = (0..90)
                .map(|i| Item {
                    id: i.to_string(),
                    title: format!("Song {i}"),
                    artist: "Test artist".into(),
                    artist_id: "artist".into(),
                    ..Default::default()
                })
                .collect();
            Music::from_model(Model::scene_fixture(rows), handle)
        })
        .on_visibility(Music::visibility)
        .on_key_capture(Music::key)
        .headless_runtime(size, Env::default());
    rt.update(|s, tx| s.scroll(tx));
    draw(&mut rt);
    rt
}
fn draw(rt: &mut Runtime<Music>) {
    rt.frame(0.016);
    rt.frame(0.016);
}
fn key(rt: &mut Runtime<Music>, key: Key, shift: bool, cmd: bool) {
    rt.key(KeyEvent {
        key,
        mods: Mods {
            shift,
            cmd,
            ..Default::default()
        },
    });
    draw(rt)
}
fn secondary(rt: &mut Runtime<Music>, key: &str) {
    let (x, y) = rt.find(key).unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    draw(rt)
}
#[test]
fn playback_ticks_reuse_the_library() {
    let mut rt = scene();
    let initial = rt.state.m.art.rendered_frames();
    for i in 1..=4 {
        rt.update_if(|s, tx| {
            s.worker_update(vec![Event::Position(i as f64, [0.; BAND_COUNT])], tx)
        });
        draw(&mut rt);
    }
    assert_eq!(rt.state.m.pos, 4.);
    assert_eq!(rt.state.m.art.rendered_frames(), initial);
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.len(), 2);
    assert!(rt.state.m.art.rendered_frames() > initial);
}
#[test]
fn type_ahead_redraws_the_track_list_only_when_the_match_arrives() {
    let mut rt = scene();
    let initial = rt.state.m.art.rendered_frames();
    for letter in ["s", "o"] {
        key(&mut rt, Key::Text(letter.into()), false, false);
    }
    assert_eq!(rt.state.m.prefix, "so");
    assert_eq!(rt.state.m.art.rendered_frames(), initial);
    rt.update(|s, tx| s.events(vec![Event::Jump(2, 36)], tx));
    draw(&mut rt);
    assert_eq!(rt.state.m.selected.cursor, Some(36));
    assert!(rt.state.m.art.rendered_frames() > initial);
}

#[test]
fn track_arrows_glide_at_the_viewport_edge() {
    let mut rt = scene();
    let first_y = rt.presented("row-0").unwrap().0[1];
    let edge = ((HEIGHT - PLAYER - first_y) / ROW) as usize;
    for _ in 0..edge {
        key(&mut rt, Key::Down, false, false);
    }
    let offset = |rt: &Runtime<Music>| rt.scroll_offset_f64("viewport").unwrap().1;
    assert_eq!(offset(&rt), 0.);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.cursor, Some(edge));
    let moving = offset(&rt);
    assert!(moving > 0.);
    rt.update_if(|s, tx| s.worker_update(vec![Event::Position(1., [0.; BAND_COUNT])], tx));
    draw(&mut rt);
    assert!(offset(&rt) > moving);

    for _ in 0..12 {
        key(&mut rt, Key::Down, false, false);
    }
    for _ in 0..30 {
        rt.frame(0.016);
    }
    let y = rt.presented(&format!("row-{}", edge + 12)).unwrap().0[1];
    assert!(y >= TOP && y + ROW <= HEIGHT - PLAYER);
    key(&mut rt, Key::Home, false, false);
    assert_eq!(offset(&rt), 0.);

    rt.set_system_reduced_motion(true);
    rt.click(&format!("row-{}", edge - 1));
    key(&mut rt, Key::Down, false, false);
    let landed = offset(&rt);
    assert!(landed > 0.);
    draw(&mut rt);
    assert_eq!(offset(&rt), landed);
}

#[test]
fn keyboard_starts_at_the_first_visible_track_below_each_header() {
    for view in [
        View::songs(),
        View::Songs(SongList::Favorites(SongOrder::default())),
        View::Album {
            id: "album".into(),
            name: "Release".into(),
        },
        View::Discography {
            favorites: false,
            id: "artist".into(),
            name: "Artist".into(),
        },
    ] {
        let mut rt = scene_size((900., 600.));
        rt.update(|s, tx| {
            if matches!(view, View::Album { .. }) {
                s.m.detail = Some(Item::default());
            } else if matches!(view, View::Discography { .. }) {
                s.m.releases = HashMap::from([(0, Item::default()), (4, Item::default())]);
            }
            s.m.view = view.clone();
            s.refresh_library();
            s.scroll(tx);
        });
        draw(&mut rt);
        rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 683.));
        draw(&mut rt);
        let first = (0..90)
            .find(|i| {
                rt.presented(&format!("row-{i}"))
                    .is_some_and(|(rect, _)| rect[1] >= TOP)
            })
            .unwrap();
        key(&mut rt, Key::Down, false, false);
        assert_eq!(rt.state.m.selected.cursor, Some(first), "{view:?}");
    }
}

#[test]
fn zoom_keeps_controls_and_the_last_song_above_the_bottom_edge() {
    let mut rt = scene_size((900., 600.));
    for (steps, queue) in [(0, false), (4, false), (4, true), (-2, true)] {
        rt.update(|s, tx| {
            s.m.prefs.zoom_steps = steps;
            s.m.prefs.queue_open = queue;
            s.refresh_library();
            tx.scroll_to_instant("viewport", 0., 10000.);
        });
        draw(&mut rt);
        let rect = |name| rt.presented(name).unwrap().0;
        for id in ["server", "search", "player", "toggle", "mute", "row-89"] {
            let [x, y, w, h] = rect(id);
            assert!(
                x >= 0. && y >= 0. && x + w <= 901. && y + h <= 601.,
                "{id} at {x},{y} {w}x{h} at zoom {steps} with queue {queue}"
            );
        }
        let [_, y, _, h] = rect("row-89");
        assert!(
            y + h <= rect("player")[1],
            "the player covers the last song"
        );
        if queue {
            let [x, _, w, _] = rect("queue");
            assert!((x + w - 900.).abs() <= 1.);
        }
    }
}

#[test]
fn narrow_headers_wrap_titles_without_pushing_actions_into_the_first_track() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.prefs.zoom_steps = 4;
        s.m.view = View::Album {
            id: "album".into(),
            name: "Release".into(),
        };
        s.m.detail = Some(Item {
            title: "An unusually long album name that must fit in two lines or less".into(),
            artist: "Test artist".into(),
            ..Default::default()
        });
        s.m.metadata = "2024 • 12 songs • 48:03 • Electronic".into();
        s.refresh_library();
    });
    draw(&mut rt);
    let [_, y, _, h] = rt.presented("play-album").unwrap().0;
    let [_, top, _, title_height] = rt.presented("hero-title").unwrap().0;
    assert!(title_height > 40. && top + title_height < y);
    assert!(y + h <= rt.presented("album-columns").unwrap().0[1]);
}

#[test]
fn first_connection_form_is_centered_and_fits_the_window() {
    for (width, height, zoom) in [(900., 600., 5), (1280., 820., 0)] {
        let mut rt = scene_size((width, height));
        rt.update(|s, tx| {
            s.m.url.clear();
            s.m.prefs.zoom_steps = zoom;
            s.act(A::SignIn, tx);
        });
        draw(&mut rt);
        for id in ["field-0", "field-1", "field-2", "connect"] {
            let [x, y, w, h] = rt.presented(id).unwrap().0;
            assert!(
                (x + w / 2. - width / 2.).abs() < 1. && y >= 0. && y + h < height,
                "{id} {x} {y} {w} {h}"
            );
        }
    }
}

#[test]
fn playback_setup_fits_the_minimum_window_with_installation_help() {
    let mut rt = scene_size((900., 600.));
    for zoom in [0, 4] {
        rt.update(|s, _| {
            s.m.prefs.zoom_steps = zoom;
            s.m.dialog = Some(Dialog::Setup);
            s.m.engine = Some(Err("Install mpv 0.38.0 or newer".into()));
            s.m.installers.methods = vec![muswag_library::engine::Manager::Brew];
        });
        draw(&mut rt);
        for id in ["choose", "check", "install", "copy", "submit"] {
            let [x, y, w, h] = rt.presented(id).unwrap().0;
            assert!(
                x > 0. && x + w <= 900. && y > 0. && y + h <= 600.,
                "{id} at {x},{y} {w}x{h}"
            );
        }
    }
}

#[test]
fn player_background_blocks_track_hover_and_selection() {
    let mut rt = scene();
    rt.update(|s, _| s.m.now = s.m.item(0).cloned());
    draw(&mut rt);

    // The gap between the cover and the title sits over a library row.
    let [left, top, w, h] = rt.presented("now-cover").unwrap().0;
    let (x, y) = (left + w + 4., top + h / 2.);
    let first = rt.presented("row-0").unwrap().0[1];
    let i = ((y - first) / ROW) as usize;
    let play = format!("play-row-{i}");
    rt.pointer_move(x, y);
    draw(&mut rt);
    assert_eq!(rt.presented(&play).unwrap().1, 0.);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    draw(&mut rt);
    assert!(rt.state.m.selected.is_empty());

    // The exposed part of the same row still responds to the pointer.
    let edge = rt.presented("player").unwrap().0[0];
    rt.pointer_move(edge - 3., y);
    draw(&mut rt);
    assert!(rt.presented(&play).unwrap().1 > 0.);

    rt.pointer_move(x, y);
    rt.wheel(x, y, -ROW);
    draw(&mut rt);
    assert!(rt.scroll_offset_f64("viewport").unwrap().1 > 0.);
}

#[test]
fn playback_ticks_update_the_clock_and_thumb_without_rebuilding_the_window() {
    let mut rt = scene();
    rt.check_live_only(false);
    rt.update(|s, _| {
        s.m.now = s.m.item(0).cloned();
        s.m.duration = 900.;
    });
    draw(&mut rt);
    for (width, zoom, position) in [(WIDTH, 0, 599.8), (900., -1, 600.1), (1400., 2, 801.2)] {
        rt.update(|s, _| s.m.prefs.zoom_steps = zoom);
        rt.set_viewport((width, HEIGHT), 1.5);
        draw(&mut rt);
        let rebuilds = rt.stats.rebuilds;
        let tick = |t| Event::Position(t, [0.; BAND_COUNT]);
        rt.update_if(|s, tx| s.worker_update(vec![tick(position - 0.1), tick(position)], tx));
        draw(&mut rt);
        assert_eq!(rt.state.m.pos, position);
        let elapsed = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("elapsed"))
            .unwrap();
        assert_eq!(elapsed.text, Some(time(position)));
        let tree = rt.accessibility_tree();
        let (_, slider) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("seek"))
            .unwrap();
        let fraction = (position / 900.) as f32;
        assert_eq!(slider.numeric_value(), Some(f64::from(fraction)));
        let [x, _, w, _] = rt.presented("seek").unwrap().0;
        let [left, _, size, _] = rt.presented("seek-thumb").unwrap().0;
        assert!((left + size / 2. - (x + w * fraction)).abs() < 1.);
        assert_eq!(rt.stats.rebuilds, rebuilds);
    }
}

#[test]
fn replacing_a_track_cancels_the_seek_in_progress() {
    let mut rt = scene();
    let load = |rt: &mut Runtime<Music>, key, buffering| {
        let event = Event::Transport(Box::new(Transport {
            now: Some(Item {
                key,
                seconds: 120.,
                ..Default::default()
            }),
            buffering,
            ..Default::default()
        }));
        rt.update_if(|s, tx| s.worker_update(vec![event], tx));
        draw(rt);
    };
    load(&mut rt, 1, false);
    let [x, y, w, h] = rt.presented("seek").unwrap().0;
    let (x, y) = (x + w * 0.75, y + h / 2.);
    rt.pointer_down(x, y);
    draw(&mut rt);
    assert!((rt.presented("seek-thumb").unwrap().0[0] + 6. - x).abs() < 1.);
    load(&mut rt, 2, true);
    rt.pointer_move(x - 20., y);
    rt.frame(0.35);
    draw(&mut rt);
    assert!(rt.presented("seek-wait").is_some());
    rt.pointer_up(x, y);
    draw(&mut rt);
    assert_eq!(rt.state.m.playhead(), 0.);
}

#[test]
fn releasing_seek_keeps_the_thumb_at_the_drop_point() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.now = s.m.item(0).cloned();
        s.m.duration = 120.;
        s.m.pos = 12.;
    });
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("seek").unwrap().0;
    let y = y + h / 2.;
    rt.pointer_down(x + w * 0.1, y);
    rt.pointer_move(x + w * 0.75, y);
    draw(&mut rt);
    let thumb = |rt: &Runtime<Music>| rt.presented("seek-thumb").unwrap().0[0];
    let dragged = thumb(&rt);
    assert!((dragged + 6. - (x + w * 0.75)).abs() < 1.);
    rt.update_if(|s, tx| s.worker_update(vec![Event::Position(12.05, [0.; BAND_COUNT])], tx));
    draw(&mut rt);
    assert_eq!(thumb(&rt), dragged);
    rt.pointer_up(x + w * 0.75, y);
    draw(&mut rt);
    assert_eq!(thumb(&rt), dragged);
    for pos in [12.1, 90.] {
        rt.update_if(|s, tx| s.worker_update(vec![Event::Position(pos, [0.; BAND_COUNT])], tx));
        draw(&mut rt);
        assert_eq!(thumb(&rt), dragged);
    }
    rt.update_if(|s, tx| {
        s.worker_update(
            vec![
                Event::SeekHandled(0),
                Event::Player(Update::Pause(false)),
                Event::Position(90.5, [0.; BAND_COUNT]),
            ],
            tx,
        )
    });
    draw(&mut rt);
    assert!(thumb(&rt) > dragged);
}

#[test]
fn keyboard_zoom_and_modal_focus() {
    let mut rt = scene();
    key(&mut rt, Key::Command('='), false, true);
    assert_eq!(rt.state.m.prefs.zoom_steps, 1);
    key(&mut rt, Key::Command('0'), false, true);
    key(&mut rt, Key::Command('n'), false, true);
    assert_eq!(rt.state.m.dialog, Some(Dialog::Create));
    assert_eq!(rt.presented_focus_key(), Some("field-0"));
    for _ in 0..8 {
        key(&mut rt, Key::Tab, false, false);
        assert!(matches!(
            rt.presented_focus_key(),
            Some("field-0" | "field-1" | "public" | "submit" | "cancel" | "close")
        ));
    }
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.state.m.dialog.is_none());
}
#[test]
fn sidebar_opens_playlists_without_taking_keyboard_focus() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.entries = vec![muswag_library::Playlist {
            id: "a".into(),
            name: "Mix".into(),
            ..Default::default()
        }]
        .into();
    });
    draw(&mut rt);
    rt.click("playlist-0");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Playlist { id, .. } if id == "a"));
    let page = Page {
        total: 1,
        rows: vec![Item::default()],
        ..Default::default()
    };
    rt.update(|s, tx| s.events(vec![Event::Page(s.m.generation, 0, Box::new(page))], tx));
    draw(&mut rt);
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.state.m.selected.cursor, Some(0));
    assert_eq!(rt.presented_focus_key(), None);
}
#[test]
fn back_restores_exact_position_after_empty_loading_frame() {
    let mut rt = scene();
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 875.));
    draw(&mut rt);
    assert_eq!(rt.state.offset.get().offset[1], 875.);
    rt.click("Albums");
    draw(&mut rt);
    assert_eq!(rt.state.m.view, View::Albums { favorites: false });
    rt.click("history-CaretLeftFill");
    draw(&mut rt);
    assert_eq!(rt.state.m.view, View::songs());
    assert_eq!(rt.scroll_offset_f64("viewport").unwrap().1, 875.);
}
#[test]
fn queue_keyboard_selection_tracks_duplicate_occurrences() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.queue_keys = vec![5, 7, 9].into();
        s.m.upcoming =
            s.m.queue_keys
                .iter()
                .map(|&key| Item {
                    key,
                    id: "duplicate".into(),
                    title: "One track".into(),
                    ..Default::default()
                })
                .collect();
    });
    draw(&mut rt);
    rt.click("q-5");
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("q-5").unwrap().0;
    let [left, top, _, size] = rt.presented("queue-cover-5").unwrap().0;
    let [right, _, button, _] = rt.presented("remove-0").unwrap().0;
    assert_eq!(left - x, (h - size) / 2.);
    assert_eq!(top - y, left - x);
    assert_eq!(x + w - right - button, left - x);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.queue_keys(5).keys, [5, 7]);
    key(&mut rt, Key::Command('a'), false, true);
    assert_eq!(rt.state.queue_keys(5).keys, [5, 7, 9]);
    rt.click("row-0");
    draw(&mut rt);
    assert_eq!(rt.state.queue_keys(5).keys, [5]);
}
#[test]
fn playlist_layout_stays_put_as_tracks_and_covers_arrive() {
    for width in [WIDTH, 700.] {
        let mut rt = scene_size((width, HEIGHT));
        rt.update(|s, _| {
            s.m.entries = vec![muswag_library::Playlist {
                id: "mix".into(),
                name: "Mix".into(),
                comment: "A test playlist".into(),
                songs: (0..101).map(|i| i.to_string()).collect(),
                ..Default::default()
            }]
            .into();
        });
        draw(&mut rt);
        rt.click("playlist-0");
        draw(&mut rt);
        let header = |rt: &Runtime<Music>| {
            ["song-columns", "shuffle", "hero-title"].map(|key| rt.presented(key).unwrap().0)
        };
        let loading = header(&rt);
        let song = |i: usize| Item {
            id: i.to_string(),
            title: format!("Song {i}"),
            cover: format!("cover-{i}"),
            ..Default::default()
        };
        let page = Page {
            total: 101,
            rows: (0..100).map(song).collect(),
            detail: Some(Item {
                title: "Mix".into(),
                artist: "101 songs • 5:03:00".into(),
                ..Default::default()
            }),
            metadata: "A test playlist".into(),
            playlist_art: vec![0, 1, 2, 100],
            ..Default::default()
        };
        let generation = rt.state.m.generation;
        rt.update(|s, tx| s.events(vec![Event::Page(generation, 0, Box::new(page))], tx));
        draw(&mut rt);
        assert_eq!(header(&rt), loading);
        let tracks = |rt: &Runtime<Music>| {
            ["row-0", "playlist-cover-3"].map(|key| rt.presented(key).unwrap().0)
        };
        let initial = tracks(&rt);
        let last = Page {
            total: 101,
            rows: vec![song(100)],
            ..Default::default()
        };
        rt.update(|s, tx| s.events(vec![Event::Page(generation, 100, Box::new(last))], tx));
        draw(&mut rt);
        assert_eq!(tracks(&rt), initial);
        for i in [0, 1, 2, 100] {
            rt.update(|s, tx| {
                let key = s.m.art.key(s.m.item(i).unwrap(), Art::FULL).unwrap();
                s.events(vec![Event::Image(key, Some(RgbaImage::new(400, 300)))], tx);
            });
            draw(&mut rt);
            assert_eq!(header(&rt), loading);
            assert_eq!(tracks(&rt), initial);
        }
    }
}

#[test]
fn sidebar_edit_does_not_change_the_open_view() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.entries = vec![
            muswag_library::Playlist {
                id: "a".into(),
                name: "Mix".into(),
                ..Default::default()
            },
            muswag_library::Playlist {
                id: "b".into(),
                name: "Shared".into(),
                readonly: true,
                ..Default::default()
            },
        ]
        .into();
    });
    draw(&mut rt);
    secondary(&mut rt, "playlist-1");
    assert!(rt.state.m.dialog.is_none());
    secondary(&mut rt, "playlist-0");
    rt.click("edit-list");
    draw(&mut rt);
    assert_eq!(rt.state.m.dialog, Some(Dialog::Edit));
    assert_eq!(rt.state.m.form.fields[0].1, "Mix");
    assert_eq!(rt.state.m.view, View::songs());
}
#[test]
fn window_can_reload_after_a_ui_panic() {
    let mut rt = scene_with_app(desktop_app(), (WIDTH, HEIGHT));
    rt.update(|_, _| panic!("simulated UI failure"));
    draw(&mut rt);
    assert!(rt.panic_report().is_some());
    rt.click("rune-panic-reload");
    draw(&mut rt);
    assert!(rt.panic_report().is_none());
    rt.click("search-icon");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("search"));
}

#[cfg(windows)]
#[test]
fn windows_caption_buttons_share_the_app_header() {
    let rt = scene();
    let insets = rt.chrome_insets();
    assert_eq!(insets.height, TOP);
    let mut left = WIDTH - insets.trailing;
    for button in ["minimize", "maximize", "close"] {
        let [x, y, w, h] = rt.presented(&format!("rune-caption-{button}")).unwrap().0;
        assert_eq!([x, y, h], [left, 0., TOP]);
        assert!(w > 0.);
        left += w;
    }
    assert_eq!(left, WIDTH);
}

#[cfg(windows)]
#[test]
fn caption_buttons_leave_library_queue_and_settings_controls_reachable() {
    let mut rt = scene_size((900., 1240.));
    rt.set_system_reduced_motion(true);
    for steps in [-3, 0, 5] {
        rt.update(|s, _| {
            s.m.prefs.sidebar_width = NAV_MAX as u16;
            s.m.prefs.zoom_steps = steps;
        });
        for (page, action) in [("Albums", "album-order-controls"), ("Songs", "shuffle")] {
            rt.click(page);
            draw(&mut rt);
            let [x, _, w, _] = rt.presented("search-field").unwrap().0;
            let [fx, _, fw, _] = rt.presented("library-filter").unwrap().0;
            let [ax, _, aw, _] = rt.presented(action).unwrap().0;
            let [left, _, _, h] = rt.presented("rune-caption-minimize").unwrap().0;
            assert!(
                fx + fw < x && x + w < ax && ax + aw < left,
                "{page} zoom {steps}: filter {fx}+{fw}, search {x}+{w}, action {ax}+{aw}, caption {left}"
            );
            assert!((h - rt.presented("top-bar").unwrap().0[3]).abs() <= 1.);
        }
        rt.click("toggle");
        draw(&mut rt);
        let bottom = rt.presented("rune-caption-close").unwrap().0[3];
        assert!(rt.presented("close-queue").unwrap().0[1] >= bottom);
        rt.click("close-queue");
        draw(&mut rt);
        assert!(!rt.state.m.prefs.queue_open);
        rt.click("server");
        draw(&mut rt);
        let bottom = rt.presented("rune-caption-close").unwrap().0[3];
        assert!(rt.presented("settings-scroll").unwrap().0[1] >= bottom - 1.);
        rt.click("close-settings");
        draw(&mut rt);
    }
}

#[test]
fn search_icon_focuses_the_editor_without_moving_or_zooming_the_window() {
    let mut rt = scene();
    let (x, y) = rt.find("search-icon").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        assert!(rt.take_titlebar_action().is_none());
        rt.pointer_up(x, y);
        draw(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("search"));
    }
    key(&mut rt, Key::Text("cloud".into()), false, false);
    assert_eq!(rt.state.m.search.text, "cloud");
    rt.click("search-icon");
    draw(&mut rt);
    assert!(rt.take_titlebar_action().is_none());
    assert_eq!(rt.state.m.search.text, "cloud");
    rt.click("clear");
    draw(&mut rt);
    assert!(rt.state.m.search.text.is_empty());
    assert_eq!(rt.presented_focus_key(), Some("search"));
}

#[test]
fn pointer_can_open_search_results() {
    let mut rt = scene();
    key(&mut rt, Key::Command('f'), false, true);
    for c in "cloud".chars() {
        key(&mut rt, Key::Text(c.to_string()), false, false);
    }
    rt.update(|s, tx| {
        s.events(
            vec![Event::Results(
                "cloud".into(),
                vec![muswag_library::Hit {
                    kind: muswag_library::Kind::Album,
                    record: muswag_library::Record {
                        id: "cloud".into(),
                        title: "Cloud".into(),
                        ..Default::default()
                    },
                }],
            )],
            tx,
        )
    });
    draw(&mut rt);
    assert!(rt.state.m.search.visible());
    rt.click("hit-0");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view,View::Album{id,..} if id=="cloud"));
    assert!(!rt.state.m.search.visible());
}
#[test]
fn keyboard_cursor_menu_and_selection_are_independent() {
    let mut rt = scene();
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Down, false, true);
    key(&mut rt, Key::Down, false, true);
    key(&mut rt, Key::Enter, false, true);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [0, 2]);
    key(&mut rt, Key::Function(10), true, false);
    assert!(matches!(rt.state.m.dialog, Some(Dialog::TrackMenu(..))));
    assert_eq!(rt.presented_focus_key(), Some("play-next"));
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.presented_focus_key(), Some("add-queue"));
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.presented_focus_key(), Some("add-to-playlist"));
    key(&mut rt, Key::Right, false, false);
    assert_eq!(rt.presented_focus_key(), Some("playlist-filter"));
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.presented_focus_key(), Some("add-to-playlist"));
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.state.m.dialog.is_none());
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [0, 2]);
}

#[test]
fn album_menu_and_reverse_button_share_the_same_order() {
    let mut rt = scene();
    rt.update(|s, tx| s.act(A::Open(View::Albums { favorites: false }), tx));
    draw(&mut rt);
    rt.click("reverse");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.album_order, AlbumOrder::Year);
    for (key, order) in [
        ("artist", AlbumOrder::Artist),
        ("artist", AlbumOrder::ArtistDesc),
        ("added", AlbumOrder::Added),
    ] {
        rt.click("order");
        draw(&mut rt);
        rt.click(key);
        draw(&mut rt);
        assert_eq!(rt.state.m.prefs.album_order, order);
    }
    assert!(rt.presented("reverse").is_none());
}

#[test]
fn album_options_fit_beside_search_with_queue_open() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| {
        if !s.m.prefs.queue_open {
            s.act(A::ShowQueue, tx);
        }
        s.act(A::Open(View::Albums { favorites: false }), tx);
    });
    draw(&mut rt);
    let ([x, _, w, _], _) = rt.presented("order").unwrap();
    let [sx, _, sw, _] = rt.presented("search-field").unwrap().0;
    assert!(sx + sw <= x);
    assert!(x + w <= rt.presented("queue").unwrap().0[0]);
    rt.click("order");
    draw(&mut rt);
    rt.click("size-2");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.tile_size, 2);
}

#[test]
fn queue_headers_and_keyboard_follow_the_manual_section() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.now = s.m.item(0).cloned();
        s.m.queue_keys = vec![11, 12, 13].into();
        s.m.upcoming =
            s.m.queue_keys
                .iter()
                .map(|&key| Item {
                    key,
                    title: format!("Track {key}"),
                    ..Default::default()
                })
                .collect();
        s.m.source_name = "Songs".into();
        s.m.manual_len = 1;
    });
    draw(&mut rt);
    assert!(rt.presented("clear-queue").is_some());
    assert_eq!(rt.presented("queue-shuffle").unwrap().1, 0.);
    assert_eq!(
        rt.presented("q-12").unwrap().0[1] - rt.presented("q-11").unwrap().0[1],
        2. * ROW
    );
    rt.click("q-11");
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.queue_keys(11).keys, [11, 12]);
    rt.update(|s, _| s.m.shuffle = true);
    draw(&mut rt);
    let shuffle = rt.presented("queue-shuffle").unwrap().0;
    assert!(shuffle[1] > rt.presented("q-11").unwrap().0[1]);
    assert!(shuffle[1] < rt.presented("q-12").unwrap().0[1]);
    rt.update(|s, _| {
        s.m.queue_keys = vec![12, 13].into();
        s.m.upcoming.remove(0);
        s.m.manual_len = 0;
    });
    draw(&mut rt);
    assert!(rt.presented("clear-queue").is_none());
    assert_eq!(rt.presented("queue-shuffle").unwrap().1, 1.);
    assert_eq!(
        rt.presented("q-12").unwrap().0[1],
        rt.presented("queue-row-0").unwrap().0[1] + 3. * ROW
    );
}

#[test]
fn shuffle_header_slides_and_fades_without_moving_tracks() {
    let mut rt = scene();
    rt.update(|s, tx| {
        tx.instant();
        s.m.prefs.queue_open = true;
        s.m.source_name = "Songs".into();
        s.m.queue_keys = vec![11].into();
        s.m.upcoming = vec![Item {
            key: 11,
            title: "Test".into(),
            ..Default::default()
        }];
    });
    draw(&mut rt);
    let sample = |rt: &Runtime<Music>| {
        let (icon, alpha) = rt.presented("queue-shuffle").unwrap();
        (
            rt.presented("queue-source-title").unwrap().0[0],
            icon[0],
            alpha,
        )
    };
    let off = sample(&rt);
    let on = (off.0 + 23., off.0, 1.);
    let track = rt.presented("q-11").unwrap().0;
    for enabled in [true, false] {
        rt.update(|s, tx| {
            tx.instant();
            s.m.shuffle = enabled;
        });
        draw(&mut rt);
        let (title, icon, opacity) = sample(&rt);
        assert!(off.0 < title && title < on.0);
        assert!(off.1 < icon && icon < on.1);
        assert!(0. < opacity && opacity < 1.);
        assert_eq!(rt.presented("q-11").unwrap().0, track);
        for _ in 0..16 {
            rt.frame(0.016);
        }
        assert_eq!(sample(&rt), if enabled { on } else { off });
    }
    rt.set_system_reduced_motion(true);
    rt.update(|s, _| s.m.shuffle = true);
    draw(&mut rt);
    assert_eq!(sample(&rt), on);
}

#[test]
fn shuffle_crossfades_only_source_tracks() {
    let mut rt = scene();
    rt.update(|s, _| s.m.prefs.queue_open = true);
    let transport = |shuffled, next| {
        let mut event = Event::Transport(Default::default());
        if let Event::Transport(t) = &mut event {
            t.now = Some(Item {
                key: 10,
                ..Default::default()
            });
            t.shuffled = shuffled;
            t.manual_len = 1;
            t.queue_keys = vec![11, next].into();
            t.upcoming = t
                .queue_keys
                .iter()
                .map(|&key| Item {
                    key,
                    title: format!("Track {key}"),
                    ..Default::default()
                })
                .collect();
        }
        event
    };
    rt.update(|s, tx| s.events(vec![transport(false, 12)], tx));
    draw(&mut rt);
    let now = rt.presented("q-10").unwrap();
    let manual = rt.presented("q-11").unwrap();
    for (enabled, old, new) in [(true, 12, 13), (false, 13, 12)] {
        rt.update(|s, tx| s.events(vec![transport(enabled, new)], tx));
        let old = format!("q-{old}");
        let new = format!("q-{new}");
        for _ in 0..7 {
            rt.frame(0.016);
        }
        let (old_rect, outgoing) = rt.presented(&old).unwrap();
        let (new_rect, incoming) = rt.presented(&new).unwrap();
        assert_eq!(old_rect, new_rect);
        assert!(outgoing > 0. && incoming > 0.);
        assert!((outgoing + incoming - 1.).abs() < 0.001);
        assert_eq!(rt.presented("q-10").unwrap(), now);
        assert_eq!(rt.presented("q-11").unwrap(), manual);
        for _ in 0..9 {
            rt.frame(0.016);
        }
        assert!(rt.presented(&old).is_none());
        assert_eq!(rt.presented(&new).unwrap(), (new_rect, 1.));
    }
    rt.set_system_reduced_motion(true);
    draw(&mut rt);
    rt.update(|s, tx| s.events(vec![transport(true, 13)], tx));
    draw(&mut rt);
    assert!(rt.presented("q-12").is_none());
    assert_eq!(rt.presented("q-13").unwrap().1, 1.);
}

#[test]
fn queue_drop_line_tracks_both_halves_and_space_after_the_last_song() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.now = s.m.item(0).cloned();
        s.m.queue_keys = vec![11, 12, 13].into();
        s.m.upcoming =
            s.m.queue_keys
                .iter()
                .map(|&key| Item {
                    key,
                    title: format!("Track {key}"),
                    ..Default::default()
                })
                .collect();
    });
    draw(&mut rt);
    let (x, y) = rt.find("row-0").unwrap();
    let [left, top, w, h] = rt.presented("q-12").unwrap().0;
    let qx = left + w / 2.;
    rt.pointer_down(x, y);
    for (dy, expected) in [(0.25, 0.), (0.75, 1.), (3., 2.)] {
        rt.pointer_move(qx, top + dy * h);
        draw(&mut rt);
        assert_eq!(rt.state.marker, Some([left, top + expected * h, w]));
    }
    rt.pointer_up(qx, top + 3. * h);
    draw(&mut rt);
    assert!(rt.state.marker.is_none());
}

fn scene_with_long_queue() -> Runtime<Music> {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.queue_keys = (1..=60).collect();
        s.m.upcoming =
            s.m.queue_keys
                .iter()
                .map(|&key| Item {
                    key,
                    id: key.to_string(),
                    title: "Test".into(),
                    ..Default::default()
                })
                .collect();
    });
    draw(&mut rt);
    rt
}

#[test]
fn queue_up_glides_past_the_header() {
    let mut rt = scene_with_long_queue();
    rt.update(|_, tx| tx.scroll_to_instant("queue-scroll", 0., 9. * ROW));
    draw(&mut rt);
    rt.click("q-10");
    key(&mut rt, Key::Up, false, false);
    assert_eq!(rt.state.queue_selection.cursor, Some(9));
    let moving = rt.state.queue_offset.get().offset[1];
    assert!(moving < 9. * ROW);
    draw(&mut rt);
    assert!(rt.state.queue_offset.get().offset[1] < moving);
    assert_eq!(rt.state.offset.get().offset[1], 0.);
}

#[test]
fn dragging_to_queue_edge_scrolls_until_release() {
    let mut rt = scene_with_long_queue();
    let (x, y) = rt.find("row-0").unwrap();
    let (qx, _) = rt.find("queue-scroll").unwrap();
    rt.pointer_move(qx, 180.);
    draw(&mut rt);
    let [left, top, width, _] = rt.presented("queue-scroll").unwrap().0;
    let header = rt.presented("queue-row-0").unwrap().0;
    assert_eq!((top, left + width), (header[1] + ROW, WIDTH));
    let bar = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.key.as_deref() == Some("scroll-bar") && e.path.contains("queue-scroll-scroll-area")
        })
        .unwrap();
    let [bx, _, bw, _] = rt.presented(&bar.path).unwrap().0;
    let [row_x, _, row_w, _] = rt.presented("q-1").unwrap().0;
    assert!(bx + bw >= WIDTH - 4. && row_x + row_w < bx);
    rt.update(|_, tx| tx.scroll_to_instant("queue-scroll", 0., ROW - 10.));
    draw(&mut rt);
    assert_eq!(rt.presented("q-1").unwrap().0[1], header[1] + 10.);
    assert!(rt.presented("close-queue").unwrap().0[1] < top);
    assert!(rt.presented("queue-fade").is_none());
    rt.pointer_down(x, y);
    rt.pointer_move(qx, HEIGHT - 6.);
    draw(&mut rt);
    assert!(rt.presented("drag-preview").is_some());
    let first = rt.state.queue_offset.get().offset[1];
    draw(&mut rt);
    assert!(rt.state.queue_offset.get().offset[1] > first);
    rt.pointer_up(qx, HEIGHT - 6.);
    draw(&mut rt);
    let last = rt.state.queue_offset.get().offset[1];
    draw(&mut rt);
    assert_eq!(rt.state.queue_offset.get().offset[1], last);
    assert!(rt.state.dragging.is_none());
    assert!(rt.presented("drag-preview").is_none());
}

#[test]
fn library_scrollbar_stays_at_the_edge_over_player_controls() {
    let mut rt = scene();
    for view in [
        View::Albums { favorites: false },
        View::Album {
            id: "record".into(),
            name: "Record".into(),
        },
    ] {
        rt.update(|s, _| {
            s.m.view = view;
            s.m.now = s.m.item(0).cloned();
            s.refresh_library();
        });
        draw(&mut rt);
        for (x, y) in [(516., 215.), (718., 706.), (1020., 706.), (1140., 706.)] {
            rt.pointer_move(x, y);
            draw(&mut rt);
            let bar = rt
                .elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref() == Some("scroll-bar")
                        && e.path.contains("viewport-scroll-area")
                })
                .unwrap();
            let ([x, y, w, _], opacity) = rt.presented(&bar.path).unwrap();
            assert!(
                x + w <= WIDTH && x + w >= WIDTH - 4. && y >= TOP && opacity > 0.95,
                "{x} {y} {w} {opacity} {}",
                bar.path
            );
        }
    }
}

#[test]
fn links_underline_only_the_hovered_credit() {
    let mut rt = scene();
    let path = |rt: &Runtime<Music>, i| {
        rt.elements()
            .into_iter()
            .find(|e| {
                e.key.as_deref() == Some("link-underline") && e.path.contains(&format!("/row-{i}/"))
            })
            .unwrap()
            .path
    };
    let first = path(&rt, 0);
    let next = path(&rt, 1);
    let ([x, y, w, _], opacity) = rt.presented(&first).unwrap();
    assert_eq!(opacity, 0.);
    assert!(w > 0. && w < 150.);
    rt.pointer_move(x + w / 2., y - 6.);
    draw(&mut rt);
    assert_eq!(rt.presented(&first).unwrap().1, 1.);
    assert_eq!(rt.presented(&next).unwrap().1, 0.);
    rt.pointer_move(x + w + 20., y - 6.);
    // The underline fades out after leaving the link.
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.presented(&first).unwrap().1, 0.);
}

#[test]
fn artist_links_and_sidebar_have_separate_history() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.artists = ["One", "Two"]
            .into_iter()
            .map(|name| Item {
                id: name.into(),
                title: name.into(),
                ..Default::default()
            })
            .collect();
    });
    let link = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("link-underline") && e.path.contains("/row-0/"))
        .unwrap();
    let [x, y, w, _] = rt.presented(&link.path).unwrap().0;
    rt.pointer_down(x + w / 2., y - 6.);
    rt.pointer_up(x + w / 2., y - 6.);
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Artist { id, .. } if id == "artist"));
    assert!(rt.presented("artist-list").is_none());
    assert!(
        !rt.state
            .m
            .nav_items()
            .iter()
            .any(|entry| entry.1 == "Artists" && entry.2)
    );
    rt.click("Artists");
    draw(&mut rt);
    assert!(rt.presented("artist-list").is_some());
    assert!(
        rt.state
            .m
            .nav_items()
            .iter()
            .any(|entry| entry.1 == "Artists" && entry.2)
    );
    rt.click("artist-1");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Discography { id, .. } if id == "Two"));
    rt.click("history-CaretLeftFill");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Artist { id, .. } if id == "artist"));
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.state.m.view, View::songs());
}

#[test]
fn artist_sections_open_the_correct_album_and_restore_scroll() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.view = View::Artist {
            id: "artist".into(),
            name: "Test artist".into(),
        };
        s.m.detail = Some(Item {
            title: "Test artist".into(),
            own_albums: 57,
            ..Default::default()
        });
        s.refresh_library();
    });
    draw(&mut rt);
    assert!(rt.presented("artist-header").is_some());
    assert!(rt.presented("artist-albums").is_some());
    assert!(rt.presented("artist-list").is_none());
    // Both headers are virtual. Scroll past the partial last row of own albums.
    rt.update(|s, tx| {
        let l = s.layout.get();
        let y = l.hero_height() + ARTIST_SECTION + 57_usize.div_ceil(l.cols) as f32 * l.grid().1;
        tx.scroll_to_instant("viewport", 0., y);
    });
    draw(&mut rt);
    let [x, y, _, h] = rt.presented("appears-on").unwrap().0;
    let first = rt.presented("tile-57").unwrap().0;
    assert!((y - TOP).abs() <= 1.);
    assert_eq!([first[0], first[1]], [x, y + h]);
    rt.update(|s, tx| {
        s.scroll(tx);
        tx.scroll_to_instant("viewport", 0., 10000.);
    });
    draw(&mut rt);
    let y = rt.presented("tile-89").unwrap().0[1];
    assert!(y > TOP && y < HEIGHT - PLAYER);
    rt.click("tile-89");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Album { id, .. } if id == "89"));
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.presented("tile-89").unwrap().0[1], y);
}

#[test]
fn scrolled_tracks_pass_under_the_fixed_header() {
    let mut rt = scene();
    let start = rt.presented("top-bar").unwrap().0;
    let y = rt.presented("row-0").unwrap().0[1];
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., y - 12.));
    draw(&mut rt);
    assert_eq!(rt.presented("top-bar").unwrap().0, start);
    assert_eq!(rt.presented("viewport").unwrap().0[1], 0.);
    assert_eq!(rt.presented("row-0").unwrap().0[1], 12.);
    rt.click("search");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("search"));
}

#[test]
fn settings_overlay_preserves_the_library_and_its_scroll_position() {
    let mut rt = scene_size((900., 600.));
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 8. * ROW));
    draw(&mut rt);
    rt.click("server");
    draw(&mut rt);
    for (control, section, field) in [
        ("general", Section::General, "light"),
        ("playback-settings", Section::Playback, "field-5"),
        ("server-sync", Section::ServerSync, "logout"),
        ("server-sync", Section::ServerSync, "sync-full"),
        ("server-sync", Section::ServerSync, "interval-0"),
        ("server-sync", Section::ServerSync, "clear-covers"),
        ("logout", Section::Logout, "confirm-logout"),
    ] {
        rt.click(control);
        draw(&mut rt);
        assert!(rt.presented("library").is_some());
        assert!(rt.presented("settings-scrim").is_some());
        assert_eq!(rt.scroll_offset_f64("viewport").unwrap().1, 8. * ROW as f64);
        assert!(rt.state.m.dialog.is_none());
        assert_eq!(rt.state.m.settings, Some(section));
        let [x, y, w, h] = rt.presented(field).unwrap().0;
        assert!(
            x > 230. && x + w < 900. && y > 0. && y + h < 600.,
            "{field} at {x},{y} {w}x{h}"
        );
    }
    key(&mut rt, Key::Escape, false, false);
    assert_eq!(rt.state.m.settings, Some(Section::ServerSync));
    rt.click("close-settings");
    draw(&mut rt);
    assert!(rt.state.m.settings.is_none());
    assert_eq!(rt.state.m.view, View::songs());
    assert_eq!(rt.scroll_offset_f64("viewport").unwrap().1, 8. * ROW as f64);
}

#[test]
fn settings_are_centered_with_fixed_navigation_and_header() {
    for (width, height) in [(900., 600.), (WIDTH, HEIGHT), (2000., 1000.)] {
        let mut rt = scene_size((width, height));
        rt.click("server");
        draw(&mut rt);
        rt.frame(0.3);
        let [x, y, w, h] = rt.presented("settings").unwrap().0;
        assert!(x > 12. && y > 16. && w <= 1280. && h <= 904.);
        assert!((x * 2. + w - width).abs() <= 2.);
        assert!((y * 2. + h - height).abs() <= 2.);
        let fixed = |rt: &Runtime<Music>| {
            ["general", "server-sync", "reset-settings", "close-settings"]
                .map(|k| rt.presented(k).unwrap().0)
        };
        let before = fixed(&rt);
        for [left, top, bw, bh] in before {
            assert!(left > x && left + bw < x + w && top > y && top + bh < y + h);
        }
        let [left, top, ..] = rt.presented("settings-scroll").unwrap().0;
        assert!(before[0][0] + before[0][2] <= left);
        assert!(before[3][1] + before[3][3] <= top);
        rt.update(|_, tx| tx.scroll_to_instant("settings-scroll", 0., 5000.));
        draw(&mut rt);
        assert_eq!(fixed(&rt), before);
        rt.click("close-settings");
        draw(&mut rt);
        assert!(rt.state.m.settings.is_none());
        assert_eq!(rt.presented_focus_key(), Some("server"));
    }
}

#[test]
fn settings_follow_the_scroll_position_in_both_directions() {
    let mut rt = scene();
    key(&mut rt, Key::Command(','), false, true);
    let at = |rt: &Runtime<Music>, key: &str| rt.presented(key).unwrap().0[1];
    let playback = at(&rt, "settings-playback") - at(&rt, "settings-scroll");
    let controls = [
        "settings-playback",
        "field-5",
        "settings-server-sync",
        "logout",
        "sync-now",
        "interval-0",
        "clear-covers",
        "interval-1",
        "interval-4",
    ];
    for [above, below] in controls.array_windows() {
        assert!(
            at(&rt, above) < at(&rt, below),
            "{above} should precede {below}"
        );
    }
    for (offset, key) in [
        (playback, "playback-settings"),
        (5000., "server-sync"),
        (0., "general"),
    ] {
        rt.update(|_, tx| tx.scroll_to_instant("settings-scroll", 0., offset));
        draw(&mut rt);
        let y = at(&rt, "current-section");
        assert!(
            (at(&rt, key)..at(&rt, key) + 32.).contains(&y),
            "{key} at {y}"
        );
    }
}

#[test]
fn settings_commit_numbers_only_on_enter_or_blur() {
    let mut rt = scene();
    key(&mut rt, Key::Command(','), false, true);
    rt.click("light");
    draw(&mut rt);
    rt.click("playback-settings");
    draw(&mut rt);
    rt.click("field-5");
    key(&mut rt, Key::Command('a'), false, true);
    key(&mut rt, Key::Text("2".into()), false, false);
    rt.frame(5.);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 1000);
    key(&mut rt, Key::Text("000".into()), false, false);
    rt.frame(5.);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 1000);
    key(&mut rt, Key::Enter, false, false);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 2000);
    rt.click("field-5");
    key(&mut rt, Key::Command('a'), false, true);
    key(&mut rt, Key::Text("-".into()), false, false);
    assert_eq!(rt.presented_focus_key(), Some("field-5"));
    key(&mut rt, Key::Text("1".into()), false, false);
    rt.frame(0.6);
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 2000);
    assert!(rt.presented("error-5").is_some());
    rt.click("server-sync");
    draw(&mut rt);
    rt.click("interval-1");
    draw(&mut rt);
    rt.click("custom");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("field-1"));
    key(&mut rt, Key::Command('a'), false, true);
    key(&mut rt, Key::Text("15".into()), false, false);
    assert_eq!(rt.state.m.prefs.album_minutes, 0);
    rt.frame(0.6);
    assert_eq!(rt.state.m.prefs.album_minutes, 0);
    key(&mut rt, Key::Enter, false, false);
    assert_eq!(rt.state.m.prefs.album_minutes, 15);
    assert!(rt.presented("submit").is_none());
    assert!(rt.presented("size-3").is_none());
    rt.click("interval-0");
    draw(&mut rt);
    rt.click("preset-1440");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.interval, 1440);
    let [_, y, _, h] = rt.presented("reset-settings").unwrap().0;
    assert!(y > 0. && y + h <= HEIGHT);
    let offset = rt.scroll_offset_f64("settings-scroll");
    for dismiss in [None, Some("cancel"), Some("close")] {
        rt.click("reset-settings");
        draw(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("cancel"));
        assert_eq!(rt.state.m.prefs.interval, 1440);
        if let Some(key) = dismiss {
            rt.click(key);
            draw(&mut rt);
        } else {
            key(&mut rt, Key::Escape, false, false);
        }
        assert!(rt.state.m.dialog.is_none());
        assert_eq!(rt.state.m.settings, Some(Section::ServerSync));
        assert_eq!(rt.state.m.prefs.interval, 1440);
        assert_eq!(rt.state.m.prefs.theme, Theme::Light);
        assert_eq!(rt.scroll_offset_f64("settings-scroll"), offset);
        assert!(rt.presented("error-5").is_some());
        assert_eq!(rt.state.fields[1].text.as_str(), "15");
    }
    rt.click("reset-settings");
    draw(&mut rt);
    rt.click("submit");
    draw(&mut rt);
    assert!(rt.state.m.dialog.is_none());
    assert_eq!(rt.state.m.prefs.interval, 10080);
    assert!(rt.presented("field-1").is_none());
    assert_eq!(rt.state.m.prefs.theme, Theme::System);
    assert!(rt.presented("error-5").is_none());
    rt.click("playback-settings");
    draw(&mut rt);
    rt.click("field-5");
    key(&mut rt, Key::Command('a'), false, true);
    key(&mut rt, Key::Text("500".into()), false, false);
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.state.m.settings.is_none());
    assert_eq!(rt.state.m.prefs.audio_cache_mb, 500);
}

#[test]
fn settings_menu_fits_a_narrow_window_and_opens_above_the_last_row() {
    let mut rt = scene_size((640., 560.));
    key(&mut rt, Key::Command(','), false, true);
    rt.click("server-sync");
    draw(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant("settings-scroll", 0., 5000.));
    draw(&mut rt);
    rt.click("interval-4");
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("settings-menu").unwrap().0;
    assert!(x > 0. && x + w < 640. && y > 0. && y + h <= rt.presented("interval-4").unwrap().0[1]);
    rt.frame(0.20);
    let [_, end_y, _, end_h] = rt.presented("settings-menu").unwrap().0;
    assert!(
        (y + h - end_y - end_h).abs() <= 1.,
        "menu bottom {} -> {}",
        y + h,
        end_y + end_h
    );
    rt.click("preset-15");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.favorites_minutes, 15);
    let [reset, y, width, _] = rt.presented("reset-settings").unwrap().0;
    let [close, top, ..] = rt.presented("close-settings").unwrap().0;
    assert!(reset + width <= close && (top - y).abs() < 1.);
}

#[test]
fn settings_menus_handle_presets_keyboard_and_custom_values() {
    let mut rt = scene();
    rt.click("server");
    draw(&mut rt);
    rt.click("server-sync");
    draw(&mut rt);
    rt.click("interval-0");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("preset-10080"));
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.presented_focus_key(), Some("custom"));
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.presented("settings-menu").is_none());
    assert_eq!(rt.state.m.settings, Some(Section::ServerSync));
    for (field, value) in [(0, "preset-0"), (4, "preset-60"), (0, "custom")] {
        rt.click(&format!("interval-{field}"));
        draw(&mut rt);
        rt.click(value);
        draw(&mut rt);
    }
    assert_eq!(rt.state.m.prefs.interval, 0);
    assert_eq!(rt.state.m.prefs.favorites_minutes, 60);
    key(&mut rt, Key::Text("3".into()), false, false);
    rt.frame(0.6);
    assert!(rt.presented("error-0").is_some());
    assert_eq!(rt.state.m.prefs.interval, 0);
    key(&mut rt, Key::Text("3".into()), false, false);
    rt.frame(0.6);
    assert_eq!(rt.state.m.prefs.interval, 0);
    rt.click("playback-settings");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.interval, 33);
    rt.click("engine-actions");
    draw(&mut rt);
    assert!(rt.presented("choose").is_some());
    assert!(rt.presented("reset").is_none());
    rt.click("check");
    draw(&mut rt);
    // The exiting menu is painted, but stops accepting input immediately.
    assert!(rt.state.settings_menu.is_none());
    assert!(rt.find("check").is_none());
    rt.frame(0.20);
    assert!(rt.presented("settings-menu").is_none());
    assert_eq!(rt.state.m.settings, Some(Section::Playback));
}

#[test]
fn playlist_form_has_a_multiline_description_and_a_checkbox() {
    let mut rt = scene();
    rt.click("create");
    draw(&mut rt);
    let [_, y, _, h] = rt.presented("field-1").unwrap().0;
    assert!(h > rt.presented("field-0").unwrap().0[3]);
    assert!(rt.presented("public").unwrap().0[1] >= y + h);
    rt.click("public");
    draw(&mut rt);
    assert!(rt.state.m.form.public);
    rt.click("close");
    draw(&mut rt);
    assert!(rt.state.m.dialog.is_none());
}

#[test]
fn search_keeps_focus_and_results_until_the_matching_reply() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.view = View::Albums { favorites: false };
        s.refresh_library();
    });
    draw(&mut rt);
    rt.click("search");
    draw(&mut rt);
    for _ in 0..3 {
        let frames = rt.state.m.art.rendered_frames();
        key(&mut rt, Key::Text("a".into()), false, false);
        rt.update(|s, tx| {
            let hits = (0..20)
                .map(|i| muswag_library::Hit {
                    kind: muswag_library::Kind::Album,
                    record: muswag_library::Record {
                        id: i.to_string(),
                        title: format!("Album {i}"),
                        ..Default::default()
                    },
                })
                .collect();
            s.events(vec![Event::Results("a".into(), hits)], tx);
        });
        draw(&mut rt);
        let before = rt.presented("results").unwrap().0;
        key(&mut rt, Key::Text("z".into()), false, false);
        assert_eq!(rt.state.m.art.rendered_frames(), frames);
        assert_eq!(rt.presented("results").unwrap().0, before);
        rt.update(|s, tx| s.events(vec![Event::Results("a".into(), vec![])], tx));
        draw(&mut rt);
        assert!(rt.presented("hit-0").is_some());
        rt.click("hit-0");
        draw(&mut rt);
        assert_eq!(rt.state.m.view, View::Albums { favorites: false });
        rt.update(|s, tx| s.events(vec![Event::Results("az".into(), vec![])], tx));
        draw(&mut rt);
        let [_, y, _, h] = rt.presented("results").unwrap().0;
        let [_, top, _, height] = rt.presented("no-results").unwrap().0;
        assert!((top + height / 2. - y - h / 2.).abs() < 1.);
        rt.click("no-results");
        draw(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("search"));
        assert!(rt.state.m.selected.is_empty());
        assert_eq!(rt.state.m.view, View::Albums { favorites: false });
        assert!(rt.state.m.search.visible());
        rt.click("clear");
        draw(&mut rt);
        assert!(rt.presented("results").is_none());
    }
}

#[test]
fn enter_searches_the_current_text_even_before_the_reply() {
    let mut rt = scene();
    rt.click("search");
    key(&mut rt, Key::Text("a".into()), false, false);
    rt.update(|s, tx| s.events(vec![Event::Results("a".into(), vec![])], tx));
    draw(&mut rt);
    key(&mut rt, Key::Text("z".into()), false, false);
    key(&mut rt, Key::Enter, false, false);
    draw(&mut rt);
    assert_eq!(
        rt.state.m.view,
        View::Search {
            query: "az".into(),
            kind: None
        }
    );
    assert!(rt.presented("results").is_none());
    assert!(rt.presented("filter-songs").is_some());
}

#[test]
fn album_title_uses_the_space_of_an_unused_artist_column() {
    let mut rt = scene();
    for show in [false, true] {
        rt.update(|s, _| {
            s.m.view = View::Album {
                id: "album".into(),
                name: "Album".into(),
            };
            s.m.show_credits = show;
            s.refresh_library();
        });
        draw(&mut rt);
        assert_eq!(rt.presented("artist-column").is_some(), show);
        let l = rt.state.m.layout(WIDTH);
        assert_eq!(l.album > 0., show);
        let [x, _, w, _] = rt.presented("row-0").unwrap().0;
        assert!(x + w <= WIDTH);
    }
}

#[test]
fn track_columns_and_credits_keep_stable_keys() {
    let mut rt = scene();
    rt.enable_key_warnings();
    rt.set_shader_status(&playing::SHADER, rune::ShaderStatus::Ready);
    let mut warnings = Vec::new();
    for (album, count, playing) in [
        (true, 1, 1),
        (true, 2, 0),
        (true, 0, 0),
        (false, 2, 1),
        (false, 1, 0),
    ] {
        rt.update(|s, _| {
            let rows = (0..3)
                .map(|i| Item {
                    id: i.to_string(),
                    title: format!("Track {i}"),
                    album: "Album".into(),
                    album_id: "album".into(),
                    artist: "Artist".into(),
                    artist_id: "artist".into(),
                    credits: (0..count)
                        .map(|j| (j.to_string(), format!("Artist {j}")))
                        .collect(),
                    ..Default::default()
                })
                .collect();
            s.m = Model::scene_fixture(rows);
            if album {
                s.m.view = View::Album {
                    id: "album".into(),
                    name: "Album".into(),
                };
                s.m.show_credits = count != 0;
            }
            s.m.now = s.m.item(playing).cloned();
            s.m.playing = true;
            s.m.meter_available = true;
            s.refresh_library();
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
            warnings.extend(rt.key_warnings().unwrap().iter().cloned());
        }
        assert!(rt.presented(&format!("playing-wave-{playing}")).is_some());
    }
    assert!(warnings.is_empty(), "{warnings:#?}");
}

#[test]
fn cover_palette_follows_artwork_across_tracks_and_sessions() {
    let mut rt = scene();
    let track = Item {
        id: "one".into(),
        cover: "art".into(),
        ..Default::default()
    };
    let other = Item {
        id: "two".into(),
        cover: "other".into(),
        ..Default::default()
    };
    let key = rt.state.m.art.key(&track, Art::FULL).unwrap();
    let image = RgbaImage::from_pixel(32, 32, image::Rgba([218, 77, 29, 255]));
    rt.update(|s, tx| {
        s.m.now = Some(track.clone());
        assert_eq!(s.playing_palette(), palette::NEUTRAL);
        s.events(vec![Event::Image(key, Some(image))], tx);
        assert_eq!(s.playing_palette(), palette::NEUTRAL);
        s.m.now = Some(other);
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while rt.state.palette(&track) == palette::NEUTRAL {
        assert!(
            std::time::Instant::now() < deadline,
            "palette worker timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        draw(&mut rt);
    }
    assert_eq!(rt.state.playing_palette(), palette::NEUTRAL);
    let shared = Item {
        id: "three".into(),
        ..track.clone()
    };
    let previous = rt.state.palette(&track);
    assert_eq!(rt.state.palette(&shared), previous);
    assert_eq!(rt.state.display_palette(&shared), previous);
    rt.update(|s, _| s.m.now = Some(shared.clone()));
    assert_eq!(rt.state.playing_palette(), previous);
    // Refreshing the same cover ID must invalidate the old palette.
    let key = rt.state.m.art.key(&shared, Art::THUMBNAIL).unwrap();
    let image = RgbaImage::from_pixel(32, 32, image::Rgba([22, 90, 225, 255]));
    rt.update(|s, tx| s.events(vec![Event::Image(key, Some(image))], tx));
    assert_eq!(rt.state.palette(&track), palette::NEUTRAL);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while rt.state.palette(&track) == palette::NEUTRAL {
        assert!(
            std::time::Instant::now() < deadline,
            "refreshed palette timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        draw(&mut rt);
    }
    assert_ne!(rt.state.palette(&shared), previous);
    rt.update(|s, tx| s.events(vec![Event::Session("server".into(), "user".into())], tx));
    assert_eq!(rt.state.palette(&track), palette::NEUTRAL);
}

#[test]
fn playing_shader_only_runs_for_visible_playback() {
    let mut rt = scene();
    let wave = "playing-wave-0";
    rt.update(|s, tx| {
        s.m.now = s.m.item(0).cloned();
        s.events(vec![Event::Player(Update::Pause(false))], tx);
    });
    draw(&mut rt);
    assert!(rt.presented("play-status-0").is_some());
    assert!(rt.presented("static-highlight-0").is_some());
    assert!(rt.presented(wave).is_none());
    rt.set_shader_status(&playing::SHADER, rune::ShaderStatus::Ready);
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    // The animation is independent of mpv's optional analysis filter.
    assert!(rt.presented(wave).is_some());
    rt.update(|s, tx| s.events(vec![Event::MeterAvailable(true)], tx));
    draw(&mut rt);
    assert!(rt.presented(wave).is_some());
    assert!(rt.presented("playing-wave-1").is_none());
    assert!(rt.state.meter.get());
    rt.window_focus(true);
    rt.window_focus(false);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    assert!(rt.presented(wave).is_some());
    assert!(rt.animating());
    // The host may stop drawing entirely when covered. The filter must
    // stop immediately, then resume even if another window still has focus.
    rt.set_live_visible(false);
    assert!(!rt.state.meter.get());
    rt.update_if(|s, tx| s.worker_update(vec![Event::Position(0.5, [1.; BAND_COUNT])], tx));
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    assert!(rt.state.indicator.sample.get().is_none());
    assert!(rt.presented(wave).is_some());
    rt.set_live_visible(true);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    assert!(rt.presented(wave).is_some());
    assert!(rt.animating());
    let revision = rt.state.revision;
    let bands = std::array::from_fn(|i| (i + 1) as f32 / BAND_COUNT as f32);
    rt.update_if(|s, tx| s.worker_update(vec![Event::Position(1., bands)], tx));
    let sample = rt.state.indicator.sample.get();
    assert_eq!(sample.unwrap().1, bands);
    rt.window_focus(true);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    assert_eq!(rt.state.indicator.sample.get(), sample);
    assert_eq!(revision, rt.state.revision);
    let frames = rt.state.m.art.rendered_frames();
    for _ in 0..10 {
        rt.frame(1. / 60.);
    }
    assert_eq!(frames, rt.state.m.art.rendered_frames());
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 1600.));
    for _ in 0..45 {
        rt.frame(1. / 60.);
    }
    assert!(!rt.animating());
    assert!(!rt.state.meter.get());
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 0.));
    draw(&mut rt);
    assert!(rt.presented(wave).is_some());
    assert!(rt.state.meter.get());
    rt.set_system_reduced_motion(true);
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    assert!(rt.presented(wave).is_some());
    assert!(!rt.state.indicator.running.get());
    rt.set_system_reduced_motion(false);
    draw(&mut rt);
    assert!(rt.presented(wave).is_some());
    rt.update(|s, tx| {
        s.events(
            vec![
                Event::Player(Update::CacheFill(0)),
                Event::Player(Update::Buffering(true)),
            ],
            tx,
        )
    });
    draw(&mut rt);
    let revision = rt.state.revision;
    for percent in [0, 8, 34, 76, 100] {
        rt.update(|s, tx| s.events(vec![Event::Player(Update::CacheFill(percent))], tx));
        draw(&mut rt);
        assert_eq!(
            rt.state.m.buffer_progress(),
            Some(f32::from(percent) / 100.)
        );
        assert_eq!(rt.state.revision, revision);
        assert!(rt.presented(wave).is_some());
        assert!(rt.animating());
        assert!(!rt.state.meter.get());
    }
    for (event, meter) in [
        (Update::Buffering(false), true),
        (Update::Pause(true), false),
    ] {
        rt.update(|s, tx| s.events(vec![Event::Player(event)], tx));
        draw(&mut rt);
        assert!(rt.presented(wave).is_some());
        assert_eq!(rt.state.meter.get(), meter);
        assert!(rt.presented("play-status-0").is_some());
    }
    assert!(rt.animating());
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert!(rt.presented(wave).is_some());
    assert!(rt.state.indicator.paused());
    assert!(!rt.animating());
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Pause(false))], tx));
    draw(&mut rt);
    assert!(rt.state.meter.get());
    assert!(rt.animating());
    rt.frame(1. / 60.);
    assert!(!rt.state.indicator.paused());
}

#[test]
#[ignore = "requires a GPU"]
fn playing_row_transitions_on_gpu() {
    use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let gpu = Gpu::headless();
    let dev = &gpu.device;
    let mut ren = Renderer::new(dev, OFFSCREEN_FORMAT);
    ren.prewarm_shader(dev, &playing::SHADER);
    let target = Offscreen::new(dev, WIDTH as u32, HEIGHT as u32);
    let mut rt = scene();
    rt.set_shader_status(&playing::SHADER, rune::ShaderStatus::Ready);
    rt.update(|s, tx| {
        s.m.now = s.m.item(0).cloned();
        s.events(
            vec![
                Event::MeterAvailable(true),
                Event::Player(Update::Pause(false)),
                Event::Player(Update::Buffering(true)),
            ],
            tx,
        );
    });
    for _ in 0..100 {
        rt.frame(1. / 60.);
        ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, &mut rt);
        if !ren.shader_status(dev, &playing::SHADER).is_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    let status = ren.shader_status(dev, &playing::SHADER);
    assert!(status.is_ready(), "{status:?}");
    let mut capture = |rt: &mut Runtime<Music>, frames| {
        for _ in 0..frames {
            rt.frame(1. / 60.);
        }
        ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, rt);
        target.read(dev)
    };
    let empty = capture(&mut rt, 36);
    let [x, y, w, h] = rt.presented("playing-wave-0").unwrap().0;
    let pixel = |frame: &[u8], dx: f32, dy: f32| {
        let start = 4 * ((y + dy) as usize * WIDTH as usize + (x + dx) as usize);
        let [r, g, b] = frame[start..start + 3] else {
            unreachable!()
        };
        // Missing cover art must leave both the dots and the gradient neutral.
        assert!(r.abs_diff(g) <= 1 && g.abs_diff(b) <= 1);
        r
    };
    let strip = |frame: &[u8], center: f32| {
        (-20..20)
            .map(|dx| f32::from(pixel(frame, w * center + dx as f32, 3.)))
            .sum::<f32>()
            / 40.
    };
    let dots = |frame: &[u8]| {
        let mut points = Vec::new();
        for dy in -13..14 {
            for dx in -13i32..14 {
                if pixel(frame, 22. + dx as f32, h / 2. + dy as f32) > 160 {
                    points.push((dx, dy));
                }
            }
        }
        assert!(!points.is_empty());
        points
    };
    rt.update(|s, tx| s.events(vec![Event::Player(Update::CacheFill(50))], tx));
    let half = capture(&mut rt, 12);
    assert_ne!(dots(&empty), dots(&half));
    assert!(strip(&half, 0.2) > strip(&empty, 0.2) + 8.);
    assert!((strip(&half, 0.8) - strip(&empty, 0.8)).abs() < 5.);
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Buffering(false))], tx));
    let idle = capture(&mut rt, 32);
    assert!(strip(&idle, 0.8) > strip(&half, 0.8) + 8.);
    rt.update_if(|s, tx| s.worker_update(vec![Event::Position(1., [1.; BAND_COUNT])], tx));
    let hit = capture(&mut rt, 6);
    assert_ne!(dots(&hit), dots(&idle));
    assert!(strip(&hit, 0.2) > strip(&idle, 0.2));
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Pause(true))], tx));
    let halfway = capture(&mut rt, 10);
    let paused = capture(&mut rt, 24);
    assert_ne!(dots(&halfway), dots(&hit));
    assert_ne!(dots(&halfway), dots(&paused));
    assert!(
        dots(&paused)
            .iter()
            .all(|&(x, _)| (1..=5).contains(&x.abs()))
    );
    assert!((15.0..strip(&idle, 0.2)).contains(&strip(&paused, 0.2)));
    let still = capture(&mut rt, 30);
    assert_eq!(dots(&paused), dots(&still));
    assert_eq!(strip(&paused, 0.2), strip(&still, 0.2));
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Pause(false))], tx));
    let resumed = capture(&mut rt, 30);
    assert_ne!(dots(&resumed), dots(&paused));

    // A very fast load may begin and end before Rune renders a single frame.
    rt.update(|s, tx| {
        s.events(
            vec![
                Event::Player(Update::Buffering(true)),
                Event::Player(Update::Buffering(false)),
            ],
            tx,
        )
    });
    let instant = capture(&mut rt, 9);
    assert!(rt.state.m.playing && !rt.state.m.buffering);
    assert!(rt.presented("seek-wait").is_none());
    for x in [0.2, 0.8] {
        assert!((strip(&instant, x) - strip(&resumed, x)).abs() < 5.);
    }

    // Measure the bright spokes away from the centre, where both
    // groups can overlap as one fades and the next begins.
    let burst = |frame: &[u8]| {
        let mut mask = 0u16;
        let mut outer = 0_f32;
        for (x, y) in dots(frame) {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let radius = x.hypot(y);
            if radius > 5. {
                outer = outer.max(radius);
                let angle = y.atan2(x) / std::f32::consts::TAU;
                let slot = (angle * 12.).round() as i32;
                mask |= 1 << slot.rem_euclid(12);
            }
        }
        (mask, outer)
    };
    // Sample every 100 ms in silence. Each set of six dots travels out
    // by about 3 px in 300 ms, then the opposite set takes over.
    let samples: Vec<_> = (0..20).map(|_| burst(&capture(&mut rt, 6))).collect();
    for (first, next) in [(0x555, 0xaaa), (0xaaa, 0x555)] {
        assert!(
            samples.windows(7).any(|s| {
                s[0].0 == first && s[3].0 == first && s[3].1 > s[0].1 + 1.5 && s[6].0 == next
            }),
            "{samples:?}"
        );
    }

    rt.set_system_reduced_motion(true);
    let reduced = capture(&mut rt, 2);
    assert_eq!(burst(&reduced).0, 0xfff);
    assert_eq!(dots(&reduced), dots(&capture(&mut rt, 30)));
}

#[test]
fn returning_to_home_during_playback_keeps_both_single_album_shelves() {
    let mut rt = scene_size((960., 660.));
    rt.update(|s, tx| {
        s.m.prefs.theme = Theme::Light;
        s.m.view = View::Album {
            id: "album".into(),
            name: "Fixture".into(),
        };
        let album = Item {
            id: "album".into(),
            title: "Fixture".into(),
            artist: "Local Artist".into(),
            cover: "cover".into(),
            ..Default::default()
        };
        s.m.detail = Some(album.clone());
        s.m.home = [vec![album.clone()], vec![album]];
        s.m.now = s.m.item(3).cloned();
        s.events(vec![Event::Player(Update::Pause(false))], tx);
    });
    rt.set_shader_status(&playing::SHADER, rune::ShaderStatus::Ready);
    draw(&mut rt);
    assert!(rt.presented("play-status-3").is_some());
    rt.click("Home");
    rt.frame(0.016);
    rt.pointer_move(1., 1.);
    draw(&mut rt);
    for i in 1..=4 {
        rt.update_if(|s, tx| {
            s.worker_update(vec![Event::Position(i as f64, [0.; BAND_COUNT])], tx)
        });
        draw(&mut rt);
        for key in ["home-0-0", "home-1-0"] {
            assert!(rt.presented(key).is_some());
        }
    }
}

#[test]
fn home_reclamps_both_shelves_when_history_shrinks() {
    let mut rt = scene_size((960., 660.));
    let update = |n: usize| {
        Event::Stats(
            Default::default(),
            std::array::from_fn(|_| {
                (0..n)
                    .map(|j| Item {
                        id: j.to_string(),
                        title: format!("Album {j}"),
                        cover: format!("cover-{j}"),
                        ..Default::default()
                    })
                    .collect()
            }),
        )
    };
    rt.update(|s, tx| s.events(vec![update(20)], tx));
    rt.click("Home");
    draw(&mut rt);
    for i in 0..2 {
        assert!(rt.presented(&format!("home-{i}-19")).is_none());
    }
    rt.update(|_, tx| {
        for i in 0..2 {
            tx.scroll_to_instant(format!("home-shelf-{i}"), 10000., 0.);
        }
    });
    draw(&mut rt);
    for i in 0..2 {
        assert!(rt.state.home_offsets[i] > 0.);
        assert!(rt.presented(&format!("home-{i}-19")).is_some());
    }
    rt.update(|s, tx| s.events(vec![update(1)], tx));
    draw(&mut rt);
    for i in 0..2 {
        assert_eq!(rt.state.home_offsets[i], 0.);
        assert!(rt.presented(&format!("home-{i}-0")).is_some());
    }
}

#[test]
fn home_shelves_scroll_independently_and_open_the_visible_album() {
    for list in 0..2 {
        let mut rt = scene();
        rt.update(|s, _| {
            s.m.home = std::array::from_fn(|i| {
                (0..20)
                    .map(|j| Item {
                        id: format!("{i}-{j}"),
                        title: format!("Album {i}-{j}"),
                        ..Default::default()
                    })
                    .collect()
            });
        });
        rt.click("Home");
        draw(&mut rt);
        let shelf = format!("home-shelf-{list}");
        let other = format!("home-shelf-{}", 1 - list);
        let [left, _, w, _] = rt.presented(&shelf).unwrap().0;
        assert_eq!(left, NAV);
        assert!((left + w - WIDTH).abs() < 1.);
        let (x, y) = rt.find(&shelf).unwrap();
        rt.pointer_move(x, y);
        // Exercise the same discrete-wheel conversion as the native host.
        rt.wheel_event(rune::WheelEvent::new(0., -150.).at(x, y));
        draw(&mut rt);
        let wheel = rt.scroll_offset_f64(&shelf).unwrap().0;
        assert!(wheel > 0., "{shelf} wheel");
        rt.wheel_xy(x, y, -100., 0.);
        draw(&mut rt);
        let swipe = rt.scroll_offset_f64(&shelf).unwrap().0;
        assert!(swipe > wheel, "{shelf} swipe");
        rt.pointer_down(x, y);
        rt.pointer_move(x - 20., y);
        rt.pointer_move(x - 140., y);
        rt.pointer_up(x - 140., y);
        draw(&mut rt);
        assert!(
            rt.scroll_offset_f64(&shelf).unwrap().0 > swipe,
            "{shelf} drag"
        );
        assert_eq!(rt.scroll_offset_f64(&other).unwrap().0, 0.);
        rt.update(|_, tx| tx.scroll_to_instant(shelf.clone(), 10000., 0.));
        draw(&mut rt);
        let end = rt.scroll_offset_f64(&shelf).unwrap().0;
        rt.click(&format!("home-{list}-19"));
        draw(&mut rt);
        assert!(matches!(&rt.state.m.view, View::Album { id, .. } if id == &format!("{list}-19")));
        rt.update(|s, tx| s.act(A::Back, tx));
        draw(&mut rt);
        assert!((rt.scroll_offset_f64(&shelf).unwrap().0 - end).abs() < 0.5);
        rt.click("server");
        draw(&mut rt);
        rt.click("close-settings");
        draw(&mut rt);
        assert!((rt.scroll_offset_f64(&shelf).unwrap().0 - end).abs() < 0.5);
    }
}

#[test]
fn both_shelves_fit_above_the_player_even_with_the_queue_and_zoom() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| {
        s.m.prefs.queue_open = true;
        s.m.prefs.zoom_steps = 5;
        s.m.home = std::array::from_fn(|_| {
            (0..20)
                .map(|i| Item {
                    id: i.to_string(),
                    title: format!("Album {i}"),
                    ..Default::default()
                })
                .collect()
        });
        s.act(A::Open(View::Home), tx);
    });
    draw(&mut rt);
    let player = rt.presented("player").unwrap().0[1];
    for key in ["home-shelf-0", "home-shelf-1"] {
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        assert!(y + h <= player);
    }
    rt.click("Albums");
    draw(&mut rt);
    assert!(rt.state.layout.get().cols >= 2);
}

#[test]
fn search_stays_centered_with_library_actions_and_queue() {
    for (width, height, zoom) in [
        (900., 600., 0),
        (1180., 760., 0),
        (1280., 820., 0),
        (900., 600., 5),
        (900., 1240., 5),
    ] {
        let mut rt = scene_size((width, height));
        rt.update(|s, _| s.m.prefs.zoom_steps = zoom);
        for open in [true, false] {
            for section in ["Albums", "Artists", "Songs", "Home"] {
                rt.update(|s, tx| {
                    if s.m.prefs.queue_open != open {
                        s.act(A::ShowQueue, tx)
                    }
                });
                rt.click(section);
                draw(&mut rt);
                let [x, _, w, _] = rt.presented("search-field").unwrap().0;
                let [left, _, main, _] = rt.presented("library").unwrap().0;
                let right = if open {
                    rt.presented("queue").unwrap().0[0]
                } else {
                    width
                };
                assert!((left + main - right).abs() <= 1.);
                assert!(
                    (x + w / 2. - (left + right) / 2.).abs() <= 1.,
                    "{width} {section} {open} {x} {w}"
                );
                if section != "Home" {
                    let [fx, _, fw, _] = rt.presented("library-filter").unwrap().0;
                    assert!(fx >= left && fx + fw + 4. <= x);
                    for name in ["all-filter", "favorites-filter"] {
                        let [bx, _, bw, _] = rt.presented(name).unwrap().0;
                        assert!(bx >= fx && bx + bw <= fx + fw + 1.);
                    }
                    for action in ["album-order-controls", "shuffle"] {
                        if let Some(([ax, _, aw, _], _)) = rt.presented(action) {
                            assert!(ax >= x + w + 4.);
                            assert!(ax + aw <= right);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn search_results_and_field_share_the_library_center_even_when_widths_differ() {
    for (width, height) in [(900., 600.), (1280., 820.)] {
        for queue in [true, false] {
            let mut rt = scene_size((width, height));
            rt.update(|s, _| s.m.prefs.queue_open = queue);
            draw(&mut rt);
            rt.click("search");
            key(&mut rt, Key::Text("missing".into()), false, false);
            rt.update(|s, tx| s.events(vec![Event::Results("missing".into(), vec![])], tx));
            draw(&mut rt);
            let [left, _, main, _] = rt.presented("library").unwrap().0;
            for id in ["search-field", "results"] {
                let [x, _, w, _] = rt.presented(id).unwrap().0;
                assert!(x > left && x + w < left + main);
                assert!(((x + w / 2.) - (left + main / 2.)).abs() <= 1.);
            }
        }
    }
}

#[test]
fn shuffle_stays_by_the_artist_name_in_both_lists() {
    for (width, queue, name) in [
        (1280., false, "Artist"),
        (900., true, "An artist with an exceptionally long name"),
    ] {
        let mut rt = scene_size((width, 760.));
        rt.update(|s, tx| {
            s.m.prefs.queue_open = queue;
            s.m.artists = vec![Item {
                id: "artist".into(),
                title: name.into(),
                ..Default::default()
            }];
            s.m.favorite_artists = s.m.artists.clone();
            s.act(A::Open(View::Artists { favorites: false }), tx);
        });
        draw(&mut rt);
        for favorites in [false, true] {
            if favorites {
                rt.click("favorites-filter");
                draw(&mut rt);
            }
            let [x, y, w, h] = rt.presented("artist-name").unwrap().0;
            let [sx, sy, sw, sh] = rt.presented("shuffle").unwrap().0;
            let [left, _, main, _] = rt.presented("library").unwrap().0;
            assert!(
                (35. ..=52.).contains(&(sx - x - w)),
                "artist ends at {}, shuffle at {sx}",
                x + w
            );
            assert!((y + h / 2. - sy - sh / 2.).abs() <= 1.);
            assert!(sx + sw < left + main);
        }
    }
}

#[test]
fn favorite_links_open_the_same_filter_and_can_be_hidden_independently() {
    let mut rt = scene();
    assert!(rt.presented("favorite-Songs").is_some());
    assert!(rt.presented("favorite-Artists").is_none());
    assert!(rt.presented("favorite-Albums").is_none());
    rt.click("favorite-Songs");
    draw(&mut rt);
    assert_eq!(rt.state.m.view.library_filter(), Some((Media::Song, true)));
    rt.click("server");
    draw(&mut rt);
    for (_, section, _) in Preferences::FAVORITE_LINKS {
        rt.click(&format!("shortcut-{section}"));
        draw(&mut rt);
    }
    rt.click("close-settings");
    draw(&mut rt);
    assert!(rt.presented("favorite-Songs").is_none());
    for (kind, section, _) in Preferences::FAVORITE_LINKS {
        rt.click(section);
        draw(&mut rt);
        assert_eq!(rt.state.m.view.library_filter(), Some((kind, false)));
        rt.click("favorites-filter");
        draw(&mut rt);
        assert_eq!(rt.state.m.view.library_filter(), Some((kind, true)));
        let filtered = rt.state.m.view.clone();
        rt.click("favorites-filter");
        draw(&mut rt);
        assert_eq!(rt.state.m.view, filtered);
        rt.click("all-filter");
        draw(&mut rt);
        assert_eq!(rt.state.m.view.library_filter(), Some((kind, false)));
        if kind != Media::Song {
            rt.click(&format!("favorite-{section}"));
            draw(&mut rt);
            assert_eq!(rt.state.m.view, filtered);
        }
    }
}

#[test]
fn keyboard_selects_the_filter_without_moving_the_track_cursor() {
    let mut rt = scene();
    rt.update(|_, tx| tx.focus("all-filter", true));
    draw(&mut rt);
    for (input, favorites) in [
        (Key::Right, true),
        (Key::Enter, true),
        (Key::Left, false),
        (Key::End, true),
        (Key::Home, false),
    ] {
        key(&mut rt, input, false, false);
        assert_eq!(
            rt.state.m.view.library_filter(),
            Some((Media::Song, favorites))
        );
        assert_eq!(
            rt.presented_focus_key(),
            Some(if favorites {
                "favorites-filter"
            } else {
                "all-filter"
            })
        );
        assert!(rt.state.m.selected.cursor.is_none());
    }
    key(&mut rt, Key::Tab, false, false);
    assert_eq!(rt.presented_focus_key(), Some("search"));
}

#[test]
fn filter_thumb_follows_selection_and_respects_reduced_motion() {
    let mut rt = scene();
    let rect = |rt: &Runtime<Music>, key: &str| rt.presented(key).unwrap().0;
    let all = rect(&rt, "all-filter");
    let favorites = rect(&rt, "favorites-filter");
    let field = rect(&rt, "search-field");
    assert_eq!(rect(&rt, "filter-thumb"), all);
    rt.click("favorites-filter");
    draw(&mut rt);
    let mid = rect(&rt, "filter-thumb");
    assert!(
        all[0] < mid[0] && mid[0] < favorites[0],
        "{all:?} {mid:?} {favorites:?}"
    );
    for _ in 0..15 {
        rt.frame(0.016);
    }
    assert_eq!(rect(&rt, "filter-thumb"), favorites);
    assert_eq!(rect(&rt, "search-field"), field);
    rt.set_system_reduced_motion(true);
    rt.click("all-filter");
    draw(&mut rt);
    assert_eq!(rect(&rt, "filter-thumb"), all);
}

#[test]
fn play_counts_are_the_rightmost_column_with_aligned_headers() {
    let mut rt = scene();
    for view in [
        View::songs(),
        View::Album {
            id: "album".into(),
            name: "Album".into(),
        },
        View::Playlist {
            id: "list".into(),
            name: "List".into(),
        },
    ] {
        rt.update(|s, _| {
            s.m.view = view;
            s.refresh_library();
        });
        draw(&mut rt);
        let edge = |key| {
            let [x, _, w, _] = rt.presented(key).unwrap().0;
            x + w
        };
        assert!(edge("track-star-0") < edge("track-time"));
        assert!(edge("track-time") < edge("play-count"));
        assert_eq!(edge("track-time"), edge("time-column"));
        assert_eq!(edge("play-count"), edge("plays-column"));
        let [x, _, w, _] = rt.presented("row-0").unwrap().0;
        let [nx, _, nw, _] = rt.presented("row-number-0").unwrap().0;
        // A tabular digit is 8pt wide at the row's 12pt font size.
        assert_eq!(nx + nw / 2. - 4. - x, x + w - edge("play-count"));
    }
}

#[test]
fn album_hearts_follow_card_hover_and_keyboard_focus() {
    let mut rt = scene();
    rt.click("Albums");
    draw(&mut rt);
    rt.update(|s, tx| {
        let rows = (0..2)
            .map(|id| Item {
                id: id.to_string(),
                title: format!("Album {id}"),
                ..Default::default()
            })
            .collect();
        let page = Page {
            rows,
            total: 2,
            ..Default::default()
        };
        s.m.stars
            .entry(Media::Album)
            .or_default()
            .insert("1".into());
        s.events(vec![Event::Page(s.m.generation, 0, Box::new(page))], tx);
    });
    draw(&mut rt);
    let alpha = |rt: &Runtime<Music>| {
        ["tile-star-0", "tile-star-1"].map(|key| rt.presented(key).unwrap().1)
    };
    assert_eq!(alpha(&rt), [0., 0.]);
    let (x, y) = rt.find("tile-1").unwrap();
    rt.pointer_move(x, y);
    for _ in 0..15 {
        rt.frame(0.016);
    }
    assert_eq!(alpha(&rt), [0., 1.]);
    rt.pointer_move(0., 0.);
    rt.update(|_, tx| tx.focus("tile-star-0", true));
    for _ in 0..15 {
        rt.frame(0.016);
    }
    assert_eq!(alpha(&rt), [1., 0.]);
}

#[test]
fn history_accepts_extra_mouse_buttons_browser_keys_and_alt_arrows() {
    use rune::PointerButton;
    let mut rt = scene();
    rt.click("Albums");
    draw(&mut rt);
    let albums = rt.state.m.view.clone();
    assert!(matches!(albums, View::Albums { .. }));
    for (button, view) in [
        (PointerButton::Back, View::songs()),
        (PointerButton::Forward, albums.clone()),
    ] {
        let (x, y) = rt.find("Songs").unwrap();
        rt.button_down(x, y, button);
        rt.button_up(x, y, button);
        draw(&mut rt);
        assert_eq!(rt.state.m.view, view);
    }
    key(&mut rt, Key::BrowserBack, false, false);
    assert_eq!(rt.state.m.view, View::songs());
    key(&mut rt, Key::BrowserForward, false, false);
    assert_eq!(rt.state.m.view, albums);
    for (key, view) in [(Key::Left, View::songs()), (Key::Right, albums.clone())] {
        rt.key(KeyEvent {
            key,
            mods: Mods {
                alt: true,
                ..Default::default()
            },
        });
        draw(&mut rt);
        assert_eq!(rt.state.m.view, view);
    }
    key(&mut rt, Key::Command(','), false, true);
    key(&mut rt, Key::BrowserBack, false, false);
    assert_eq!(rt.state.m.view, albums);
    assert!(rt.state.m.settings.is_some());
}

#[test]
fn song_sort_and_filter_follow_history_and_the_shortcut() {
    let mut rt = scene();
    rt.click("artist");
    draw(&mut rt);
    let order = SongOrder {
        field: SongField::Artist,
        descending: false,
    };
    let filtered = View::Songs(SongList::Favorites(order));
    let full = View::Songs(SongList::All(order));
    assert_eq!(rt.state.m.view, full);
    rt.click("favorites-filter");
    draw(&mut rt);
    assert_eq!(rt.state.m.view, filtered);
    rt.update(|s, tx| s.act(A::Back, tx));
    draw(&mut rt);
    assert_eq!(rt.state.m.view, full);
    rt.update(|s, tx| s.act(A::Forward, tx));
    draw(&mut rt);
    assert_eq!(rt.state.m.view, filtered);
    rt.click("Albums");
    draw(&mut rt);
    rt.click("favorite-Songs");
    draw(&mut rt);
    assert_eq!(rt.state.m.view, filtered);
}

#[test]
fn unfiltering_keeps_a_selected_artist_visible_in_a_long_list() {
    let mut rt = scene();
    rt.update(|s, tx| {
        s.m.artists = (0..100)
            .map(|i| Item {
                id: i.to_string(),
                title: format!("Artist {i}"),
                ..Default::default()
            })
            .collect();
        s.m.favorite_artists = vec![s.m.artists[92].clone()];
        s.act(A::Open(View::Artists { favorites: true }), tx);
    });
    draw(&mut rt);
    rt.click("all-filter");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view, View::Discography {id, favorites:false,..} if id=="92"));
    let [_, y, _, h] = rt.presented("artist-92").unwrap().0;
    assert!(y >= TOP && y + h <= HEIGHT - PLAYER);
    rt.click("server");
    draw(&mut rt);
    rt.click("close-settings");
    draw(&mut rt);
    let [_, y, _, h] = rt.presented("artist-92").unwrap().0;
    assert!(y >= TOP && y + h <= HEIGHT - PLAYER);
}

#[test]
fn artist_filter_keeps_the_discography_and_reacts_to_removal() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, _| {
        s.m.artists = (0..5)
            .map(|i| Item {
                id: i.to_string(),
                title: format!("Artist {i}"),
                ..Default::default()
            })
            .collect();
        s.m.favorite_artists = vec![s.m.artists[1].clone(), s.m.artists[4].clone()];
    });
    rt.click("Artists");
    draw(&mut rt);
    rt.click("artist-4");
    draw(&mut rt);
    rt.click("favorites-filter");
    draw(&mut rt);
    assert!(rt.presented("artist-list").is_some());
    assert!(rt.presented("discography").is_some());
    assert!(rt.presented("artist-2").is_none());
    assert!(matches!(&rt.state.m.view,View::Discography {id,favorites:true,..} if id=="4"));
    rt.click("artist-0");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view,View::Discography {id,favorites:true,..} if id=="1"));
    rt.update(|s, tx| {
        s.events(
            vec![Event::FavoriteArtists(
                AccountEpoch::default(),
                vec![s.m.artists[4].clone()],
            )],
            tx,
        )
    });
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view,View::Discography {id,favorites:true,..} if id=="4"));
    rt.update(|s, tx| {
        s.events(
            vec![Event::FavoriteArtists(AccountEpoch::default(), vec![])],
            tx,
        )
    });
    draw(&mut rt);
    assert_eq!(rt.state.m.view, View::Artists { favorites: true });
    rt.click("all-filter");
    draw(&mut rt);
    assert!(rt.presented("artist-4").is_some());
}

#[test]
fn large_album_grid_keeps_loaded_covers_between_worker_batches() {
    const TOTAL: usize = 400;
    let mut rt = scene_size((2560., 1440.));
    rt.set_system_reduced_motion(true);
    rt.update(|s, _| {
        s.m = Model::scene_fixture(vec![]);
        s.m.view = View::Albums { favorites: false };
        for start in (0..TOTAL).step_by(100) {
            let page = Page {
                total: TOTAL,
                rows: (start..start + 100)
                    .map(|i| Item {
                        id: i.to_string(),
                        cover: format!("cover-{i}"),
                        title: format!("Album {i}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            s.m.update(Event::Page(s.m.generation, start, Box::new(page)), make);
        }
        s.refresh_library();
    });
    draw(&mut rt);
    let l = rt.state.layout.get();
    let side = rt.state.m.art.side(l.tile - 2. * CONTENT_INSET);
    let row = l.tile + TILE_CAPTION;
    let pending = |m: &Model<Pixels>| {
        (0..TOTAL)
            .map(|i| m.item(i).unwrap())
            .filter(|it| m.art.pending(it))
            .map(|it| m.art.key(it, side).unwrap())
            .collect::<Vec<_>>()
    };
    for offset in [307., 4. * row - 1., 4. * row + 1., 9. * row, 0.] {
        rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., offset));
        draw(&mut rt);
        // A refresh after scrolling lets Rune center its buffer and request any
        // new rows before we simulate a burst of replies with a fixed viewport.
        rt.update(|s, _| s.refresh_library());
        draw(&mut rt);
        let requests = pending(&rt.state.m);
        if offset == 307. {
            assert!(requests.len() >= 72);
        }
        for batch in requests.chunks(16) {
            rt.update(|s, tx| {
                // Several worker callbacks can precede a single draw.
                for key in batch {
                    let image = RgbaImage::new(side, side);
                    s.events(
                        vec![Event::CachedImage(
                            key.clone(),
                            image,
                            std::time::Duration::from_secs(60),
                        )],
                        tx,
                    );
                }
            });
            draw(&mut rt);
        }
        for _ in 0..2 {
            rt.update(|s, _| s.refresh_library());
            draw(&mut rt);
            assert!(
                pending(&rt.state.m).is_empty(),
                "reloaded at rest at {offset}"
            );
        }
    }
}

#[test]
fn hearts_do_not_trigger_the_underlying_row_or_tile() {
    let mut rt = scene();
    rt.click("track-star-0");
    draw(&mut rt);
    assert!(rt.state.m.starred(Media::Song, "0"));
    assert!(rt.state.m.selected.is_empty());
    rt.update(|s, _| {
        s.m.view = View::Albums { favorites: false };
        s.refresh_library()
    });
    draw(&mut rt);
    rt.click("tile-star-0");
    draw(&mut rt);
    assert!(rt.state.m.starred(Media::Album, "0"));
    assert_eq!(rt.state.m.view, View::Albums { favorites: false });
}

#[test]
fn paused_seek_bar_follows_the_file_without_playback_ticks() -> anyhow::Result<()> {
    use muswag_library::{Client, Credentials, audio::AudioCache};
    use std::{io::Write, time::Duration};
    let dir = tempfile::tempdir()?;
    let cache = AudioCache::open(dir.path())?;
    cache.resize(131072)?;
    let server = tiny_http::Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?;
    let url = format!("http://{}", server.server_addr());
    let client = Client::new(Credentials::new(&url, "fixture", "fixture")?)?;
    let source = cache.source(&client, "track", true)?;
    let mut origin = server
        .recv_timeout(Duration::from_secs(5))?
        .unwrap()
        .into_writer();
    write!(
        origin,
        "HTTP/1.1 200 OK\r\nContent-Length: 131072\r\nConnection: close\r\n\r\n"
    )?;
    let mut rt = scene();
    rt.update(|s, tx| {
        s.m.now = s.m.item(0).cloned();
        s.m.duration = 200.;
        s.m.playing = false;
        s.m.download = Some(source.progress());
        s.seek_bar.update(&s.m, true, tx);
    });
    draw(&mut rt);
    assert!(rt.presented("downloaded-0").is_none());
    let frames = rt.state.m.art.rendered_frames();
    for (bytes, fraction) in [(32768, 0.25), (98304, 1.)] {
        origin.write_all(&vec![0; bytes])?;
        origin.flush()?;
        let start = std::time::Instant::now();
        while source.progress().fraction() != Some(fraction) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..10 {
            rt.frame(0.016);
        }
        let width = rt.presented("seek").unwrap().0[2];
        let downloaded = rt.presented("downloaded-0").unwrap().0[2];
        assert!((downloaded - fraction * width).abs() < 1.);
        assert!(rt.presented("seek-wait").is_none());
        assert_eq!(rt.state.m.art.rendered_frames(), frames);
    }
    Ok(())
}

#[test]
fn seek_bar_preserves_gaps_and_sweeps_only_during_real_waits() {
    let mut rt = scene();
    rt.update(|s, tx| {
        let mut current = s.m.item(0).unwrap().clone();
        current.artist_id = "current".into();
        s.m.now = Some(current);
        s.m.duration = 120.;
        s.m.pos = 45.;
        s.events(
            vec![
                Event::Player(Update::Pause(false)),
                Event::Player(Update::Buffered(vec![(90., 130.), (15., 60.), (-1., 20.)])),
                Event::Player(Update::Buffering(true)),
            ],
            tx,
        )
    });
    draw(&mut rt);
    let [x, _, w, _] = rt.presented("seek").unwrap().0;
    for (i, start, end) in [(0, 0., 0.5), (1, 0.75, 1.)] {
        let [left, _, width, _] = rt.presented(&format!("downloaded-{i}")).unwrap().0;
        assert!((left - x - w * start).abs() < 1. && (width - w * (end - start)).abs() < 1.);
    }
    assert!(rt.presented("seek-wait").is_none());
    rt.frame(0.1);
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Buffering(false))], tx));
    for _ in 0..20 {
        rt.frame(0.016);
    }
    assert!(rt.presented("seek-wait").is_none());
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Buffering(true))], tx));
    for _ in 0..20 {
        rt.frame(0.016);
    }
    assert!(rt.presented("artist-0-current").is_some());
    assert!(rt.animating());
    let frames = rt.state.m.art.rendered_frames();
    let thumb = rt.presented("seek-thumb").unwrap().0;
    let [left, top, width, height] = rt.presented("seek-wait").unwrap().0;
    assert!((left - x).abs() < 1. && (width - w).abs() < 1. && height == 4.);
    let mut previous = rt.presented("seek-sweep").unwrap().0[0];
    let mut wraps = 0;
    for _ in 0..94 {
        rt.frame(1. / 60.);
        let [pos, y, span, h] = rt.presented("seek-sweep").unwrap().0;
        assert_eq!(rt.presented("seek-thumb").unwrap().0, thumb);
        assert_eq!((y, h), (top, height));
        if pos < previous {
            // The highlight only wraps once it has reached the far edge.
            assert!(previous > x + 0.97 * w && pos + span < x + 0.03 * w);
            wraps += 1;
        }
        previous = pos;
    }
    assert_eq!(wraps, 1);
    assert_eq!(rt.state.m.art.rendered_frames(), frames);

    // Keep the drag target clear until the user lets go.
    let y = top + height / 2.;
    rt.pointer_down(x + w * 0.4, y);
    rt.pointer_move(x + w * 0.7, y);
    draw(&mut rt);
    assert!(rt.presented("seek-wait").is_none());
    let [pos, _, size, _] = rt.presented("seek-thumb").unwrap().0;
    assert!((pos + size / 2. - (x + w * 0.7)).abs() < 1.);
    rt.pointer_up(x + w * 0.7, y);
    draw(&mut rt);
    assert!(rt.presented("seek-wait").is_some());

    rt.set_system_reduced_motion(true);
    draw(&mut rt);
    let still = rt.presented("seek-sweep").unwrap().0;
    rt.frame(0.3);
    assert_eq!(rt.presented("seek-sweep").unwrap().0, still);
    assert!(!rt.animating());
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Buffering(false))], tx));
    draw(&mut rt);
    assert!(rt.presented("seek-wait").is_none());
}

#[test]
#[ignore = "requires a GPU"]
fn seek_highlight_crosses_played_and_buffered_audio_without_leaving_the_rail() {
    use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let gpu = Gpu::headless();
    let dev = &gpu.device;
    let mut ren = Renderer::new(dev, OFFSCREEN_FORMAT);
    let target = Offscreen::new(dev, WIDTH as u32, HEIGHT as u32);
    let mut rt = scene();
    rt.update(|s, tx| {
        s.m.now = s.m.item(0).cloned();
        s.m.duration = 120.;
        s.m.pos = 45.;
        s.events(
            vec![
                Event::Player(Update::Pause(false)),
                Event::Player(Update::Buffered(vec![(0., 72.), (90., 120.)])),
                Event::Player(Update::Buffering(true)),
            ],
            tx,
        )
    });
    for _ in 0..20 {
        rt.frame(1. / 60.);
    }
    let [x, y, w, h] = rt.presented("seek-wait").unwrap().0;
    let mut capture = |rt: &mut Runtime<Music>, at: f32| {
        for _ in 0..95 {
            rt.frame(1. / 60.);
            let [left, _, width, _] = rt.presented("seek-sweep").unwrap().0;
            if (left + 0.64 * width - (x + at * w)).abs() < 0.01 * w {
                ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, rt);
                return target.read(dev);
            }
        }
        panic!("highlight never reached {at}");
    };
    for theme in [Theme::Dark, Theme::Light] {
        rt.update(|s, _| s.m.prefs.theme = theme);
        let start = capture(&mut rt, 0.2);
        let middle = capture(&mut rt, 0.5);
        let end = capture(&mut rt, 0.84);
        let pixel = |frame: &[u8], x: f32, y: f32| {
            frame[4 * ((y as usize) * (WIDTH as usize) + x as usize)]
        };
        let sample = |frame: &[u8], t: f32| pixel(frame, x + w * t, y + h / 2.);
        assert!(sample(&start, 0.2).abs_diff(sample(&middle, 0.2)) > 15);
        assert!(sample(&start, 0.5).abs_diff(sample(&middle, 0.5)) > 35);
        assert!(sample(&start, 0.84).abs_diff(sample(&end, 0.84)) > 35);
        assert!(sample(&start, 0.5).abs_diff(sample(&start, 0.68)) > 24);
        assert!(sample(&start, 0.5).abs_diff(sample(&start, 0.84)) < 3);
        // No animated marker above/below the four-pixel line or over the times.
        for i in x as usize - 24..(x + w) as usize + 24 {
            for j in y as usize - 6..(y + h) as usize + 6 {
                let (i, j) = (i as f32, j as f32);
                if !(x..x + w).contains(&i) || !(y..y + h).contains(&j) {
                    assert_eq!(
                        pixel(&start, i, j),
                        pixel(&middle, i, j),
                        "{theme:?} middle {i},{j}, rail {x},{y} {w}x{h}"
                    );
                    assert_eq!(
                        pixel(&start, i, j),
                        pixel(&end, i, j),
                        "{theme:?} end {i},{j}, rail {x},{y} {w}x{h}"
                    );
                }
            }
        }
    }
}
