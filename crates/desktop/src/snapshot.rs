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
    cx.spawn_in(window, async move |_, cx| {
        let frames = if scenario == "sync" { 160 } else { 15 };
        for frame in 0..frames {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            cx.update(|window, app| {
                if frame == 4 {
                    let keys: &[&str] = match scenario.as_str() {
                        "selection" | "enqueue" => &["home", "down", "down", "down", "shift-down"],
                        "play" => &["home", "down", "down", "down", "down", "enter"],
                        "settings" => &["cmd-,"],
                        "new" => &["cmd-n", "t", "e", "s", "t"],
                        "end" => &["end"],
                        "search" => &["cmd-f", "l", "o", "v", "e"],
                        _ => &[],
                    };
                    for key in keys {
                        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
                    }
                }
                if matches!(frame, 5 | 6) {
                    let target = match scenario.as_str() {
                        "detail" => Some((368., 145.)),
                        "artists" => Some((74., 102.)),
                        "playlist" => Some((80., 222.)),
                        "toggle" => Some((1141., 706.)),
                        _ => None,
                    };
                    if let Some((x, y)) = target {
                        let position = point(px(x), px(y));
                        let button = MouseButton::Left;
                        let event = if frame == 5 {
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
                if scenario == "enqueue" {
                    drag(frame, window, app)
                }
                window.draw(app).clear(app);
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

fn drag(frame: usize, window: &mut Window, cx: &mut App) {
    let start = point(px(430.), px(273.));
    let end = point(px(1030.), px(143.));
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
                point(px(460.), px(273.))
            } else {
                end
            },
            ..Default::default()
        }),
        9 => PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: end,
            click_count: 1,
            ..Default::default()
        }),
        _ => return,
    };
    window.dispatch_event(event, cx);
}
