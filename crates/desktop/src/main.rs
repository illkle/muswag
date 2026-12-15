#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod panel;
mod theme;
mod widgets;
use theme::rgb;
#[cfg(feature = "snap")]
mod snapshot;
use gpui::{
    App, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight, RenderImage, ScrollStrategy,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, size,
    uniform_list,
};
use muswag::{Action as A, *};
use std::sync::Arc;

struct Music {
    ui: widgets::Widgets,
    icons: Icons<Arc<RenderImage>>,
    m: Model<Arc<RenderImage>>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    artists_scroll: UniformListScrollHandle,
    detail_list: gpui::ListState,
    detail_generation: u64,
    hit_scroll: gpui::ScrollHandle,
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
#[derive(Clone)]
enum Source {
    Rows(usize),
    Album(String),
    Track(String),
    Playlist,
}
#[derive(Clone)]
struct Drag {
    source: Source,
    generation: u64,
    label: String,
}
struct DragPreview {
    offset: gpui::Point<gpui::Pixels>,
    label: String,
}
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // GPUI anchors a drag view to the source element's original origin.
        // Reapply that offset so the badge follows the pointer, even on a wide row.
        div()
            .pl(self.offset.x + px(12.))
            .pt(self.offset.y + px(12.))
            .child(
                label(&self.label, 14., INK)
                    .max_w(px(280.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(SELECT))
                    .border_1()
                    .border_color(rgb(TRACK))
                    .shadow_lg(),
            )
    }
}
fn preview(
    d: &Drag,
    offset: gpui::Point<gpui::Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> gpui::Entity<DragPreview> {
    cx.new(|_| DragPreview {
        offset,
        label: d.label.clone(),
    })
}
use Icon::*;
type Ctx<'a> = Context<'a, Music>;
fn click(cx: &Ctx, id: impl Into<gpui::ElementId>, a: A) -> gpui::Stateful<Div> {
    line()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .rounded(px(7.))
        .hover(|d| d.opacity(0.82))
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
            detail_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(96.)),
            detail_generation: 0,
            hit_scroll: Default::default(),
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
    fn drop_tracks(&mut self, d: &Drag, playlist: Option<String>, cx: &mut Ctx) {
        if self.m.generation != d.generation {
            return;
        }
        match &d.source {
            Source::Album(id) => self.m.drop_album(id.clone(), playlist),
            Source::Track(id) => self.m.drop_song(id.clone(), playlist),
            Source::Rows(_) | Source::Playlist => {
                if let Source::Rows(i) = d.source {
                    if !self.m.selected.rows.contains(&i) {
                        self.m.act(A::Select(i, false, false));
                    }
                } else if self.m.total > 0 {
                    self.m.act(A::Select(0, false, false));
                    self.m.act(A::Select(self.m.total - 1, true, false));
                }
                self.m.act(playlist.map_or(A::Add, A::Append));
            }
        }
        cx.notify();
    }
    fn album_drag(&self, it: &Item) -> Drag {
        Drag {
            source: Source::Album(it.id.clone()),
            generation: self.m.generation,
            label: it.title.clone(),
        }
    }
    fn sidebar(&self, cx: &Ctx) -> Div {
        let m = &self.m;
        let mut history = line().h(px(42.)).pt(px(6.)).justify_end().child(
            div()
                .flex_1()
                .h_full()
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.start_window_move()
                }),
        );
        for (i, disabled, a) in [
            (CaretLeftFill, m.back.is_empty(), A::Back),
            (CaretRightFill, m.forward.is_empty(), A::Forward),
        ] {
            history = history.child(
                click(cx, ("history", i as usize), a)
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(i, if disabled { QUIET } else { INK })),
            );
        }
        let mut links = stack().gap(px(4.)).pt(px(8.));
        for (i, name, on, a) in m.nav_items() {
            let c = if on { INK } else { NAV_INK };
            links = links.child(
                click(cx, name, a)
                    .px(px(8.))
                    .h(px(32.))
                    .gap(px(8.))
                    .when(on, |d| d.bg(rgb(PANEL)))
                    .child(self.icon(i, c))
                    .child(label(name, 14., c).font_weight(FontWeight::MEDIUM)),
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
                click(cx, "refresh", A::ReloadPlaylists)
                    .size(px(32.))
                    .justify_center()
                    .child(self.icon(ArrowsClockwise, INK)),
            )
            .child(
                click(cx, "create", A::Create)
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
        for (j, (id, name)) in m.playlists.iter().enumerate() {
            let on = matches!(&m.view,View::Playlist{id:k,..} if k==id);
            let c = if on { INK } else { NAV_INK };
            playlists = playlists.child(
                click(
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
                .drag_over::<Drag>(|v, _, _, _| v.bg(rgb(SELECT)))
                .on_drop(cx.listener({
                    let id = id.clone();
                    move |s, d: &Drag, _, cx| {
                        s.drop_tracks(d, Some(id.clone()), cx);
                    }
                }))
                .child(self.icon(if on { PlaylistFill } else { Playlist }, c))
                .child(label(name, 14., c).font_weight(FontWeight::MEDIUM)),
            );
        }
        if m.playlists.is_empty() {
            playlists = playlists.child(label("No playlists yet.", 12., DIM).px_2().pt_1());
        }
        let footer = click(cx, "server", A::Settings)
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
                    d.child(click(cx, "pending", A::SyncSettings).child(label(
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
            .h(px(42.))
            .pt(px(2.))
            .relative()
            .flex_shrink_0()
            .justify_center()
            .child(search);
        if m.view == View::Albums {
            let (order, icon) = m.album_control();
            top = top.child(
                line()
                    .absolute()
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
            .size_full();
            split = split.child(
                stack()
                    .w(px(NAV))
                    .px(px(8.))
                    .pr(px(18.))
                    .border_r_1()
                    .border_color(rgb(0x1e1e1e))
                    .child(index),
            );
        }
        let tracks = gpui::list(
            self.detail_list.clone(),
            cx.processor(move |s, i: usize, _, cx| s.release_row(i, l, cx).into_any_element()),
        )
        .size_full();
        split.child(
            stack()
                .flex_1()
                .pl(px(8.))
                .pr(px(18.))
                .child(self.heading(cx, l))
                .child(tracks),
        )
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
            let play = click(cx, ("release", i), A::Activate(i))
                .w(px(72.))
                .h(px(32.))
                .justify_center()
                .gap(px(6.))
                .bg(rgb(PRIMARY))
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
                    click(cx, "play-album", A::Activate(0))
                        .bg(rgb(PRIMARY))
                        .h_full()
                        .w(px(128.))
                        .justify_center()
                        .gap(px(8.))
                        .child(self.icon(PlayFill, PANEL))
                        .child(label("Play", 16., PANEL).font_weight(FontWeight::MEDIUM)),
                )
                .child(
                    click(cx, "shuffle", A::ShuffleSource)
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
                        .px_2()
                        .child(self.icon(PencilSimple, DIM)),
                )
                .child(
                    click(cx, "delete", A::Delete)
                        .px_2()
                        .child(self.icon(Trash, DIM)),
                )
            });
            bar = bar.child(
                line()
                    .h(px(228.))
                    .pl(px(8.))
                    .pb(px(4.))
                    .gap(px(20.))
                    .child(self.hero_art(it).id("detail-cover").cursor_grab().on_drag(
                        if matches!(m.view, View::Playlist { .. }) {
                            Drag {
                                source: Source::Playlist,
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
                click(cx, "shuffle", A::ShuffleSource)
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
        if matches!(m.view, View::Playlist { .. }) && !m.selected.rows.is_empty() {
            bar = bar.child(
                line()
                    .gap_3()
                    .pl_2()
                    .h(px(32.))
                    .child(
                        click(cx, "move-up", A::MoveSongs(true)).child(label("Move up", 13., DIM)),
                    )
                    .child(click(cx, "move-down", A::MoveSongs(false)).child(label(
                        "Move down",
                        13.,
                        DIM,
                    )))
                    .child(click(cx, "remove-selected", A::RemoveSongs).child(label(
                        "Remove selected",
                        13.,
                        DIM,
                    ))),
            );
        }
        let sort = |field: &'static str, t: &'static str| {
            let active = m.sort_icon(field).is_some();
            click(cx, field, A::Sort(field)).child(label(t, 12., if active { INK } else { DIM }))
        };
        let mut headers = line()
            .w_full()
            .gap(px(12.))
            .px(px(8.))
            .h(px(32.))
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
            .on_drag(drag, preview),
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
                .hover(|v| v.opacity(0.85))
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
                if j > 0 {
                    row = row.child(
                        click(cx, ("up", j), A::MoveBefore(it.key, items[j - 1].key))
                            .child(self.icon(ArrowUp, DIM)),
                    )
                }
                if j + 1 < items.len() {
                    row = row.child(
                        click(cx, ("down", j), A::MoveBefore(items[j + 1].key, it.key))
                            .child(self.icon(ArrowDown, DIM)),
                    )
                }
                row =
                    row.child(click(cx, ("remove", j), A::Remove(it.key)).child(self.icon(X, DIM)));
            } else {
                row = row.child(label(&it.time, 12., DIM))
            }
            return outer.child(row);
        }
        outer
    }
    fn queue(&self, cx: &Ctx) -> gpui::Stateful<Div> {
        let count = self
            .m
            .queue_sections()
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(_, items)| items.len() + 1)
            .sum::<usize>();
        let body = if count == 0 {
            label("Nothing is playing.", 12., DIM).pt(px(12.))
        } else {
            div().size_full().child(
                uniform_list(
                    "queue-scroll",
                    count,
                    cx.processor(|s, r: std::ops::Range<usize>, _, cx| {
                        r.map(|i| s.queue_row(i, cx)).collect()
                    }),
                )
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
            .pt(px(44.))
            .child(body)
            .drag_over::<Drag>(|v, _, _, _| v.bg(rgb(SELECT)))
            .on_drop(cx.listener(|s, d: &Drag, _, cx| {
                s.drop_tracks(d, None, cx);
            }))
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
                click(cx, ("control", j), a)
                    .size(px(32.))
                    .justify_center()
                    .when(j == 2, |d| d.bg(rgb(PRIMARY)).rounded_full())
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
                .child(self.icon(if m.prefs.queue_open { QueueFill } else { Queue }, INK)),
        );
        stack()
            .absolute()
            .left(px(15.))
            .right(px(15.))
            .bottom(px(5.))
            .h(px(78.))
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
        let count = self.m.total + if details { 2 } else { 1 };
        if (details || discography)
            && (self.detail_generation != self.m.generation
                || self.detail_list.item_count() != count)
        {
            if let View::Artist { id, .. } = &self.m.view
                && let Some(i) = self.m.artists.iter().position(|v| v.id == *id)
            {
                self.artists_scroll
                    .scroll_to_item_with_offset(i + 2, ScrollStrategy::Nearest, 2);
            }
            self.detail_list.reset(count);
            self.detail_list.scroll_to(gpui::ListOffset::default());
            self.detail_generation = self.m.generation;
        }
        if self.m.total > 0
            && let Some(i) = self.m.scroll.take()
        {
            if details || discography {
                if i == 0 {
                    self.detail_list.scroll_to(gpui::ListOffset::default())
                } else {
                    self.detail_list
                        .scroll_to_reveal_item((i + 2 + usize::from(details)).min(count - 1))
                }
            }
            // Reserve two rows below the cursor for the floating player.
            let pad = if albums { 0 } else { 2 };
            self.scroll
                .scroll_to_item_with_offset(i / cols + pad, ScrollStrategy::Nearest, pad)
        }
        let m = &self.m;
        let mut library = stack().relative().flex_1().child(self.top(cx, l));
        let content = if matches!(m.view, View::Artist { .. }) {
            self.artist_view(l, cx)
        } else if details {
            let list = gpui::list(
                self.detail_list.clone(),
                cx.processor(move |s, i: usize, _, cx| {
                    if i == 0 {
                        s.heading(cx, l)
                    } else if i <= s.m.total {
                        s.track(i - 1, l, cx)
                    } else {
                        div().h(px(PLAYER + 16.)).when(s.m.total == 0, |d| {
                            d.child(label(s.m.status(), 14., DIM).p_2())
                        })
                    }
                    .into_any_element()
                }),
            )
            .size_full();
            stack()
                .flex_1()
                .min_h_0()
                .pl(px(8.))
                .pr(px(18.))
                .child(list)
        } else {
            let mut content =
                stack()
                    .flex_1()
                    .min_h_0()
                    .pl(px(8.))
                    .pr(px(if albums { 24. } else { 18. }));
            if !albums && m.view != View::Artists {
                content = content.child(self.heading(cx, l))
            }
            if m.total > 0 {
                let count = m.total.div_ceil(cols);
                let height = if albums { l.tile + 44. } else { ROW };
                let list = uniform_list(
                    if albums { "albums" } else { "songs" },
                    count + if albums { 1 } else { 2 },
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|i| {
                                if i >= count {
                                    div().h(px(height))
                                } else if albums {
                                    line().h(px(height)).children(
                                        (i * cols..((i + 1) * cols).min(s.m.total))
                                            .map(|j| s.tile(j, l.tile, cx)),
                                    )
                                } else {
                                    s.track(i, l, cx)
                                }
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .flex_1();
                content = content.child(list)
            } else {
                content = content.child(label(m.status(), 14., DIM).p_2())
            }
            content
        };
        library = library.child(content).child(self.player(cx, l));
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
            .child(self.sidebar(cx))
            .child(library)
            .when(m.prefs.queue_open, |d| d.child(self.queue(cx)))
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
