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
        assert_eq!(rt.state.m.back.last(), Some(&view));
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
            "back-to-library",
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
            let [dx, _, dw, _] = rect("favorite-date");
            let [ax, _, aw, _] = rect("album");
            assert!(
                (x - dx).abs() <= 1. && w <= dw + 1.,
                "date at {dx}, header at {x}"
            );
            assert!(ax + aw <= x && dx + dw <= rect("track-star-0")[0]);
            assert!((rect("time-column")[0] - rect("track-time")[0]).abs() <= 1.);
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
    rt.update(|s, tx| s.events(vec![Event::PersonalPending(pending.clone())], tx));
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
    pending.edits = 0;
    pending.oldest_edit = None;
    pending.listens = 1;
    rt.update(|s, tx| s.events(vec![Event::PersonalPending(pending)], tx));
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
        let [_, y, _, h] = rt.presented("interval-4").unwrap().0;
        assert!(
            (20.0..32.0).contains(&(height - y - h)),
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
        let art = s.m.art_key(&item, true).unwrap();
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
