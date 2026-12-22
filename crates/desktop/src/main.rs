#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod commands;
mod context_menu;
mod drag;
mod library;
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
mod updates;
use drag::Source;
use rune::TextEdit;
use rune_kit_core::{ScrollBar, ScrollBarStyle};
// Bind visibility to the whole library, including the floating transport.
fn library_bar() -> ScrollBarStyle {
    bar_style().track_offset(TOP, 0.).hover_target()
}
fn bar_style() -> ScrollBarStyle {
    ScrollBarStyle::native(rgb(0x454545), rgb(QUIET))
        .inside()
        .webkit_parts(10., 3., 0.)
        .min_thumb(40.)
}
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
mod theme;
use theme::rgb;

use muswag::{Action as A, *};
use rune::{
    App, AppSpec, Color, Cursor, Cx, El, GrowthSpec, Key, KeyEvent, Phase, Pixels, ScrollSpec, Tx,
    col, el, row, text, tok::TextStyle,
};
#[derive(Clone)]
enum DropTarget {
    Queue(usize),
    Queued(u64),
    Row(usize),
    Playlist(String),
}

struct Music {
    icons: Icons<Pixels>,
    visible: bool,
    indicator: playing::Indicator,
    palettes: RefCell<palette::Palettes>,
    playing_rows: RefCell<HashMap<usize, bool>>,
    meter: Cell<bool>,
    m: Model<Pixels>,
    dragging: Option<(String, [f32; 2])>,
    marker: Option<[f32; 3]>,
    revision: u64,
    zoom: Cell<f32>,
    queue_selection: queue_panel::QueueSelection,
    shuffle_width: rune::Live<f32>,
    shuffle_opacity: rune::Live<f32>,
    target: Source,
    fields: Vec<TextEdit>,
    search: TextEdit,
    seeking: Option<(u64, f64)>,
    history: navigation::History,
    offset: Rc<Cell<rune::ScrollPos>>,
    queue_offset: Rc<Cell<rune::ScrollPos>>,
    queue_left: Cell<f32>,
    grid: Cell<(usize, f32)>,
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
                handle.update(move |s, tx| s.events(batch, tx));
            }
        });
        state
    }
    fn events(&mut self, batch: Vec<Event>, tx: &mut Tx) {
        use muswag_library::player::Update;
        tx.instant();
        let old = self.m.dialog;
        let previous_shuffle = self.m.shuffle;
        let had_source = self.m.queue_keys.len() > self.m.manual_len;
        let previous_track = self.m.now.as_ref().map(|item| item.key);
        let mut started_buffering = false;
        // A playback tick changes only the transport. Keep the cached list and its artwork priorities.
        if batch.iter().any(|e| {
            !matches!(
                e,
                Event::Position(..)
                    | Event::SeekHandled(..)
                    | Event::Player(Update::Position(_) | Update::CacheFill(_))
            )
        }) {
            self.refresh_library();
        }
        for event in batch {
            if self.meter.get()
                && let Event::Position(_, bands) = event
            {
                self.indicator.sample.set(Some((tx.clock(), bands)));
            }
            if let Event::Results(query, hits) = &event
                && !hits.is_empty()
                && query == &self.m.search.text
                && self.m.search.visible()
            {
                tx.scroll_to_instant("matches", 0., 0.);
            }
            let waiting = self.m.buffering || self.m.recovering;
            self.m.update(event, make);
            started_buffering |= !waiting && (self.m.buffering || self.m.recovering);
        }
        // A cache hit can start and finish loading in a single event batch.
        let track_changed = previous_track != self.m.now.as_ref().map(|item| item.key);
        if track_changed {
            self.indicator.new_track(self.m.playing);
        } else if started_buffering && self.m.playing {
            self.indicator.start_buffering(tx.clock());
        }
        self.refresh_inputs(old, tx);
        self.scroll(tx);
        // Animate the replacement only when the worker delivers the new order.
        if self.m.prefs.queue_open
            && had_source
            && !track_changed
            && previous_shuffle != self.m.shuffle
        {
            tx.animated();
        }
    }
    fn refresh_library(&mut self) {
        self.revision += 1;
        self.m.begin_frame(drop);
    }
    fn from_model(m: Model<Pixels>, handle: rune::AppHandle<Self>) -> Self {
        Self {
            m,
            handle,
            history: Default::default(),
            offset: Default::default(),
            queue_offset: Default::default(),
            queue_left: Default::default(),
            grid: Cell::new((1, 224.)),
            updates: updates::Status::Local,
            queue_selection: Default::default(),
            shuffle_width: rune::Live::new(0.),
            shuffle_opacity: rune::Live::new(0.),
            target: Source::Rows(0),
            fields: vec![],
            search: TextEdit::new(""),
            seeking: None,
            icons: Icons::new(make),
            visible: true,
            indicator: Default::default(),
            palettes: Default::default(),
            playing_rows: RefCell::default(),
            meter: Cell::new(false),
            dragging: None,
            marker: None,
            zoom: Cell::new(1.),
            revision: 0,
        }
    }
    fn scroll(&mut self, tx: &mut Tx) {
        self.navigate(tx);
        // Keep the destination until its viewport exists, including a history
        // entry whose cached first page was evicted.
        if self.m.loading && self.m.total == 0 {
            return;
        }
        if let Some(i) = self.m.scroll.take() {
            if i == 0 {
                tx.scroll_to_instant("viewport", 0., 0.)
            } else {
                tx.scroll_center_unless_visible_in_instant(
                    "viewport",
                    if matches!(self.m.view, View::Discography { .. }) {
                        format!("release-row-{i}")
                    } else if self.m.view.album_grid() {
                        format!("tile-{i}")
                    } else {
                        format!("row-{i}")
                    },
                )
            }
        }
    }
    fn act(&mut self, a: A, tx: &mut Tx) {
        tx.instant();
        self.refresh_library();
        let search = matches!(a, A::FocusSearch | A::ClearSearch);
        if !search && self.m.search.focused {
            tx.blur();
        }
        if matches!(
            a,
            A::Open(..)
                | A::Back
                | A::Forward
                | A::ShowQueue
                | A::FocusSearch
                | A::ClearQueue
                | A::RemoveQueued(_)
        ) {
            self.queue_selection.clear();
        }
        let old = self.m.dialog;
        if matches!(old, Some(Dialog::TrackMenu(..) | Dialog::SidebarMenu(..))) {
            self.m.dialog = None;
        }
        self.panel_action(a, tx);
        self.refresh_inputs(old, tx);
        if search {
            tx.focus("search", false);
        }
        self.scroll(tx)
    }
    fn key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        // Keep keyboard navigation as immediate as pointer navigation. Animating
        // a replaced virtual list can leave Rune with stale layout nodes.
        tx.instant();
        let cmd = e.mods.cmd || matches!(e.key, Key::Command(_));
        if matches!(e.key, Key::Command('q')) {
            tx.quit();
            return true;
        }
        self.refresh_library();
        if e.key == Key::Function(10)
            && e.mods.shift
            && self.m.dialog.is_none()
            && !self.m.search.focused
        {
            let at = self.m.selected.cursor.unwrap_or(0);
            let source = if let Some(key) = self.queue_selection.cursor {
                Source::Queued(key)
            } else if self.m.total > at {
                Source::Rows(at)
            } else {
                return false;
            };
            self.open_menu(
                source,
                rune::PointerPress {
                    x: NAV + 60.,
                    y: 180.,
                },
                tx,
            );
            return true;
        }
        let mut buf = [0; 4];
        let key: &str = match &e.key {
            Key::Text(s) => s.as_str(),
            Key::Command(c) => c.encode_utf8(&mut buf),
            Key::Delete => "delete",
            Key::Left => "left",
            Key::Right => "right",
            Key::Up => "up",
            Key::Down => "down",
            Key::Enter => "enter",
            Key::Escape => "escape",
            Key::Home => "home",
            Key::End => "end",
            Key::PageDown => "pagedown",
            Key::PageUp => "pageup",
            Key::Backspace => "backspace",
            _ => return false,
        };
        if self.m.dialog.is_none() && cmd && key == "f" {
            self.act(A::FocusSearch, tx);
            return true;
        }
        if self.m.dialog.is_some() {
            if key == "escape" {
                self.act(A::Cancel, tx);
                return true;
            }
            return false;
        }
        if cmd && matches!(key, "+" | "=" | "-" | "0") {
            self.m.change_zoom(match key {
                "0" => 0,
                "-" => -1,
                _ => 1,
            });
            return true;
        }
        if !self.m.search.focused && self.queue_key(key, e.mods.shift, cmd, tx) {
            return true;
        }
        let was_searching = self.m.search.focused;
        let pos = self.offset.get();
        let (offset, height) = (pos.offset[1], pos.viewport[1] - TOP);
        let handled = self.album_key(key, e.mods.shift, cmd)
            || self.m.key_in_view(
                key,
                e.mods.shift,
                cmd,
                ((offset - if self.m.detail.is_some() { 264. } else { 76. }) / ROW).ceil() as usize,
                (((height - PLAYER) / ROW) as usize).max(1),
            );
        self.refresh_inputs(None, tx);
        if was_searching && !self.m.search.focused {
            tx.blur();
        }
        if let Some(i) = self.m.search.cursor {
            tx.scroll_into_view(format!("hit-{i}"))
        }
        self.scroll(tx);
        handled
    }
    fn icon(&self, i: Icon, c: u32) -> El {
        el().size(16., 16.)
            .pixels_fit(&self.icons.get(i, theme::color(c)), rune::SurfaceFit::Fill)
    }
    fn art(&self, it: &Item, n: f32) -> El {
        let d = el()
            .size(n, n)
            .radius(if it.portrait { n / 2. } else { 4. })
            .fill(rgb(SELECT))
            .center();
        if let Some(pic) = self.m.artwork(it, n > 60.) {
            d.pixels_fit(pic, rune::SurfaceFit::Fill)
        } else if !self.m.cover_id(it).is_empty() && !self.m.cover_failed(it) {
            d
        } else if n >= 100. && !it.portrait {
            col()
                .size(n, n)
                .radius(4.)
                .fill(rgb(SELECT))
                .padding(n * 0.08)
                .justify_end()
                .child(weight(
                    if it.album.is_empty() {
                        &it.title
                    } else {
                        &it.album
                    },
                    (n * 0.11).max(14.),
                    NAV_INK,
                    600.,
                ))
                .child(label(&it.artist, (n * 0.065).max(12.), DIM))
        } else {
            d.border(1., rgb(0x3c3c3c))
                .child(weight(it.initial(), 18., DIM, 600.))
        }
    }
    fn top(&self, l: Layout) -> El {
        let m = &self.m;
        let input = rune::text_input(&self.search, TextStyle::new(14., 400.))
            .key("search")
            .label("Search")
            .placeholder("Search", rgb(DIM))
            .color(rgb(INK))
            .single_line()
            .h(24.)
            .py(3.)
            .grow(1.)
            .min_w(0.)
            .on_edit(|s: &mut Self| &mut s.search)
            .on_input_change(|s: &mut Self, tx: &mut Tx| {
                tx.instant();
                s.m.search_changed(s.search.text.to_string())
            })
            .on_focus_change(|s: &mut Self, focused, tx| {
                tx.instant();
                s.m.search.focused = focused;
            });
        let search = line()
            // Route presses on the icon, hint and padding to the inner editor.
            .role("textbox")
            .size(l.search, 34.)
            .gap(8.)
            .px(13.)
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(if m.search.focused { TRACK } else { BORDER }))
            .child(self.icon(MagnifyingGlass, DIM).key("search-icon"))
            .child(input)
            .child(if m.search.text.is_empty() {
                label(
                    if cfg!(target_os = "macos") {
                        "⌘F"
                    } else {
                        "Ctrl F"
                    },
                    12.,
                    DIM,
                )
            } else {
                click("clear", A::ClearSearch).child(self.icon(X, DIM))
            });
        let mut top = line()
            .key("top-bar")
            .absolute(0., 0.)
            .w(l.main)
            .h(TOP)
            .pt(2.)
            .window_drag()
            .wheel_passes_below()
            .justify_center()
            .gradient(rgb(BG), rgb(BG).alpha(0.))
            .child(search);
        if m.view == View::Albums {
            let (order, icon) = m.album_control();
            let compact = (l.main - l.search) / 2. < 176.;
            let split = !compact && m.prefs.album_order != "added";
            let mut button = click("order", A::AlbumMenu)
                .corners(if split { [10., 0., 0., 10.] } else { [10.; 4] })
                .h(32.)
                .center()
                .child(self.icon(SlidersHorizontal, DIM));
            if !compact {
                button = button.px(11.).gap(6.).child(weight(order, 14., DIM, 500.));
            } else {
                button = button.w(34.);
            }
            let mut controls = line()
                .absolute(8., 5.)
                .padding(1.)
                .h(34.)
                .radius(11.)
                .fill(rgb(PANEL))
                .border(1., rgb(BORDER))
                .child(button);
            if split {
                let reverse = match m.prefs.album_order.as_str() {
                    "year-desc" => "year",
                    "artist" => "artist-desc",
                    "artist-desc" => "artist",
                    _ => "year-desc",
                };
                controls = controls.child(el().size(1., 32.).fill(rgb(TRACK))).child(
                    click("reverse", A::AlbumOrder(reverse))
                        .label("Reverse sort order")
                        .corners([0., 10., 10., 0.])
                        .size(32., 32.)
                        .center()
                        .child(self.icon(icon, DIM)),
                );
            }
            top = top.child(controls.key("album-order-controls"));
        }
        top
    }
    fn results(&self, l: Layout) -> El {
        let search = &self.m.search;
        let mut list = col().key("matches").grow(1.).scroll(ScrollSpec::default());
        for (i, (item, view)) in search.hits.iter().enumerate() {
            let hit = click(format!("hit-{i}"), A::Open(view.clone()))
                .preserve_focus_on_press(true)
                .disabled(!search.current())
                .h(ROW)
                .px(8.)
                .gap(10.)
                .child(self.art(item, 40.))
                .child(info(item, false).w(l.search - 76.));
            list = list.child(if search.cursor == Some(i) {
                hit.fill(rgb(SELECT))
            } else {
                hit
            });
        }
        if search.hits.is_empty() {
            list = line()
                .h(ROW)
                .px(8.)
                .child(label("No results", 14., DIM).key("no-results"));
        }
        col()
            .key("results")
            // Consume presses on empty space before they reach a tile or row underneath.
            .preserve_focus_on_press(true)
            .on_press(|_: &mut Self| {})
            .role("group")
            .absolute((l.main - l.search) / 2., 41.)
            .size(l.search, search.height())
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER))
            .padding(5.)
            .child(list)
    }
    fn set_meter(&self, enabled: bool) {
        if self.meter.replace(enabled) != enabled {
            self.m.set_meter_visible(enabled);
            if !enabled {
                self.indicator.sample.set(None);
            }
        }
    }

    fn visibility(&mut self, visible: bool, _: &mut Tx) {
        self.visible = visible;
        // A hidden window might never get another frame.
        if !visible {
            self.indicator.suspend(self.m.playing);
            self.set_meter(false);
        }
    }

    fn view(&self, cx: &mut Cx<Self>) -> El {
        theme::update(self.m.prefs.theme, cx.system_dark());
        let (width, h) = cx.window_size();
        let m = &self.m;
        let zoom = (1. + m.prefs.zoom_steps as f32 * 0.1)
            .min(width / (NAV + 356. + if m.prefs.queue_open { QUEUE } else { 0. }))
            .min(h / 540.);
        self.zoom.set(zoom);
        let (width, h) = (width / zoom, h / zoom);
        let l = m.layout(width);
        self.grid.set((l.cols, l.tile + 44.));
        self.queue_left.set(NAV + l.main);
        let albums = m.view == View::Albums;
        let mut library = col().key("library").w(l.main).scroll_bar_hover("viewport");
        let show_glow = m.now.is_some() && cx.is_shader_ready(&playing::SHADER);
        let running =
            show_glow && !cx.is_reduced_motion() && (m.playing || !self.indicator.paused());
        self.indicator.running.set(running);
        // Virtual rows can unmount without a final on_visible(false). Watch
        // their keys too, including duplicate occurrences in playlists.
        let mut showing = false;
        self.playing_rows.borrow_mut().retain(|i, laid_out| {
            let present = cx
                .window_layout_with(&format!("playing-wave-{i}"), move |[_, y, _, height]| {
                    (TOP..h - PLAYER).contains(&(y + height / 2.))
                });
            // The first layout read can resolve one commit after on_visible.
            if let Some(visible) = present {
                *laid_out = true;
                showing |= visible;
                true
            } else {
                !*laid_out
            }
        });
        // Rune suspends drawing covered windows. Keep the shader mounted and
        // use window visibility only to suspend the separate mpv filter.
        self.set_meter(
            self.visible
                && running
                && showing
                && m.meter_available
                && m.playing
                && !m.buffering
                && !m.recovering,
        );
        let version = (
            show_glow,
            running,
            self.revision,
            m.generation,
            l.main.to_bits(),
            h.to_bits(),
            theme::color(INK),
        );
        let content = rune::memo("library-content", version, || {
            if matches!(m.view, View::Discography { .. }) {
                self.discography(l, show_glow)
            } else if matches!(m.view, View::Artist { .. }) {
                self.artist_page(l)
            } else {
                let mut content = col().grow(1.).min_h(0.);
                let heading = if albums || m.view == View::Artists {
                    el().h(0.)
                } else {
                    self.heading(l)
                };

                if m.total > 0 {
                    let list = col().key("items").w_full().growth(GrowthSpec::default());
                    let body = if albums {
                        list.virtual_grid(
                            m.total + l.cols,
                            (l.tile, l.tile + 44.),
                            |_: &Self, i| format!("tile-{i}").into(),
                            move |s, i| s.tile(i, l.tile),
                        )
                    } else {
                        list.virtual_rows(
                            m.total + 2,
                            ROW,
                            |_: &Self, i| format!("row-{i}").into(),
                            move |s, i| s.track(i, l, show_glow),
                        )
                    }
                    .virtual_rows_version(m.generation);
                    content = content.child(
                        col()
                            .key("viewport")
                            .grow(1.)
                            .min_h(0.)
                            .scroll(ScrollSpec::default())
                            .scroll_margin(PLAYER)
                            .on_scroll_offset({
                                let offset = self.offset.clone();
                                move |p| offset.set(p)
                            })
                            .pl(8.)
                            .pr(if albums { 24. } else { 18. })
                            .child(el().h(TOP))
                            .child(heading)
                            .child(body)
                            .scroll_bar_styled(library_bar()),
                    )
                } else {
                    content = content
                        .pt(TOP)
                        .pl(8.)
                        .pr(18.)
                        .child(heading)
                        .child(label(m.status(), 14., DIM).key("status").padding(8.))
                }
                content
            }
        });
        library = library
            .child(content)
            .child(self.top(l))
            .child(self.player(l, h));
        if m.search.visible() {
            library = library.child(self.results(l))
        }
        if !m.error.is_empty() && m.total > 0 {
            library = library.child(
                label(&m.error, 14., INK)
                    .absolute(16., h - 128.)
                    .padding(8.)
                    .fill(rgb(SELECT))
                    .radius(6.),
            )
        }
        let app = row()
            .key("root")
            .size(width, h)
            .origin(0., 0.)
            .scale(zoom)
            .fill(rgb(BG))
            .child(self.sidebar())
            .child(library);
        let app = if m.prefs.queue_open {
            app.child(self.queue(cx.is_reduced_motion()))
        } else {
            app
        };
        let app = if let Some([x, y, w]) = self.marker {
            app.child(
                el().absolute(x / zoom, y / zoom - 1.)
                    .size(w / zoom, 2.)
                    .fill(rgb(ACCENT)),
            )
        } else {
            app
        };
        let app = if let Some((title, [x, y])) = &self.dragging {
            let y = y / zoom;
            app.child(
                label(title, 14., INK)
                    .key("drag-preview")
                    .absolute(
                        (x / zoom + 12.).min(width - 254.),
                        if y + 52. > h { y - 48. } else { y + 12. },
                    )
                    .max_w(248.)
                    .px(12.)
                    .py(8.)
                    .radius(6.)
                    .fill(rgb(SELECT))
                    .border(1., rgb(TRACK)),
            )
        } else {
            app
        };
        if let Some(dialog) = m.dialog {
            app.child(self.panel(dialog, width, h))
        } else {
            app
        }
    }
}
use Icon::*;
fn line() -> El {
    row().items_center()
}
fn weight(t: impl Into<String>, size: f32, c: u32, weight: f32) -> El {
    let mut font = TextStyle::new(size, weight);
    font.line_height = if size == 12. { 16. } else { size + 6. };
    text(t.into()).font(font).color(rgb(c)).truncate()
}
fn label(t: impl Into<String>, size: f32, c: u32) -> El {
    weight(t, size, c, 400.)
}
fn right(t: impl Into<String>, w: f32) -> El {
    line().w(w).justify_end().child(label(t, 12., DIM))
}
fn row_title(name: &str, playing: bool) -> El {
    weight(name, 14., INK, if playing { 550. } else { 400. })
}
fn row_metadata(playing: bool) -> u32 {
    if playing { theme::ROW_TEXT } else { DIM }
}
fn row_time(time: &str, playing: bool) -> El {
    line()
        .w(48.)
        .justify_end()
        .child(label(time, 12., row_metadata(playing)))
}
fn link(name: &str, id: &str, artist: bool, size: f32, color: u32) -> El {
    let entry = label(name, size, color).min_w(0.).shrink();
    if id.is_empty() {
        return entry;
    }
    let target = if artist {
        View::Artist {
            id: id.into(),
            name: name.into(),
        }
    } else {
        View::Album {
            id: id.into(),
            name: name.into(),
        }
    };
    line()
        .hover_group()
        .label(name)
        .min_w(0.)
        .shrink()
        .child(entry.group_color(rgb(INK)))
        .child(
            el().key("link-underline")
                .absolute(0., size + 2.)
                .w_full()
                .h(1.)
                .fill(rgb(INK))
                .group_opacity(0., 1.),
        )
        .role("link")
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut Music, tx: &mut Tx| s.act(A::Open(target.clone()), tx))
}
fn credits(it: &Item, size: f32) -> El {
    row_credits(it, size, DIM)
}
fn row_credits(it: &Item, size: f32, color: u32) -> El {
    let mut row = line().min_w(0.);
    if it.credits.is_empty() {
        return row.child(
            link(&it.artist, &it.artist_id, true, size, color)
                .key(format!("artist-0-{}", it.artist_id)),
        );
    }
    for (i, (id, name)) in it.credits.iter().enumerate() {
        if i != 0 {
            row = row.child(label(", ", size, color).key(format!("comma-{i}")))
        }
        row = row.child(link(name, id, true, size, color).key(format!("artist-{i}-{id}")))
    }
    row
}
fn track_info(it: &Item, active: bool) -> El {
    col()
        .min_w(0.)
        .child(row_title(&it.title, active))
        .child(row_credits(it, 12., row_metadata(active)))
}
fn info(it: &Item, active: bool) -> El {
    col()
        .min_w(0.)
        .child(row_title(&it.title, active))
        .child(label(&it.artist, 12., DIM))
}
fn primary(node: El) -> El {
    node.fill(rgb(PRIMARY))
        .hover_fill(rgb(theme::PRIMARY_HOVER))
        .press_fill(rgb(theme::PRIMARY_PRESS))
}
fn secondary(node: El) -> El {
    node.fill(rgb(SELECT))
        .hover_fill(rgb(TRACK))
        .press_fill(rgb(BORDER))
}
fn click(key: impl Into<String>, a: A) -> El {
    let node = line().key(key.into()).role("button").focusable(true);
    let node = if let Some(hint) = commands::hint(&a) {
        node.help(hint).label(hint)
    } else {
        node
    };
    node.radius(7.)
        .cursor(Cursor::Pointer)
        .hover_fill(rgb(HOVER))
        .on_press(move |s: &mut Music, tx: &mut Tx| s.act(a.clone(), tx))
}
fn desktop_app() -> App<Music> {
    let app = App::new(AppSpec {
        poll: Some(Music::poll_indicator),
        min_size: Some((900., 600.)),
        ..AppSpec::new("muswag", (WIDTH, HEIGHT), || unreachable!(), Music::view)
    });
    commands::menus(app)
        .chrome(rune::Chrome {
            // Align the native buttons with the sidebar icons and history arrows.
            traffic_lights: Some((16., 17.)),
            drag_regions: true,
            ..Default::default()
        })
        .recover_panics(true)
        .capture_panic_location(true)
}
fn main() {
    let app = desktop_app();
    let handle = app.handle();
    app.prewarm_shaders([playing::SHADER.clone()])
        .init(move || Music::new(handle))
        .on_visibility(Music::visibility)
        .on_key_capture(Music::key)
        .on_quit(Music::install_on_quit)
        .run();
}
