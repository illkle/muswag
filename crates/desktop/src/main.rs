#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod panel;
mod theme;
use theme::rgb;

use muswag::{Action as A, *};
use rune::{
    App, AppSpec, Color, Cursor, Cx, El, GrowthSpec, Key, KeyEvent, Phase, Pixels, ScrollSpec, Tx,
    col, el, row, text, tok::TextStyle,
};
#[derive(Clone)]
enum DropTarget {
    Queue,
    Playlist(String),
}
struct Music {
    icons: Icons<Pixels>,
    m: Model<Pixels>,
    dragging: bool,
}
impl Music {
    fn new(handle: rune::AppHandle<Self>) -> Self {
        let (m, events) = Model::new();
        fn make(pic: RgbaImage) -> Pixels {
            Pixels::from_rgba(pic.width(), pic.height(), pic.into_raw())
        }
        std::thread::spawn(move || {
            while let Ok(event) = events.recv_blocking() {
                let batch: Vec<_> = std::iter::once(event)
                    .chain(std::iter::from_fn(|| events.try_recv().ok()))
                    .collect();
                handle.update(move |s, tx| {
                    tx.instant();
                    for event in batch {
                        s.m.update(event, make);
                    }
                    s.scroll(tx);
                });
            }
        });
        Self {
            m,
            icons: Icons::new(make),
            dragging: false,
        }
    }
    fn scroll(&mut self, tx: &mut Tx) {
        if let Some(i) = self.m.scroll.take() {
            if i == 0 {
                tx.scroll_to_instant("viewport", 0., 0.)
            } else {
                tx.scroll_center_unless_visible_in_instant("viewport", format!("row-{i}"))
            }
        }
    }
    fn act(&mut self, a: A, tx: &mut Tx) {
        tx.instant();
        let search = matches!(a, A::FocusSearch | A::ClearSearch);
        if !search && self.m.search.focused {
            tx.blur();
        }
        self.m.act(a);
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
        let mut buf = [0; 4];
        let key: &str = match &e.key {
            Key::Text(s) => s.as_str(),
            Key::Command(c) => c.encode_utf8(&mut buf),
            Key::Delete => "delete",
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
        let was_searching = self.m.search.focused;
        let handled = self.m.key(key, e.mods.shift, cmd);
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
        } else {
            d.border(1., rgb(0x3c3c3c))
                .child(weight(it.initial(), 18., DIM, 600.))
        }
    }
    fn sidebar(&self) -> El {
        let m = &self.m;
        let mut history = line()
            .h(42.)
            .pt(6.)
            .justify_end()
            .child(el().grow(1.).h_full().window_drag());
        for (i, disabled, a) in [
            (CaretLeftFill, m.back.is_empty(), A::Back),
            (CaretRightFill, m.forward.is_empty(), A::Forward),
        ] {
            history = history.child(
                click(format!("history-{i:?}"), a)
                    .size(32., 32.)
                    .center()
                    .child(self.icon(i, if disabled { QUIET } else { INK })),
            );
        }
        let mut links = col().gap(4.).pt(8.);
        let link = |key: String, i, name: &str, on, a| {
            let c = if on { INK } else { NAV_INK };
            let d = click(key, a)
                .px(8.)
                .h(32.)
                .gap(8.)
                .child(self.icon(i, c))
                .child(weight(name, 14., c, 440.).shrink());
            if on { d.fill(rgb(PANEL)) } else { d }
        };
        for (i, name, on, a) in m.nav_items() {
            links = links.child(link(name.into(), i, name, on, a))
        }
        let head = line()
            .h(32.)
            .pl(8.)
            .gap(2.)
            .child(weight("Playlists", 12., QUIET, 500.).grow(1.))
            .child(
                click("refresh", A::ReloadPlaylists)
                    .size(32., 32.)
                    .center()
                    .child(self.icon(ArrowsClockwise, INK)),
            )
            .child(
                click("create", A::Create)
                    .size(32., 32.)
                    .center()
                    .child(self.icon(Plus, INK)),
            );
        let mut playlists = col()
            .key("playlists")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .gap(4.)
            .pt(4.);
        for (id, name) in &m.playlists {
            let on = matches!(&m.view,View::Playlist{id:k,..} if k==id);
            playlists = playlists.child(
                link(
                    format!("playlist-{id}"),
                    if on { PlaylistFill } else { Playlist },
                    name,
                    on,
                    A::Open(View::Playlist {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                )
                .data(DropTarget::Playlist(id.clone())),
            )
        }
        let footer = click("server", A::Settings)
            .px(8.)
            .gap(10.)
            .h(56.)
            .child(self.icon(HardDrives, NAV_INK))
            .child(weight(&m.server, 14., NAV_INK, 500.).grow(1.).shrink())
            .child(self.icon(CaretUpDown, NAV_INK));
        let mut sidebar = col()
            .w(NAV)
            .pl(8.)
            .pr(9.)
            .fill(rgb(SIDE))
            .child(history)
            .child(links)
            .child(el().h(16.))
            .child(head)
            .child(playlists);
        if !m.progress.is_empty() {
            sidebar = sidebar.child(label(&m.progress, 12., DIM).px(8.))
        } else if !m.pending_changes.is_empty() {
            sidebar = sidebar.child(click("pending", A::Settings).child(label(
                "Review playlist edits",
                13.,
                ACCENT,
            )))
        }
        sidebar.child(footer).child(
            el().absolute(NAV - 1., 0.)
                .w(1.)
                .h_full()
                .fill(rgb(0x1e1e1e)),
        )
    }
    fn top(&self, l: Layout) -> El {
        let m = &self.m;
        let input = rune::text_input(&m.search.input, TextStyle::new(14., 400.))
            .key("search")
            .label("Search")
            .placeholder("Search", rgb(DIM))
            .color(rgb(INK))
            .single_line()
            .h(24.)
            .py(3.)
            .grow(1.)
            .min_w(0.)
            .on_edit(|s: &mut Self| &mut s.m.search.input)
            .on_input_change(|s: &mut Self, tx: &mut Tx| {
                tx.instant();
                s.m.search_changed()
            })
            .on_focus_change(|s: &mut Self, focused, tx| {
                tx.instant();
                s.m.search.focused = focused;
            });
        let search = line()
            .size(l.search, 34.)
            .gap(8.)
            .px(13.)
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(if m.search.focused { TRACK } else { BORDER }))
            .child(self.icon(MagnifyingGlass, DIM))
            .child(input)
            .child(if m.search.input.text.is_empty() {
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
        let mut top = line().h(42.).pt(2.).justify_center().child(search);
        if m.view == View::Albums {
            let (order, icon) = m.album_control();
            top = top.child(
                line()
                    .absolute(11., 5.)
                    .h(34.)
                    .radius(11.)
                    .fill(rgb(PANEL))
                    .border(1., rgb(BORDER))
                    .child(
                        click("order", A::AlbumOrder(false))
                            .px(11.)
                            .gap(6.)
                            .h(32.)
                            .child(self.icon(SlidersHorizontal, DIM))
                            .child(weight(order, 14., DIM, 500.)),
                    )
                    .child(el().size(1., 32.).fill(rgb(TRACK)))
                    .child(
                        click("reverse", A::AlbumOrder(true))
                            .size(32., 32.)
                            .center()
                            .child(self.icon(icon, DIM)),
                    ),
            );
        }
        top
    }
    fn results(&self, l: Layout) -> El {
        let search = &self.m.search;
        let mut list = col().key("matches").grow(1.).scroll(ScrollSpec::default());
        for (i, (item, view)) in search.hits.iter().enumerate() {
            let hit = click(format!("hit-{i}"), A::Open(view.clone()))
                .preserve_focus_on_press(true)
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
            list = list.child(label("No results", 14., DIM).padding(8.))
        }
        col()
            .key("results")
            .absolute((l.main - l.search) / 2., 41.)
            .size(l.search, search.height())
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER))
            .padding(5.)
            .child(list)
    }
    fn hero_art(&self, it: &Item) -> El {
        if matches!(self.m.view, View::Playlist { .. }) && self.m.total >= 4 {
            let mut grid = col().size(200., 200.);
            for i in [0, 2] {
                let mut pair = row();
                for j in i..i + 2 {
                    if let Some(song) = self.m.item(j) {
                        pair = pair.child(self.art(song, 100.))
                    }
                }
                grid = grid.child(pair)
            }
            grid
        } else {
            self.art(it, 200.)
        }
    }
    fn artist_view(&self, l: Layout) -> El {
        let m = &self.m;
        let mut split = row().key("artist-split").grow(1.).min_h(0.);
        if l.main >= 600. {
            let index = col()
                .key("artist-index")
                .growth(GrowthSpec::default())
                .virtual_rows(
                    m.artists.len() + 2,
                    44.,
                    |_: &Self, i| format!("artist-{i}").into(),
                    |s, i| {
                        let key = format!("artist-{i}");
                        let Some(artist) = s.m.artists.get(i) else {
                            return el().key(key).h(44.);
                        };
                        let view = artist.artist_view();
                        let active = s.m.view == view;
                        let entry = click(key, A::Open(view))
                            .w_full()
                            .h(44.)
                            .gap(12.)
                            .px(8.)
                            .child(s.art(artist, 32.))
                            .child(label(&artist.title, 14., INK).shrink());
                        if active {
                            entry.fill(rgb(SELECT))
                        } else {
                            entry
                        }
                    },
                );
            split = split
                .child(
                    col()
                        .key("artist-list")
                        .w(NAV - 1.)
                        .pl(8.)
                        .pr(18.)
                        .scroll(ScrollSpec::default())
                        .child(index),
                )
                .child(el().w(1.).fill(rgb(0x1e1e1e)));
        }
        let mut tracks = col()
            .key("viewport")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .scroll_margin(PLAYER);
        for i in 0..m.total {
            if let Some(album) = m.releases.get(&i) {
                let play = click(format!("release-{i}"), A::Activate(i))
                    .size(72., 32.)
                    .center()
                    .gap(6.)
                    .fill(rgb(PRIMARY))
                    .child(self.icon(PlayFill, PANEL))
                    .child(label("Play", 14., PANEL));
                tracks = tracks.child(
                    line()
                        .key(format!("release-heading-{i}"))
                        .h(144.)
                        .pl(8.)
                        .pb(8.)
                        .gap(16.)
                        .child(self.art(album, 128.))
                        .child(
                            col()
                                .grow(1.)
                                .min_w(0.)
                                .h(128.)
                                .justify_end()
                                .gap(8.)
                                .child(weight(&album.title, 20., INK, 650.))
                                .child(label(&album.artist, 14., DIM))
                                .child(play),
                        ),
                );
            }
            tracks = tracks.child(self.track(i, l))
        }
        if m.total == 0 {
            tracks = tracks.child(label(m.status(), 14., DIM).key("status"))
        }
        tracks = tracks.child(el().key("end-padding").h(PLAYER));
        split.child(
            col()
                .key("discography")
                .grow(1.)
                .min_w(0.)
                .pl(8.)
                .pr(18.)
                .child(self.heading(l))
                .child(tracks),
        )
    }
    fn heading(&self, l: Layout) -> El {
        let m = &self.m;
        let mut bar = col().key(if m.detail.is_some() {
            "hero"
        } else {
            "table-head"
        });
        if let Some(it) = &m.detail {
            let buttons = line()
                .h(40.)
                .gap(5.)
                .child(
                    click("play-album", A::Activate(0))
                        .fill(rgb(PRIMARY))
                        .size(128., 40.)
                        .center()
                        .gap(8.)
                        .child(self.icon(PlayFill, PANEL))
                        .child(weight("Play", 16., PANEL, 500.)),
                )
                .child(
                    click("shuffle", A::ShuffleSource)
                        .fill(rgb(SELECT))
                        .size(126., 40.)
                        .center()
                        .gap(8.)
                        .child(self.icon(Shuffle, INK))
                        .child(weight("Shuffle", 16., INK, 500.)),
                );
            let buttons = if matches!(m.view, View::Playlist { .. }) {
                buttons
                    .child(click("edit", A::Edit).px(8.).child(label("Edit", 14., INK)))
                    .child(
                        click("delete", A::Delete)
                            .px(8.)
                            .child(label("Delete", 14., DIM)),
                    )
            } else {
                buttons
            };
            bar = bar.child(
                line()
                    .h(228.)
                    .pl(8.)
                    .pb(4.)
                    .gap(20.)
                    .child(self.hero_art(it))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .h(200.)
                            .justify_end()
                            .child(weight(&it.title, 36., INK, 700.))
                            .child(el().h(6.))
                            .child(label(
                                &it.artist,
                                if matches!(m.view, View::Playlist { .. }) {
                                    14.
                                } else {
                                    18.
                                },
                                DIM,
                            ))
                            .child(label(&m.metadata, 14., DIM).pt(6.))
                            .child(el().h(12.))
                            .child(buttons),
                    ),
            );
        } else if matches!(
            m.view,
            View::Songs(_) | View::Playlist { .. } | View::Artist { .. }
        ) {
            let mut buttons = line().h(40.).pl(9.).pb(8.).gap(12.).child(
                click("shuffle", A::ShuffleSource)
                    .size(90., 30.)
                    .center()
                    .gap(6.)
                    .fill(rgb(SELECT))
                    .child(self.icon(Shuffle, INK))
                    .child(weight("Shuffle", 14., INK, 500.)),
            );
            if matches!(m.view, View::Artist { .. }) {
                return bar.child(buttons);
            }
            if !matches!(m.view, View::Songs(_)) {
                buttons = buttons.child(weight(m.view.name(), 16., INK, 600.))
            }
            bar = bar.child(buttons)
        }
        if matches!(m.view, View::Playlist { .. }) && !m.selected.rows.is_empty() {
            bar = bar.child(
                line()
                    .gap(12.)
                    .pl(8.)
                    .h(32.)
                    .child(click("move-up", A::MoveSongs(true)).child(label("Move up", 13., DIM)))
                    .child(click("move-down", A::MoveSongs(false)).child(label(
                        "Move down",
                        13.,
                        DIM,
                    )))
                    .child(click("remove-selected", A::RemoveSongs).child(label(
                        "Remove selected",
                        13.,
                        DIM,
                    ))),
            );
        }
        let sort = |field: &'static str, t: &'static str| {
            let active = m.sort_icon(field).is_some();
            click(field, A::Sort(field)).child(label(t, 12., if active { INK } else { DIM }))
        };
        let mut headers = line()
            .gap(12.)
            .px(8.)
            .h(31.)
            .child(label("#", 12., DIM).w(32.));
        if matches!(m.view, View::Album { .. }) {
            headers = headers
                .child(label("Title", 12., DIM).w(l.title))
                .child(label("Artist", 12., DIM).w(l.album));
        } else {
            let mut title = line()
                .w(l.title)
                .child(sort("title", "Title"))
                .child(el().w(8.));
            if matches!(m.view, View::Songs(_)) {
                title = title.child(sort("artist", "Artist"))
            }
            let mut album = line().w(l.album).child(sort("album", "Album"));
            if let Some(i) = m.sort_icon("title").or(m.sort_icon("artist")) {
                title = title.child(self.icon(i, INK))
            }
            if let Some(i) = m.sort_icon("album") {
                album = album.child(self.icon(i, INK))
            }
            headers = headers.child(el().w(40.)).child(title).child(album);
        }
        bar.child(headers.child(right("Time", 48.)))
            .child(el().h(1.).fill(rgb(BORDER)))
            .pb(4.)
    }
    fn link(&self, i: usize, name: &str, id: &str, artist: bool, width: f32) -> El {
        let text = label(name, 14., DIM).w(width);
        if id.is_empty() {
            return text;
        }
        let view = if artist {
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
        text.key(format!("credit-{i}"))
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Self, tx: &mut Tx| s.act(A::Open(view.clone()), tx))
    }
    fn track(&self, i: usize, l: Layout) -> El {
        let outer = col().key(format!("row-{i}")).w_full().h(ROW).padding(2.);
        let Some(it) = self.m.item(i) else {
            return outer;
        };
        let selected = self.m.selected.rows.contains(&i);
        let playing = self.m.now.as_ref().is_some_and(|n| n.id == it.id);
        let gen_id = self.m.generation;
        let detail = matches!(self.m.view, View::Album { .. } | View::Artist { .. });
        let number = if detail {
            it.track.unwrap_or(i + 1)
        } else {
            i + 1
        };
        let mut song = line()
            .w_full()
            .h(44.)
            .px(6.)
            .gap(12.)
            .radius(8.)
            .child(label(number.to_string(), 12., DIM).w(32.));
        if detail {
            song = song
                .child(label(&it.title, 14., if playing { ACCENT } else { INK }).w(l.title))
                .child(self.link(i, &it.artist, &it.artist_id, true, l.album))
        } else {
            song = song
                .child(self.art(it, 40.))
                .child(info(it, playing).w(l.title))
                .child(self.link(i, &it.album, &it.album_id, false, l.album))
        }
        if self.m.view != View::Artists {
            song = song.child(right(&it.time, 48.))
        }
        outer
            .child(if selected {
                song.fill(rgb(SELECT))
            } else {
                song.hover_fill(rgb(HOVER))
            })
            .on_drag(move |s: &mut Self, d, tx| {
                if d.cancelled() || gen_id != s.m.generation {
                    s.dragging = false;
                    return;
                }
                match d.phase {
                    Phase::Down => s.dragging = false,
                    Phase::Move => s.dragging |= d.dx.hypot(d.dy) > 5.,
                    Phase::Up if s.dragging || d.dx.hypot(d.dy) > 5. => {
                        s.dragging = false;
                        let [x, y] = d.window_point();
                        tx.element_at(x, y, move |s: &mut Self, hit, tx| {
                            if s.m.generation != gen_id {
                                return;
                            }
                            let Some(target) = hit.as_ref().and_then(|h| h.data::<DropTarget>())
                            else {
                                return;
                            };
                            if !s.m.selected.rows.contains(&i) {
                                s.m.act(A::Select(i, false, false))
                            }
                            s.act(
                                match target {
                                    DropTarget::Queue => A::Add,
                                    DropTarget::Playlist(id) => A::Append(id.clone()),
                                },
                                tx,
                            );
                        });
                    }
                    Phase::Up => {
                        let mods = tx.mods();
                        s.act(
                            if d.clicks == 2 {
                                A::Activate(i)
                            } else {
                                A::Select(i, mods.shift, mods.cmd || mods.ctrl)
                            },
                            tx,
                        )
                    }
                }
            })
    }
    fn tile(&self, i: usize, n: f32) -> El {
        let d = col().key(format!("tile-{i}")).size(n, n + 44.).padding(2.);
        let Some(it) = self.m.item(i) else { return d };
        d.child(
            col()
                .w_full()
                .h_full()
                .padding(6.)
                .radius(10.)
                .hover_fill(rgb(HOVER))
                .cursor(Cursor::Pointer)
                .child(self.art(it, n - 16.))
                .child(el().h(8.))
                .child(weight(&it.title, 14., INK, 500.).w_full())
                .child(label(it.caption(), 12., DIM).w_full())
                .on_press(move |s: &mut Self, tx: &mut Tx| s.act(A::Activate(i), tx)),
        )
    }
    fn queue_row(&self, index: usize) -> El {
        let mut at = index;
        let outer = col().key(format!("queue-row-{index}")).h(ROW).w_full();
        for (section, (name, items)) in self.m.queue_sections().into_iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            if at > items.len() {
                at -= items.len() + 1;
                continue;
            }
            if at == 0 {
                let mut header = line().h(ROW).child(weight(name, 14., INK, 600.).grow(1.));
                if section == 1 {
                    header = header
                        .child(click("clear-queue", A::ClearQueue).child(label("Clear", 13., DIM)))
                }
                return outer.child(header);
            }
            let j = at - 1;
            let it = &items[j];
            let mut row = line()
                .h(ROW)
                .gap(10.)
                .pr(6.)
                .radius(7.)
                .hover_fill(rgb(HOVER))
                .child(
                    click(format!("q-{}", it.key), A::Queue(it.key))
                        .grow(1.)
                        .min_w(0.)
                        .gap(10.)
                        .child(self.art(it, 40.))
                        .child(info(it, section == 0).grow(1.).shrink()),
                );
            if section == 1 {
                if j > 0 {
                    row = row.child(
                        click(format!("up-{j}"), A::MoveBefore(it.key, items[j - 1].key))
                            .child(self.icon(ArrowUp, DIM)),
                    )
                }
                if j + 1 < items.len() {
                    row = row.child(
                        click(format!("down-{j}"), A::MoveBefore(items[j + 1].key, it.key))
                            .child(self.icon(ArrowDown, DIM)),
                    )
                }
                row = row.child(
                    click(format!("remove-{j}"), A::Remove(it.key)).child(self.icon(X, DIM)),
                );
            } else {
                row = row.child(label(&it.time, 12., DIM))
            }
            return outer.child(row);
        }
        outer
    }
    fn queue(&self) -> El {
        let count = self
            .m
            .queue_sections()
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(_, items)| items.len() + 1)
            .sum::<usize>();
        let body = if count == 0 {
            label("Queue is empty", 14., DIM).pt(12.)
        } else {
            col()
                .key("queue-scroll")
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .key("queue-items")
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            count,
                            ROW,
                            |_: &Self, i| format!("queue-row-{i}").into(),
                            |s, i| s.queue_row(i),
                        ),
                )
        };
        col()
            .key("queue")
            .data(DropTarget::Queue)
            .w(QUEUE)
            .pl(17.)
            .pr(16.)
            .pt(44.)
            .fill(rgb(if self.dragging { SELECT } else { SIDE }))
            .child(body)
            .child(el().absolute(0., 0.).w(1.).h_full().fill(rgb(0x1e1e1e)))
    }
    fn slider(&self, volume: bool) -> El {
        let m = &self.m;
        let progress = if volume {
            if m.muted { 0. } else { m.volume }
        } else {
            (m.pos / m.duration.max(1.)).clamp(0., 1.) as f32
        };
        let d = col()
            .key(if volume { "volume" } else { "seek" })
            .h(16.)
            .justify_center()
            .cursor(Cursor::Pointer)
            .child(
                row()
                    .h(4.)
                    .radius(2.)
                    .fill(rgb(TRACK))
                    .child(el().h_full().radius(2.).w_frac(progress).fill(rgb(INK))),
            )
            .on_press(move |s: &mut Self, tx: &mut Tx| {
                if let Some(p) = tx.press_point() {
                    let f = (p.x / p.w) as f64;
                    s.m.act(if volume { A::Volume(f) } else { A::Seek(f) })
                }
            });
        if volume { d.w(112.) } else { d.grow(1.) }
    }
    fn player(&self, l: Layout, h: f32) -> El {
        let m = &self.m;
        let side = (l.main - 48. - 192.) / 2.;
        let mut current = line().w(side).gap(10.);
        if let Some(it) = &m.now {
            current = current
                .child(self.art(it, 40.))
                .child(info(it, false).grow(1.).shrink())
        } else {
            current = current
                .child(self.icon(MusicNotes, DIM))
                .child(label("Nothing playing", 14., DIM).shrink())
        }
        let mut controls = line().gap(8.);
        for (j, (icon, c, a)) in m.transport().into_iter().enumerate() {
            let button = click(format!("control-{j}"), a)
                .size(32., 32.)
                .center()
                .child(self.icon(icon, c));
            controls = controls.child(if j == 2 {
                button.fill(rgb(PRIMARY)).radius(16.)
            } else {
                button
            })
        }
        let mut volume = line().w(side + 40.).gap(5.).justify_end().child(
            click("mute", A::Mute)
                .size(30., 30.)
                .center()
                .child(self.icon(m.volume_icon(), INK)),
        );
        if l.main >= 580. {
            volume = volume.child(self.slider(true))
        }
        let toggle = click("toggle", A::ShowQueue)
            .size(30., 30.)
            .center()
            .child(self.icon(if m.prefs.queue_open { QueueFill } else { Queue }, INK));
        volume = volume.child(if m.prefs.queue_open {
            toggle.fill(rgb(SELECT))
        } else {
            toggle
        });
        col()
            .key("player")
            .absolute(15., h - 83.)
            .size(l.main - 30., 78.)
            .radius(11.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER))
            .padding(9.)
            .gap(4.)
            .child(line().h(40.).child(current).child(controls).child(volume))
            .child(
                line()
                    .gap(8.)
                    .child(label(time(m.pos), 12., DIM).w(36.))
                    .child(self.slider(false))
                    .child(right(time(m.duration), 36.)),
            )
    }
    fn view(&self, cx: &mut Cx<Self>) -> El {
        theme::update(self.m.prefs.theme, cx.system_dark());
        let (width, h) = cx.window_size();
        let m = &self.m;
        let l = m.layout(width);
        let albums = m.view == View::Albums;
        let mut library = col().key("library").w(l.main).child(self.top(l));
        let content = if matches!(m.view, View::Artist { .. }) {
            self.artist_view(l)
        } else {
            let mut content = col()
                .key(format!("content-{}", m.generation))
                .grow(1.)
                .min_h(0.)
                .pl(8.)
                .pr(if albums { 24. } else { 18. });
            if !albums && m.view != View::Artists {
                content = content.child(self.heading(l))
            }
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
                        move |s, i| s.track(i, l),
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
                        .child(body),
                )
            } else {
                content = content.child(label(m.status(), 14., DIM).key("status").padding(8.))
            }
            content
        };
        library = library.child(content).child(self.player(l, h));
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
            .w_full()
            .h_full()
            .fill(rgb(BG))
            .child(self.sidebar())
            .child(library);
        let app = if m.prefs.queue_open {
            app.child(self.queue())
        } else {
            app
        };
        if let Some(dialog) = m.dialog {
            app.child(self.panel(dialog))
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
fn info(it: &Item, active: bool) -> El {
    col()
        .min_w(0.)
        .child(label(&it.title, 14., if active { ACCENT } else { INK }))
        .child(label(&it.artist, 12., DIM))
}
fn click(key: impl Into<String>, a: A) -> El {
    line()
        .key(key.into())
        .role("button")
        .radius(7.)
        .cursor(Cursor::Pointer)
        .hover_fill(rgb(HOVER))
        .on_press(move |s: &mut Music, tx: &mut Tx| s.act(a.clone(), tx))
}
fn main() {
    let app = App::new(AppSpec {
        min_size: Some((900., 600.)),
        ..AppSpec::new(
            "Muswag · Rune",
            (WIDTH, HEIGHT),
            || unreachable!(),
            Music::view,
        )
    });
    let handle = app.handle();
    app.init(move || Music::new(handle))
        .on_key_capture(Music::key)
        .run();
}
