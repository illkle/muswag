use super::*;

impl Music {
    fn search_field(&self, width: f32) -> El {
        let search = &self.m.search;
        let input = rune::text_input(&self.search, TextStyle::new(14., 400.))
            .key("search")
            .label("Search")
            .placeholder(
                if width >= 240. {
                    "Search library"
                } else {
                    "Search"
                },
                rgb(DIM),
            )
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
        let mut field = line()
            // Route presses on the icon, hint and padding to the inner editor.
            .key("search-field")
            .role("textbox")
            .size(width, 38.)
            .gap(9.)
            .pl(12.)
            .pr(9.)
            .radius(11.)
            .fill(rgb(theme::SEARCH))
            .border(1., rgb(if search.focused { NAV_INK } else { BORDER }))
            .child(
                self.icon_at(MagnifyingGlass, if search.focused { INK } else { DIM }, 17.)
                    .key("search-icon"),
            )
            .child(input);
        if !search.text.is_empty() {
            field = field.child(
                click("clear", A::ClearSearch)
                    .size(24., 24.)
                    .center()
                    .child(self.icon(X, DIM)),
            );
        } else if self.m.stale() {
            let help = "Refresh failed. Showing saved data.";
            let badge = if width >= 300. {
                label("Saved data", 12., DIM)
            } else {
                self.icon(WarningCircle, DIM)
            };
            field = field.child(
                badge
                    .key("saved-page")
                    .label("Saved data")
                    .help(help)
                    .mr(5.),
            );
        } else if width >= 220. {
            field = field.child(
                weight(
                    if cfg!(target_os = "macos") {
                        "⌘ F"
                    } else {
                        "Ctrl F"
                    },
                    11.,
                    DIM,
                    520.,
                )
                .px(6.)
                .py(2.)
                .radius(5.)
                .border(1., rgb(BORDER))
                .fill(rgb(BG)),
            );
        }
        field
    }

    fn album_order(&self, compact: bool) -> El {
        let (order, icon) = self.m.album_control();
        let split = !compact && self.m.prefs.album_order != AlbumOrder::Added;
        let mut button = click("order", A::AlbumMenu)
            .corners(if split { [9., 0., 0., 9.] } else { [9.; 4] })
            .h(34.)
            .center()
            .child(self.icon(SlidersHorizontal, NAV_INK));
        if compact {
            button = button.w(34.);
        } else {
            button = button.px(12.).gap(7.).child(weight(order, 13., INK, 500.));
        }
        let mut controls = line()
            .key("album-order-controls")
            .padding(1.)
            .h(36.)
            .radius(10.)
            .fill(rgb(PANEL))
            .border(1., rgb(BORDER))
            .child(button);
        if split {
            controls = controls.child(el().size(1., 18.).fill(rgb(TRACK))).child(
                click(
                    "reverse",
                    A::AlbumOrder(self.m.prefs.album_order.reversed()),
                )
                .label("Reverse sort order")
                .corners([0., 9., 9., 0.])
                .size(34., 34.)
                .center()
                .child(self.icon(icon, NAV_INK)),
            );
        }
        controls
    }

    fn favorites_filter(&self, kind: Media, on: bool, space: f32, reduced_motion: bool) -> El {
        let wide = space >= 171.;
        let compact = space < 138.;
        let (all, favorites) = if wide {
            (52., 102.)
        } else if compact {
            (38., 38.)
        } else {
            (44., 78.)
        };
        let offset = [if on { all } else { 0. }, 0.];
        let width = if on { favorites } else { all };
        // Keep only the thumb moving. Replacing a filtered virtual list and
        // resizing the window should never animate all of the library rows.
        let previous = self.filter_width.get();
        let same_section = self.filter_kind.replace(Some(kind)) == Some(kind);
        if !same_section || reduced_motion || (previous != all && previous != favorites) {
            self.filter_offset.snap(offset);
            self.filter_width.snap(width);
        } else {
            self.filter_offset.set(offset);
            self.filter_width.set(width);
        }
        let motion = rune::Curve::tween(0.16, rune::Easing::EASE_OUT);
        let mut group = line()
            .key("library-filter")
            .role("radiogroup")
            .label("Library filter")
            .focus_group()
            .orientation(rune::Orientation::Horizontal)
            .size(all + favorites + 6., 36.)
            .padding(3.)
            .radius(10.)
            .fill(rgb(theme::FILTER))
            .border(1., rgb(BORDER))
            .child(
                el().key("filter-thumb")
                    .absolute(3., 3.)
                    .h(30.)
                    .live_width(self.filter_width.smooth_with(motion))
                    .live_offset(self.filter_offset.smooth_with(motion))
                    .radius(7.)
                    .fill(rgb(theme::THUMB))
                    .shadow(
                        1.,
                        3.,
                        Color::BLACK.alpha(if theme::light() { 0.10 } else { 0.22 }),
                    )
                    .a11y_hidden(),
            );
        for (key, name, filtered, width) in [
            ("all-filter", "All", false, all),
            ("favorites-filter", "Favorites", true, favorites),
        ] {
            let selected = on == filtered;
            let color = if selected { INK } else { NAV_INK };
            let mut segment = line()
                .key(key)
                .role("radio")
                .label(name)
                .focusable(true)
                .focus_selected(selected)
                .checked(selected)
                .cursor(Cursor::Pointer)
                .size(width, 30.)
                .center()
                .gap(6.)
                .radius(7.)
                .on_press(move |s: &mut Music, tx: &mut Tx| {
                    if !selected {
                        s.act(A::Open(s.m.library_view(kind, filtered)), tx);
                    }
                });
            if !selected {
                segment = segment.hover_fill(rgb(INK).alpha(0.05));
            }
            if filtered && (wide || compact) {
                segment = segment.child(self.icon_at(
                    if selected { HeartFill } else { Heart },
                    color,
                    15.,
                ));
            }
            if filtered && compact {
                segment = segment.help("Favorites");
            } else {
                segment =
                    segment.child(weight(name, 13., color, if selected { 580. } else { 480. }));
            }
            group = group.child(segment);
        }
        group
    }

    pub(super) fn filter_key(&mut self, key: &Key, tx: &mut Tx) -> bool {
        if !matches!(tx.focused(), Some("all-filter" | "favorites-filter")) {
            return false;
        }
        let Some((kind, on)) = self.m.view.library_filter() else {
            return false;
        };
        let next = match key {
            Key::Home => false,
            Key::End => true,
            Key::Left | Key::Right | Key::Up | Key::Down => !on,
            Key::Enter => on,
            Key::Text(s) if s == " " => on,
            _ => return false,
        };
        if next != on {
            self.act(A::Open(self.m.library_view(kind, next)), tx);
        }
        tx.focus(
            if next {
                "favorites-filter"
            } else {
                "all-filter"
            },
            true,
        );
        true
    }

    pub(super) fn top(&self, l: Layout, reduced_motion: bool) -> El {
        let m = &self.m;
        let side = l.search_x - l.gutter;
        let mut leading = line().w(side);
        if let Some((kind, on)) = m.view.library_filter() {
            leading = leading.child(self.favorites_filter(kind, on, side, reduced_motion));
        } else {
            self.filter_kind.set(None);
        }
        let space = l.main - l.header_right - l.search_x - l.search;
        let trailing = line().w(space).justify_end();
        let trailing = match m.view {
            View::Albums { .. } => trailing.child(self.album_order(space < 166.)),
            View::Songs(_) => trailing.child(self.shuffle_button(space < 122.)),
            _ => trailing,
        };
        line()
            .key("top-bar")
            .absolute(0., 0.)
            .size(l.main, TOP)
            .pl(l.gutter)
            .pr(l.header_right)
            .window_drag()
            .wheel_passes_below()
            // Hold the shade behind the floating controls, then fade it to
            // zero before the first row. Keep the covers visible on scroll.
            .child(
                el().absolute(0., 0.)
                    .size(l.main, TOP + CONTENT_INSET)
                    .linear_gradient(
                        std::f32::consts::PI,
                        [
                            (0., rgb(BG)),
                            (0.34, rgb(BG).alpha(0.96)),
                            (0.64, rgb(BG).alpha(0.78)),
                            (0.82, rgb(BG).alpha(0.38)),
                            (1., rgb(BG).alpha(0.)),
                        ],
                    ),
            )
            .child(leading)
            .child(self.search_field(l.search))
            .child(trailing)
    }

    pub(super) fn results(&self, l: Layout) -> El {
        let search = &self.m.search;
        let width = l.search.max(460.).min(l.main - 2. * l.gutter);
        let mut list = col().key("matches").grow(1.).scroll(ScrollSpec::default());
        for (i, result) in search.hits.iter().enumerate() {
            let item = &result.item;
            let selected = search.cursor == Some(i);
            let mut hit = click(format!("hit-{i}"), A::OpenHit(i))
                .preserve_focus_on_press(true)
                .disabled(!search.current())
                .label(format!("{}, {}", item.title, item.artist))
                .a11y_selected(selected)
                .h(result.height())
                .px(9.)
                .gap(11.)
                .child(self.art(item, 38.))
                .child(
                    col()
                        .min_w(0.)
                        .grow(1.)
                        .shrink()
                        .child(row_title(&item.title, false))
                        .child(
                            label(&item.artist, 13., DIM).max_lines(if result.is_song() {
                                2
                            } else {
                                1
                            }),
                        ),
                );
            if result.is_song() {
                hit = hit.help(format!("{} — {}", item.title, item.artist)).child(
                    click(format!("play-hit-{i}"), A::PlayHit(i))
                        .preserve_focus_on_press(true)
                        .disabled(!search.current())
                        .label(format!("Play {}", item.title))
                        .help("Play song")
                        .size(32., 32.)
                        .center()
                        .hover_fill(rgb(TRACK))
                        .child(self.icon(PlayFill, INK)),
                );
            }
            list = list.child(if selected { hit.fill(rgb(SELECT)) } else { hit });
        }
        if search.hits.is_empty() {
            use muswag_library::SearchLimit;
            let message = match search.limit {
                Some(SearchLimit::Bytes(n)) => format!("Search is limited to {n} bytes"),
                Some(SearchLimit::Words(n)) => format!("Search is limited to {n} words"),
                None => "No results".into(),
            };
            list = line()
                .h(ROW)
                .px(12.)
                .gap(10.)
                .child(self.icon(MagnifyingGlass, DIM))
                .child(panel::prose(message, 14., DIM).shrink().key("no-results"));
        }
        surface(col())
            .key("results")
            // Consume presses on empty space before they reach a tile or row underneath.
            .preserve_focus_on_press(true)
            .on_press(|_: &mut Self| {})
            .role("group")
            .absolute(
                (l.search_x + (l.search - width) / 2.)
                    .clamp(l.gutter, (l.main - l.gutter - width).max(l.gutter)),
                ((TOP + 38.) / 2. + 6.).max(l.caption_height),
            )
            .size(width, search.height())
            .padding(5.)
            .child(list)
    }
}
