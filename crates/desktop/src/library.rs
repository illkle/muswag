use super::*;

// Match the animated spinner while the shader warms up or if it is unavailable.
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
    fn playing_layer(&self, i: usize, show_glow: bool) -> El {
        let layer = el().absolute(0., 0.).w_full().h_full().radius(8.);
        if !show_glow {
            // Keep a neutral highlight while the shader warms up or if unavailable.
            return layer
                .key(format!("static-highlight-{i}"))
                .fill(rgb(INK).alpha(if self.m.playing { 0.1 } else { 0.055 }));
        }
        let shader = self
            .indicator
            .shader(self.playing_palette(), self.m.playing);
        layer
            .key(format!("playing-wave-{i}"))
            .on_visible(move |s: &mut Music, on, tx| {
                s.visible = tx.window_visible();
                if on {
                    s.playing_rows.get_mut().insert(i, false);
                } else {
                    s.playing_rows.get_mut().remove(&i);
                }
            })
            .fill(rgb(INK).alpha(0.1))
            .shader(shader)
    }

    fn hero_art(&self, it: &Item, n: f32) -> El {
        if matches!(self.m.view, View::Playlist { .. }) && self.m.playlist_art.len() >= 4 {
            let side = n / 2.;
            let mut grid = col().size(n, n);
            for i in [0, 2] {
                let mut pair = row();
                for j in i..i + 2 {
                    // The four albums can come from different pages of tracks.
                    let tile = match self.m.item(self.m.playlist_art[j]) {
                        Some(song) => self.art(song, side),
                        None => el().size(side, side).radius(4.).fill(rgb(SELECT)),
                    };
                    pair = pair.child(tile.key(format!("playlist-cover-{j}")));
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
                                line()
                                    .gap(8.)
                                    .child(
                                        secondary(click("shuffle", A::ShuffleSource))
                                            .size(126., 40.)
                                            .center()
                                            .gap(6.)
                                            .disabled(m.total == 0)
                                            .child(self.icon(Shuffle, INK))
                                            .child(weight("Shuffle", 16., INK, 500.)),
                                    )
                                    .child(self.heart("artist-star", Media::Artist, artist)),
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

    pub(super) fn discography(&self, l: Layout, show_glow: bool) -> El {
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
                move |s, i| s.release_row(i, l, show_glow),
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
    fn release_row(&self, i: usize, l: Layout, show_glow: bool) -> El {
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
                            .child(label(
                                self.album_caption(album, album.release_info.clone()),
                                14.,
                                DIM,
                            ))
                            .child(line().gap(8.).child(play).child(self.heart(
                                format!("release-star-{i}"),
                                Media::Album,
                                album,
                            ))),
                    ),
            );
        }

        tracks.child(self.track(i, l, show_glow))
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
                .child(action("play-album", A::PlaySource, PlayFill, "Play", true))
                .child(action(
                    "shuffle",
                    A::ShuffleSource,
                    Shuffle,
                    "Shuffle",
                    false,
                ));
            if matches!(m.view, View::Album { .. }) {
                buttons = buttons.child(self.heart("album-star", Media::Album, it));
                if let Some(count) = m.plays(Media::Album, &it.id) {
                    buttons = buttons.child(label(play_label(count), 12., DIM));
                }
            }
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
                            .child(
                                weight(&it.title, if compact { 24. } else { 36. }, INK, 700.)
                                    .key("hero-title"),
                            )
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
            View::Songs(_)
                | View::Favorites(Media::Song)
                | View::Playlist { .. }
                | View::Discography { .. }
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
            if let View::Discography { id, name } = &m.view {
                buttons = buttons
                    .child(weight(name, 16., INK, 600.).shrink())
                    .child(self.heart(
                        "artist-star",
                        Media::Artist,
                        &Item {
                            id: id.clone(),
                            title: name.clone(),
                            ..Default::default()
                        },
                    ));
                return bar.child(buttons);
            }
            if matches!(m.view, View::Playlist { .. }) {
                buttons = buttons.child(weight(m.view.name(), 16., INK, 600.))
            }
            bar = bar.child(buttons)
        }
        let sort = |field: SongField| {
            let (key, t) = match field {
                SongField::Title => ("title", "Title"),
                SongField::Artist => ("artist", "Artist"),
                SongField::Album => ("album", "Album"),
            };
            if !matches!(m.view, View::Songs(_)) {
                return label(t, 12., DIM);
            }
            let active = m.sort_icon(field).is_some();
            click(key, A::Sort(field)).child(label(t, 12., if active { INK } else { DIM }))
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
                .child(sort(SongField::Title))
                .child(el().w(8.));
            if matches!(m.view, View::Songs(_)) {
                title = title.child(sort(SongField::Artist))
            }
            let mut album = line().w(l.album).child(sort(SongField::Album));
            if let Some(i) = m
                .sort_icon(SongField::Title)
                .or(m.sort_icon(SongField::Artist))
            {
                title = title.child(self.icon(i, INK))
            }
            if let Some(i) = m.sort_icon(SongField::Album) {
                album = album.child(self.icon(i, INK))
            }
            headers = headers.child(el().w(40.)).child(title).child(album);
        }
        if l.list >= 470. {
            headers = headers.child(right("Plays", 44.));
        }
        headers = headers.child(el().w(28.));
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
    pub(super) fn track(&self, i: usize, l: Layout, show_glow: bool) -> El {
        let outer = col().key(format!("row-{i}")).w_full().h(ROW).padding(2.);
        let Some(it) = self.m.item(i) else {
            return outer;
        };
        if self.m.view == View::Favorites(Media::Artist) {
            return outer.child(
                line()
                    .gap(12.)
                    .child(
                        click(format!("artist-open-{i}"), A::Activate(i))
                            .h(44.)
                            .gap(12.)
                            .grow(1.)
                            .child(self.art(it, 40.))
                            .child(weight(&it.title, 14., INK, 500.).shrink()),
                    )
                    .child(self.heart(format!("artist-star-{i}"), Media::Artist, it)),
            );
        }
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
        if playing {
            song = song.child(self.playing_layer(i, show_glow));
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
            if show_glow {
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
            song = song.child(row_title(&it.title, playing).key("track-title").w(l.title));
            if self.m.show_credits {
                let credits = if it.hide_credit {
                    el().key("empty-credits")
                } else {
                    row_credits(it, 14., row_metadata(playing)).key("track-credits")
                };
                song = song.child(credits.w(l.album));
            }
        } else {
            let album = link(&it.album, &it.album_id, false, 14., row_metadata(playing));
            song = song
                .child(self.art(it, 40.).key("track-art"))
                .child(track_info(it, playing).key("track-info").w(l.title))
                .child(line().key("track-album").w(l.album).child(album))
        }
        if self.m.view != View::Artists {
            if l.list >= 470. {
                song = song.child(
                    right(
                        self.m
                            .plays(Media::Song, &it.id)
                            .map_or_else(|| "–".into(), |n| n.to_string()),
                        44.,
                    )
                    .key("play-count"),
                );
            }
            song = song
                .child(if it.unavailable {
                    el().w(28.)
                } else {
                    self.heart(format!("track-star-{i}"), Media::Song, it)
                })
                .child(row_time(&it.time, playing).key("track-time"))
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
                    .child(
                        line()
                            .w_full()
                            .child(weight(&it.title, 14., INK, 500.).grow(1.).shrink())
                            .child(
                                self.heart(format!("tile-star-{i}"), Media::Album, it)
                                    .h(20.),
                            ),
                    )
                    .child(label(self.album_caption(it, caption), 12., DIM).w_full()),
            ),
            Source::Album(it.id.clone(), Some(i)),
        )
    }
}

fn play_label(n: i64) -> String {
    format!("{n} {}", if n == 1 { "play" } else { "plays" })
}
impl Music {
    pub(super) fn heart(&self, key: impl Into<String>, kind: Media, it: &Item) -> El {
        let on = self.m.starred(kind, &it.id);
        let hint = if on {
            format!("Remove {} from favorites", it.title)
        } else {
            format!("Add {} to favorites", it.title)
        };
        click(key, A::SetStar(kind, it.id.clone(), !on))
            .size(28., 28.)
            .center()
            .label(&hint)
            .help(&hint)
            .disabled(it.id.is_empty())
            .child(self.icon(
                if on { HeartFill } else { Heart },
                if on { ACCENT } else { DIM },
            ))
    }
    fn album_caption(&self, it: &Item, caption: String) -> String {
        match self.m.plays(Media::Album, &it.id) {
            Some(n) if n > 0 => [caption, play_label(n)]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" • "),
            _ => caption,
        }
    }
    pub(super) fn refresh_page(&self) -> El {
        let mut r = line().gap(6.).justify_end();
        let stale = self.m.stale();
        if stale {
            r = r.child(label("Saved data", 12., DIM).key("saved-page").shrink());
        }
        r.child(
            click("refresh-page", A::RefreshPersonal)
                .help(if stale {
                    "Could not update. Retry"
                } else {
                    "Refresh page"
                })
                .label("Refresh page")
                .size(32., 32.)
                .center()
                .child(self.icon(ArrowsClockwise, if stale { ACCENT } else { INK })),
        )
    }
    pub(super) fn favorite_tabs(&self, kind: Media) -> El {
        let mut tabs = line().gap(4.);
        for (k, name) in [
            (Media::Song, "Songs"),
            (Media::Album, "Albums"),
            (Media::Artist, "Artists"),
        ] {
            let tab = click(format!("favorites-{name}"), A::Open(View::Favorites(k)))
                .h(32.)
                .px(12.)
                .child(weight(name, 14., if k == kind { INK } else { DIM }, 500.));
            tabs = tabs.child(if k == kind {
                tab.fill(rgb(SELECT))
            } else {
                tab
            });
        }
        col()
            .gap(10.)
            .padding(8.)
            .child(
                line()
                    .child(weight("Favorites", 26., INK, 650.).grow(1.))
                    .child(self.refresh_page()),
            )
            .child(tabs)
    }
    pub(super) fn home(&self, l: Layout) -> El {
        let mut page = col()
            .key("viewport")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .on_scroll_offset({
                let offset = self.offset.clone();
                move |p| offset.set(p)
            })
            .px(16.)
            .pt(TOP + 12.)
            .pb(PLAYER + 20.)
            .gap(16.)
            .child(
                line()
                    .child(weight("Home", 28., INK, 700.).grow(1.))
                    .child(self.refresh_page()),
            );
        let cols = (((l.main - 20.) / 172.) as usize).max(2);
        let w = (l.main - 32. - 12. * (cols - 1) as f32) / cols as f32;
        for (i, title) in ["Recently played", "Frequently played"]
            .into_iter()
            .enumerate()
        {
            let albums = &self.m.home[i];
            let last = albums.len().saturating_sub(1) / cols;
            let at = self.m.home_page[i].min(last);
            let mut heading = line().h(32.).child(weight(title, 19., INK, 600.).grow(1.));
            if last > 0 {
                for (dir, icon, target, disabled) in [
                    ("previous", CaretLeftFill, at.saturating_sub(1), at == 0),
                    ("next", CaretRightFill, at + 1, at == last),
                ] {
                    heading = heading.child(
                        click(format!("home-{i}-{dir}"), A::HomePage(i, target))
                            .label(format!("{title} {dir}"))
                            .size(32., 32.)
                            .center()
                            .disabled(disabled)
                            .child(self.icon(icon, if disabled { QUIET } else { INK })),
                    );
                }
            }
            let mut cards = row().gap(12.);
            for (j, a) in albums.iter().skip(at * cols).take(cols).enumerate() {
                let open = A::Open(View::Album {
                    id: a.id.clone(),
                    name: a.title.clone(),
                });
                cards = cards.child(
                    col()
                        .w(w)
                        .child(
                            click(format!("home-{i}-{j}"), open.clone())
                                .label(&a.title)
                                .child(self.art(a, w)),
                        )
                        .child(
                            line()
                                .pt(4.)
                                .child(
                                    click(format!("home-title-{i}-{j}"), open)
                                        .grow(1.)
                                        .min_w(0.)
                                        .child(weight(&a.title, 14., INK, 500.).shrink()),
                                )
                                .child(self.heart(format!("home-star-{i}-{j}"), Media::Album, a)),
                        )
                        .child(label(self.album_caption(a, a.artist.clone()), 12., DIM)),
                );
            }
            if albums.is_empty() {
                cards = cards.child(label("No albums yet", 14., DIM).py(16.));
            }
            page = page.child(col().gap(8.).child(heading).child(cards));
        }
        col()
            .grow(1.)
            .min_h(0.)
            .child(page.scroll_bar_styled(library_bar()))
    }
}
