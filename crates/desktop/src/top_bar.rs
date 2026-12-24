use super::*;

impl Music {
    pub(super) fn top(&self, l: Layout) -> El {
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
        if matches!(
            m.view,
            View::Artist { .. } | View::Album { .. } | View::Discography { .. }
        ) {
            let width = (l.main - l.search) / 2. - 8.;
            top = top.child(
                self.refresh_page()
                    .absolute(l.main - width - 8., 5.)
                    .w(width),
            );
        }
        if m.view == View::Albums {
            let (order, icon) = m.album_control();
            let compact = (l.main - l.search) / 2. < 176.;
            let split = !compact && m.prefs.album_order != AlbumOrder::Added;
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
                let reverse = m.prefs.album_order.reversed();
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
    pub(super) fn results(&self, l: Layout) -> El {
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
}
