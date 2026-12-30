use super::*;
use muswag_library::{Kind, SearchLimit};

impl Music {
    fn no_results(&self, limit: Option<SearchLimit>) -> El {
        let message = match limit {
            Some(SearchLimit::Bytes(n)) => format!("Search is limited to {n} bytes"),
            Some(SearchLimit::Words(n)) => format!("Search is limited to {n} words"),
            None => "No results".into(),
        };
        line()
            .h(ROW)
            .px(12.)
            .gap(10.)
            .child(self.icon(MagnifyingGlass, DIM))
            .child(panel::prose(message, 14., DIM).shrink().key("no-results"))
    }

    fn result_row(&self, i: usize, item: &Item, quick: bool) -> El {
        let target = context_menu::Target::hit(item, i, quick);
        let menu = target.clone();
        let song = item.search_kind == Some(Kind::Song);
        let subtitle = item.hit_subtitle();
        let (key, selected, open, play) = if quick {
            (
                format!("hit-{i}"),
                self.m.search.cursor == Some(i),
                A::OpenHit(i),
                A::PlayHit(i),
            )
        } else {
            (
                format!("row-{i}"),
                self.m.selected.cursor == Some(i),
                A::Activate(i),
                A::PlayResult(i),
            )
        };
        let disabled = quick && !self.m.search.current();
        let mut hit = click(key, open)
            .hover_group()
            .on_secondary_press(move |s: &mut Music, p, tx| s.open_menu(menu.clone(), p, tx))
            .preserve_focus_on_press(quick)
            .disabled(disabled)
            .label(format!("{}, {subtitle}", item.title))
            .a11y_selected(selected)
            .h(if !quick || song { RESULT_HEIGHT } else { ROW })
            .px(9.)
            .gap(11.)
            .child(self.art(item, if quick { 38. } else { 44. }))
            .child(
                col()
                    .min_w(0.)
                    .grow(1.)
                    .shrink()
                    .child(row_title(&item.title, false))
                    .child(label(&subtitle, 13., DIM).max_lines(if song { 2 } else { 1 })),
            );
        if song {
            hit = hit.help(format!("{} — {subtitle}", item.title)).child(
                click(
                    format!("play-{}-{i}", if quick { "hit" } else { "result" }),
                    play,
                )
                .preserve_focus_on_press(quick)
                .disabled(disabled)
                .label(format!("Play {}", item.title))
                .help("Play song")
                .size(32., 32.)
                .center()
                .hover_fill(rgb(TRACK))
                .child(self.icon(PlayFill, INK)),
            );
        }
        hit = hit.child(
            self.more_button(
                format!("more-{}-{i}", if quick { "hit" } else { "result" }),
                target,
            )
            .disabled(disabled),
        );
        if selected { hit.fill(rgb(SELECT)) } else { hit }
    }

    pub(crate) fn search_page(&self, l: Layout, query: &str, kind: Option<Kind>) -> El {
        let m = &self.m;
        let mut filters = line().key("result-filters").gap(4.).h(40.);
        for (id, name, filter) in [
            ("all", "All", None),
            ("songs", "Songs", Some(Kind::Song)),
            ("albums", "Albums", Some(Kind::Album)),
            ("artists", "Artists", Some(Kind::Artist)),
            ("playlists", "Playlists", Some(Kind::Playlist)),
        ] {
            let on = kind == filter;
            let mut button = click(format!("filter-{id}"), A::SearchFilter(filter))
                .a11y_selected(on)
                .label(name)
                .px(if l.main < 420. { 6. } else { 12. })
                .h(30.)
                .center()
                .child(weight(
                    name,
                    13.,
                    if on { INK } else { NAV_INK },
                    if on { 580. } else { 480. },
                ));
            if on {
                button = button.fill(rgb(SELECT));
            }
            filters = filters.child(button);
        }
        let title = format!("Results for “{query}”");
        let mut heading = line().h(36.).gap(12.).child(
            weight(&title, 21., INK, 620.)
                .key("search-title")
                .help_when_truncated(title)
                .grow(1.)
                .min_w(0.)
                .shrink(),
        );
        if !m.loading {
            heading = heading.child(figure(m.total.to_string(), DIM).key("result-count"));
        }
        let mut page = self.scrollable(l.gutter - CONTENT_INSET);
        if m.total == 0 {
            page = page.child(if m.loading || !m.error.is_empty() {
                self.empty_library()
            } else {
                col()
                    .grow(1.)
                    .pt(24.)
                    .items_center()
                    .child(self.no_results(muswag_library::search_limit(query)))
                    .child(label(
                        if kind.is_none() {
                            "Try another title or artist."
                        } else {
                            "Try another type or select All."
                        },
                        14.,
                        DIM,
                    ))
            });
        } else {
            page = page.child(
                col()
                    .key("items")
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        m.total,
                        RESULT_HEIGHT,
                        |_: &Self, i| format!("row-{i}").into(),
                        |s, i| match s.m.item(i) {
                            Some(item) => s.result_row(i, item, false),
                            None => el().key(format!("row-{i}")).h(RESULT_HEIGHT),
                        },
                    )
                    .virtual_rows_version(m.generation),
            );
        }
        col()
            .grow(1.)
            .min_h(0.)
            .pt(TOP)
            .child(col().px(l.gutter).pb(6.).child(heading).child(filters))
            .child(page.pb(PLAYER + 8.).scroll_bar_styled(bar_style()))
    }

    pub(crate) fn results(&self, l: Layout) -> El {
        let search = &self.m.search;
        let width = l.search.max(460.).min(l.main - 2. * l.gutter);
        let mut list = col().key("matches").grow(1.).scroll(ScrollSpec::default());
        for (i, result) in search.hits.iter().enumerate() {
            list = list.child(self.result_row(i, &result.item, true));
        }
        let mut panel = surface(col())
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
            .padding(5.);
        if search.hits.is_empty() {
            return panel.child(self.no_results(search.limit));
        }
        panel = panel.child(list);
        let all = View::Search {
            query: search.text.trim().to_owned(),
            kind: None,
        };
        let mut footer = click("all-results", A::Open(all))
            .h(36.)
            .px(10.)
            .gap(10.)
            .preserve_focus_on_press(true)
            .disabled(!search.current())
            .child(self.icon(MagnifyingGlass, NAV_INK))
            .child(weight("View all results", 13., INK, 520.).grow(1.));
        if search.cursor.is_none() {
            footer = footer.child(label("Enter", 12., DIM).key("all-results-enter"));
        }
        panel.child(footer)
    }
}
