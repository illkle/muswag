use super::*;

fn settle(rt: &mut Runtime<Music>) {
    for _ in 0..20 {
        rt.frame(0.016);
    }
}

fn partial(rt: &Runtime<Music>, k: &str) -> [f32; 4] {
    let (rect, alpha) = rt.presented(k).unwrap_or_else(|| panic!("missing {k}"));
    assert!(alpha > 0. && alpha < 1., "{k} {rect:?} {alpha}");
    rect
}

pub(super) fn drag(rt: &mut Runtime<Music>, k: &str, dx: f32) {
    let (x, y) = rt.find(k).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + dx * 0.5, y);
    draw(rt);
    rt.pointer_move(x + dx, y);
    draw(rt);
    rt.pointer_up(x + dx, y);
    draw(rt);
}

#[test]
fn dividers_follow_zoom_limits_and_cancel() {
    let mut rt = scene_size((1440., 960.));
    rt.update(|s, _| {
        s.m.prefs.queue_open = true;
        s.m.prefs.zoom_steps = 2;
    });
    draw(&mut rt);
    drag(&mut rt, "resize-sidebar", 24.);
    drag(&mut rt, "resize-queue", -36.);
    assert_eq!(rt.state.layout.get().nav, NAV + 20.);
    assert_eq!(rt.state.layout.get().queue, QUEUE + 30.);
    drag(&mut rt, "resize-sidebar", -100.);
    drag(&mut rt, "resize-queue", -100.);
    assert_eq!(rt.state.layout.get().nav, NAV_MIN);
    assert_eq!(rt.state.layout.get().queue, QUEUE_MAX);
    let (x, y) = rt.find("resize-queue").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 150., y);
    draw(&mut rt);
    assert_eq!(rt.state.layout.get().queue, QUEUE_MIN);
    key(&mut rt, Key::Escape, false, false);
    rt.pointer_up(x + 150., y);
    draw(&mut rt);
    assert_eq!(rt.state.layout.get().queue, QUEUE_MAX);
    rt.click("server");
    draw(&mut rt);
    drag(&mut rt, "resize-sidebar", 110.);
    assert_eq!(rt.state.layout.get().nav, NAV_MIN);
    key(&mut rt, Key::Escape, false, false);
    settle(&mut rt);
    drag(&mut rt, "resize-sidebar", 110.);
    assert_eq!(rt.state.layout.get().nav, NAV_MAX);
}

#[test]
fn settings_capture_input_above_the_library() {
    let mut rt = scene();
    let (x, y) = rt.find("sidebar-sync").unwrap();
    key(&mut rt, Key::Command(','), false, true);
    settle(&mut rt);
    assert_eq!(rt.state.m.settings, Some(Section::General));
    assert_eq!(rt.presented_focus_key(), Some("general"));
    key(&mut rt, Key::Tab, false, false);
    assert_eq!(rt.presented_focus_key(), Some("playback-settings"));
    key(&mut rt, Key::Command('r'), false, true);
    let [left, top, w, h] = rt.presented("settings-scroll").unwrap().0;
    rt.wheel(left + w / 2., top + h / 2., -180.);
    settle(&mut rt);
    assert!(rt.scroll_offset_f64("settings-scroll").unwrap().1 > 0.);
    assert_eq!(rt.scroll_offset_f64("viewport").unwrap().1, 0.);
    // Click through the dimmed margin where the sync button sits.
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.m.settings.is_none());
    assert!(!rt.state.m.sync.active());
    assert_eq!(rt.presented_focus_key(), Some("server"));
}

#[test]
fn narrow_window_keeps_library_usable() {
    let mut rt = scene_size((900., 600.));
    rt.update(|s, _| s.m.prefs.queue_open = true);
    draw(&mut rt);
    drag(&mut rt, "resize-queue", -90.);
    let l = rt.state.layout.get();
    assert_eq!(l.main, MAIN_MIN);
    assert_eq!(l.nav + l.queue + l.main, 900.);
    drag(&mut rt, "resize-sidebar", 50.);
    assert_eq!(rt.state.layout.get().main, MAIN_MIN);
    assert_eq!(rt.state.layout.get().queue, l.queue);
}

#[test]
fn only_queue_moves_and_reduced_motion_only_fades() {
    for reduced in [false, true] {
        let mut rt = scene();
        rt.set_system_reduced_motion(reduced);
        draw(&mut rt);
        rt.click("toggle");
        draw(&mut rt);
        let x = partial(&rt, "queue")[0];
        let main = rt.presented("library").unwrap().0;
        assert_eq!(main[2], WIDTH - NAV - QUEUE);
        settle(&mut rt);
        let at = rt.presented("queue").unwrap().0[0];
        assert_eq!(x > at, !reduced);
        assert_eq!(main, rt.presented("library").unwrap().0);
        rt.click("close-queue");
        draw(&mut rt);
        partial(&rt, "queue");
        assert_eq!(rt.presented("library").unwrap().0[2], WIDTH - NAV);
        settle(&mut rt);
        assert!(rt.presented("queue").is_none());
    }
}

#[test]
fn dialogs_keep_focus_and_shortcuts_are_instant() {
    let mut rt = scene();
    rt.click("create");
    draw(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("field-0"));
    partial(&rt, "overlay");
    let start = partial(&rt, "panel-Create");
    settle(&mut rt);
    let full = rt.presented("panel-Create").unwrap().0;
    assert!(start[2] < full[2]);
    rt.click("cancel");
    draw(&mut rt);
    partial(&rt, "overlay");
    assert!(partial(&rt, "panel-Create")[2] < full[2]);
    settle(&mut rt);
    key(&mut rt, Key::Command('n'), false, true);
    assert_eq!(rt.presented("panel-Create").unwrap().1, 1.);
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.presented("overlay").is_none());
}

#[test]
fn worker_error_enters_above_player_and_can_be_dismissed() {
    let mut rt = scene();
    rt.update(|s, tx| s.events(vec![Event::Error("Offline".into())], tx));
    draw(&mut rt);
    let start = partial(&rt, "error-message");
    settle(&mut rt);
    assert!(start[1] > rt.presented("error-message").unwrap().0[1]);
    rt.click("dismiss-error");
    draw(&mut rt);
    partial(&rt, "error-message");
    settle(&mut rt);
    assert!(rt.presented("error-message").is_none());
}

#[test]
fn anchored_menus_fade_and_escape_dismisses_immediately() {
    let mut rt = scene();
    rt.click("Albums");
    draw(&mut rt);
    rt.click("order");
    draw(&mut rt);
    partial(&rt, "panel-AlbumMenu");
    settle(&mut rt);
    rt.click("size-2");
    draw(&mut rt);
    partial(&rt, "panel-AlbumMenu");
    settle(&mut rt);
    rt.click("server");
    draw(&mut rt);
    rt.click("server-sync");
    draw(&mut rt);
    rt.click("interval-0");
    draw(&mut rt);
    partial(&rt, "settings-menu");
    key(&mut rt, Key::Escape, false, false);
    assert!(rt.presented("settings-menu").is_none());
}

#[test]
fn populated_queue_can_reverse_and_dividers_reset_on_double_click() {
    let mut rt = scene_with_long_queue();
    drag(&mut rt, "resize-queue", -44.);
    let w = rt.state.layout.get().queue;
    assert_eq!(w, QUEUE + 44.);
    rt.click("toggle");
    draw(&mut rt);
    partial(&rt, "queue");
    rt.click("toggle");
    draw(&mut rt);
    settle(&mut rt);
    assert_eq!(rt.presented("queue").unwrap().0[2], w);
    assert_eq!(rt.presented("q-1").unwrap().1, 1.);
    for _ in 0..2 {
        rt.click("resize-queue");
        draw(&mut rt);
    }
    assert_eq!(rt.state.layout.get().queue, QUEUE);
}

#[test]
fn blocked_drag_in_a_smaller_window_preserves_preferred_widths() {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.prefs.sidebar_width = NAV_MAX as u16;
        s.m.prefs.queue_width = QUEUE_MAX as u16;
        s.m.prefs.queue_open = true;
    });
    draw(&mut rt);
    rt.set_viewport((900., 600.), 1.);
    draw(&mut rt);
    assert_eq!(rt.state.layout.get().main, MAIN_MIN);
    let constrained = rt.state.layout.get().queue;
    assert!(constrained < QUEUE_MAX);
    drag(&mut rt, "resize-queue", -25.);
    assert_eq!(rt.state.layout.get().queue, constrained);
    assert_eq!(rt.state.m.prefs.queue_width, QUEUE_MAX as u16);
    rt.set_viewport((WIDTH, HEIGHT), 1.);
    draw(&mut rt);
    assert_eq!(rt.state.layout.get().nav, NAV_MAX);
    assert_eq!(rt.state.layout.get().queue, QUEUE_MAX);
}

fn playlist_scene() -> Runtime<Music> {
    let mut rt = scene();
    rt.update(|s, _| {
        s.m.entries = ["A", "B"]
            .map(|name| muswag_library::Playlist {
                id: name.into(),
                name: name.into(),
                ..Default::default()
            })
            .to_vec()
            .into();
    });
    draw(&mut rt);
    rt
}

fn drop_song(rt: &mut Runtime<Music>, playlist: &str) {
    let (x, y) = rt.find("row-0").unwrap();
    rt.pointer_down(x, y);
    let (x, y) = rt.find(playlist).unwrap();
    rt.pointer_move(x, y);
    draw(rt);
    assert!(rt.presented("playlist-drop").is_some());
    rt.pointer_up(x, y);
}

#[test]
fn playlist_confirmation_before_the_first_frame_is_visible() {
    let mut rt = playlist_scene();
    drop_song(&mut rt, "playlist-0");
    rt.update(|s, tx| s.events(vec![Event::PlaylistAppended("A".into())], tx));
    // A busy UI can also delay the first paint after the acknowledgement.
    rt.frame(0.1);
    let (rect, alpha) = rt.presented("playlist-added").unwrap();
    assert_eq!(rect, rt.presented("playlist-0").unwrap().0);
    assert!(alpha > 0.);
    settle(&mut rt);
    assert!(rt.presented("playlist-added").is_none());
}

#[test]
fn playlist_confirmations_follow_each_drop_independently() {
    let mut rt = playlist_scene();
    drop_song(&mut rt, "playlist-0");
    draw(&mut rt);
    drop_song(&mut rt, "playlist-1");
    draw(&mut rt);
    rt.update(|s, tx| s.events(vec![Event::PlaylistAppended("A".into())], tx));
    draw(&mut rt);
    let (rect, alpha) = rt.presented("playlist-added").unwrap();
    assert_eq!(rect, rt.presented("playlist-0").unwrap().0);
    assert!(alpha > 0.);
    rt.update(|s, tx| s.events(vec![Event::PlaylistAppended("B".into())], tx));
    draw(&mut rt);
    for i in 0..2 {
        let (rect, alpha) = rt
            .presented(&format!("playlist-{i}/playlist-added"))
            .unwrap();
        assert_eq!(rect, rt.presented(&format!("playlist-{i}")).unwrap().0);
        assert!(alpha > 0.);
    }
    settle(&mut rt);
    assert!(rt.presented("playlist-added").is_none());
}
