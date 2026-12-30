//! Shared release, playlist and artist headers, and the artist browser.
use super::*;

fn compact_release(info: &str, fields: usize) -> &str {
    // Drop the genre first. The full release information stays in the tooltip.
    info.match_indices('•')
        .nth(fields - 1)
        .map_or(info, |(i, _)| info[..i].trim_end())
}

impl Music {
    fn hero_art(&self, it: &Item, n: f32) -> El {
        let m = &self.m;
        if !matches!(m.view, View::Playlist { .. }) {
            return self.art(it, n);
        }
        if m.playlist_art.len() >= 4 {
            let side = n / 2.;
            let mut grid = col().size(n, n).clip_rounded(11.);
            for i in [0, 2] {
                let mut pair = row();
                for j in i..i + 2 {
                    // Albums can arrive on different pages. Reserve each quadrant.
                    let tile = match m.item(m.playlist_art[j]) {
                        Some(song) => self.art(song, side).radius(0.),
                        None => el().size(side, side).fill(rgb(SELECT)),
                    };
                    pair = pair.child(tile.key(format!("playlist-cover-{j}")));
                }
                grid = grid.child(pair)
            }
            grid
        } else if let Some(song) = m.playlist_art.first().and_then(|i| m.item(*i)) {
            self.art(song, n)
        } else {
            el().size(n, n)
                .center()
                .radius(11.)
                .gradient(rgb(SELECT), rgb(HOVER))
                .border(1., rgb(BORDER))
                .child(self.icon_at(Playlist, DIM, 32.))
        }
    }

    fn release_button(&self, key: impl Into<String>, action: A, cover: &Item, play: bool) -> El {
        let colors = self.display_palette(cover);
        let colors = if play { colors.for_play() } else { colors };
        // Tint the existing gradient throughout the hover, including its
        // first frame. Replacing the fill fades the gradient out underneath.
        let motion = rune::Curve::tween(0.16, rune::Easing::EASE_OUT);
        let [edge, face] = colors.button_colors(theme::light());
        let tint = Color::srgb(colors.accents[0]);
        // Keep white labels readable even on a bright cover during hover.
        let tint = if theme::light() {
            tint
        } else {
            tint.brightness(0.5 / tint.luminance().max(0.5))
        };
        let base = rgb(PANEL);
        let strength = if play { 1.65 } else { 1. };
        button_action(line().key(key.into()), action)
            .radius(7.)
            .hover_motion(motion, motion)
            .gradient(
                base.mix(tint, 0.065 * strength),
                base.mix(tint, 0.024 * strength),
            )
            .box_shadow(rune::Shadow {
                inset: true,
                y: 1.,
                blur: 9.,
                color: tint.alpha(0.13 * strength),
                ..Default::default()
            })
            .border_gradient(1., edge.alpha(0.38 * strength), face.alpha(0.22 * strength))
            .hover(tint.alpha(0.16))
            .press(tint.alpha(0.07))
    }

    fn hero_actions(&self, it: &Item, cover: &Item, compact: bool) -> El {
        let m = &self.m;
        let size = if compact { 34. } else { 40. };
        let action = |key, action, icon, title, play| {
            let b = self
                .release_button(key, action, cover, play)
                .h(size)
                .center()
                .gap(7.)
                .disabled(m.total == 0)
                .opacity(if m.total == 0 { 0.5 } else { 1. })
                .child(icon);
            if compact {
                b.w(if play { size } else { SHUFFLE_PLAY_WIDTH })
            } else {
                b.px(21.).child(weight(title, 14., INK, 590.))
            }
        };
        let mut buttons = line()
            .h(size)
            .gap(8.)
            .child(action(
                "play-album",
                A::PlaySource,
                self.icon(PlayFill, INK),
                "Play",
                true,
            ))
            .child(action(
                "shuffle",
                A::ShuffleSource,
                self.shuffle_icons(),
                "Shuffle",
                false,
            ));
        if let View::Album { .. } | View::Artist { .. } = m.view {
            let (key, kind) = if matches!(m.view, View::Album { .. }) {
                ("album-star", Media::Album)
            } else {
                ("artist-star", Media::Artist)
            };
            buttons = buttons.child(
                self.heart(key, kind, it)
                    .size(size, size)
                    .radius(7.)
                    .border(1., rgb(TRACK)),
            );
        }
        if let Some(p) = m.current_playlist().filter(|p| !p.readonly) {
            for (key, icon, action) in [
                ("edit", PencilSimple, A::Edit(p.id.clone())),
                ("delete", Trash, A::Delete(p.id.clone())),
            ] {
                buttons = buttons.child(
                    click(key, action)
                        .size(size, size)
                        .radius(7.)
                        .center()
                        .border(1., rgb(BORDER))
                        .child(self.icon(icon, NAV_INK)),
                );
            }
        }
        buttons
    }

    pub(super) fn hero(&self, it: &Item, l: Layout) -> El {
        let m = &self.m;
        let n = l.hero_size();
        let small = l.main < 640.;
        let artist = matches!(m.view, View::Artist { .. });
        let playlist = matches!(m.view, View::Playlist { .. });
        let title_size = match l.main {
            w if w < 480. => 24.,
            w if w < 640. => 30.,
            w if w < 820. => 36.,
            _ => 44.,
        };
        let art = self.hero_art(it, n).key("hero-art").self_start().shadow(
            7.,
            22.,
            Color::BLACK.alpha(if theme::light() { 0.13 } else { 0.35 }),
        );
        let glow = m
            .playlist_art
            .first()
            .and_then(|i| m.item(*i))
            .unwrap_or(it);
        let mut copy = col().grow(1.).min_w(0.).child(
            weight(&it.title, title_size, INK, 720.)
                .max_lines(2)
                .help(&it.title)
                .key("hero-title"),
        );
        if !artist {
            copy = copy
                .child(el().h(if small { 2. } else { 6. }))
                .child(if playlist {
                    label(&it.artist, if small { 13. } else { 15. }, theme::ROW_TEXT)
                        .help(&it.artist)
                        .h(if small { 19. } else { 21. })
                } else {
                    row_credits(
                        it,
                        if small { 15. } else { 18. },
                        theme::ROW_TEXT,
                        Credits::Detail,
                    )
                });
        }
        if !m.metadata.is_empty() {
            let album = matches!(m.view, View::Album { .. });
            let plays = if album {
                m.plays(Media::Album, &it.id).filter(|n| *n > 0)
            } else {
                None
            };
            let full = if let Some(n) = plays {
                &format!("{} • {}", m.metadata, play_label(n))
            } else {
                &m.metadata
            };
            let metadata = if !small && let Some(n) = plays {
                &format!("{} • {}", m.metadata, compact_play_label(n))
            } else if l.main < 480. && album {
                compact_release(&m.metadata, 3)
            } else {
                &m.metadata
            };
            let note = label(metadata, if small { 12. } else { 14. }, DIM)
                .help(full)
                .pt(if small { 3. } else { 6. });
            copy = copy.child(if playlist { note.max_lines(2) } else { note });
        }
        let copy = copy
            .child(el().h(if small { 12. } else { 22. }))
            .child(self.hero_actions(it, glow, small));
        let content = if matches!(m.view, View::Album { .. }) {
            let source = Source::Album(it.id.clone(), None);
            let cover = art.hover_group().child(
                self.more_button("more-album".into(), source.clone())
                    .absolute(n - 38., 6.)
                    .fill(rgb(PANEL)),
            );
            self.draggable(cover, source)
        } else {
            art
        };
        line()
            .h(l.hero_height())
            .px(CONTENT_INSET)
            .pt(CONTENT_INSET)
            .pb(20.)
            .gap(if small { 16. } else { 28. })
            .child(self.artwork_glow(glow, [n, l.hero_height() / 2.], [n / l.list, 0.5]))
            .child(content)
            .child(copy)
    }

    pub(crate) fn artist_page(&self, l: Layout, height: f32) -> El {
        let m = &self.m;
        let mut page = self.viewport(l.gutter - CONTENT_INSET);
        if let Some(artist) = &m.detail {
            page = page.child(self.hero(artist, l).key("artist-header"));
            // Keep a single virtual grid when restoring a scrolled artist.
            // Each section starts a new row even after a partial album row.
            use rune::{GridSection, GridSectionItem::*};
            let own = artist.own_albums.min(m.total);
            let sections = [
                ("artist-albums", "Albums", own),
                ("appears-on", "Appears on", m.total - own),
            ];
            let section_at = move |i: usize| sections[i + usize::from(own == 0)];
            let index_of = move |section, index| if section == 0 { index } else { own + index };
            if m.total > 0 {
                let grid = col()
                    .key("artist-records")
                    .w_full()
                    .virtual_grid_sections(
                        sections
                            .into_iter()
                            .filter(|s| s.2 > 0)
                            .map(|(_, _, n)| GridSection::new(n).header_height(ARTIST_SECTION)),
                        (l.tile, l.tile + TILE_CAPTION),
                        move |_: &Self, item| match item {
                            Header(i) => section_at(i).0.into(),
                            Tile { section, index } => {
                                format!("tile-{}", index_of(section, index)).into()
                            }
                        },
                        move |s, item| match item {
                            Header(i) => {
                                let (key, title, _) = section_at(i);
                                line()
                                    .key(key)
                                    .h(ARTIST_SECTION)
                                    .pl(CONTENT_INSET)
                                    .child(weight(title, 21., INK, 640.))
                            }
                            Tile { section, index } => s.tile(index_of(section, index), l.tile),
                        },
                    )
                    .virtual_rows_version(m.generation);
                page = page.child(Self::album_grid(grid, l, height));
            }
        } else {
            page = page.child(self.empty_library());
        }
        col()
            .grow(1.)
            .min_h(0.)
            .child(page.pb(PLAYER + 16.).scroll_bar_styled(library_bar()))
    }

    fn artist_browser(&self, l: Layout) -> El {
        let narrow = l.index_width() < INDEX_WIDTH;
        let index = col()
            .key("artist-index")
            .growth(GrowthSpec::default())
            .virtual_rows(
                self.m.artist_index(self.m.view.favorites()).len(),
                ROW,
                |_: &Self, i| format!("artist-{i}").into(),
                move |s, i| {
                    let favorites = s.m.view.favorites();
                    let artist = &s.m.artist_index(favorites)[i];
                    let view = artist.discography(favorites);
                    let active = s.m.view == view;
                    let mut entry = click(format!("artist-{i}"), A::Open(view))
                        .label(&artist.title)
                        .a11y_selected(active)
                        .w_full()
                        .h(ROW - 4.)
                        .gap(11.)
                        .px(if narrow { 5. } else { 8. })
                        .help(&artist.title);
                    if !narrow {
                        entry = entry.child(s.art(artist, 34.));
                    }
                    entry = entry.child(
                        weight(
                            &artist.title,
                            if narrow { 13. } else { 14. },
                            if active { INK } else { NAV_INK },
                            if active { 600. } else { 430. },
                        )
                        .key(format!("artist-name-{i}"))
                        .max_lines(if narrow { 2 } else { 1 })
                        .shrink(),
                    );
                    if active {
                        entry = entry.fill(rgb(SELECT)).hover_fill(rgb(SELECT));
                    }
                    entry
                },
            )
            .virtual_rows_version(self.revision);
        col()
            .key("artist-list")
            .w(l.index_width() - 1.)
            .px(if narrow { 8. } else { 12. })
            .scroll(ScrollSpec::default())
            .scroll_margin(PLAYER)
            .child(el().h(TOP + CONTENT_INSET))
            .child(index)
            .pb(PLAYER + CONTENT_INSET)
            .scroll_bar_styled(bar_style().track_offset(TOP, 0.))
    }

    pub(crate) fn discography(&self, l: Layout, use_shader: bool) -> El {
        let m = &self.m;
        let View::Discography { id, name, .. } = &m.view else {
            unreachable!()
        };
        let inset = (l.main - l.index_width() - l.list) / 2.;
        let mut tracks = self.viewport(inset).child(
            line()
                .key("track-actions")
                .h(ARTIST_ACTIONS)
                .gap(8.)
                .px(8.)
                .child(
                    weight(name, if l.list < 420. { 20. } else { 24. }, INK, 660.)
                        .key("artist-name")
                        .help(name)
                        .min_w(0.)
                        .shrink(),
                )
                .child(self.heart(
                    "artist-star",
                    Media::Artist,
                    &Item {
                        id: id.clone(),
                        title: name.clone(),
                        ..Default::default()
                    },
                ))
                .child(self.shuffle_button(l.list < 420.).ml(4.)),
        );
        if m.total == 0 {
            tracks = tracks.child(self.empty_library());
        } else {
            let list = col()
                .key("releases")
                .growth(GrowthSpec::default())
                .virtual_rows(
                    m.total,
                    ROW,
                    |_: &Self, i| format!("release-row-{i}").into(),
                    move |s, i| s.release_row(i, l, use_shader),
                )
                .virtual_row_heights(|s: &Self, i| {
                    if s.m.releases.contains_key(&i) {
                        ROW + RELEASE
                    } else {
                        ROW
                    }
                })
                .virtual_row_heights_version(m.generation)
                .virtual_rows_version(m.generation);
            tracks = tracks.child(list);
        }
        row()
            .grow(1.)
            .min_h(0.)
            .child(self.artist_browser(l))
            .child(el().w(1.).mt(TOP).fill(rgb(BORDER)))
            .child(
                col()
                    .key("discography")
                    // Give the releases their own paint layer. When they arrive
                    // after the artist index, Rune can otherwise reuse stale
                    // virtual row positions from the other scroll viewport.
                    .cache()
                    .grow(1.)
                    .min_w(0.)
                    .child(tracks.pb(PLAYER).scroll_bar_styled(library_bar())),
            )
    }

    fn release_row(&self, i: usize, l: Layout, use_shader: bool) -> El {
        let mut tracks = col().key(format!("release-row-{i}")).w_full();
        if let Some(album) = self.m.releases.get(&i) {
            let compact = l.list < 460.;
            let n = if compact { 96. } else { 120. };
            let play = self
                .release_button(
                    format!("release-{i}"),
                    A::PlayAlbum(album.id.clone(), album.title.clone()),
                    album,
                    true,
                )
                .size(78., 32.)
                .center()
                .gap(6.)
                .child(self.icon(PlayFill, INK))
                .child(weight("Play", 14., INK, 550.));
            let caption = &album.release_info;
            let mut release = col().grow(1.).min_w(0.).gap(6.).child(
                weight(&album.title, if compact { 17. } else { 21. }, INK, 650.)
                    .max_lines(2)
                    .help(&album.title),
            );
            if !caption.is_empty() {
                let info = if compact {
                    compact_release(caption, 2)
                } else {
                    caption
                };
                release = release.child(label(info, 13., DIM).help(caption));
            }
            let source = Source::Album(album.id.clone(), None);
            release = release.child(
                line()
                    .pt(5.)
                    .gap(8.)
                    .child(play)
                    .child(self.heart(format!("release-star-{i}"), Media::Album, album))
                    .child(self.more_button(format!("more-release-{i}"), source.clone())),
            );
            tracks = tracks.child(
                line()
                    .key(format!("release-heading-{i}"))
                    .hover_group()
                    .on_secondary_press(move |s: &mut Music, p, tx| {
                        s.open_menu(source.clone(), p, tx)
                    })
                    .h(RELEASE)
                    .px(8.)
                    .gap(18.)
                    .child(self.artwork_glow(album, [n, RELEASE / 2.], [n / l.list, 0.5]))
                    .child(
                        click(
                            format!("artist-album-{i}"),
                            A::Open(View::Album {
                                id: album.id.clone(),
                                name: album.title.clone(),
                            }),
                        )
                        .label(&album.title)
                        .child(self.art(album, n)),
                    )
                    .child(release),
            );
        }
        tracks.child(self.track(i, l, use_shader))
    }
}
