#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod commands;
mod context_menu;
mod credits;
mod drag;
mod input;
mod library;
mod motion;
mod navigation;
mod palette;
mod panel;
mod player;
mod playing;
mod popovers;
mod preferences;
mod queue_panel;
#[cfg(all(test, feature = "snap"))]
mod scene_tests;
mod sidebar;
mod theme;
mod top_bar;
mod updates;
mod widgets;
mod window;
#[cfg(windows)]
mod windows;

use credits::{Credits, row_credits};
use drag::{DropTarget, Source};
use muswag::{Action as A, Icon::*, *};
use rune::{
    App, AppSpec, Color, Cursor, Cx, El, GrowthSpec, Key, KeyEvent, Phase, Pixels, ScrollSpec,
    TextEdit, Tx, col, el, row, text, tok::TextStyle,
};
use rune_kit_core::ScrollBar;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use theme::rgb;
use widgets::*;

struct Music {
    icons: Icons<Pixels>,
    visible: bool,
    indicator: playing::Indicator,
    playhead: player::Playhead,
    seek_bar: player::SeekBar,
    palettes: RefCell<palette::Palettes>,
    playing_rows: RefCell<HashMap<usize, bool>>,
    meter: Cell<bool>,
    m: Model<Pixels>,
    dragging: Option<drag::Drag>,
    marker: Option<[f32; 3]>,
    revision: u64,
    library_dirty: Cell<bool>,
    zoom: Cell<f32>,
    queue_selection: queue_panel::QueueSelection,
    shuffle_width: rune::Live<f32>,
    shuffle_opacity: rune::Live<f32>,
    filter_offset: rune::Live<[f32; 2]>,
    filter_width: rune::Live<f32>,
    filter_kind: Cell<Option<Media>>,
    target: context_menu::Target,
    playlist_menu: Option<context_menu::PlaylistMenu>,
    fields: Vec<TextEdit>,
    pending_setting: Option<NumericSetting>,
    pending_badge: sidebar::PendingBadge,
    playlist_feedback: HashMap<String, f64>,
    removal_feedback: Option<(String, bool, f64)>,
    settings_menu: Option<preferences::Menu>,
    credit_menu: Option<Credits>,
    custom_intervals: std::collections::HashSet<NumericSetting>,
    search: TextEdit,
    history: navigation::History,
    offset: Rc<Cell<rune::ScrollPos>>,
    home_offsets: [f32; 2],
    queue_offset: Rc<Cell<rune::ScrollPos>>,
    layout: Cell<Layout>,
    updates: updates::Status,
    handle: rune::AppHandle<Self>,
}
fn make(pic: RgbaImage) -> Pixels {
    Pixels::from_rgba(pic.width(), pic.height(), pic.into_raw())
}
impl Music {
    fn new(handle: rune::AppHandle<Self>) -> Self {
        let (m, events) = Model::new();
        let mut state = Self::from_model(m, handle.clone());
        state.check_updates();
        std::thread::spawn(move || {
            while let Ok(event) = events.recv_blocking() {
                let batch: Vec<_> = std::iter::once(event)
                    .chain(std::iter::from_fn(|| events.try_recv().ok()))
                    .collect();
                handle.update_if(move |s, tx| s.worker_update(batch, tx));
            }
        });
        state
    }
    fn from_model(m: Model<Pixels>, handle: rune::AppHandle<Self>) -> Self {
        Self {
            m,
            handle,
            history: Default::default(),
            offset: Default::default(),
            home_offsets: Default::default(),
            queue_offset: Default::default(),
            layout: Cell::new(Layout::new(WIDTH, false, false)),
            updates: updates::Status::Local,
            queue_selection: Default::default(),
            shuffle_width: rune::Live::new(0.),
            shuffle_opacity: rune::Live::new(0.),
            filter_offset: rune::Live::new([0., 0.]),
            filter_width: rune::Live::new(0.),
            filter_kind: Cell::new(None),
            target: Source::Rows(0).into(),
            playlist_menu: None,
            fields: vec![],
            pending_setting: None,
            pending_badge: Default::default(),
            playlist_feedback: HashMap::new(),
            removal_feedback: None,
            settings_menu: None,
            credit_menu: None,
            custom_intervals: Default::default(),
            search: TextEdit::new(""),
            icons: Icons::new(make),
            visible: true,
            indicator: Default::default(),
            playhead: Default::default(),
            seek_bar: Default::default(),
            palettes: Default::default(),
            playing_rows: RefCell::default(),
            meter: Cell::new(false),
            dragging: None,
            marker: None,
            zoom: Cell::new(1.),
            revision: 0,
            library_dirty: Cell::new(false),
        }
    }
}

fn desktop_app() -> App<Music> {
    let app = App::new(AppSpec {
        poll: Some(|s: &mut Music, now, tx| {
            let count = s.playlist_feedback.len();
            s.playlist_feedback.retain(|_, until| now < *until);
            let fading = count != s.playlist_feedback.len();
            if fading {
                motion::animate(tx);
            }
            let badge_changed = s.pending_badge.poll(now);
            let expired = s
                .removal_feedback
                .take_if(|(_, _, until)| now >= *until)
                .is_some();
            s.poll(now, tx) || badge_changed || fading || expired
        }),
        min_size: Some((900., 600.)),
        ..AppSpec::new("muswag", (WIDTH, HEIGHT), || unreachable!(), Music::view)
    });
    // Overlay the Windows caption buttons on our own header. This also
    // prevents Rune from attaching a separate Win32 menu bar.
    #[cfg(windows)]
    let app = {
        let handle = app.handle();
        app.titlebar(rune::Titlebar::new(TOP))
            .media_keys()
            .on_ready(move |window| windows::listen(window, handle.clone()))
    };
    commands::menus(app)
        .chrome(rune::Chrome {
            // Align the native buttons with the sidebar icons and history arrows.
            traffic_lights: Some((16., 17.)),
            drag_regions: true,
            ..Default::default()
        })
        .recover_panics(true)
        .capture_panic_location(true)
        .on_quit(|s, tx| {
            s.flush_setting();
            s.install_on_quit(tx);
        })
        // Rune's fast exit skips destructors. Allow the worker to release the
        // profile after saving, but don't leave a hung player blocking exit.
        .on_quit_cleanup(std::time::Duration::from_secs(5), |s, cleanup, _| {
            s.m.shutdown(move || cleanup.finish());
        })
}
fn main() {
    // Exit before initializing Rune, playback, updates or the session lock.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|s| s == "--build-search-index") {
        let Some(path) = args.next() else {
            std::process::exit(2)
        };
        if muswag_library::Library::build_search_index(path.as_ref()).is_err() {
            std::process::exit(1);
        }
        return;
    }
    // Use the same icon group as Explorer for the taskbar and Alt+Tab.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    let app = desktop_app();
    let handle = app.handle();
    app.prewarm_shaders([playing::SHADER.clone()])
        .init(move || Music::new(handle))
        .on_visibility(Music::visibility)
        .on_key_capture(Music::key)
        .run();
}
