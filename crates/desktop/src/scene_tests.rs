//! Exercise the real Rune tree without opening a profile or connecting to a server.
use super::*;
use muswag_library::player::Update;
use rune::{Env, Mods, Runtime};

fn scene() -> Runtime<Music> {
    scene_size((WIDTH, HEIGHT))
}
fn scene_size(size: (f32, f32)) -> Runtime<Music> {
    let app = App::new(AppSpec::new(
        "Test",
        (WIDTH, HEIGHT),
        || unreachable!(),
        Music::view,
    ));
    let app = commands::menus(app);
    let handle = app.handle();
    let mut rt = app
        .init(move || {
            let rows = (0..90)
                .map(|i| Item {
                    id: i.to_string(),
                    title: format!("Song {i}"),
                    artist: "Test artist".into(),
                    ..Default::default()
                })
                .collect();
            Music::from_model(Model::scene_fixture(rows), handle)
        })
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
            Some("field-0" | "field-1" | "public" | "submit" | "cancel")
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
