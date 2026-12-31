//! Pointer, keyboard and scroll interactions shared by library views.
use super::*;
use std::time::{Duration, SystemTime};

fn child(rt: &Runtime<Music>, parent: &str, key: &str) -> String {
    let path = format!("/{parent}/");
    rt.elements()
        .into_iter()
        .find(|e| e.path.contains(&path) && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {parent} / {key}"))
        .path
}

#[test]
fn volume_thumb_tracks_the_pointer_without_worker_replies() {
    let mut rt = scene();
    let [x, y, w, h] = rt.presented("volume").unwrap().0;
    let y = y + h / 2.;
    let frames = rt.state.m.art.rendered_frames();
    rt.pointer_down(x + w * 0.1, y);
    for fraction in [0.85, 0.33, 0.12, 0.75] {
        let target = x + w * fraction;
        rt.pointer_move(target, y);
        draw(&mut rt);
        let [left, _, width, _] = rt.presented("volume-thumb").unwrap().0;
        assert!((left + width / 2. - target).abs() < 1.);
    }
    rt.pointer_up(x + w * 0.75, y);
    draw(&mut rt);
    assert!((rt.state.m.volume - 0.75).abs() < 0.001);
    assert_eq!(rt.state.m.art.rendered_frames(), frames);
}

#[test]
fn player_collapses_two_artists_only_when_they_do_not_fit() {
    let mut rt = scene_size((1000., HEIGHT));
    rt.update(|s, _| {
        s.m.prefs.queue_open = false;
        s.m.now = Some(Item {
            title: "На холма".into(),
            credits: vec![
                ("a".into(), "Платина".into()),
                ("b".into(), "PLOHOYPAREN".into()),
            ],
            ..Default::default()
        });
    });
    draw(&mut rt);
    let more = "more-artists-player";
    assert!(rt.presented("artist-0-a").is_some());
    assert!(rt.presented("artist-1-b").is_none());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.path.contains(more) && e.text.as_deref() == Some("+1"))
    );
    let (x, y) = rt.find(more).unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    assert!(rt.presented("credit-option-1").is_some());

    rt.set_viewport((1400., HEIGHT), 1.);
    draw(&mut rt);
    assert!(rt.presented(more).is_none());
    assert!(rt.presented("credit-menu").is_none());
    assert!(rt.presented("artist-1-b").is_some());
}

#[test]
fn album_and_ranking_cards_have_independent_links_and_hearts() {
    for (card, star) in [
        ("home-0-0", "home-star-0-0"),
        ("home-1-0", "home-star-1-0"),
        ("tile-0", "tile-star-0"),
    ] {
        let mut rt = scene();
        let grid = card == "tile-0";
        rt.update(|s, _| {
            let item = Item {
                title: "Winter".into(),
                id: "album".into(),
                artist: "Ada, Ben".into(),
                credits: vec![("a".into(), "Ada".into()), ("b".into(), "Ben".into())],
                year: "2026".into(),
                ..Default::default()
            };
            s.m = Model::scene_fixture(vec![item.clone()]);
            s.m.home = [vec![item.clone()], vec![item]];
            s.m.view = if grid {
                View::Albums { favorites: false }
            } else {
                View::Home
            };
            s.refresh_library();
        });
        draw(&mut rt);
        let view = rt.state.m.view.clone();
        let [x, y, w, h] = rt.presented(card).unwrap().0;
        let [sx, sy, sw, sh] = rt.presented(star).unwrap().0;
        assert!(sx + sw <= x + w - CONTENT_INSET && sy + sh < y + h);
        let (mx, my) = rt.find(card).unwrap();
        rt.pointer_move(mx, my);
        draw(&mut rt);
        assert_eq!(rt.presented(star).unwrap().1, 1.);
        rt.click(star);
        draw(&mut rt);
        assert_eq!(rt.state.m.view, view);
        assert!(rt.state.m.starred(Media::Album, "album"));

        let artist = child(&rt, card, "artist-1-b");
        let (mx, my) = rt.find(&artist).unwrap();
        rt.pointer_move(mx, my);
        draw(&mut rt);
        assert_eq!(rt.presented(star).unwrap().1, 1.);
        let underline = format!("{artist}/link-underline");
        assert_eq!(rt.presented(&underline).unwrap().1, 1.);
        rt.pointer_down(mx, my);
        rt.pointer_up(mx, my);
        draw(&mut rt);
        assert!(
            matches!(&rt.state.m.view, View::Artist {id,..} if id=="b"),
            "{card}"
        );
        assert_eq!(rt.state.m.previous_view(), Some(&view));
    }
}

#[test]
fn home_cards_scroll_through_the_gutter_and_leave_space_for_the_bar() {
    let mut rt = scene();
    rt.update(|s, tx| {
        let albums = (0..20)
            .map(|i| s.m.item(i).unwrap().clone())
            .collect::<Vec<_>>();
        s.m.home = [albums.clone(), albums];
        s.act(A::Open(View::Home), tx);
    });
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("home-0-0").unwrap().0;
    let [ax, ay, _, ah] = rt
        .presented(&child(&rt, "home-0-0", "card-cover"))
        .unwrap()
        .0;
    assert_eq!(ax, NAV + rt.state.layout.get().gutter);
    assert_eq!([ax - x, ay - y], [CONTENT_INSET; 2]);
    assert!(ah < h);
    let (mx, my) = rt.find("home-0-0").unwrap();
    rt.pointer_move(mx, my);
    draw(&mut rt);
    let [_, by, _, _] = rt
        .presented(&child(&rt, "home-shelf-0-scroll-area", "scroll-bar"))
        .unwrap()
        .0;
    let [_, cy, _, ch] = rt
        .presented(&child(&rt, "home-0-0", "artist-0-artist"))
        .unwrap()
        .0;
    assert!(
        by - (cy + ch) >= 10.,
        "caption at {}, scrollbar at {by}",
        cy + ch
    );
    rt.update(|_, tx| tx.scroll_to_instant("home-shelf-0", w / 2., 0.));
    draw(&mut rt);
    let left = rt.presented("home-0-0").unwrap().0[0];
    assert!(left < NAV && left + w > NAV);
}

#[test]
fn covers_start_at_the_same_inset_in_the_grid_and_detail_views() {
    for (size, queue) in [((900., 600.), true), ((1280., 820.), false)] {
        let mut rt = scene_size(size);
        rt.update(|s, _| {
            s.m.prefs.queue_open = queue;
            s.m.view = View::Albums { favorites: false };
            s.refresh_library();
        });
        draw(&mut rt);
        let [x, y, ..] = rt.presented("card-cover").unwrap().0;
        assert_eq!(
            [x, y],
            [NAV + rt.state.layout.get().gutter, TOP + CONTENT_INSET]
        );
        for view in [
            View::Album {
                id: "0".into(),
                name: "Test".into(),
            },
            View::Artist {
                id: "artist".into(),
                name: "Test".into(),
            },
            View::Playlist {
                id: "list".into(),
                name: "Test".into(),
            },
        ] {
            rt.update(|s, _| {
                s.m.view = view;
                s.m.detail = s.m.item(0).cloned();
                s.refresh_library();
            });
            draw(&mut rt);
            assert_eq!(rt.presented("hero-art").unwrap().0[..2], [x, y]);
            if matches!(rt.state.m.view, View::Artist { .. }) {
                // This artist appears only on collaborations.
                assert!(rt.presented("artist-albums").is_none());
                assert!(rt.presented("appears-on").is_some());
                assert!(rt.presented("tile-0").is_some());
            }
        }
    }
}

#[test]
fn favorite_artist_shortcut_keeps_the_index_in_place_as_releases_arrive() {
    for (count, queue) in [(1, false), (150, false), (150, true)] {
        let mut rt = if queue {
            scene_with_long_queue()
        } else {
            scene()
        };
        let first = rt.state.m.item(0).unwrap().clone();
        let album = Item {
            id: "album".into(),
            title: "Winter".into(),
            ..Default::default()
        };
        rt.update(|s, tx| {
            s.m.favorite_artists = (0..count)
                .map(|i| Item {
                    id: i.to_string(),
                    title: format!("Artist {i}"),
                    ..Default::default()
                })
                .collect();
            s.act(
                A::Open(View::Album {
                    id: album.id.clone(),
                    name: album.title.clone(),
                }),
                tx,
            );
            let page = Page {
                detail: Some(album.clone()),
                rows: vec![first.clone(); 4],
                total: 4,
                ..Default::default()
            };
            s.events(vec![Event::Page(s.m.generation, 0, Box::new(page))], tx);
        });
        draw(&mut rt);
        for key in [
            "server",
            "shortcut-Artists",
            "close-settings",
            "favorite-Artists",
        ] {
            rt.click(key);
            draw(&mut rt);
        }
        let before = rt.presented("artist-0").unwrap().0;
        assert_eq!(before[1], TOP + CONTENT_INSET);
        let page = Page {
            rows: vec![first; 4],
            total: 4,
            releases: vec![(0, album)],
            ..Default::default()
        };
        rt.update(|s, tx| s.events(vec![Event::Page(s.m.generation, 0, Box::new(page))], tx));
        draw(&mut rt);
        let (x, y) = rt.find("release-0").unwrap();
        rt.pointer_move(x, y);
        for _ in 0..12 {
            rt.frame(0.016);
        }
        assert_eq!(rt.presented("artist-0").unwrap().0, before);
        assert!(rt.presented("row-0").is_some());
        if count > 1 {
            rt.update(|_, tx| tx.scroll_to_instant("artist-list", 0., 10_000.));
            draw(&mut rt);
            assert!(rt.presented("artist-149").is_some());
            assert!(rt.presented("release-0").is_some());
        }
    }
}

#[test]
fn favorite_dates_stay_aligned_and_sort_only_the_filtered_list() {
    for (size, queue, zoom) in [
        ((1280., 820.), false, 0),
        ((1180., 760.), true, 0),
        ((900., 600.), false, 0),
        ((900., 600.), true, 0),
        ((900., 600.), true, 5),
    ] {
        let mut rt = scene_size(size);
        assert!(rt.presented("date-added").is_none());
        rt.click("favorite-Songs");
        rt.update(|s, _| {
            s.m.prefs.queue_open = queue;
            s.m.prefs.zoom_steps = zoom;
        });
        let load = |rt: &mut Runtime<Music>| {
            let page = Page {
                rows: vec![Item {
                    id: "fav".into(),
                    title: "Test".into(),
                    date_added: "2008-05-28".into(),
                    ..Default::default()
                }],
                total: 1,
                ..Default::default()
            };
            rt.update(|s, tx| s.events(vec![Event::Page(s.m.generation, 0, Box::new(page))], tx));
            draw(rt);
        };
        load(&mut rt);
        for descending in [true, false] {
            rt.click("date-added");
            draw(&mut rt);
            assert!(rt.presented("date-added").is_some());
            assert!(rt.presented("favorite-date").is_none());
            load(&mut rt);
            assert_eq!(
                rt.state.m.view,
                View::Songs(SongList::ByDateAdded { descending })
            );
            let rect = |name| rt.presented(name).unwrap().0;
            let [x, _, w, _] = rect("date-added");
            let [ax, _, aw, _] = rect("album");
            assert!(ax + aw <= x);
            assert!((rect("time-column")[0] - rect("track-time")[0]).abs() <= 1.);
            if rt.state.layout.get().list < 520. {
                assert!(rt.presented("favorite-date").is_none());
                assert!(rt.presented("track-album").is_none());
                assert!(rt.presented("play-count").is_none());
                assert!(rt.state.layout.get().title >= 185.);
                assert!(x + w <= rect("track-star-0")[0]);
                continue;
            }
            let [dx, _, dw, _] = rect("favorite-date");
            assert!(
                (x - dx).abs() <= 1. && w <= dw + 1.,
                "date at {dx}, header at {x}"
            );
            assert!(dx + dw <= rect("track-star-0")[0]);
            let short = rt.state.layout.get().short_date();
            assert_eq!(
                rt.state.m.item(0).unwrap().favorite_date(short),
                if short {
                    "May 28 ’08"
                } else {
                    "May 28, 2008"
                }
            );
        }
        rt.click("all-filter");
        draw(&mut rt);
        assert_eq!(rt.state.m.view, View::songs());
        assert!(rt.presented("date-added").is_none());
        rt.click("favorite-Songs");
        draw(&mut rt);
        assert_eq!(
            rt.state.m.view,
            View::Songs(SongList::ByDateAdded { descending: false })
        );
        rt.click("title");
        draw(&mut rt);
        assert_eq!(
            rt.state.m.view,
            View::Songs(SongList::Favorites(SongOrder::default()))
        );
    }
}

#[test]
fn the_filter_only_slides_within_the_same_section() {
    let mut rt = scene();
    let x = |rt: &Runtime<Music>, key: &str| rt.presented(key).unwrap().0[0];
    for next in ["Songs", "Albums", "Artists"] {
        rt.click("favorite-Songs");
        for _ in 0..15 {
            rt.frame(0.016);
        }
        let from = x(&rt, "favorites-filter");
        assert_eq!(x(&rt, "filter-thumb"), from);
        rt.click(next);
        draw(&mut rt);
        let thumb = x(&rt, "filter-thumb");
        let to = x(&rt, "all-filter");
        if next == "Songs" {
            assert!(to < thumb && thumb < from);
        } else {
            assert_eq!(thumb, to, "{next}");
        }
    }
}

#[test]
fn drag_feedback_tracks_writable_playlists_and_clears_on_cancel_or_drop() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.entries = (0..3)
            .map(|i| muswag_library::Playlist {
                name: format!("Playlist {i}"),
                id: i.to_string(),
                readonly: i == 1,
                ..Default::default()
            })
            .collect();
    });
    draw(&mut rt);
    for cancel in [true, false] {
        let (x, y) = rt.find("row-0").unwrap();
        rt.pointer_down(x, y);
        for id in ["playlist-0", "playlist-1", "Songs", "playlist-2"] {
            let (x, y) = rt.find(id).unwrap();
            rt.pointer_move(x, y);
            draw(&mut rt);
            let mark = rt.presented("playlist-drop");
            if matches!(id, "playlist-0" | "playlist-2") {
                assert_eq!(mark.unwrap().0, rt.presented(id).unwrap().0);
                assert!(rt.presented("drag-preview").unwrap().0[0] > NAV);
            } else {
                assert!(mark.is_none());
            }
        }
        let (x, y) = rt.find("playlist-2").unwrap();
        if cancel {
            key(&mut rt, Key::Escape, false, false);
        }
        rt.pointer_up(x, y);
        draw(&mut rt);
        assert!(rt.state.dragging.is_none(), "cancel={cancel}");
        assert!(rt.presented("playlist-drop").is_none(), "cancel={cancel}");
        assert!(rt.presented("drag-preview").is_none());
    }
}

#[test]
fn reminder_uses_the_oldest_outstanding_edit_and_cancels_stale_wakeups() {
    let mut rt = scene();
    let server = rt.presented("server").unwrap().0;
    let dot = |rt: &Runtime<Music>| rt.presented("pending-dot").is_some();
    let mut pending = muswag_library::personal::Pending::default();
    pending.edits = 1;
    pending.oldest_edit = Some(SystemTime::now() - Duration::from_secs(59));
    rt.update(|s, tx| s.events(vec![Event::PersonalPending(pending)], tx));
    draw(&mut rt);
    assert!(!dot(&rt) && rt.presented("pending").is_none());
    for _ in 0..70 {
        rt.frame(0.016);
    }
    assert!(dot(&rt));
    assert_eq!(server, rt.presented("server").unwrap().0);
    let recent = SystemTime::now();
    rt.update(|s, tx| {
        s.events(
            vec![Event::PlaylistIssues(HashMap::new(), Some(recent))],
            tx,
        )
    });
    draw(&mut rt);
    assert!(dot(&rt));
    rt.update(|s, tx| s.events(vec![Event::PersonalPending(Default::default())], tx));
    draw(&mut rt);
    assert!(!dot(&rt));
    rt.update(|s, tx| s.events(vec![Event::PlaylistIssues(HashMap::new(), None)], tx));
    assert!(!rt.state.pending_badge.poll(1000.));
    rt.update(|s, tx| s.events(vec![Event::DiagnosticsChanged], tx));
    draw(&mut rt);
    assert!(!rt.state.pending_badge.poll(1000.));
    assert!(!dot(&rt));
}

#[test]
fn compact_and_tall_settings_stop_after_the_last_control() {
    for (width, height) in [(900., 600.), (1180., 820.), (1440., 1100.)] {
        let mut rt = scene_size((width, height));
        rt.click("server");
        draw(&mut rt);
        for id in ["playback-settings", "server-sync"] {
            rt.click(id);
            draw(&mut rt);
            let active = rt.presented("current-section").unwrap().0;
            let rect = rt.presented(id).unwrap().0;
            assert!(
                (rect[1]..rect[1] + rect[3]).contains(&active[1]),
                "{id} at {height}pt"
            );
        }
        rt.update(|_, tx| tx.scroll_to_instant("settings-scroll", 0., 1e6));
        draw(&mut rt);
        let [_, y, _, h] = rt.presented("interval-4").unwrap().0;
        let [_, top, _, viewport] = rt.presented("settings-scroll").unwrap().0;
        assert!(
            (33.0..45.0).contains(&(top + viewport - y - h)),
            "last control at {} in {height}pt",
            y + h
        );
    }
}

#[test]
#[ignore = "requires a GPU"]
fn hovered_tracks_never_dim_during_keyboard_selection_and_album_actions_tween() {
    use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let gpu = Gpu::headless();
    let dev = &gpu.device;
    let mut ren = Renderer::new(dev, OFFSCREEN_FORMAT);
    let target = Offscreen::new(dev, WIDTH as u32, HEIGHT as u32);
    let mut color = |rt: &mut Runtime<Music>, x: f32, y: f32| {
        ren.render_runtime_to_offscreen(dev, &gpu.queue, &target, rt);
        let pixels = target.read(dev);
        let start = 4 * (y as usize * WIDTH as usize + x as usize);
        pixels[start..start + 3]
            .iter()
            .map(|&v| i32::from(v))
            .sum::<i32>()
    };
    let mut rt = scene();
    let [x, y, _, _] = rt.presented("row-0").unwrap().0;
    rt.pointer_move(x + 50., y + 15.);
    for _ in 0..20 {
        rt.frame(0.016);
    }
    let hovered = color(&mut rt, x + 42., y + 10.);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    let mut values = vec![hovered];
    for _ in 0..18 {
        rt.frame(0.016);
        values.push(color(&mut rt, x + 42., y + 10.));
    }
    assert!(
        values.iter().all(|n| *n >= hovered - 3) && values.last().unwrap() > &hovered,
        "{values:?}"
    );
    rt.pointer_move(0., 0.);
    rt.update(|s, tx| {
        let item = Item {
            id: "album".into(),
            title: "Winter".into(),
            cover: "art".into(),
            ..Default::default()
        };
        s.m.view = View::Album {
            id: item.id.clone(),
            name: item.title.clone(),
        };
        let art = s.m.art.key(&item, Art::FULL).unwrap();
        s.m.detail = Some(item);
        let image = RgbaImage::from_pixel(32, 32, image::Rgba([218, 66, 43, 255]));
        s.events(vec![Event::Image(art, Some(image))], tx);
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while rt
        .state
        .display_palette(rt.state.m.detail.as_ref().unwrap())
        == palette::NEUTRAL
    {
        assert!(std::time::Instant::now() < deadline);
        draw(&mut rt);
    }
    for id in ["play-album", "shuffle"] {
        let [x, y, w, h] = rt.presented(id).unwrap().0;
        let mut sample = |rt: &mut Runtime<Music>| color(rt, x + 10., y + h / 2.);
        let start = sample(&mut rt);
        rt.pointer_move(x + w / 2., y + h / 2.);
        draw(&mut rt);
        let mid = sample(&mut rt);
        for _ in 0..14 {
            rt.frame(0.016);
        }
        let end = sample(&mut rt);
        assert!(start < mid && mid < end, "{id} {start} {mid} {end}");
        rt.pointer_move(0., 0.);
        for _ in 0..14 {
            rt.frame(0.016);
        }
        assert_eq!(sample(&mut rt), start);
    }
}

#[test]
fn sidebar_navigation_works_from_the_keyboard() {
    let mut rt = scene();
    for _ in 0..12 {
        key(&mut rt, Key::Tab, false, false);
        if rt.presented_focus_key() == Some("Albums") {
            break;
        }
    }
    assert_eq!(rt.presented_focus_key(), Some("Albums"));
    key(&mut rt, Key::Enter, false, false);
    assert!(rt.state.m.view.tile_grid());
}

#[test]
fn zoom_displays_the_window_limit_and_keeps_the_preference() {
    let mut rt = scene_size((900., 600.));
    key(&mut rt, Key::Command(','), false, true);
    for _ in 0..5 {
        rt.click("zoom-in");
        draw(&mut rt);
    }
    assert_eq!(rt.state.m.prefs.zoom_steps, 5);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("111%"))
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|s| s.contains("150%")))
    );
    rt.click("zoom-reset");
    draw(&mut rt);
    assert_eq!(rt.state.m.prefs.zoom_steps, 0);
}

#[test]
fn queue_header_and_playing_song_stay_together_when_scrolling() {
    let mut rt = scene_with_long_queue();
    rt.update(|s, _| {
        s.m.now = Some(Item {
            key: 99,
            title: "Current".into(),
            ..Default::default()
        });
    });
    draw(&mut rt);
    let pinned = |rt: &Runtime<Music>| ["close-queue", "q-99"].map(|k| rt.presented(k).unwrap().0);
    let before = pinned(&rt);
    rt.update(|_, tx| tx.scroll_to_instant("queue-scroll", 0., ROW * 18.));
    draw(&mut rt);
    assert_eq!(pinned(&rt), before);
    assert_eq!(rt.state.queue_offset.get().offset[1], ROW * 18.);
    rt.click("q-20");
    key(&mut rt, Key::Home, false, false);
    assert_eq!(rt.state.queue_selection.cursor, Some(99));
    assert_eq!(rt.state.queue_offset.get().offset[1], 0.);
}

#[test]
fn keyboard_activation_follows_visible_button_focus() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.view = View::Albums { favorites: false };
        s.refresh_library();
    });
    draw(&mut rt);
    for _ in 0..24 {
        key(&mut rt, Key::Tab, false, false);
        if rt.presented_focus_key() == Some("tile-star-1") {
            break;
        }
    }
    assert_eq!(rt.presented_focus_key(), Some("tile-star-1"));
    key(&mut rt, Key::Enter, false, false);
    assert!(rt.state.m.starred(Media::Album, "1"));
    assert!(rt.state.m.view.tile_grid());
    key(&mut rt, Key::Right, false, false);
    assert_eq!(rt.presented_focus_key(), None);
    assert_eq!(rt.state.m.selected.cursor, Some(0));
    rt.update(|_, tx| tx.focus("toggle", true));
    draw(&mut rt);
    key(&mut rt, Key::Text(" ".into()), false, false);
    assert!(rt.state.m.prefs.queue_open);
}

#[test]
fn compact_player_exposes_volume_and_artist_names() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.artists = ["Anna", "Angel"]
            .map(|name| Item {
                title: name.into(),
                id: name.into(),
                ..Default::default()
            })
            .to_vec();
        s.m.view = s.m.artists[0].discography(false);
        s.refresh_library();
    });
    draw(&mut rt);
    assert!(rt.presented("artist-name-1").is_some());
    assert!(rt.presented("volume").is_none());
    rt.click("mute");
    draw(&mut rt);
    let [x, y, w, h] = rt.presented("volume").unwrap().0;
    assert!(x >= NAV && x + w <= 900. - QUEUE && y + h < rt.presented("mute").unwrap().0[1]);
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_up(x + w / 2., y + h / 2.);
    draw(&mut rt);
    assert!((rt.state.m.volume - 0.5).abs() < 0.001);
    assert!(rt.presented("popup-mute").is_some());
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.presented("volume-menu").is_none());
}

#[test]
fn current_track_button_does_not_change_selection() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.now = s.m.item(1).cloned();
        s.m.selected.select(2, false, false);
        s.refresh_library();
    });
    draw(&mut rt);
    let (x, y) = rt.find("play-status-1").unwrap();
    rt.pointer_move(x, y);
    for _ in 0..18 {
        rt.frame(0.016);
    }
    assert_eq!(rt.presented("toggle-row-1").unwrap().1, 1.);
    rt.click("toggle-row-1");
    draw(&mut rt);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [2]);
}

#[test]
fn song_result_reveals_exact_track_and_back_restores_search() {
    let mut rt = scene();
    rt.click("search");
    key(&mut rt, Key::Text("echo".into()), false, false);
    let results = |names: &[&str]| {
        let hits = names.iter().map(|&name| muswag_library::Hit {
            kind: muswag_library::Kind::Song,
            record: muswag_library::Record {
                id: format!("song-{name}"),
                title: "Echo".into(),
                artist: "Singer".into(),
                album_id: name.into(),
                album: name.into(),
                ..Default::default()
            },
        });
        Event::Results("echo".into(), hits.collect())
    };
    rt.update(|s, tx| s.events(vec![results(&["Studio", "Live"])], tx));
    draw(&mut rt);
    let hit = &rt.state.m.search.hits[1].item;
    assert_eq!(hit.hit_subtitle(), "Singer • Live");
    assert_eq!(hit.artist, "Singer");
    rt.click("play-hit-1");
    draw(&mut rt);
    assert!(rt.state.m.search.visible());
    assert_eq!(rt.state.m.view, View::songs());
    rt.click("hit-1");
    draw(&mut rt);
    assert!(matches!(&rt.state.m.view,View::Album{id,..} if id=="Live"));
    rt.update(|s, tx| {
        let mut rows = vec![Item::default(); 40];
        rows[35].id = "song-Live".into();
        let page = Page {
            total: 40,
            rows,
            detail: Some(Item::default()),
            ..Default::default()
        };
        s.events(vec![Event::Page(s.m.generation, 0, Box::new(page))], tx);
    });
    draw(&mut rt);
    assert_eq!(rt.state.m.selected.cursor, Some(35));
    let y = rt.presented("row-35").unwrap().0[1];
    assert!(y >= TOP && y + ROW < HEIGHT - PLAYER);
    rt.click("history-CaretLeftFill");
    draw(&mut rt);
    assert_eq!(rt.state.search.text.as_str(), "echo");
    assert_eq!(rt.presented_focus_key(), Some("search"));
    assert!(rt.state.m.search.hits.is_empty());
    assert!(!rt.state.m.search.current());
    // A refreshed search can move the song below the first screen of results.
    rt.update(|s, tx| {
        let names = [
            "Studio", "Demo", "Mono", "Mix", "Radio", "Dub", "Edit", "Live",
        ];
        s.events(vec![results(&names)], tx);
    });
    draw(&mut rt);
    assert_eq!(rt.state.m.search.cursor, Some(7));
    let [_, y, _, h] = rt.presented("hit-7").unwrap().0;
    let [_, top, _, height] = rt.presented("matches").unwrap().0;
    assert!(y >= top && y + h <= top + height + 0.5);
}

#[test]
fn queue_and_library_use_exclusive_selection() {
    let mut rt = scene_with_long_queue();
    rt.click("row-0");
    draw(&mut rt);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [0, 1]);
    rt.click("q-2");
    draw(&mut rt);
    assert!(rt.state.m.selected.is_empty());
    assert_eq!(rt.state.m.selected.cursor, None);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.queue_keys(2).keys, [2, 3]);
    secondary(&mut rt, "q-2");
    assert_eq!(rt.state.queue_keys(2).keys, [2, 3]);
    key(&mut rt, Key::Escape, false, false);
    rt.click("row-4");
    draw(&mut rt);
    assert!(!rt.state.queue_selection.focused);
    assert_eq!(rt.state.queue_selection.cursor, None);
    assert_eq!(rt.state.queue_keys(2).keys, [2]);
    key(&mut rt, Key::Down, true, false);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [4, 5]);
    secondary(&mut rt, "q-3");
    assert!(rt.state.m.selected.is_empty());
    assert_eq!(rt.state.queue_selection.cursor, Some(3));
    rt.click("remove-tracks");
    draw(&mut rt);
    key(&mut rt, Key::Down, false, false);
    assert!(rt.state.m.selected.cursor.is_none());
    assert!(rt.state.queue_selection.cursor.is_some());
    key(&mut rt, Key::Escape, false, false);
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.state.m.selected.cursor, Some(0));
}

#[test]
fn queue_removal_and_playback_changes_keep_shortcuts_in_the_queue() {
    let mut rt = scene_with_long_queue();
    rt.click("row-0");
    draw(&mut rt);
    let (x, y) = rt.find("remove-1").unwrap();
    rt.pointer_move(x, y);
    draw(&mut rt);
    rt.click("remove-1");
    draw(&mut rt);
    assert!(rt.state.m.selected.is_empty());
    assert!(rt.state.queue_selection.focused);
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.state.queue_selection.cursor, Some(1));

    // The cursor may disappear at a track boundary without a user action.
    rt.update(|s, _| {
        s.m.now = Some(s.m.upcoming[1].clone());
        s.m.upcoming.drain(..2);
        s.m.queue_keys = s.m.queue_keys[2..].into();
        s.refresh_library();
    });
    draw(&mut rt);
    key(&mut rt, Key::Function(10), true, false);
    assert!(rt.state.m.dialog.is_none());
    key(&mut rt, Key::Delete, false, false);
    key(&mut rt, Key::Home, false, false);
    assert_eq!(rt.state.queue_selection.cursor, Some(2));
    assert!(rt.state.m.selected.cursor.is_none());
    rt.click("close-queue");
    draw(&mut rt);
    key(&mut rt, Key::Down, false, false);
    assert_eq!(rt.state.m.selected.cursor, Some(0));
}

#[test]
fn clearing_the_queue_cannot_redirect_shortcuts_to_the_library() {
    let mut rt = scene_with_long_queue();
    rt.update(|s, _| s.m.manual_len = 60);
    draw(&mut rt);
    rt.click("row-0");
    draw(&mut rt);
    rt.click("clear-queue");
    draw(&mut rt);
    assert!(rt.state.queue_selection.focused);
    assert!(rt.state.m.selected.is_empty());
    key(&mut rt, Key::Function(10), true, false);
    assert!(rt.state.m.dialog.is_none());
    secondary(&mut rt, "row-2");
    assert!(!rt.state.queue_selection.focused);
    assert_eq!(rt.state.m.selected.iter().collect::<Vec<_>>(), [2]);
}

#[test]
fn background_activity_keeps_the_playlists_and_cached_library_in_place() {
    let mut rt = scene();
    let bounds = |rt: &Runtime<Music>| {
        ["playlists", "server", "sidebar-sync"].map(|key| rt.presented(key).unwrap().0)
    };
    let original = bounds(&rt);
    assert!(rt.presented("sidebar-update").is_none());
    let [_, [x, y, w, h], [sync, sy, sw, sh]] = original;
    assert_eq!([y, w, h], [sy, sw, sh]);
    assert!(sync >= x + w && sync < x + w + 10.);
    rt.click("sidebar-sync");
    draw(&mut rt);
    assert!(!rt.state.m.sync.catalog.as_ref().unwrap().force);
    assert!(rt.state.m.settings.is_none());
    rt.update(|s, _| s.updates = updates::Status::Ready("next".into(), None));
    draw(&mut rt);
    assert!(rt.presented("sidebar-sync-spinner").is_some());
    let [dx, dy, dw, dh] = rt.presented("sidebar-update").unwrap().0;
    assert!(dx > x + w / 2. && dx + dw <= x + w && dy >= y && dy + dh < y + h / 2.);
    let frames = rt.state.m.art.rendered_frames();
    for completed in 1..=4 {
        rt.update(|s, tx| {
            s.events(
                vec![Event::CatalogProgress(CatalogProgress::AlbumTracks {
                    completed,
                    total: 4,
                })],
                tx,
            )
        });
        draw(&mut rt);
        assert_eq!(bounds(&rt), original);
    }
    assert_eq!(rt.state.m.art.rendered_frames(), frames);
    rt.update(|s, tx| s.events(vec![Event::CatalogFinished(Ok(()))], tx));
    draw(&mut rt);
    assert!(rt.presented("sidebar-sync-spinner").is_none());
    assert!(rt.presented("sidebar-update").is_some());
    assert_eq!(bounds(&rt), original);
    rt.click("server");
    draw(&mut rt);
    assert!(rt.presented("update-now").is_some());
}

#[test]
fn sync_errors_keep_the_selected_section_and_allow_scrolling_back() {
    let mut rt = scene_size((960., 680.));
    rt.click("server");
    draw(&mut rt);
    rt.click("server-sync");
    draw(&mut rt);
    let current = |rt: &Runtime<Music>, key: &str| {
        let y = rt.presented("current-section").unwrap().0[1];
        let [_, start, _, height] = rt.presented(key).unwrap().0;
        assert!((start..start + height).contains(&y), "expected {key}");
    };
    current(&rt, "server-sync");
    rt.click("sync-now");
    rt.update(|s, tx| {
        s.events(
            vec![
                Event::PlaylistsStarted,
                Event::PlaylistsFinished(Err("Server unavailable. ".repeat(10))),
            ],
            tx,
        )
    });
    draw(&mut rt);
    current(&rt, "server-sync");
    rt.update(|s, tx| s.events(vec![Event::CatalogFinished(Ok(()))], tx));
    draw(&mut rt);
    current(&rt, "server-sync");
    rt.click("sync-now");
    rt.update(|s, tx| {
        s.events(
            vec![
                Event::PlaylistsStarted,
                Event::CatalogFinished(Err("Offline".into())),
                Event::PlaylistsFinished(Err("Offline".into())),
            ],
            tx,
        )
    });
    draw(&mut rt);
    current(&rt, "server-sync");
    let elements = rt.elements();
    let mut messages = elements
        .iter()
        .filter_map(|e| e.text.as_deref())
        .filter(|s| s.contains("Offline"));
    assert_eq!(messages.next(), Some("Library and playlists · Offline"));
    assert_eq!(messages.next(), None);
    rt.update(|_, tx| tx.scroll_to_instant("settings-scroll", 0., 0.));
    draw(&mut rt);
    current(&rt, "general");
}

#[test]
fn settings_sync_shows_progress_in_place_until_both_refreshes_finish() {
    let mut rt = scene();
    rt.click("server");
    draw(&mut rt);
    rt.click("server-sync");
    draw(&mut rt);
    let bounds = |rt: &Runtime<Music>| {
        ["settings-scroll", "sync-now", "interval-0"].map(|key| rt.presented(key).unwrap().0)
    };
    let original = bounds(&rt);
    rt.click("sync-full");
    draw(&mut rt);
    assert!(rt.state.m.sync.catalog.as_ref().unwrap().force);
    assert_eq!(bounds(&rt), original);
    let angle = |rt: &Runtime<Music>| rt.presented_pose("sync-spinner").unwrap().rotation();
    let start = angle(&rt);
    rt.frame(0.25);
    assert_ne!(angle(&rt), start);
    rt.set_system_reduced_motion(true);
    draw(&mut rt);
    let still = angle(&rt);
    rt.frame(0.25);
    assert_eq!(angle(&rt), still);
    let progress = "Reading albums… 42/100";
    rt.update(|s, tx| {
        s.events(
            vec![
                Event::PlaylistsStarted,
                Event::CatalogProgress(CatalogProgress::AlbumTracks {
                    completed: 42,
                    total: 100,
                }),
            ],
            tx,
        )
    });
    draw(&mut rt);
    let bar = rt.presented("album-progress").unwrap().0;
    assert!(bar[2] > 100.);
    let fill = rt
        .presented(&child(&rt, "album-progress", "meter-fill"))
        .unwrap()
        .0;
    assert!((fill[2] - 0.42 * bar[2]).abs() < 1.);
    let elements = rt.elements();
    let mut messages = elements
        .iter()
        .filter(|e| e.text.as_deref() == Some(progress));
    assert!(messages.next().unwrap().path.contains("library-sync"));
    assert!(messages.next().is_none());
    for key in ["sync-now", "sync-full"] {
        assert!(
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .disabled
        );
    }
    assert_eq!(bounds(&rt), original);
    rt.update(|s, tx| s.events(vec![Event::SyncedAt(1), Event::CatalogFinished(Ok(()))], tx));
    draw(&mut rt);
    assert!(rt.presented("sync-spinner").is_some());
    assert!(rt.presented("album-progress").is_none());
    rt.update(|s, tx| s.events(vec![Event::PlaylistsFinished(Ok(()))], tx));
    draw(&mut rt);
    assert!(rt.presented("sync-spinner").is_none());
    assert_eq!(bounds(&rt), original);
    rt.click("sync-now");
    assert!(!rt.state.m.sync.catalog.as_ref().unwrap().force);
}

#[test]
fn settings_update_meter_uses_real_totals_and_keeps_playback_in_place() {
    use updates::Status;
    for size in [(WIDTH, HEIGHT), (600., 600.)] {
        let mut rt = scene_size(size);
        rt.click("server");
        draw(&mut rt);
        rt.frame(0.3);
        let version = "0.6.0-nightly.20261230.123";
        let mut show = |status| {
            rt.update(|s, _| s.updates = status);
            draw(&mut rt);
            let width = |key| rt.presented(key).map(|p| p.0[2]);
            let ratio = width("meter-fill")
                .zip(width("update-progress"))
                .map(|(fill, track)| fill / track);
            (
                rt.presented("settings-playback").unwrap().0[1],
                ratio,
                rt.presented("update-spinner").is_some(),
            )
        };
        let (y, _, busy) = show(Status::Checking);
        assert!(busy);
        for (total, fraction) in [(None, None), (Some(100), Some(0.25))] {
            assert_eq!(
                show(Status::Downloading {
                    version: version.into(),
                    received: 25,
                    total
                }),
                (y, fraction, true)
            );
        }
        assert_eq!(show(Status::Verifying(version.into())), (y, None, true));
        assert_eq!(show(Status::Ready(version.into(), None)), (y, None, false));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Install and restart"))
        );
    }
}
