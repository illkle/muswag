use super::*;

// Virtual rows can be rebuilt without repeating their layout callbacks.
// Retain the measured text bounds for as long as that row is visible.
pub(super) struct PlayingRow {
    pub(super) laid_out: bool,
    mask: Option<visualizers::RowMask>,
}

// Match the animated spinner while the shader warms up or motion is disabled.
fn still_dots(mut slot: El) -> El {
    for i in 0..12 {
        let angle = std::f32::consts::TAU * i as f32 / 12.;
        let size = 2. + i as f32 / 8.;
        let center = 16. - size * 0.5;
        slot = slot.child(
            el().absolute(center + 8. * angle.cos(), center + 8. * angle.sin())
                .size(size, size)
                .radius(size * 0.5)
                .fill(rgb(INK).alpha(0.3 + i as f32 * 0.06)),
        );
    }
    slot
}

// Isolate only the decoration. Text, covers and pointer targets stay in the normal row.
impl Music {
    fn playing_layer(&self, i: usize, mask: Option<&visualizers::RowMask>) -> El {
        let shader = self.lab.row_shader(mask, self.playing_palette());
        let mask = mask.cloned();
        el().key(format!("playing-wave-{i}"))
            .on_visible(move |s: &mut Music, on, tx| {
                s.visible = tx.window_visible();
                if on {
                    s.waves.get_mut().insert(
                        i,
                        PlayingRow {
                            laid_out: false,
                            mask: mask.clone(),
                        },
                    );
                } else {
                    s.waves.get_mut().remove(&i);
                }
            })
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .radius(8.)
            .fill(rgb(INK).alpha(0.1))
            .shader(shader)
    }

    fn hero_art(&self, it: &Item, n: f32) -> El {
        if matches!(self.m.view, View::Playlist { .. }) && self.m.playlist_art.len() >= 4 {
            let mut grid = col().size(n, n);
            for i in [0, 2] {
                let mut pair = row();
                for j in i..i + 2 {
                    if let Some(song) = self.m.item(self.m.playlist_art[j]) {
                        pair = pair.child(self.art(song, n / 2.))
                    }
                }
                grid = grid.child(pair)
            }
            grid
        } else if let Some(song) = self.m.playlist_art.first().and_then(|i| self.m.item(*i)) {
            self.art(song, n)
        } else if matches!(self.m.view, View::Playlist { .. }) {
            el().size(n, n)
                .center()
                .radius(5.)
                .fill(rgb(SELECT))
                .child(self.icon(Playlist, QUIET))
        } else {
            self.art(it, n)
        }
    }
    pub(super) fn artist_page(&self, l: Layout) -> El {
        let m = &self.m;
        let mut page = col()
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
            .pr(18.)
            .child(el().h(TOP));
        if let Some(artist) = &m.detail {
            let size = if l.main < 480. { 112. } else { 200. };
            page = page.child(
                line()
                    .key("artist-header")
                    .pl(8.)
                    .pt(12.)
                    .pb(16.)
                    .gap(20.)
                    .child(self.art(artist, size))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .h(size)
                            .justify_end()
                            .gap(6.)
                            .child(weight(
                                &artist.title,
                                if l.main < 700. { 24. } else { 36. },
                                INK,
                                700.,
                            ))
                            .child(label(&m.metadata, 14., DIM))
                            .child(
                                secondary(click("shuffle", A::ShuffleSource))
                                    .size(126., 40.)
                                    .center()
                                    .gap(6.)
                                    .disabled(m.total == 0)
                                    .child(self.icon(Shuffle, INK))
                                    .child(weight("Shuffle", 16., INK, 500.)),
                            ),
                    ),
            );
            for (key, title, range) in [
                ("artist-albums", "Albums", 0..artist.own_albums),
                ("appears-on", "Appears On", artist.own_albums..m.total),
            ] {
                if range.is_empty() {
                    continue;
                }
                let start = range.start;
                page = page
                    .child(
                        line()
                            .key(key)
                            .h(48.)
                            .pl(8.)
                            .child(weight(title, 24., INK, 600.)),
                    )
                    .child(
                        col()
                            .key(format!("{key}-grid"))
                            .virtual_grid(
                                range.len(),
                                (l.tile, l.tile + 44.),
                                move |_: &Self, i| format!("tile-{}", start + i).into(),
                                move |s, i| s.tile(start + i, l.tile),
                            )
                            .virtual_rows_version(m.generation),
                    );
            }
        } else {
            page = page.child(label(m.status(), 14., DIM).key("status").padding(8.));
        }
        col().grow(1.).min_h(0.).child(
            page.child(el().h(PLAYER + 16.))
                .scroll_bar_styled(library_bar()),
        )
    }

    pub(super) fn discography(&self, l: Layout, animate: bool) -> El {
        let m = &self.m;
        let mut split = row().grow(1.).min_h(0.);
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
                        let view = artist.discography();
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
                        .child(el().h(TOP))
                        .child(index)
                        .scroll_bar_styled(bar_style().track_offset(TOP, 0.)),
                )
                .child(el().w(1.).fill(rgb(0x1e1e1e)));
        }
        let mut tracks = col()
            .key("viewport")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .scroll_margin(PLAYER)
            .on_scroll_offset({
                let offset = self.offset.clone();
                move |p| offset.set(p)
            });
        let list = col()
            .key("releases")
            .growth(GrowthSpec::default())
            .virtual_rows(
                m.total,
                ROW,
                |_: &Self, i| format!("release-row-{i}").into(),
                move |s, i| s.release_row(i, l, animate),
            )
            .virtual_row_heights(|s: &Self, i| {
                if s.m.releases.contains_key(&i) {
                    ROW + 144.
                } else {
                    ROW
                }
            })
            .virtual_row_heights_version(m.generation)
            .virtual_rows_version(m.generation);
        tracks = tracks
            .pl(8.)
            .pr(18.)
            .pb(PLAYER)
            .child(el().h(TOP))
            .child(self.heading(l));
        if m.total == 0 {
            tracks = tracks.child(label(m.status(), 14., DIM).key("status"))
        } else {
            tracks = tracks.child(list);
        }
        split.child(
            col()
                .key("discography")
                .grow(1.)
                .min_w(0.)
                .child(tracks.scroll_bar_styled(library_bar())),
        )
    }
    fn release_row(&self, i: usize, l: Layout, animate: bool) -> El {
        let mut tracks = col().key(format!("release-row-{i}")).w_full();
        if let Some(album) = self.m.releases.get(&i) {
            let play = primary(click(format!("release-{i}"), A::Activate(i)))
                .size(72., 32.)
                .center()
                .gap(6.)
                .child(self.icon(PlayFill, PANEL))
                .child(label("Play", 14., PANEL));
            tracks = tracks.child(
                line()
                    .key(format!("release-heading-{i}"))
                    .h(144.)
                    .pl(8.)
                    .pb(8.)
                    .gap(16.)
                    .child(
                        click(
                            format!("artist-album-{i}"),
                            A::Open(View::Album {
                                id: album.id.clone(),
                                name: album.title.clone(),
                            }),
                        )
                        .child(self.art(album, 128.)),
                    )
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .h(128.)
                            .justify_end()
                            .gap(8.)
                            .child(weight(&album.title, 20., INK, 650.))
                            .child(label(&album.release_info, 14., DIM))
                            .child(play),
                    ),
            );
        }

        tracks.child(self.track(i, l, animate))
    }
    pub(super) fn heading(&self, l: Layout) -> El {
        let m = &self.m;
        let mut bar = col().w_full().key(if m.detail.is_some() {
            "hero"
        } else {
            "table-head"
        });
        if let Some(it) = &m.detail {
            let compact = l.main < 700.;
            let n = if l.main < 480. { 112. } else { 200. };
            let action = |key, action, icon, title, primary| {
                let node = click(key, action);
                let mut b = (if primary {
                    super::primary(node)
                } else {
                    secondary(node)
                })
                .size(if compact { 40. } else { 128. }, 40.)
                .center()
                .gap(6.)
                .child(self.icon(icon, if primary { PANEL } else { INK }));
                if !compact {
                    b = b.child(weight(title, 16., if primary { PANEL } else { INK }, 500.))
                }
                b
            };
            let mut buttons = line()
                .h(40.)
                .gap(5.)
                .child(action("play-album", A::Activate(0), PlayFill, "Play", true))
                .child(action(
                    "shuffle",
                    A::ShuffleSource,
                    Shuffle,
                    "Shuffle",
                    false,
                ));
            if let Some(p) = m.current_playlist().filter(|p| !p.readonly) {
                buttons = buttons
                    .child(
                        click("edit", A::Edit(p.id.clone()))
                            .size(30., 32.)
                            .center()
                            .child(self.icon(PencilSimple, INK)),
                    )
                    .child(
                        click("delete", A::Delete(p.id.clone()))
                            .size(30., 32.)
                            .center()
                            .child(self.icon(Trash, DIM)),
                    );
            }
            bar = bar.child(
                line()
                    .h(228.)
                    .pl(8.)
                    .pb(4.)
                    .gap(20.)
                    .child(if matches!(m.view, View::Album { .. }) {
                        self.draggable(self.hero_art(it, n), Source::Album(it.id.clone(), None))
                    } else {
                        self.hero_art(it, n)
                    })
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .h(200.)
                            .justify_end()
                            .child(weight(
                                &it.title,
                                if compact { 24. } else { 36. },
                                INK,
                                700.,
                            ))
                            .child(el().h(6.))
                            .child(if matches!(m.view, View::Playlist { .. }) {
                                label(&it.artist, 14., DIM)
                            } else {
                                credits(it, 18.)
                            })
                            .child(label(&m.metadata, 14., DIM).pt(6.))
                            .child(el().h(12.))
                            .child(buttons),
                    ),
            );
        } else if matches!(
            m.view,
            View::Songs(_) | View::Playlist { .. } | View::Discography { .. }
        ) {
            let mut buttons = line()
                .key("track-actions")
                .h(40.)
                .pl(9.)
                .pb(8.)
                .gap(12.)
                .child(
                    secondary(click("shuffle", A::ShuffleSource))
                        .size(90., 30.)
                        .center()
                        .gap(6.)
                        .child(self.icon(Shuffle, INK))
                        .child(weight("Shuffle", 14., INK, 500.)),
                );
            if matches!(m.view, View::Discography { .. }) {
                return bar.child(buttons);
            }
            if !matches!(m.view, View::Songs(_)) {
                buttons = buttons.child(weight(m.view.name(), 16., INK, 600.))
            }
            bar = bar.child(buttons)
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
            headers = headers.child(label("Title", 12., DIM).w(l.title));
            if m.show_credits {
                headers = headers.child(label("Artist", 12., DIM).key("artist-column").w(l.album));
            }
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
        bar.child(
            headers
                .key(if matches!(m.view, View::Album { .. }) {
                    "album-columns"
                } else {
                    "song-columns"
                })
                .child(right("Time", 48.)),
        )
        .child(el().h(1.).fill(rgb(BORDER)))
        .pb(4.)
    }
    pub(super) fn track(&self, i: usize, l: Layout, animate: bool) -> El {
        let outer = col().key(format!("row-{i}")).w_full().h(ROW).padding(2.);
        let Some(it) = self.m.item(i) else {
            return outer;
        };
        let selected = self.m.selected.rows.contains(&i);
        let playing = self.m.now.as_ref().is_some_and(|n| n.id == it.id);

        let detail = matches!(self.m.view, View::Album { .. } | View::Discography { .. });
        let number = if detail {
            it.track.unwrap_or(i + 1)
        } else {
            i + 1
        };
        let mut song = line()
            .hover_group()
            .w_full()
            .h(44.)
            .px(6.)
            .gap(12.)
            .radius(8.);
        let mask = (playing && animate && self.lab.waves_in_library()).then(|| {
            let column = if detail {
                if self.m.show_credits && !it.hide_credit {
                    62. + l.title
                } else {
                    0.
                }
            } else {
                114. + l.title
            };
            let mut mask = self
                .waves
                .borrow()
                .get(&i)
                .and_then(|row| row.mask.clone())
                .unwrap_or_else(|| visualizers::RowMask::new(column));
            mask.column = column;
            mask
        });
        if playing && animate {
            song = song.child(self.playing_layer(i, mask.as_ref()));
        }
        song = song.child(if playing {
            let status = if !self.m.playing {
                "Paused"
            } else if self.m.recovering || self.m.buffering {
                "Buffering"
            } else {
                "Playing"
            };
            let slot = line()
                .size(32., 32.)
                .center()
                .key(format!("play-status-{i}"))
                .label(status);
            if animate {
                slot
            } else if self.m.playing {
                still_dots(slot)
            } else {
                slot.child(self.icon(PauseFill, INK))
            }
        } else if it.unavailable || self.m.unplayable.contains(&it.id) {
            line()
                .key(format!("row-number-{i}"))
                .w(32.)
                .child(self.icon(WarningCircle, 0xffaaaa))
        } else {
            line()
                .key(format!("row-number-{i}"))
                .w(32.)
                .h(32.)
                .child(label(number.to_string(), 12., DIM).group_opacity(1., 0.))
                .child(
                    click(format!("play-row-{i}"), A::Activate(i))
                        .label(format!("Play {}", it.title))
                        .absolute(0., 0.)
                        .size(32., 32.)
                        .group_opacity(0., 1.)
                        .child(self.icon(PlayFill, INK)),
                )
        });
        if detail {
            let title = if let Some(mask) = &mask {
                mask.title(&it.title)
            } else {
                row_title(&it.title, playing)
            };
            song = song.child(title.key("track-title").w(l.title));
            if self.m.show_credits {
                let credits = if it.hide_credit {
                    el().key("empty-credits")
                } else {
                    let names = row_credits(it, 14., row_metadata(playing));
                    if let Some(mask) = &mask {
                        line().key("measured-credits").child(mask.credit(names))
                    } else {
                        names.key("track-credits")
                    }
                };
                song = song.child(credits.w(l.album));
            }
        } else {
            let mut info = track_info(it, playing);
            let mut album = link(&it.album, &it.album_id, false, 14., row_metadata(playing));
            if let Some(mask) = &mask {
                info = mask.info(info);
                album = mask.credit(album);
            }
            song = song
                .child(self.art(it, 40.).key("track-art"))
                .child(
                    info.key(if mask.is_some() {
                        "measured-info"
                    } else {
                        "track-info"
                    })
                    .w(l.title),
                )
                .child(line().key("track-album").w(l.album).child(album))
        }
        if self.m.view != View::Artists {
            song = song.child(row_time(&it.time, playing).key("track-time"))
        }
        let outer = outer
            .label(format!("{} by {}", it.title, it.artist))
            .role("option")
            .a11y_selected(selected)
            .data(DropTarget::Row(i))
            .child(if selected {
                song.fill(rgb(SELECT))
            } else {
                song.hover_fill(rgb(HOVER))
            });
        self.draggable(outer, Source::Rows(i))
    }
    pub(super) fn tile(&self, i: usize, n: f32) -> El {
        let d = col().key(format!("tile-{i}")).size(n, n + 44.).padding(2.);
        let Some(it) = self.m.item(i) else { return d };
        let d = if self.m.selected.rows.contains(&i) {
            d.fill(rgb(SELECT))
        } else {
            d
        };
        let caption = if matches!(self.m.view, View::Artist { .. })
            && self
                .m
                .detail
                .as_ref()
                .is_some_and(|artist| i < artist.own_albums)
            && it.credits.len() <= 1
        {
            it.year.clone()
        } else {
            it.caption()
        };
        self.draggable(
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
                    .child(label(caption, 12., DIM).w_full()),
            ),
            Source::Album(it.id.clone(), Some(i)),
        )
    }
}
