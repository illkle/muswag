use super::*;
impl Music {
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
            let buttons =
                buttons.when_some(m.current_playlist().filter(|p| !p.readonly), |d, p| {
                    d.child(
                        click(cx, "edit", A::Edit(p.id.clone()))
                            .size(px(32.))
                            .justify_center()
                            .child(self.icon(PencilSimple, DIM)),
                    )
                    .child(
                        click(cx, "delete", A::Delete(p.id.clone()))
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
    pub(super) fn credits(&self, it: &Item, key: &str, size: f32, cx: &Ctx) -> Div {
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
                    .role(gpui::Role::Link)
                    .aria_label(name.clone())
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
    pub(super) fn track_info(&self, it: &Item, active: bool, scope: &str, cx: &Ctx) -> Div {
        if it.unavailable {
            return stack()
                .flex_1()
                .child(label("Not in local library", 14., INK).italic())
                .child(label(&it.id, 12., DIM));
        }
        stack()
            .flex_1()
            .child(label(&it.title, 14., if active { ACCENT } else { INK }))
            .child(self.credits(it, scope, 12., cx))
    }
    fn ordinal(&self, i: usize, it: &Item, number: usize, playing: bool, cx: &Ctx) -> Div {
        let cell = line().w(px(32.)).h_full().relative().flex_shrink_0();
        if playing {
            let (icon, status) = if self.m.recovering || self.m.buffering {
                (ArrowsClockwise, "Buffering")
            } else if self.m.playing {
                (Waveform, "Playing")
            } else {
                (PauseFill, "Paused")
            };
            return cell.child(
                div()
                    .id(("play-status", i))
                    .test_support()
                    .role(gpui::Role::Image)
                    .aria_label(status)
                    .child(self.icon(icon, ACCENT)),
            );
        }
        let number = if self.m.unplayable.contains(&it.id) {
            div()
                .id(("playback-error", i))
                .test_support()
                .role(gpui::Role::Image)
                .aria_label("Could not play this track")
                .tooltip(|_, cx| {
                    cx.new(|_| commands::Hint("Could not play this track"))
                        .into()
                })
                .child(self.icon(WarningCircle, 0xffaaaa))
                .into_any_element()
        } else {
            label(number.to_string(), 12., DIM).into_any_element()
        };
        if it.unavailable {
            return cell.child(number);
        }
        cell.child(
            div()
                .group_hover("track-row", |v| v.opacity(0.))
                .child(number),
        )
        .child(
            line()
                .id(("play-track", i))
                .role(gpui::Role::Button)
                .aria_label("Play track")
                .absolute()
                .left_0()
                .size(px(20.))
                .opacity(0.)
                .group_hover("track-row", |v| v.opacity(1.))
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    s.action(A::Activate(i), w, cx);
                }))
                .child(self.icon(PlayFill, INK)),
        )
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
            .test_support()
            .group("track-row")
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!("{} by {}", it.title, it.artist))
            .aria_selected(selected)
            .when(self.m.selected.cursor == Some(i), |v| {
                v.aria_active_descendant()
            })
            .aria_position_in_set(i + 1)
            .aria_size_of_set(self.m.total)
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |s, e, w, cx| s.library_menu(i, e, w, cx)),
            )
            .size_full()
            .px(px(6.))
            .gap(px(12.))
            .rounded(px(8.))
            .when(selected, |d| d.bg(rgb(SELECT)))
            .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .child(self.ordinal(i, it, number, playing, cx));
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
                .child(self.track_info(it, playing, &format!("track-credits-{i}"), cx))
                .child(
                    label(&it.album, 14., DIM)
                        .w(px(l.album))
                        .flex_shrink_0()
                        .id(("album-link", i))
                        .when(!it.album_id.is_empty(), |d| {
                            d.role(gpui::Role::Link)
                                .aria_label(it.album.clone())
                                .cursor_pointer()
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
                label(if it.unavailable { "-" } else { &it.time }, 12., DIM)
                    .w(px(48.))
                    .flex_shrink_0()
                    .text_right(),
            )
        }
        song = song.cursor_grab().when(it.unavailable, |v| v.opacity(0.55));
        let view = cx.weak_entity();
        outer.child(
            song.on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                s.queue_selection.clear();
                s.focus.focus(w, cx);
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
                .test_support()
                .role(gpui::Role::ListBoxOption)
                .aria_label(format!("{} by {}", it.title, it.artist))
                .aria_selected(selected)
                .when(self.m.selected.cursor == Some(i), |v| {
                    v.aria_active_descendant()
                })
                .aria_position_in_set(i + 1)
                .aria_size_of_set(self.m.total)
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |s, e, w, cx| s.library_menu(i, e, w, cx)),
                )
                .cursor_pointer()
                .when(selected, |d| d.bg(rgb(SELECT)))
                .when(!selected, |d| d.hover(|v| v.bg(rgb(HOVER))))
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                    s.queue_selection.clear();
                    s.focus.focus(w, cx);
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

    pub(super) fn library(&mut self, w: &mut Window, cx: &mut Ctx, l: Layout) -> Div {
        self.m.begin_frame(|image| {
            cx.drop_image(image, None);
        });
        self.restore_navigation(l);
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
        self.apply_navigation();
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
        let m = &self.m;
        if discography {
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
                .when(m.current_playlist().is_some_and(|p| !p.readonly), |v| {
                    self.playlist_target(v, w, cx)
                })
        }
    }
}
