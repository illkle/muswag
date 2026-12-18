#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod commands;
mod context_menu;
mod drag;
mod library;
mod navigation;
mod panel;
mod panes;
mod player;
mod queue_panel;
mod sidebar;
use context_menu::Target;
#[cfg(all(test, feature = "snap"))]
mod scene_tests;
#[cfg(feature = "snap")]
mod snapshot;
mod theme;
mod updates;
mod widgets;
use drag::{Drag, DropList, Source, preview};
use gpui::{
    App, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight, RenderImage, ScrollStrategy,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions, div, img, prelude::*, size,
    uniform_list,
};
use gpui_kit::TestSupportExt;
use muswag::{Action as A, *};
use std::sync::Arc;
use theme::rgb;

const HERO_HEIGHT: f32 = 228.;
const COLUMN_HEADER: f32 = 36.;
const DETAIL_HEADER: f32 = HERO_HEIGHT + COLUMN_HEADER;

struct Music {
    updates: updates::Status,
    ui: widgets::Widgets,
    panes: panes::Panes,
    history: navigation::History,
    grid: (usize, f32),
    icons: Icons<Arc<RenderImage>>,
    m: Model<Arc<RenderImage>>,
    focus: FocusHandle,
    modal_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    artists_scroll: UniformListScrollHandle,
    queue_scroll: UniformListScrollHandle,
    queue_selection: queue_panel::QueueSelection,
    menu_target: Target,
    sidebar_target: Option<String>,
    discography_list: gpui::ListState,
    discography_generation: u64,
    hit_scroll: gpui::ScrollHandle,
    list_drag: Option<(u64, bool)>,
}
fn px(n: f32) -> gpui::Pixels {
    gpui::px(n * theme::zoom())
}
fn logical(p: gpui::Pixels) -> f32 {
    f32::from(p) / theme::zoom()
}
fn line() -> Div {
    div().flex().flex_row().items_center()
}
fn stack() -> Div {
    div().flex().flex_col().min_w_0()
}
fn label(t: impl Into<String>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(if size == 12. { 16. } else { size + 6. }))
        .text_color(rgb(color))
        .truncate()
        .child(t.into())
}
use Icon::*;
type Ctx<'a> = Context<'a, Music>;
fn scrollbar(handle: &UniformListScrollHandle, id: &'static str) -> impl IntoElement {
    use gpui_kit::base::{Scrollbar, ScrollbarMode};
    div().absolute().inset_0().child(
        Scrollbar::vertical(handle)
            .id(id)
            .mode(ScrollbarMode::Always)
            .viewport_from_layout()
            .styles(|v| {
                v.thumb(|t| {
                    t.bg(rgb(0x454545))
                        .width(px(5.))
                        .inset(px(3.))
                        .radius(px(4.))
                })
                .thumb_hover(|t| t.bg(rgb(QUIET)).radius(px(4.)))
                .thumb_active(|t| t.bg(rgb(DIM)).radius(px(4.)))
            }),
    )
}
fn title_drag() -> Div {
    div()
        .block_mouse_except_scroll()
        .on_mouse_down(gpui::MouseButton::Left, |event, window, cx| {
            cx.stop_propagation();
            if event.click_count == 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        })
}
fn fade(color: u32) -> gpui::Background {
    let start = rgb(color);
    gpui::linear_gradient(
        180.,
        gpui::linear_color_stop(start, 0.),
        gpui::linear_color_stop(gpui::Rgba { a: 0., ..start }, 1.),
    )
}
type Control = gpui_kit::base::ObservedElement<gpui::Stateful<Div>>;
fn click(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> Control {
    control(cx, id, a).hover(|d| d.bg(rgb(SELECT)))
}
fn sidebar_button(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> Control {
    control(cx, id, a)
        .group("sidebar-button")
        .hover(|d| d.bg(rgb(PANEL)))
}
fn primary(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> Control {
    control(cx, id, a)
        .bg(rgb(PRIMARY))
        .hover(|d| d.opacity(0.88))
}
fn control(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> Control {
    let hint = commands::hint(&a);
    line()
        .id(id)
        .test_support()
        .when(!matches!(a, A::FocusSearch), |v| {
            v.role(gpui::Role::Button)
                .tab_index(0)
                .focus_visible(|c| c.border_1().border_color(rgb(ACCENT)))
        })
        .when_some(hint, |v, text| {
            v.aria_label(text)
                .tooltip(move |_, cx| cx.new(|_| commands::Hint(text)).into())
        })
        .cursor_pointer()
        .flex_shrink_0()
        .rounded(px(7.))
        .on_click(cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            s.action(a.clone(), w, cx);
        }))
}
fn info(it: &Item, active: bool) -> Div {
    stack()
        .min_w_0()
        .flex_1()
        .child(label(&it.title, 14., if active { ACCENT } else { INK }))
        .child(label(&it.artist, 12., DIM))
}
impl Music {
    fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        mut m: Model<Arc<RenderImage>>,
        rx: async_channel::Receiver<Event>,
    ) -> Self {
        fn icon_image(mut image: RgbaImage) -> Arc<RenderImage> {
            // GPUI's Metal atlas expects BGRA.
            for p in image.pixels_mut() {
                p.0.swap(0, 2);
            }
            Arc::new(RenderImage::new([Frame::new(image)]))
        }
        #[cfg(feature = "snap")]
        snapshot::schedule(w, cx);
        // Apply already available library data before the very first render.
        while let Ok(event) = rx.try_recv() {
            Self::apply_event(&mut m, event, cx);
        }
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        let mut player_only = true;
                        for e in
                            std::iter::once(event).chain(std::iter::from_fn(|| rx.try_recv().ok()))
                        {
                            player_only &= matches!(
                                &e,
                                Event::Player(
                                    muswag_library::player::Update::Position(_)
                                        | muswag_library::player::Update::Duration(_)
                                ) | Event::Volume(..)
                            );
                            if matches!(&e, Event::Session(..)) {
                                s.history = Default::default();
                                s.queue_selection.clear();
                                s.queue_scroll = UniformListScrollHandle::new();
                            }
                            Self::apply_event(&mut s.m, e, cx);
                        }
                        if player_only {
                            s.panes.tick(cx)
                        } else {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            m,
            updates: Self::check_updates(cx),
            icons: Icons::new(icon_image),
            ui: widgets::Widgets::new(w, cx),
            panes: panes::Panes::new(cx),
            history: Default::default(),
            grid: (1, 1.),
            focus,
            modal_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            artists_scroll: UniformListScrollHandle::new(),
            queue_scroll: UniformListScrollHandle::new(),
            queue_selection: Default::default(),
            menu_target: Target::Library,
            sidebar_target: None,
            discography_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(96.)),
            discography_generation: 0,
            hit_scroll: Default::default(),
            list_drag: None,
        }
    }
    fn apply_event(m: &mut Model<Arc<RenderImage>>, event: Event, cx: &mut Ctx) {
        for image in m.update(event, |bgra| Arc::new(RenderImage::new([Frame::new(bgra)]))) {
            cx.drop_image(image, None);
        }
    }
    fn icon(&self, i: Icon, c: u32) -> gpui::Img {
        img(self.icons.get(i, theme::color(c)))
            .size(px(16.))
            .flex_shrink_0()
    }
    fn art(&self, it: &Item, n: f32) -> Div {
        let d = line()
            .size(px(n))
            .flex_shrink_0()
            .rounded(px(if it.portrait { n / 2. } else { 4. }))
            .overflow_hidden()
            .bg(rgb(SELECT))
            .justify_center();
        if let Some(pic) = self.m.artwork(it, n > 60.) {
            d.child(
                img(pic.clone())
                    .size_full()
                    .rounded(px(if it.portrait { n / 2. } else { 4. }))
                    .object_fit(gpui::ObjectFit::Cover),
            )
        } else if !self.m.cover_id(it).is_empty() && !self.m.cover_failed(it) {
            d
        } else if n >= 100. && !it.album_id.is_empty() {
            d.border_1().border_color(rgb(TRACK))
        } else if n >= 100. && !it.portrait {
            d.flex_col()
                .items_start()
                .justify_end()
                .p(px(n * 0.08))
                .gap_1()
                .child(
                    label(
                        if it.album.is_empty() {
                            &it.title
                        } else {
                            &it.album
                        },
                        (n * 0.11).max(14.),
                        NAV_INK,
                    )
                    .w_full()
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(&it.artist, (n * 0.065).max(12.), DIM).w_full())
        } else {
            d.border_1()
                .border_color(rgb(0x3c3c3c))
                .child(label(it.initial(), 18., DIM).font_weight(FontWeight::SEMIBOLD))
        }
    }
    fn top(&self, cx: &Ctx, l: Layout) -> Div {
        let m = &self.m;

        let search = click(cx, "search", A::FocusSearch)
            .w(px(l.search))
            .h(px(34.))
            .gap(px(8.))
            .px(px(12.))
            .rounded(px(11.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(self.icon(MagnifyingGlass, DIM))
            .child(self.search_input())
            .when(m.search.text.is_empty(), |d| {
                d.child(label(
                    if cfg!(target_os = "macos") {
                        "⌘F"
                    } else {
                        "Ctrl F"
                    },
                    12.,
                    DIM,
                ))
            })
            .when(!m.search.text.is_empty(), |d| {
                d.child(click(cx, "clear", A::ClearSearch).child(self.icon(X, DIM)))
            });
        let mut top = line()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(TOP))
            .bg(fade(BG))
            .justify_center()
            .child(title_drag().h_full().flex_1())
            .child(search.mt(px(2.)))
            .child(title_drag().h_full().flex_1());
        if m.view == View::Albums {
            let (order, icon) = m.album_control();
            top = top.child(
                line()
                    .absolute()
                    .occlude()
                    .left(px(11.))
                    .top(px(5.))
                    .rounded(px(11.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        click(cx, "order", A::AlbumMenu)
                            .px(px(10.))
                            .gap(px(6.))
                            .h(px(32.))
                            .child(self.icon(SlidersHorizontal, DIM))
                            .child(label(order, 14., DIM).font_weight(FontWeight::MEDIUM)),
                    )
                    .when(m.prefs.album_order != "added", |d| {
                        let reverse = match m.prefs.album_order.as_str() {
                            "year-desc" => "year",
                            "artist" => "artist-desc",
                            "artist-desc" => "artist",
                            _ => "year-desc",
                        };
                        d.child(
                            click(cx, "reverse", A::AlbumOrder(reverse))
                                .size(px(32.))
                                .border_l_1()
                                .border_color(rgb(TRACK))
                                .justify_center()
                                .child(self.icon(icon, DIM)),
                        )
                    }),
            );
        }
        top
    }
    fn results(&self, cx: &Ctx, l: Layout) -> Div {
        let search = &self.m.search;
        let mut list = stack()
            .id("results")
            .role(gpui::Role::ListBox)
            .aria_label("Search results")
            .track_scroll(&self.hit_scroll)
            .overflow_y_scroll()
            .flex_1();
        for (i, (item, view)) in search.hits.iter().enumerate() {
            list = list.child(
                click(cx, ("hit", i), A::Open(view.clone()))
                    .role(gpui::Role::ListBoxOption)
                    .aria_label(format!("{} {}", item.title, item.artist))
                    .aria_selected(search.cursor == Some(i))
                    .h(px(ROW))
                    .px(px(8.))
                    .gap(px(10.))
                    .when(search.cursor == Some(i), |d| d.bg(rgb(SELECT)))
                    .child(self.art(item, 40.))
                    .child(info(item, false)),
            );
        }
        if search.hits.is_empty() {
            list = list.child(label("No results", 14., DIM).p_2())
        }
        stack()
            .absolute()
            .left(px((l.main - l.search) / 2.))
            .top(px(41.))
            .w(px(l.search))
            .h(px(search.height()))
            .rounded(px(11.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .p(px(4.))
            .shadow_lg()
            .occlude()
            .child(list)
    }
}
impl Render for Music {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::update(self.m.prefs.theme, w.appearance());
        theme::set_zoom(self.m.prefs.zoom_steps, w, self.m.prefs.queue_open);
        self.sync_widgets(w, cx);
        let l = self.m.layout(logical(w.viewport_size().width));
        if self.m.dialog.is_none() && self.m.search.focused {
            self.queue_selection.clear();
        }
        if !cx.has_active_drag() {
            self.list_drag = None;
        }
        let m = &self.m;
        let mut library = stack()
            .relative()
            .flex_1()
            .child(self.panes.library())
            .child(self.top(cx, l))
            .child(self.panes.player());
        if m.search.visible() {
            library = library.child(self.results(cx, l))
        }
        if !m.error.is_empty() && m.total > 0 {
            library = library.child(
                label(&m.error, 14., INK)
                    .absolute()
                    .bottom(px(90.))
                    .left(px(16.))
                    .p_2()
                    .bg(rgb(SELECT))
                    .rounded_md(),
            )
        }
        div()
            .flex()
            .size_full()
            .bg(rgb(BG))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::keys))
            .map(|v| self.commands(v, cx))
            .on_drag_move(cx.listener(Self::drag_move))
            .child(self.panes.sidebar())
            .child(library)
            .when(m.prefs.queue_open, |d| {
                use gpui::AnimationExt;
                let queue = div()
                    .h_full()
                    .w(px(QUEUE))
                    .flex_shrink_0()
                    .child(self.panes.queue());
                if cx.reduce_motion() {
                    d.child(queue)
                } else {
                    d.child(queue.with_animation(
                        "queue-appear",
                        gpui::Animation::new(std::time::Duration::from_millis(160)),
                        |v, t| v.opacity(t),
                    ))
                }
            })
            .when_some(m.dialog, |d, dialog| {
                use gpui::AnimationExt;
                use gpui_kit::base::FocusTrapElement;
                let panel = self
                    .panel(dialog, w, cx)
                    .focus_trap("modal", &self.modal_focus)
                    .role(gpui::Role::Dialog);
                if cx.reduce_motion() {
                    d.child(panel)
                } else {
                    d.child(panel.with_animation(
                        "appear",
                        gpui::Animation::new(std::time::Duration::from_millis(110)),
                        |v, t| v.opacity(t),
                    ))
                }
            })
    }
}
fn main() {
    // Open the profile and restore playback while GPUI starts the platform and window.
    let (model, events) = Model::new();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        commands::install(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        gpui_kit::open_window(
            WindowOptions {
                #[cfg(target_os = "macos")]
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: true,
                    traffic_light_position: Some(gpui::point(px(14.), px(14.))),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(WIDTH), px(HEIGHT)),
                    cx,
                ))),
                window_min_size: Some(size(px(900.), px(600.))),
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("muswag");
                cx.new(|cx| Music::new(w, cx, model, events))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true)
    });
}
