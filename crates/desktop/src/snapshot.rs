//! Exercise the real event handlers and capture the resulting Metal scene, even
//! when macOS has suspended presentation for an occluded window.
use super::Music;
use gpui::{
    App, Context, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, Window, point, px,
};
pub fn schedule(window: &Window, cx: &Context<Music>) {
    let Ok(path) = std::env::var("MUSWAG_SNAPSHOT") else {
        return;
    };
    let scenario = std::env::var("MUSWAG_SCENE").unwrap_or_default();
    cx.spawn_in(window, async move |this, cx| {
        let delayed_drag = matches!(
            scenario.as_str(),
            "queue-move"
                | "queue-block"
                | "reorder"
                | "insert-playlist"
                | "album-thumb"
                | "cancel-reorder"
        );
        let frames: usize = if scenario == "sync" {
            160
        } else if delayed_drag {
            19
        } else {
            15
        };
        let mut initial_queue = 0;
        for frame in 0..frames {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            cx.update(|window, app| {
                if scenario == "form" && (4..14).contains(&frame) {
                    let key = ["a", "tab", "b", "tab", "c", "d", "cmd-a", "e", "f", "g"][frame - 4];
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
                }
                if scenario == "search-dismiss" && (5..8).contains(&frame) {
                    let key = ["a", "b", "escape"][frame - 5];
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
                }
                if scenario == "search" && frame >= 5 {
                    let keys = ["s", "k", "y", "cmd-a", "c", "l", "o", "u", "d"];
                    if let Some(key) = keys.get(frame - 5) {
                        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
                    }
                }
                if frame == 4 && scenario == "zoom" {
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position: point(px(475.), px(22.)),
                            click_count: 2,
                            ..Default::default()
                        }),
                        app,
                    );
                }
                if frame == 4 && matches!(scenario.as_str(), "queue-move" | "queue-block") {
                    this.update(app, |s, cx| {
                        if !s.m.prefs.queue_open {
                            s.m.act(super::A::ShowQueue);
                        }
                        s.m.act(super::A::Select(0, false, false));
                        s.m.act(super::A::Select(2, true, false));
                        s.m.act(super::A::Add);
                        cx.notify();
                    })
                    .unwrap();
                }
                if scenario == "queue-block" && frame == 8 {
                    let position = point(px(1030.), px(110.));
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        }),
                        app,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        }),
                        app,
                    );
                    window.dispatch_keystroke(Keystroke::parse("shift-down").unwrap(), app);
                }
                if scenario == "back-grid" && matches!(frame, 5 | 8 | 11) {
                    this.update(app, |s, cx| {
                        match frame {
                            5 => s
                                .scroll
                                .0
                                .borrow()
                                .base_handle
                                .set_offset(point(px(0.), px(-875.))),
                            8 => s.m.act(super::A::Activate(4)),
                            _ => s.m.act(super::A::Back),
                        }
                        cx.notify();
                    })
                    .unwrap();
                }
                if frame == 4 {
                    let keys: &[&str] = match scenario.as_str() {
                        "selection" | "enqueue" => &["home", "down", "down", "down", "shift-down"],
                        "play" | "seek-drag" | "player-link" => {
                            &["home", "down", "down", "down", "down", "enter"]
                        }
                        "settings" | "playback" | "sync-settings" => &["cmd-,"],
                        "new" => &["cmd-n", "t", "e", "s", "t"],
                        "end" => &["end"],
                        "search" | "search-dismiss" => &["cmd-f"],
                        _ => &[],
                    };
                    for key in keys {
                        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
                    }
                }
                let credit = matches!(scenario.as_str(), "first-credit" | "second-credit");
                if matches!(frame, 5 | 6) || (credit && matches!(frame, 9 | 10)) {
                    let target = match scenario.as_str() {
                        "server-name" => Some((78., 733.)),
                        "order" => Some((306., 21.)),
                        "playback" => Some((105., 576.)),
                        "sync-settings" => Some((225., 536.)),
                        "player-link" => Some((352., 704.)),
                        "first-credit" if frame >= 9 => Some((547., 164.)),
                        "second-credit" if frame >= 9 => Some((678., 164.)),
                        "detail" | "scroll-album" | "album-thumb" | "first-credit"
                        | "second-credit" => Some((368., 145.)),
                        "artists" => Some((74., 102.)),
                        "playlist" | "reorder" | "insert-playlist" | "cancel-reorder"
                        | "track-menu" => Some((80., 222.)),
                        "toggle" => Some((1141., 706.)),
                        _ => None,
                    };
                    if let Some((x, y)) = target {
                        let position = point(px(x), px(y));
                        let button = MouseButton::Left;
                        let event = if frame == 5 || frame == 9 {
                            PlatformInput::MouseDown(MouseDownEvent {
                                button,
                                position,
                                click_count: 1,
                                ..Default::default()
                            })
                        } else {
                            PlatformInput::MouseUp(MouseUpEvent {
                                button,
                                position,
                                click_count: 1,
                                ..Default::default()
                            })
                        };
                        window.dispatch_event(event, app);
                    }
                }
                if frame == 9
                    && matches!(
                        scenario.as_str(),
                        "reorder" | "insert-playlist" | "cancel-reorder"
                    )
                {
                    // This scenario stages a real edit. Only use the disconnected fixture.
                    assert!(this.upgrade().unwrap().read(app).m.url == "http://127.0.0.1:1");
                    for key in ["home", "down", "shift-down"] {
                        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
                    }
                }
                if frame == 10 && scenario == "track-menu" {
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Right,
                            position: point(px(438.), px(372.)),
                            click_count: 1,
                            ..Default::default()
                        }),
                        app,
                    );
                }
                if frame == 10 && matches!(scenario.as_str(), "hover" | "hover-playlist") {
                    let position = if scenario == "hover" {
                        point(px(197.), px(185.))
                    } else {
                        point(px(128.), px(222.))
                    };
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            ..Default::default()
                        }),
                        app,
                    );
                }
                if frame == 14 && scenario == "cancel-reorder" {
                    window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), app);
                }
                let drag_frame = if delayed_drag {
                    frame.saturating_sub(4)
                } else {
                    frame
                };
                let gesture = match scenario.as_str() {
                    "insert-playlist" => Some(((94., 258.), (495., 539.))),
                    "reorder" => Some(((435., 374.), (495., 539.))),
                    "cancel-reorder" => Some(((435., 374.), (495., 665.))),
                    "queue-move" | "queue-block" => Some(((1025., 113.), (1035., 251.))),
                    "album-thumb" => Some(((1173., 122.), (1173., 744.))),
                    "enqueue" | "drag-preview" => Some(((430., 273.), (1030., 143.))),
                    "cover-drop" => Some(((368., 145.), (1030., 143.))),
                    "volume-drag" => Some(((1010., 704.), (1070., 704.))),
                    "seek-drag" => Some(((380., 738.), (652., 738.))),
                    _ => None,
                };
                if let Some((from, to)) = gesture {
                    drag(drag_frame, from, to, window, app);
                }
                if frame == 10 && scenario == "logout" {
                    this.update(app, |s, cx| {
                        s.m.act(super::A::Logout);
                        cx.notify()
                    })
                    .unwrap();
                }
                if frame == 10 && matches!(scenario.as_str(), "scroll-album" | "scroll-grid") {
                    this.upgrade()
                        .unwrap()
                        .read(app)
                        .scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.), px(-320.)));
                }
                window.draw(app).clear(app);
                let view = this.upgrade().unwrap();
                let s = view.read(app);
                if frame == 5 {
                    initial_queue = s.m.manual.len();
                }
                if frame == 9 && matches!(scenario.as_str(), "volume-drag" | "seek-drag") {
                    let i = usize::from(scenario == "volume-drag");
                    let fraction = s.ui.preview[i].expect("missing live slider preview");
                    assert!(
                        (0.42..0.82).contains(&fraction),
                        "incorrect live slider position {fraction}"
                    );
                }
                if drag_frame == 9 && gesture.is_some() {
                    window
                        .render_to_image()
                        .unwrap()
                        .save(format!("{path}.drag.png"))
                        .unwrap();
                }
                if frame == frames - 1 {
                    match scenario.as_str() {
                        "insert-playlist" => {
                            let added = s.m.entries[1].songs.len();
                            assert!(added > 0);
                            assert_eq!(s.m.selected.rows, (5..5 + added).collect());
                            assert_eq!(s.m.pending_changes.len(), 1);
                        }
                        "queue-block" => {
                            assert_eq!(s.m.manual.len(), 3);
                            for (i, index) in [2, 0, 1].into_iter().enumerate() {
                                assert_eq!(s.m.manual[i].id, s.m.item(index).unwrap().id);
                            }
                        }
                        "back-grid" => {
                            assert!(s.m.view == super::View::Albums);
                            assert!(
                                (s.scroll.0.borrow().base_handle.offset().y + px(875.)).abs()
                                    < px(1.)
                            );
                        }
                        "queue-move" => {
                            assert_eq!(s.m.manual.len(), 3);
                            assert_eq!(s.m.manual[2].id, s.m.item(0).unwrap().id);
                        }
                        "reorder" => {
                            assert_eq!(s.m.selected.rows, [3, 4].into());
                            assert_eq!(s.m.pending_changes.len(), 1);
                        }
                        "cancel-reorder" => {
                            assert!(s.m.pending_changes.is_empty());
                            assert!(s.scroll.0.borrow().base_handle.offset().y < px(0.));
                        }
                        "track-menu" => {
                            assert!(matches!(s.m.dialog, Some(super::Dialog::TrackMenu(..))))
                        }
                        "album-thumb" => {
                            let handle = &s.scroll.0.borrow().base_handle;
                            assert!(handle.max_offset().y > px(0.));
                            assert!((handle.max_offset().y + handle.offset().y).abs() <= px(2.));
                        }
                        "server-name" => assert!(s.m.dialog == Some(super::Dialog::Settings)),
                        "form" => {
                            assert!(s.m.form.fields[0].1 == "a" && s.m.form.fields[1].1 == "b");
                            assert!(s.m.form.fields[2].1.len() == 3);
                        }
                        "search-dismiss" => {
                            assert!(!s.m.search.focused);
                            assert!(s.ui.search.read(app).value().is_empty());
                        }
                        "search" => {
                            assert_eq!(s.m.search.text, "cloud");
                            assert!(s.m.selected.rows.is_empty());
                        }
                        "first-credit" | "second-credit" => {
                            let expected = if scenario == "first-credit" {
                                "The Projectionists"
                            } else {
                                "Ada Reel"
                            };
                            assert!(
                                matches!(&s.m.view,super::View::Artist{name,..} if name==expected)
                            );
                        }
                        "player-link" | "detail" => {
                            assert!(matches!(s.m.view, super::View::Album { .. }))
                        }
                        "volume-drag" => {
                            assert!(s.ui.preview[1].is_none());
                            assert!((0.42..0.82).contains(&s.m.volume));
                        }
                        "seek-drag" => {
                            assert!(s.ui.preview[0].is_none());
                            assert!(s.m.pos > s.m.duration * 0.4);
                        }
                        "cover-drop" | "drag-preview" => assert!(s.m.manual.len() > initial_queue),
                        "scroll-album" => {
                            assert!(s.scroll.0.borrow().base_handle.offset().y <= px(-320.))
                        }
                        _ => {}
                    }
                }
            })
            .unwrap();
        }
        cx.update(|window, app| {
            window.render_to_image().unwrap().save(path).unwrap();
            app.quit()
        })
        .unwrap();
    })
    .detach()
}

fn drag(frame: usize, from: (f32, f32), to: (f32, f32), window: &mut Window, cx: &mut App) {
    let start = point(px(from.0), px(from.1));
    let end = point(px(to.0), px(to.1));
    let button = MouseButton::Left;
    let event = match frame {
        6 => PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: start,
            click_count: 1,
            ..Default::default()
        }),
        7 | 8 => PlatformInput::MouseMove(MouseMoveEvent {
            pressed_button: Some(button),
            position: if frame == 7 {
                point(px(from.0 + 12.), px(from.1))
            } else {
                end
            },
            ..Default::default()
        }),
        11 => PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: end,
            click_count: 1,
            ..Default::default()
        }),
        _ => return,
    };
    window.dispatch_event(event, cx);
}
