//! Exercise the real Rune tree without opening a profile or connecting to a server.
use super::*;
use muswag_library::player::Update;
use rune::{Env, Mods, Runtime};

fn scene() -> Runtime<Music> {
    scene_size((WIDTH, HEIGHT))
}
fn scene_size(size: (f32, f32)) -> Runtime<Music> {
    let app = App::new(AppSpec {
        poll: Some(Music::poll_visualizers),
        ..AppSpec::new("Test", (WIDTH, HEIGHT), || unreachable!(), Music::view)
    });
    let app = commands::menus(app);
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
    let initial = rt.state.m.rendered_frames();
    for i in 1..=4 {
        rt.update(|s, tx| s.events(vec![Event::Player(Update::Position(i as f64))], tx));
        draw(&mut rt);
    }
    assert_eq!(rt.state.m.pos, 4.);
    assert_eq!(rt.state.m.rendered_frames(), initial);
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.rows.len(), 2);
    assert!(rt.state.m.rendered_frames() > initial);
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
fn context_menu_carries_selection_into_create() {
    let mut rt = scene();
    key(&mut rt, Key::Down, false, false);
    key(&mut rt, Key::Down, true, false);
    secondary(&mut rt, "row-0");
    rt.click("new-from-selection");
    draw(&mut rt);
    assert_eq!(rt.state.m.dialog, Some(Dialog::Create));
    assert_eq!(rt.state.m.selected.rows.len(), 2);
}
#[test]
fn back_restores_exact_position_after_empty_loading_frame() {
    let mut rt = scene();
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 875.));
    draw(&mut rt);
    assert_eq!(rt.state.offset.get().offset[1], 875.);
    rt.click("Albums");
    draw(&mut rt);
    assert_eq!(rt.state.m.view, View::Albums);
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
        s.m.manual_keys = vec![5, 7, 9].into();
        s.m.manual =
            s.m.manual_keys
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
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.queue_keys(5), [5, 7]);
    key(&mut rt, Key::Command('a'), false, true);
    assert_eq!(rt.state.queue_keys(5), [5, 7, 9]);
    rt.click("row-0");
    draw(&mut rt);
    assert_eq!(rt.state.queue_keys(5), [5]);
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
    assert_eq!(rt.state.m.selected.rows, [0, 2].into());
    key(&mut rt, Key::Function(10), true, false);
    assert!(matches!(rt.state.m.dialog, Some(Dialog::TrackMenu(..))));
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.state.m.dialog.is_none());
}

#[test]
fn album_options_fit_beside_search_with_queue_open() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| {
        if !s.m.prefs.queue_open {
            s.act(A::ShowQueue, tx);
        }
        s.act(A::Open(View::Albums), tx);
    });
    draw(&mut rt);
    let ([x, _, w, _], _) = rt.presented("order").unwrap();
    assert!(x + w < rt.presented("search").unwrap().0[0]);
    rt.click("order");
    draw(&mut rt);
    rt.click("size-2");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.tile_size, 2);
}

#[test]
fn dragging_to_queue_edge_scrolls_until_release() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.manual_keys = (1..=60).collect();
        s.m.manual =
            s.m.manual_keys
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
    let (x, y) = rt.find("row-0").unwrap();
    let (qx, _) = rt.find("queue-scroll").unwrap();
    rt.pointer_move(qx, 180.);
    draw(&mut rt);
    let [left, top, width, _] = rt.presented("queue-scroll").unwrap().0;
    assert_eq!((top, left + width), (0., WIDTH));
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
    rt.update(|_, tx| tx.scroll_to_instant("queue-scroll", 0., TOP + ROW - 10.));
    draw(&mut rt);
    assert_eq!(rt.presented("q-1").unwrap().0[1], 10.);
    assert_eq!(
        rt.presented("queue-fade").unwrap().0,
        [left, 0., width, TOP]
    );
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
        View::Albums,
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
    assert!(!rt.state.m.nav_items()[1].2);
    rt.click("Artists");
    draw(&mut rt);
    assert!(rt.presented("artist-list").is_some());
    assert!(rt.state.m.nav_items()[1].2);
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
    assert!(rt.presented("appears-on").is_some());
    assert!(rt.presented("artist-list").is_none());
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
fn account_popover_and_dialogs_fit_the_minimum_window() {
    let mut rt = scene_size((900., 600.));
    for (control, dialog) in [
        ("interval", Dialog::Sync),
        ("playback-settings", Dialog::Playback),
        ("updates", Dialog::About),
        ("logout", Dialog::Logout),
    ] {
        rt.click("server");
        draw(&mut rt);
        assert!(rt.presented("signin").is_none());
        assert_eq!(rt.presented("server").unwrap().0[3], 40.);
        let ([x, y, w, h], _) = rt.presented("panel-Settings").unwrap();
        assert!(x + w <= NAV && y > 0. && y + h <= rt.presented("server").unwrap().0[1]);
        rt.click(control);
        draw(&mut rt);
        assert_eq!(rt.state.m.dialog, Some(dialog));
        let ([x, y, w, h], _) = rt.presented(&format!("panel-{dialog:?}")).unwrap();
        assert_eq!(w, 448.);
        assert!((x + w / 2. - 450.).abs() < 1. && y > 0. && y + h < 600.);
        rt.pointer_down(20., 100.);
        rt.pointer_up(20., 100.);
        draw(&mut rt);
        assert!(rt.state.m.dialog.is_none());
        assert_eq!(rt.state.m.view, View::songs());
    }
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
        s.m.view = View::Albums;
        s.refresh_library();
    });
    draw(&mut rt);
    rt.click("search");
    for _ in 0..3 {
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
        assert_eq!(rt.presented("results").unwrap().0, before);
        rt.update(|s, tx| s.events(vec![Event::Results("a".into(), vec![])], tx));
        draw(&mut rt);
        assert!(rt.presented("hit-0").is_some());
        key(&mut rt, Key::Enter, false, false);
        rt.click("hit-0");
        draw(&mut rt);
        assert_eq!(rt.state.m.view, View::Albums);
        rt.update(|s, tx| s.events(vec![Event::Results("az".into(), vec![])], tx));
        draw(&mut rt);
        let [_, y, _, h] = rt.presented("results").unwrap().0;
        let [_, top, _, height] = rt.presented("no-results").unwrap().0;
        assert!((top + height / 2. - y - h / 2.).abs() < 1.);
        rt.click("no-results");
        draw(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("search"));
        assert!(rt.state.m.selected.rows.is_empty());
        assert_eq!(rt.state.m.view, View::Albums);
        assert!(rt.state.m.search.visible());
        rt.click("clear");
        draw(&mut rt);
        assert!(rt.presented("results").is_none());
    }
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
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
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
    let key = rt.state.m.art_key(&track, true).unwrap();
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
    assert_eq!(rt.state.palette(&shared), rt.state.palette(&track));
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
    assert!(rt.presented(wave).is_none());
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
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
    rt.update(|s, tx| s.events(vec![Event::Position(0.5, [1.; 5])], tx));
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    assert_eq!(rt.state.bands.get(), [0.; 4]);
    assert!(rt.presented(wave).is_some());
    rt.set_live_visible(true);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    assert!(rt.presented(wave).is_some());
    assert!(rt.animating());
    let revision = rt.state.revision;
    rt.update(|s, tx| s.events(vec![Event::Position(1., [0.1, 0.2, 0.3, 0.4, 0.5])], tx));
    assert_eq!(rt.state.bands.get(), [0.1, 0.2, 0.3, 0.4]);
    assert_eq!(rt.state.treble.get(), 0.5);
    rt.window_focus(true);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    assert_eq!(rt.state.treble.get(), 0.5);
    assert_eq!(revision, rt.state.revision);
    let frames = rt.state.m.rendered_frames();
    for _ in 0..10 {
        rt.frame(1. / 60.);
    }
    assert_eq!(frames, rt.state.m.rendered_frames());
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
    assert!(rt.presented(wave).is_none());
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
    for (event, visible) in [
        (Update::Buffering(false), true),
        (Update::Pause(true), false),
    ] {
        rt.update(|s, tx| s.events(vec![Event::Player(event)], tx));
        draw(&mut rt);
        assert_eq!(rt.presented(wave).is_some(), visible);
        assert_eq!(rt.state.meter.get(), visible);
        assert!(rt.presented("play-status-0").is_some());
    }
}

#[test]
fn visualizers_share_playback_and_suspend_analysis() {
    let mut rt = scene();
    rt.update(|s, tx| {
        s.m.now = s.m.item(0).cloned();
        s.events(
            vec![
                Event::MeterAvailable(true),
                Event::Player(Update::Pause(false)),
            ],
            tx,
        );
    });
    draw(&mut rt);
    rt.click("Visualizers");
    draw(&mut rt);
    assert_eq!(rt.state.m.view, View::Visualizers);
    assert!(!rt.state.meter.get());
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    rt.update(|s, tx| s.events(vec![Event::Position(1., [0.8; 5])], tx));
    draw(&mut rt);
    assert_eq!(rt.state.bands.get(), [0.8; 4]);
    assert!(rt.state.lab.sample_time.is_some());
    rt.set_live_visible(false);
    assert!(rt.state.lab.sample_time.is_none());
    assert!(!rt.state.meter.get());
    rt.set_live_visible(true);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    rt.click("viz-demo");
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    assert!(rt.animating());
    let frames = rt.state.m.rendered_frames();
    for _ in 0..10 {
        rt.frame(1. / 60.);
    }
    assert_eq!(frames, rt.state.m.rendered_frames());
    for i in 0..4 {
        assert!(rt.presented(&format!("motion-{i}")).is_some());
    }
    rt.click("viz-silence");
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    rt.click("viz-live");
    draw(&mut rt);
    assert!(rt.state.meter.get());
    rt.window_focus(true);
    rt.window_focus(false);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    rt.set_system_reduced_motion(true);
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    assert!(!rt.state.lab.motion.get());
    rt.set_system_reduced_motion(false);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    key(&mut rt, Key::Escape, false, false);
    assert!(matches!(rt.state.m.view, View::Songs(_)));
    // The same prewarmed shader now drives the visible playing row.
    assert!(rt.presented("playing-wave-0").is_some());
    assert!(rt.state.meter.get());
}

#[test]
fn drift_library_preview_uses_live_playback_only_while_visible() {
    let mut rt = scene();
    assert!(!rt.state.lab.waves_in_library());
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
    for button in ["Visualizers", "viz-demo", "drift-style-2", "drift-library"] {
        rt.click(button);
        draw(&mut rt);
    }
    assert!(rt.state.lab.waves_in_library());
    assert!(!rt.state.meter.get());
    rt.update(|s, tx| {
        s.m = Model::scene_fixture(vec![Item {
            id: "track".into(),
            title: "Test track".into(),
            ..Default::default()
        }]);
        s.m.now = s.m.item(0).cloned();
        s.events(
            vec![
                Event::MeterAvailable(true),
                Event::Player(Update::Pause(false)),
            ],
            tx,
        );
    });
    draw(&mut rt);
    assert!(rt.presented("playing-wave-0").is_some());
    assert!(rt.state.meter.get());
    rt.update(|s, tx| s.events(vec![Event::Position(1., [0.4; 5])], tx));
    draw(&mut rt);
    assert!(rt.state.lab.sample_time.is_some());
    assert_eq!(rt.state.bands.get(), [0.4; 4]);
    rt.set_live_visible(false);
    assert!(!rt.state.meter.get());
    assert!(rt.state.lab.sample_time.is_none());
    rt.set_live_visible(true);
    draw(&mut rt);
    assert!(rt.state.meter.get());
    rt.set_system_reduced_motion(true);
    draw(&mut rt);
    assert!(!rt.state.meter.get());
    assert!(rt.presented("playing-wave-0").is_none());
    rt.set_system_reduced_motion(false);
    draw(&mut rt);
    rt.click("Visualizers");
    draw(&mut rt);
    rt.click("drift-library");
    draw(&mut rt);
    assert!(!rt.state.lab.waves_in_library());
}

#[test]
fn drift_controls_keep_per_mode_settings_and_reset() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, tx| s.act(A::ShowQueue, tx));
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
    draw(&mut rt);
    for button in ["Visualizers", "viz-demo"] {
        rt.click(button);
        draw(&mut rt);
    }
    let has_text = |rt: &Runtime<Music>, text: &str| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(text))
    };
    assert!(has_text(&rt, "Cover glow"));
    rt.focus_by_role("slider", "Dot speed");
    key(&mut rt, Key::End, false, false);
    assert!(has_text(&rt, "2.0×"));
    rt.click("drift-reset");
    draw(&mut rt);
    assert!(!has_text(&rt, "2.0×"));
    rt.click("drift-style-0");
    draw(&mut rt);
    assert!(has_text(&rt, "Liquid + Beats"));
    assert!(has_text(&rt, "Silk finish"));
    rt.click("drift-style-1");
    draw(&mut rt);
    assert!(has_text(&rt, "Mist finish"));
    rt.focus_by_role("slider", "Beat mix");
    key(&mut rt, Key::End, false, false);
    rt.focus_by_role("slider", "Blur");
    key(&mut rt, Key::Home, false, false);
    assert!(has_text(&rt, "0%"));
    rt.click("drift-style-2");
    draw(&mut rt);
    assert!(has_text(&rt, "Tide finish"));
    assert!(!has_text(&rt, "0%"));
    assert!(!has_text(&rt, "25%"));
    rt.click("drift-style-1");
    draw(&mut rt);
    assert!(has_text(&rt, "0%"));
    rt.click("drift-reset");
    draw(&mut rt);
    assert!(has_text(&rt, "75%"));
    assert!(has_text(&rt, "25%"));
    rt.click("drift-switch");
    draw(&mut rt);
    for value in [
        "50%", "1.8 s", "10%", "42%", "1.1×", "72%", "60 ms", "320 ms",
    ] {
        assert!(has_text(&rt, value), "missing preset value {value}");
    }
    let preview = rt.presented("drift-preview").unwrap().0;
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 1200.));
    draw(&mut rt);
    let [_, y, _, h] = rt.presented("drift-slider-8").unwrap().0;
    assert!(y + h <= 600. - PLAYER, "last slider at {y}, height {h}");
    assert_eq!(rt.presented("drift-preview").unwrap().0, preview);
    rt.update(|_, tx| tx.scroll_to_instant("viewport", 0., 0.));
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("drift-slider-0").unwrap().0;
    rt.pointer_down(x + 0.5 * w, y + h / 2.);
    rt.pointer_move(x + 0.75 * w, y + h / 2.);
    rt.pointer_up(x + 0.75 * w, y + h / 2.);
    draw(&mut rt);
    assert!(has_text(&rt, "150%"));
    rt.focus_by_role("slider", "Response");
    key(&mut rt, Key::Left, false, false);
    assert!(has_text(&rt, "145%"));
    rt.click("drift-mode-1");
    draw(&mut rt);
    assert!(has_text(&rt, "Cycle time"));
    assert!(has_text(&rt, "100%"));
    assert!(has_text(&rt, "50%"));
    rt.click("drift-mode-0");
    draw(&mut rt);
    assert!(has_text(&rt, "145%"));
    rt.click("drift-reset");
    draw(&mut rt);
    assert!(has_text(&rt, "50%"));
    assert!(!has_text(&rt, "145%"));
    rt.click("drift-mode-5");
    draw(&mut rt);
    assert!(has_text(&rt, "Accents"));
    assert!(!has_text(&rt, "Travel time"));
    rt.focus_by_role("slider", "Accents");
    key(&mut rt, Key::End, false, false);
    assert!(has_text(&rt, "100%"));
    rt.click("drift-reset");
    draw(&mut rt);
    assert!(has_text(&rt, "60%"));
}

#[test]
#[ignore = "requires a GPU"]
fn all_visualizers_animate_on_gpu() {
    use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let gpu = Gpu::headless();
    let dev = &gpu.device;
    let mut ren = Renderer::new(dev, OFFSCREEN_FORMAT);
    ren.prewarm_shader(dev, &visualizers::SHADER);
    let target = Offscreen::new(dev, WIDTH as u32, HEIGHT as u32);
    let mut rt = scene();
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
    for button in ["Visualizers", "viz-demo", "drift-band-1"] {
        rt.click(button);
        draw(&mut rt);
    }
    for _ in 0..100 {
        rt.frame(1. / 60.);
        ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, &mut rt);
        if !ren.shader_status(dev, &visualizers::SHADER).is_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    let status = ren.shader_status(dev, &visualizers::SHADER);
    assert!(status.is_ready(), "{status:?}");
    let mut capture = |rt: &mut Runtime<Music>| {
        for _ in 0..20 {
            rt.frame(1. / 60.);
        }
        ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, rt);
        target.read(dev)
    };
    let changed = |[x, y, w, h]: [f32; 4], before: &[u8], after: &[u8]| {
        (y as usize..(y + h) as usize).any(|line| {
            let start = 4 * (line * WIDTH as usize + x as usize);
            let area = start..start + 4 * w as usize;
            before[area.clone()]
                .iter()
                .zip(&after[area])
                .any(|(a, b)| a.abs_diff(*b) > 20)
        })
    };
    let before = capture(&mut rt);
    let after = capture(&mut rt);
    for i in 0..4 {
        let rect = rt.presented(&format!("motion-{i}")).unwrap().0;
        assert_eq!(rect[3], ROW - 4.);
        let [x, y, w, h] = rect;
        assert!(
            changed([x + 10., y, 24., h], &before, &after),
            "Spinner {i}"
        );
        if i == 3 {
            // With no cover even the highlighted spinner dots are achromatic.
            for line in y as usize..(y + h) as usize {
                let start = 4 * (line * WIDTH as usize + x as usize);
                for px in after[start..start + 4 * w as usize]
                    .as_chunks::<4>()
                    .0
                    .iter()
                {
                    assert!(px[0].abs_diff(px[1]) <= 1 && px[1].abs_diff(px[2]) <= 1);
                }
            }
            continue;
        }
        assert!(
            changed([x + w * 0.4, y, w * 0.5, h], &before, &after),
            "Finish {i} did not animate"
        );
    }

    // Fix the pool centres so only the simulated beat can brighten the row.
    rt.focus_by_role("slider", "Drift speed");
    key(&mut rt, Key::Home, false, false);
    rt.click("viz-silence");
    draw(&mut rt);
    for _ in 0..100 {
        rt.frame(1. / 60.);
    }
    let idle = capture(&mut rt);
    rt.click("drift-band-1");
    rt.click("viz-demo");
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("motion-3").unwrap().0;
    let peak = capture(&mut rt);
    assert!(changed([x + 48., y, w - 52., h], &idle, &peak), "Glow");

    // Freeze orbit motion and compare different buffer levels on the GPU.
    rt.click("viz-live");
    draw(&mut rt);
    rt.update(|s, tx| {
        s.m.now = s.m.item(0).cloned();
        s.events(
            vec![
                Event::Player(Update::Pause(false)),
                Event::Player(Update::Buffering(true)),
            ],
            tx,
        );
    });
    let _ = capture(&mut rt);
    let empty = capture(&mut rt);
    let waiting = capture(&mut rt);
    assert!(!changed([x + 48., y, w - 52., h], &empty, &waiting));
    assert!(changed([x + 10., y, 24., h], &empty, &waiting));
    rt.update(|s, tx| s.events(vec![Event::Player(Update::CacheFill(50))], tx));
    let half = capture(&mut rt);
    assert!(changed([x + w * 0.1, y, w * 0.3, h], &empty, &half));
    assert!(!changed([x + w * 0.6, y, w * 0.3, h], &empty, &half));
    rt.update(|s, tx| s.events(vec![Event::Player(Update::Buffering(false))], tx));
    let _ = capture(&mut rt);
    let full = capture(&mut rt);
    assert!(changed([x + w * 0.6, y, w * 0.3, h], &half, &full));

    // Start the classic timeline after shader compilation so its variable
    // duration cannot shift the wave phase in the travel test.
    let mut rt = scene();
    rt.set_shader_status(&visualizers::SHADER, rune::ShaderStatus::Ready);
    rt.update(|s, _| s.m.now = s.m.item(0).cloned());
    for button in ["Visualizers", "drift-switch", "viz-demo"] {
        rt.click(button);
        draw(&mut rt);
    }
    let rect = rt.presented("drift-preview").unwrap().0;
    for mode in 0..6 {
        rt.click(&format!("drift-mode-{mode}"));
        draw(&mut rt);
        let before = capture(&mut rt);
        let after = capture(&mut rt);
        assert!(
            changed(rect, &before, &after),
            "Drift {mode} did not animate"
        );
    }

    // Isolate treble with no idle oscillation. The pixels changed by a
    // single burst should move across the preview even as the input goes quiet.
    for button in ["drift-mode-0", "drift-band-4", "viz-live"] {
        rt.click(button);
        draw(&mut rt);
    }
    rt.focus_by_role("slider", "Idle height");
    key(&mut rt, Key::Home, false, false);
    rt.update(|s, tx| {
        s.events(
            vec![
                Event::MeterAvailable(true),
                Event::Player(Update::Pause(false)),
            ],
            tx,
        )
    });
    for _ in 0..210 {
        rt.frame(1. / 60.);
    }
    assert!(rt.state.meter.get());
    let idle = capture(&mut rt);
    let center = |frame: &[u8]| {
        let [x, y, w, h] = rect;
        let mut sum = 0.;
        let mut count = 0.;
        for row in y as usize..(y + h) as usize {
            for col in x as usize..(x + w) as usize {
                let start = 4 * (row * WIDTH as usize + col);
                if frame[start].abs_diff(idle[start]) > 25 {
                    sum += (col as f32 - x) / w;
                    count += 1.;
                }
            }
        }
        assert!(count > 50.);
        sum / count
    };
    rt.update(|s, tx| s.events(vec![Event::Position(1., [0., 0., 0., 0., 1.])], tx));
    let early = center(&capture(&mut rt));
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    let late = center(&capture(&mut rt));
    assert!(
        early < 0.3 && late > early + 0.3,
        "burst moved from {early} to {late}"
    );

    // Together links the five envelopes and bypasses the travel history.
    // A bass-only hit must reach the far end of the isolated treble wave.
    rt.click("drift-mode-1");
    draw(&mut rt);
    rt.focus_by_role("slider", "Idle height");
    key(&mut rt, Key::Home, false, false);
    for _ in 0..160 {
        rt.frame(1. / 60.);
    }
    let idle = capture(&mut rt);
    rt.update(|s, tx| s.events(vec![Event::Position(2., [1., 0., 0., 0., 0.])], tx));
    draw(&mut rt);
    ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, &mut rt);
    let hit = target.read(dev);
    let [x, y, w, h] = rect;
    for offset in [0., 0.75] {
        assert!(changed([x + offset * w, y, w * 0.25, h], &idle, &hit));
    }

    // Standing has no clock-driven motion. With treble still isolated, a
    // bass hit leaves the image unchanged and treble lifts it in place.
    rt.click("drift-mode-5");
    draw(&mut rt);
    for _ in 0..40 {
        rt.frame(0.1);
    }
    let mut snapshot = |rt: &mut Runtime<Music>| {
        ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, rt);
        target.read(dev)
    };
    let idle = snapshot(&mut rt);
    rt.update(|s, tx| s.events(vec![Event::Position(3., [1., 0., 0., 0., 0.])], tx));
    for _ in 0..6 {
        rt.frame(1. / 60.);
    }
    assert!(!changed(rect, &idle, &snapshot(&mut rt)));
    rt.update(|s, tx| s.events(vec![Event::Position(3.1, [0., 0., 0., 0., 1.])], tx));
    for _ in 0..6 {
        rt.frame(1. / 60.);
    }
    let peak = snapshot(&mut rt);
    assert!(changed(rect, &idle, &peak));
    for _ in 0..40 {
        rt.frame(0.1);
    }
    assert!(!changed(rect, &idle, &snapshot(&mut rt)));
}
