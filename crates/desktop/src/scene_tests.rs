//! Exercise the real GPUI tree on the test platform, without a profile or server.
use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext, point};
use gpui_kit::base::Root;
use muswag_library::player::Update;

fn scene(
    cx: &mut TestAppContext,
) -> (
    Entity<Music>,
    async_channel::Sender<Event>,
    &mut VisualTestContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        commands::install(cx)
    });
    let (tx, rx) = async_channel::unbounded();
    let mut music = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let model = Model::scene_fixture(
            (0..90)
                .map(|i| Item {
                    id: i.to_string(),
                    title: format!("Song {i}"),
                    artist: "Test artist".into(),
                    ..Default::default()
                })
                .collect(),
        );
        let view = cx.new(|cx| Music::new(w, cx, model, rx));
        music = Some(view.clone());
        Root::new(view, w, cx)
    });
    cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
    cx.update(|w, cx| {
        w.activate_window();
        w.draw(cx).clear(cx)
    });
    (music.unwrap(), tx, cx)
}
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|w, cx| w.draw(cx).clear(cx));
}
#[gpui::test]
fn playback_ticks_reuse_the_library(cx: &mut TestAppContext) {
    let (view, tx, cx) = scene(cx);
    draw(cx);
    let initial = view.read_with(cx, |v, _| v.m.rendered_frames());
    for i in 1..=4 {
        tx.try_send(Event::Player(Update::Position(i as f64)))
            .unwrap();
        draw(cx);
    }
    view.read_with(cx, |v, _| {
        assert_eq!(v.m.pos, 4.);
        assert_eq!(v.m.rendered_frames(), initial);
    });
    cx.simulate_keystrokes("down shift-down");
    draw(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.m.selected.rows.len(), 2);
        assert!(v.m.rendered_frames() > initial);
    });
}
#[gpui::test]
fn keyboard_zoom_and_modal_focus(cx: &mut TestAppContext) {
    let (view, _tx, cx) = scene(cx);
    let mac = cfg!(target_os = "macos");
    cx.simulate_keystrokes(if mac { "cmd-=" } else { "ctrl-=" });
    draw(cx);
    assert_eq!(view.read_with(cx, |v, _| v.m.prefs.zoom_steps), 1);
    cx.simulate_keystrokes(if mac { "cmd-0 cmd-n" } else { "ctrl-0 ctrl-n" });
    draw(cx);
    assert!(view.read_with(cx, |v, _| v.m.dialog) == Some(Dialog::Create));
    for _ in 0..8 {
        cx.simulate_keystrokes("tab");
        draw(cx);
        cx.update(|w, cx| assert!(view.read(cx).modal_focus.contains_focused(w, cx)));
    }
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(view.read_with(cx, |v, _| v.m.dialog).is_none());
}
#[gpui::test]
fn context_menu_carries_selection_into_create(cx: &mut TestAppContext) {
    let (view, _tx, cx) = scene(cx);
    cx.simulate_keystrokes("down shift-down");
    draw(cx);
    cx.simulate_mouse_down(
        point(px(436.), px(144.)),
        gpui::MouseButton::Right,
        Default::default(),
    );
    draw(cx);
    cx.simulate_click(point(px(487.), px(232.)), Default::default());
    draw(cx);
    view.read_with(cx, |v, _| {
        assert!(v.m.dialog == Some(Dialog::Create));
        assert_eq!(v.m.selected.rows.len(), 2);
    });
}

#[gpui::test]
fn back_restores_exact_position_after_empty_loading_frame(cx: &mut TestAppContext) {
    let (view, _tx, cx) = scene(cx);
    draw(cx);
    view.update(cx, |v, cx| {
        v.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-875.)));
        cx.notify();
    });
    draw(cx);
    view.update(cx, |v, cx| {
        v.m.act(A::Open(View::Albums));
        cx.notify();
    });
    draw(cx);
    view.update(cx, |v, cx| {
        v.m.act(A::Back);
        cx.notify();
    });
    draw(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.scroll.0.borrow().base_handle.offset().y, px(-875.))
    });
}

#[gpui::test]
fn queue_keyboard_selection_tracks_duplicate_occurrences(cx: &mut TestAppContext) {
    let (view, _tx, cx) = scene(cx);
    view.update(cx, |v, cx| {
        v.m.prefs.queue_open = true;
        v.m.manual_keys = vec![5, 7, 9].into();
        v.m.manual =
            v.m.manual_keys
                .iter()
                .map(|&key| Item {
                    key,
                    id: "duplicate".into(),
                    title: "One track".into(),
                    ..Default::default()
                })
                .collect();
        cx.notify()
    });
    draw(cx);
    cx.simulate_click(point(px(1030.), px(108.)), Default::default());
    cx.simulate_keystrokes("shift-down");
    draw(cx);
    view.read_with(cx, |v, _| assert_eq!(v.queue_keys(5), [5, 7]));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    draw(cx);
    view.read_with(cx, |v, _| assert_eq!(v.queue_keys(5), [5, 7, 9]));
    cx.simulate_click(point(px(414.), px(142.)), Default::default());
    draw(cx);
    view.read_with(cx, |v, _| assert_eq!(v.queue_keys(5), [5]));
}

#[gpui::test]
fn sidebar_edit_does_not_change_the_open_view(cx: &mut TestAppContext) {
    let (view, _tx, cx) = scene(cx);
    view.update(cx, |v, cx| {
        v.m.entries = vec![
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
        cx.notify();
    });
    draw(cx);
    cx.simulate_mouse_down(
        point(px(80.), px(257.)),
        gpui::MouseButton::Right,
        Default::default(),
    );
    draw(cx);
    assert!(view.read_with(cx, |v, _| v.m.dialog.is_none()));
    cx.simulate_mouse_down(
        point(px(80.), px(222.)),
        gpui::MouseButton::Right,
        Default::default(),
    );
    draw(cx);
    cx.simulate_click(point(px(120.), px(243.)), Default::default());
    draw(cx);
    view.read_with(cx, |v, _| {
        assert!(v.m.dialog == Some(Dialog::Edit));
        assert_eq!(v.m.form.fields[0].1, "Mix");
        assert_eq!(v.m.view, View::songs());
    });
}
#[gpui::test]
fn pointer_can_open_search_results(cx: &mut TestAppContext) {
    let (view, tx, cx) = scene(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    draw(cx);
    cx.simulate_input("cloud");
    draw(cx);
    tx.try_send(Event::Results(
        "cloud".into(),
        vec![muswag_library::Hit {
            kind: muswag_library::Kind::Album,
            record: muswag_library::Record {
                id: "cloud".into(),
                title: "Cloud".into(),
                ..Default::default()
            },
        }],
    ))
    .unwrap();
    draw(cx);
    assert!(view.read_with(cx, |v, _| v.m.search.visible()));
    cx.simulate_mouse_down(
        point(px(728.), px(66.)),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(cx);
    cx.simulate_mouse_up(
        point(px(728.), px(66.)),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(cx);
    view.read_with(cx, |v, _| {
        assert!(matches!(&v.m.view,View::Album{id,..} if id=="cloud"));
        assert!(!v.m.search.visible());
    });
}

#[gpui::test]
fn keyboard_cursor_menu_and_selection_are_independent(cx: &mut TestAppContext) {
    let (view, _tx, cx) = scene(cx);
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-down cmd-down cmd-enter"
    } else {
        "ctrl-down ctrl-down ctrl-enter"
    });
    draw(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.m.selected.rows.clone()),
        [0, 2].into()
    );
    cx.simulate_keystrokes("shift-f10");
    draw(cx);
    assert!(matches!(
        view.read_with(cx, |v, _| v.m.dialog),
        Some(Dialog::TrackMenu(..))
    ));
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(view.read_with(cx, |v, _| v.m.dialog.is_none()));
}
