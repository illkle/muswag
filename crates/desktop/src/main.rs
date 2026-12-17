#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod drag;
mod panel;
#[cfg(feature = "snap")]
mod snapshot;
mod theme;
mod widgets;
use drag::{Drag, DropList, Source, preview};
use gpui::{
    App, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight, RenderImage, ScrollStrategy,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, size,
    uniform_list,
};
use muswag::{Action as A, *};
use std::sync::Arc;
use theme::rgb;

const HERO_HEIGHT: f32 = 228.;
const COLUMN_HEADER: f32 = 36.;
const DETAIL_HEADER: f32 = HERO_HEIGHT + COLUMN_HEADER;

struct Music {
    ui: widgets::Widgets,
    icons: Icons<Arc<RenderImage>>,
    m: Model<Arc<RenderImage>>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    artists_scroll: UniformListScrollHandle,
    queue_scroll: UniformListScrollHandle,
    discography_list: gpui::ListState,
    discography_generation: u64,
    hit_scroll: gpui::ScrollHandle,
    list_drag: Option<(u64, DropList)>,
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
fn click(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> gpui::Stateful<Div> {
    control(cx, id, a).hover(|d| d.bg(rgb(SELECT)))
}
fn sidebar_button(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> gpui::Stateful<Div> {
    control(cx, id, a)
        .group("sidebar-button")
        .hover(|d| d.bg(rgb(PANEL)))
}
fn primary(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> gpui::Stateful<Div> {
    control(cx, id, a)
        .bg(rgb(PRIMARY))
        .hover(|d| d.opacity(0.88))
}
fn control(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> gpui::Stateful<Div> {
    line()
        .id(id)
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
                        for e in
                            std::iter::once(event).chain(std::iter::from_fn(|| rx.try_recv().ok()))
                        {
                            Self::apply_event(&mut s.m, e, cx);
                        }
                        cx.notify()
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
            icons: Icons::new(icon_image),
            ui: widgets::Widgets::new(w, cx),
            focus,
            scroll: UniformListScrollHandle::new(),
            artists_scroll: UniformListScrollHandle::new(),
            queue_scroll: UniformListScrollHandle::new(),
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
    fn sidebar(&self, cx: &Ctx) -> Div {
        let m = &self.m;
        let mut history = line()
            .h(px(TOP))
            .justify_end()
            .child(title_drag().flex_1().h_full());
        for (i, disabled, a) in [
            (CaretLeftFill, m.back.is_empty(), A::Back),
            (CaretRightFill, m.forward.is_empty(), A::Forward),
        ] {
            history = history.child(
                sidebar_button(cx, ("history", i as usize), a)
                    .mt(px(6.))
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(i, if disabled { QUIET } else { INK })),
            );
        }
        let mut links = stack().gap(px(4.)).pt(px(8.));
        for (i, name, on, a) in m.nav_items() {
            let c = if on { INK } else { NAV_INK };
            links = links.child(
                sidebar_button(cx, name, a)
                    .px(px(8.))
                    .h(px(32.))
                    .gap(px(8.))
                    .when(on, |d| d.bg(rgb(PANEL)))
                    .child(self.icon(i, c))
                    .child(
                        label(name, 14., c)
                            .font_weight(FontWeight::MEDIUM)
                            .group_hover("sidebar-button", |v| v.text_color(rgb(INK))),
                    ),
            );
        }
        let head = line()
            .mt(px(16.))
            .h(px(32.))
            .pl(px(8.))
            .gap(px(2.))
            .child(
                label("Playlists", 12., QUIET)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1(),
            )
            .child(
                sidebar_button(cx, "refresh", A::ReloadPlaylists)
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(ArrowsClockwise, INK)),
            )
            .child(
                sidebar_button(cx, "create", A::Create)
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(Plus, INK)),
            );
        let mut playlists = stack()
            .id("playlists")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(4.))
            .pt(px(4.));
        for (j, playlist) in m.entries.iter().enumerate() {
            let (id, name) = (&playlist.id, &playlist.name);
            let on = matches!(&m.view,View::Playlist{id:k,..} if k==id);
            let c = if on { INK } else { NAV_INK };
            playlists = playlists.child(
                sidebar_button(
                    cx,
                    ("playlist", j),
                    A::Open(View::Playlist {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                )
                .px(px(8.))
                .h(px(32.))
                .gap(px(8.))
                .when(on, |d| d.bg(rgb(PANEL)))
                .when(!playlist.songs.is_empty(), |v| {
                    v.on_drag(
                        Drag {
                            source: Source::Playlist(id.clone()),
                            generation: m.generation,
                            label: name.clone(),
                        },
                        preview,
                    )
                })
                .drag_over::<Drag>(|v, d, _, _| {
                    if matches!(d.source, Source::Playlist(_)) {
                        v
                    } else {
                        v.bg(rgb(SELECT)).border_2().border_color(rgb(ACCENT))
                    }
                })
                .on_drop(cx.listener({
                    let id = id.clone();
                    move |s, d: &Drag, _, cx| {
                        s.drop_tracks(d, Some(id.clone()), cx);
                    }
                }))
                .child(self.icon(if on { PlaylistFill } else { Playlist }, c))
                .child(
                    label(name, 14., c)
                        .font_weight(FontWeight::MEDIUM)
                        .group_hover("sidebar-button", |v| v.text_color(rgb(INK))),
                ),
            );
        }
        if m.entries.is_empty() {
            playlists = playlists.child(label("No playlists yet.", 12., DIM).px_2().pt_1());
        }
        let footer = sidebar_button(cx, "server", A::Settings)
            .px(px(8.))
            .gap(px(10.))
            .h(px(40.))
            .my_2()
            .when(m.dialog == Some(Dialog::Settings), |d| d.bg(rgb(PANEL)))
            .child(if matches!(m.engine, Some(Err(_))) {
                self.icon(WarningCircle, 0xffaaaa)
            } else {
                self.icon(HardDrives, NAV_INK)
            })
            .child(
                label(&m.server, 14., NAV_INK)
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(self.icon(CaretUpDown, NAV_INK));
        stack()
            .w(px(NAV))
            .flex_shrink_0()
            .px(px(8.))
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(0x1e1e1e))
            .child(history)
            .child(links)
            .child(head)
            .child(playlists)
            .when(!m.progress.is_empty(), |d| {
                d.child(label(&m.progress, 12., DIM).px_2())
            })
            .when(
                !m.pending_changes.is_empty() && m.progress.is_empty(),
                |d| {
                    d.child(sidebar_button(cx, "pending", A::SyncSettings).child(label(
                        "Review playlist edits",
                        13.,
                        ACCENT,
                    )))
                },
            )
            .child(footer)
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
            .track_scroll(&self.hit_scroll)
            .overflow_y_scroll()
            .flex_1();
        for (i, (item, view)) in search.hits.iter().enumerate() {
            list = list.child(
                click(cx, ("hit", i), A::Open(view.clone()))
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
    fn hero_art(&self, it: &Item) -> Div {
        if !matches!(self.m.view, View::Playlist { .. }) {
            return self.art(it, 200.);
        }
        let indices = &self.m.playlist_art;
        let mut grid = stack()
            .size(px(200.))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(px(4.))
            .bg(rgb(SELECT));
        if indices.len() == 4 {
            for pair in indices.chunks(2) {
                grid = grid.child(
                    line().children(
                        pair.iter()
                            .filter_map(|&i| self.m.item(i))
                            .map(|song| self.art(song, 100.)),
                    ),
                );
            }
            grid
        } else if let Some(song) = indices.first().and_then(|&i| self.m.item(i)) {
            self.art(song, 200.)
        } else {
            grid.items_center()
                .justify_center()
                .child(self.icon(Playlist, QUIET).size(px(62.)))
        }
    }
    fn artist_view(&self, l: Layout, cx: &Ctx) -> Div {
        let m = &self.m;
        let mut split = div().flex().flex_1().min_h_0();
        if l.main >= 600. {
            let index = uniform_list(
                "artist-index",
                m.artists.len() + 2,
                cx.processor(|s, r: std::ops::Range<usize>, _, cx| {
                    r.map(|i| {
                        let row = div().h(px(44.));
                        let Some(artist) = s.m.artists.get(i) else {
                            return row;
                        };
                        let view = artist.artist_view();
                        let active = s.m.view == view;
                        row.child(
                            click(cx, ("artist", i), A::Open(view))
                                .size_full()
                                .gap(px(12.))
                                .px(px(8.))
                                .when(active, |d| d.bg(rgb(SELECT)))
                                .child(s.art(artist, 32.))
                                .child(label(&artist.title, 14., INK)),
                        )
                    })
                    .collect()
                }),
            )
            .track_scroll(&self.artists_scroll)
            .pt(px(TOP))
            .size_full();
            split = split.child(
                stack()
                    .w(px(NAV))
                    .px(px(8.))
                    .pr(px(18.))
                    .border_r_1()
                    .border_color(rgb(0x1e1e1e))
                    .child(index)
                    .child(scrollbar(&self.artists_scroll, "artist-scroll")),
            );
        }
        let tracks = gpui::list(
            self.discography_list.clone(),
            cx.processor(move |s, i: usize, _, cx| {
                stack()
                    .w_full()
                    .when(i == 0, |v| v.pt(px(TOP)).child(s.heading(cx, l)))
                    .child(s.release_row(i, l, cx))
                    .into_any_element()
            }),
        )
        .size_full();
        split.child(stack().flex_1().pl(px(8.)).pr(px(18.)).child(tracks))
    }
    fn release_row(&self, i: usize, l: Layout, cx: &Ctx) -> Div {
        let m = &self.m;
        if i >= m.total {
            return div()
                .h(px(PLAYER + 16.))
                .when(m.total == 0, |d| d.child(label(m.status(), 14., DIM)));
        }
        let mut tracks = stack().w_full();
        if let Some(album) = m.releases.get(&i) {
            let play = primary(cx, ("release", i), A::Activate(i))
                .w(px(72.))
                .h(px(32.))
                .justify_center()
                .gap(px(6.))
                .child(self.icon(PlayFill, PANEL))
                .child(label("Play", 14., PANEL));
            tracks = tracks.child(
                line()
                    .h(px(144.))
                    .flex_shrink_0()
                    .pl(px(8.))
                    .pb(px(8.))
                    .gap(px(16.))
                    .child(
                        click(
                            cx,
                            ("artist-album", i),
                            A::Open(View::Album {
                                id: album.id.clone(),
                                name: album.title.clone(),
                            }),
                        )
                        .on_drag(self.album_drag(album), preview)
                        .child(self.art(album, 128.)),
                    )
                    .child(
                        stack()
                            .flex_1()
                            .h(px(128.))
                            .justify_end()
                            .gap(px(8.))
                            .child(label(&album.title, 20., INK).font_weight(FontWeight::BOLD))
                            .child(label(&album.release_info, 14., DIM))
                            .child(play),
                    ),
            );
        }
        tracks.child(self.track(i, l, cx))
    }
    fn heading(&self, cx: &Ctx, l: Layout) -> Div {
        let m = &self.m;
        let mut bar = stack().w_full().flex_shrink_0();
        if let Some(it) = &m.detail {
            let buttons = line()
                .mt(px(12.))
                .h(px(40.))
                .gap(px(5.))
                .child(
                    primary(cx, "play-album", A::Activate(0))
                        .h_full()
                        .w(px(128.))
                        .justify_center()
                        .gap(px(8.))
                        .child(self.icon(PlayFill, PANEL))
                        .child(label("Play", 16., PANEL).font_weight(FontWeight::MEDIUM)),
                )
                .child(
                    control(cx, "shuffle", A::ShuffleSource)
                        .hover(|v| v.bg(rgb(TRACK)))
                        .bg(rgb(SELECT))
                        .h_full()
                        .w(px(126.))
                        .justify_center()
                        .gap(px(8.))
                        .child(self.icon(Shuffle, INK))
                        .child(label("Shuffle", 16., INK).font_weight(FontWeight::MEDIUM)),
                );
            let buttons = buttons.when(matches!(m.view, View::Playlist { .. }), |d| {
                d.child(
                    click(cx, "edit", A::Edit)
                        .size(px(32.))
                        .justify_center()
                        .child(self.icon(PencilSimple, DIM)),
                )
                .child(
                    click(cx, "delete", A::Delete)
                        .size(px(32.))
                        .justify_center()
                        .child(self.icon(Trash, DIM)),
                )
            });
            bar = bar.child(
                line()
                    .h(px(HERO_HEIGHT))
                    .pl(px(8.))
                    .pb(px(4.))
                    .gap(px(20.))
                    .child(self.hero_art(it).id("detail-cover").cursor_grab().on_drag(
                        if let View::Playlist { id, .. } = &m.view {
                            Drag {
                                source: Source::Playlist(id.clone()),
                                generation: m.generation,
                                label: it.title.clone(),
                            }
                        } else {
                            self.album_drag(it)
                        },
                        preview,
                    ))
                    .child(
                        stack()
                            .flex_1()
                            .h(px(200.))
                            .justify_end()
                            .child(
                                label(&it.title, 36., INK)
                                    .font_weight(FontWeight::BOLD)
                                    .mb(px(6.)),
                            )
                            .child(if matches!(m.view, View::Playlist { .. }) {
                                label(&it.artist, 14., DIM)
                            } else {
                                self.credits(it, "header", 18., cx)
                            })
                            .child(label(&m.metadata, 14., DIM).mt(px(6.)))
                            .child(buttons),
                    ),
            );
        } else if matches!(
            m.view,
            View::Songs(_) | View::Playlist { .. } | View::Artist { .. }
        ) {
            let mut buttons = line().h(px(40.)).pl(px(9.)).pb(px(8.)).gap(px(12.)).child(
                control(cx, "shuffle", A::ShuffleSource)
                    .hover(|v| v.bg(rgb(TRACK)))
                    .w(px(90.))
                    .h(px(30.))
                    .justify_center()
                    .gap(px(6.))
                    .bg(rgb(SELECT))
                    .child(self.icon(Shuffle, INK))
                    .child(label("Shuffle", 14., INK).font_weight(FontWeight::MEDIUM)),
            );
            if matches!(m.view, View::Artist { .. }) {
                return bar.child(buttons);
            }
            if !matches!(m.view, View::Songs(_)) {
                buttons =
                    buttons.child(label(m.view.name(), 16., INK).font_weight(FontWeight::SEMIBOLD))
            }
            bar = bar.child(buttons)
        }
        let sort = |field: &'static str, t: &'static str| {
            let active = m.sort_icon(field).is_some();
            click(cx, field, A::Sort(field)).child(label(t, 12., if active { INK } else { DIM }))
        };
        let mut headers = line()
            .w_full()
            .gap(px(12.))
            .px(px(8.))
            .h(px(COLUMN_HEADER - 4.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(label("#", 12., DIM).w(px(32.)));
        if matches!(m.view, View::Album { .. }) {
            headers = headers
                .child(label("Title", 12., DIM).flex_1().min_w_0())
                .when(m.show_credits, |d| {
                    d.child(label("Artist", 12., DIM).w(px(l.album)))
                });
        } else {
            let mut title = line()
                .w(px(l.title))
                .gap(px(8.))
                .child(sort("title", "Title"))
                .when(matches!(m.view, View::Songs(_)), |d| {
                    d.child(sort("artist", "Artist"))
                });
            let mut album = line().w(px(l.album)).child(sort("album", "Album"));
            if let Some(i) = m.sort_icon("title").or(m.sort_icon("artist")) {
                title = title.child(self.icon(i, INK).ml(px(-8.)))
            }
            if let Some(i) = m.sort_icon("album") {
                album = album.child(self.icon(i, INK))
            }
            headers = headers.child(div().w(px(40.))).child(title).child(album);
        }
        bar.child(headers.child(label("Time", 12., DIM).w(px(48.)).text_right()))
            .pb(px(4.))
    }
    fn credits(&self, it: &Item, key: &str, size: f32, cx: &Ctx) -> Div {
        let mut row = line()
            .min_w_0()
            .overflow_hidden()
            .id(gpui::SharedString::from(key.to_owned()));
        let fallback = [(it.artist_id.clone(), it.artist.clone())];
        let credits = if it.credits.is_empty() {
            &fallback[..]
        } else {
            &it.credits
        };
        for (i, (id, name)) in credits.iter().enumerate() {
            if i > 0 {
                row = row.child(label(", ", size, DIM).flex_shrink_0())
            }
            let entry = label(name, size, DIM).min_w_0().id(("credit", i));
            row = row.child(if id.is_empty() {
                entry
            } else {
                let target = View::Artist {
                    id: id.clone(),
                    name: name.clone(),
                };
                entry
                    .cursor_pointer()
                    .hover(|v| v.underline().text_color(rgb(INK)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        s.m.act(A::Open(target.clone()));
                        cx.notify()
                    }))
            });
        }
        div().min_w_0().child(row)
    }
    fn track(&self, i: usize, l: Layout, cx: &Ctx) -> Div {
        let outer = div().h(px(ROW)).p(px(2.)).w_full();
        let Some(it) = self.m.item(i) else {
            return outer;
        };
        let selected = self.m.selected.rows.contains(&i);
        let playing = self.m.now.as_ref().is_some_and(|n| n.id == it.id);
        let drag = Drag {
            source: Source::Rows(i),
            label: if selected && self.m.selected.rows.len() > 1 {
                format!("{} songs", self.m.selected.rows.len())
            } else {
                it.title.clone()
            },
            generation: self.m.generation,
        };
        let detail = matches!(self.m.view, View::Album { .. } | View::Artist { .. });
        let number = if detail {
            it.track.unwrap_or(i + 1)
        } else {
            i + 1
        };
        let mut song = line()
            .id(("song", i))
            .size_full()
            .px(px(6.))
            .gap(px(12.))
            .rounded(px(8.))
            .when(selected, |d| d.bg(rgb(SELECT)))
            .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .child(label(number.to_string(), 12., DIM).w(px(32.)));
        if detail {
            song = song
                .child(label(&it.title, 14., if playing { ACCENT } else { INK }).flex_1())
                .when(self.m.show_credits && !it.hide_credit, |d| {
                    d.child(
                        self.credits(it, &format!("row-credit-{i}"), 14., cx)
                            .w(px(l.album)),
                    )
                })
        } else {
            song = song
                .child(self.art(it, 40.))
                .child(info(it, playing))
                .child(
                    label(&it.album, 14., DIM)
                        .w(px(l.album))
                        .flex_shrink_0()
                        .id(("album-link", i))
                        .when(!it.album_id.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(|v| v.underline())
                                .on_click(cx.listener({
                                    let album = View::Album {
                                        id: it.album_id.clone(),
                                        name: it.album.clone(),
                                    };
                                    move |s, _, _, cx| {
                                        cx.stop_propagation();
                                        s.m.act(A::Open(album.clone()));
                                        cx.notify()
                                    }
                                }))
                        }),
                )
        }
        if self.m.view != View::Artists {
            song = song.child(
                label(&it.time, 12., DIM)
                    .w(px(48.))
                    .flex_shrink_0()
                    .text_right(),
            )
        }
        if matches!(self.m.view, View::Playlist { .. }) {
            song = song.cursor_grab().on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                    if !s.m.selected.rows.contains(&i) {
                        s.m.act(A::Select(i, false, false));
                    }
                    let bounds = w.viewport_size();
                    s.m.dialog = Some(Dialog::TrackMenu(
                        f32::from(e.position.x.min(bounds.width - px(208.))) as i32,
                        f32::from(e.position.y.min(bounds.height - px(88.))) as i32,
                    ));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        }
        let view = cx.weak_entity();
        outer.child(
            song.on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                let mods = e.modifiers();
                s.m.act(if e.click_count() == 2 {
                    A::Activate(i)
                } else {
                    A::Select(i, mods.shift, mods.platform || mods.control)
                });
                cx.notify()
            }))
            .on_drag(drag, move |drag, offset, w, cx| {
                let _ = view.update(cx, |s, cx| {
                    if !s.m.selected.rows.contains(&i) {
                        s.m.act(A::Select(i, false, false));
                        cx.notify();
                    }
                });
                preview(drag, offset, w, cx)
            }),
        )
    }
    fn tile(&self, i: usize, n: f32, cx: &Ctx) -> Div {
        let d = div().w(px(n)).h(px(n + 44.)).p(px(2.));
        let Some(it) = self.m.item(i) else { return d };
        let selected = self.m.selected.rows.contains(&i);
        let drag = if selected && self.m.selected.rows.len() > 1 {
            Drag {
                source: Source::Rows(i),
                generation: self.m.generation,
                label: format!("{} albums", self.m.selected.rows.len()),
            }
        } else {
            self.album_drag(it)
        };
        d.child(
            line()
                .id(("tile", i))
                .cursor_pointer()
                .when(selected, |d| d.bg(rgb(SELECT)))
                .when(!selected, |d| d.hover(|v| v.bg(rgb(HOVER))))
                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    let mods = e.modifiers();
                    s.m.act(A::Select(i, mods.shift, mods.platform || mods.control));
                    cx.notify()
                }))
                .on_drag(drag, preview)
                .flex_col()
                .items_start()
                .size_full()
                .p(px(6.))
                .rounded(px(10.))
                .child(self.art(it, n - 16.))
                .child(
                    label(&it.title, 14., INK)
                        .w_full()
                        .mt(px(8.))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(label(it.caption(), 12., DIM).w_full()),
        )
    }
    fn queue_row(&self, mut index: usize, cx: &Ctx) -> Div {
        let outer = div().h(px(48.)).w_full();
        for (section, (name, items)) in self.m.queue_sections().into_iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            if index > items.len() {
                index -= items.len() + 1;
                continue;
            }
            if index == 0 {
                return outer.child(
                    line()
                        .h_full()
                        .child(
                            label(name, 14., INK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1(),
                        )
                        .when(section == 1, |d| {
                            d.child(
                                click(cx, "clear-queue", A::ClearQueue)
                                    .child(label("Clear", 13., DIM)),
                            )
                        }),
                );
            }
            let j = index - 1;
            let it = &items[j];
            let mut row = click(cx, ("q", it.key as usize), A::Queue(it.key))
                .size_full()
                .gap(px(10.))
                .pr(px(6.))
                .child(self.art(it, 40.))
                .child(info(it, section == 0));
            if section == 1 {
                row = row
                    .cursor_grab()
                    .on_drag(
                        Drag {
                            source: Source::Queued(it.key, it.id.clone()),
                            generation: self.m.generation,
                            label: it.title.clone(),
                        },
                        preview,
                    )
                    .child(
                        control(cx, ("remove", j), A::Remove(it.key))
                            .size(px(24.))
                            .justify_center()
                            .hover(|v| v.bg(rgb(TRACK)))
                            .child(self.icon(X, DIM)),
                    );
            } else {
                row = row.child(label(&it.time, 12., DIM))
            }
            return outer.child(row);
        }
        outer
    }
    fn queue(&self, window: &Window, cx: &Ctx) -> gpui::Stateful<Div> {
        let count = self
            .m
            .queue_sections()
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(_, items)| items.len() + 1)
            .sum::<usize>();
        let body = if count == 0 {
            label("Nothing is playing.", 12., DIM).pt(px(TOP + 12.))
        } else {
            div().size_full().child(
                uniform_list(
                    "queue-scroll",
                    count,
                    cx.processor(|s, r: std::ops::Range<usize>, _, cx| {
                        r.map(|i| s.queue_row(i, cx)).collect()
                    }),
                )
                .pt(px(TOP))
                .track_scroll(&self.queue_scroll)
                .size_full(),
            )
        };
        stack()
            .id("queue")
            .w(px(QUEUE))
            .flex_shrink_0()
            .bg(rgb(SIDE))
            .border_l_1()
            .border_color(rgb(0x1e1e1e))
            .px(px(16.))
            .relative()
            .child(body)
            .when(count > 0, |v| {
                v.child(scrollbar(&self.queue_scroll, "queue-bar"))
            })
            .children(self.drop_marker(window, DropList::Queue))
            .child(
                title_drag()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(TOP))
                    .bg(fade(SIDE)),
            )
            .drag_over::<Drag>(|v, d, _, _| {
                if matches!(d.source, Source::Queued(..)) {
                    v
                } else {
                    v.bg(rgb(SELECT))
                }
            })
            .on_drop(cx.listener(Self::drop_queue))
    }
    fn player(&self, cx: &Ctx, l: Layout) -> Div {
        let m = &self.m;
        let mut current = line().flex_1().min_w_0().gap(px(10.));
        if let Some(it) = &m.now {
            let target = View::Album {
                id: it.album_id.clone(),
                name: it.album.clone(),
            };
            let album_link = |key: &'static str, content: Div| {
                let view = target.clone();
                content.id(key).when(!it.album_id.is_empty(), |d| {
                    d.cursor_pointer()
                        .hover(|v| v.underline())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.m.act(A::Open(view.clone()));
                            cx.notify()
                        }))
                })
            };
            let now = current
                .id("now-playing")
                .on_drag(
                    Drag {
                        source: Source::Track(it.id.clone()),
                        generation: m.generation,
                        label: it.title.clone(),
                    },
                    preview,
                )
                .child(album_link("playing-cover", self.art(it, 40.)))
                .child(
                    stack()
                        .flex_1()
                        .child(album_link("playing-title", label(&it.title, 14., INK)))
                        .child(self.credits(it, "now-credits", 12., cx)),
                );
            current = line().min_w_0().flex_1().child(now)
        } else {
            current = current
                .child(
                    line()
                        .size(px(40.))
                        .justify_center()
                        .rounded(px(4.))
                        .bg(rgb(SELECT))
                        .child(self.icon(MusicNotes, DIM)),
                )
                .child(label("Nothing playing", 14., DIM))
        }
        let mut controls = line().pr(px(40.)).gap(px(8.)).flex_shrink_0();
        for (j, (icon, c, a)) in m.transport().into_iter().enumerate() {
            controls = controls.child(
                control(cx, ("control", j), a)
                    .size(px(32.))
                    .justify_center()
                    .when(j == 2, |d| {
                        d.bg(rgb(PRIMARY)).rounded_full().hover(|v| v.opacity(0.88))
                    })
                    .when(j != 2, |d| d.hover(|v| v.bg(rgb(TRACK))))
                    .when(m.now.is_none() && j != 0, |d| d.opacity(0.55))
                    .child(self.icon(icon, c)),
            )
        }
        let mut volume = line().flex_1().min_w_0().gap(px(5.)).justify_end().child(
            click(cx, "mute", A::Mute)
                .size(px(30.))
                .justify_center()
                .child(self.icon(m.volume_icon(), INK)),
        );
        if l.main >= 580. {
            volume = volume.child(self.slider(cx, true))
        }
        volume = volume.child(
            click(cx, "toggle", A::ShowQueue)
                .size(px(30.))
                .justify_center()
                .when(m.prefs.queue_open, |d| d.bg(rgb(SELECT)))
                .when(!m.prefs.queue_open, |d| {
                    d.drag_over::<Drag>(|v, _, _, _| {
                        v.bg(rgb(SELECT)).border_2().border_color(rgb(ACCENT))
                    })
                    .on_drop(cx.listener(|s, drag: &Drag, _, cx| s.drop_tracks(drag, None, cx)))
                })
                .child(self.icon(if m.prefs.queue_open { QueueFill } else { Queue }, INK)),
        );
        stack()
            .absolute()
            .left(px(l.player_inset))
            .right(px(l.player_inset))
            .bottom(px(6.))
            .h(px(PLAYER - 6.))
            .rounded(px(11.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .p(px(8.))
            .gap(px(4.))
            .occlude()
            .child(
                line()
                    .h(px(40.))
                    .child(current)
                    .child(controls)
                    .child(volume),
            )
            .child(
                line()
                    .gap(px(8.))
                    .child(
                        label(
                            if m.now.is_some() {
                                time(self.ui.preview[0].map_or(m.pos, |p| p as f64 * m.duration))
                            } else {
                                "–:––".into()
                            },
                            12.,
                            DIM,
                        )
                        .w(px(36.)),
                    )
                    .child(self.slider(cx, false))
                    .child(
                        label(
                            if m.now.is_some() {
                                time(m.duration)
                            } else {
                                "–:––".into()
                            },
                            12.,
                            DIM,
                        )
                        .w(px(36.))
                        .text_right(),
                    ),
            )
    }
}
impl Render for Music {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::update(self.m.prefs.theme, w.appearance());
        self.m.begin_frame(|image| {
            cx.drop_image(image, None);
        });
        self.sync_widgets(w, cx);
        let l = self.m.layout(w.viewport_size().width.into());
        let albums = self.m.view == View::Albums;
        let cols = if albums { l.cols } else { 1 };
        let details = matches!(self.m.view, View::Album { .. } | View::Playlist { .. });
        let discography = matches!(self.m.view, View::Artist { .. });
        let count = self.m.total + 1;
        if discography
            && (self.discography_generation != self.m.generation
                || self.discography_list.item_count() != count)
        {
            if let View::Artist { id, .. } = &self.m.view
                && let Some(i) = self.m.artists.iter().position(|v| v.id == *id)
            {
                self.artists_scroll
                    .scroll_to_item_with_offset(i + 2, ScrollStrategy::Nearest, 2);
            }
            self.discography_list.reset(count);
            self.discography_list.scroll_to(gpui::ListOffset::default());
            self.discography_generation = self.m.generation;
        }
        if self.m.total > 0
            && let Some(i) = self.m.scroll.take()
        {
            if discography {
                if i == 0 {
                    self.discography_list.scroll_to(gpui::ListOffset::default())
                } else {
                    self.discography_list
                        .scroll_to_reveal_item((i + 2).min(count - 1))
                }
            } else {
                let pad = if albums { 0 } else { 2 };
                self.scroll
                    .scroll_to_item_with_offset(i / cols + pad, ScrollStrategy::Nearest, pad)
            }
        }
        if !cx.has_active_drag() {
            self.list_drag = None;
        }
        let m = &self.m;
        let content = if discography {
            self.artist_view(l, cx)
        } else {
            let count = m.total.div_ceil(cols);
            let height = if albums { l.tile + 44. } else { ROW };
            let header = if albums {
                0.
            } else if details {
                DETAIL_HEADER
            } else {
                40. + COLUMN_HEADER
            };
            let list = uniform_list(
                if albums { "albums" } else { "songs" },
                count + if albums { 1 } else { 2 },
                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let row = if i >= count {
                                div()
                                    .h(px(height))
                                    .when(i == 0, |v| v.child(label(s.m.status(), 14., DIM).p_2()))
                            } else if albums {
                                line().h(px(height)).children(
                                    (i * cols..((i + 1) * cols).min(s.m.total))
                                        .map(|j| s.tile(j, l.tile, cx)),
                                )
                            } else {
                                s.track(i, l, cx)
                            };
                            // The heading scrolls through the list's top padding. Attaching
                            // it to row zero keeps every measured row the same height.
                            row.when(i == 0 && header > 0., |v| {
                                v.relative()
                                    .child(s.heading(cx, l).absolute().top(px(-header)).left_0())
                            })
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .pt(px(TOP + header))
            .size_full()
            .flex_1();
            stack()
                .flex_1()
                .min_h_0()
                .pl(px(8.))
                .pr(px(if albums { 24. } else { 18. }))
                .child(list)
                .child(scrollbar(&self.scroll, "library-scroll"))
                .when(matches!(m.view, View::Playlist { .. }), |v| {
                    self.playlist_target(v, w, cx)
                })
        };
        let mut library = stack()
            .relative()
            .flex_1()
            .child(content)
            .child(self.top(cx, l))
            .child(self.player(cx, l));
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
            .on_drag_move(cx.listener(Self::drag_move))
            .child(self.sidebar(cx))
            .child(library)
            .when(m.prefs.queue_open, |d| d.child(self.queue(w, cx)))
            .when_some(m.dialog, |d, dialog| d.child(self.panel(dialog, cx)))
    }
}
gpui::actions!(muswag, [Quit]);
fn main() {
    // Open the profile and restore playback while GPUI starts the platform and window.
    let (model, events) = Model::new();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([gpui::KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-q"
            },
            Quit,
            None,
        )]);
        cx.set_menus([
            gpui::Menu::new("muswag").items([gpui::MenuItem::action("Quit muswag", Quit)])
        ]);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.open_window(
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
            move |w, cx| {
                w.set_window_title("muswag");
                {
                    let view = cx.new(|cx| Music::new(w, cx, model, events));
                    cx.new(|cx| gpui_kit::base::Root::new(view, w, cx))
                }
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true)
    });
}
