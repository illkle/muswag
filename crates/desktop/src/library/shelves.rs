//! Cover grids share their typography and hit areas with Home.
use super::*;

// Leave a clear strip under the card for the native overlay scrollbar.
const SCROLL_SPACE: f32 = 12.;
const TILE_GAP: f32 = 2.;

impl Music {
    pub(crate) fn album_grid(grid: El, l: Layout, height: f32) -> El {
        // Rune measures overscan in viewports. Preload about one row on
        // either side and shift the window when half that margin remains.
        let row = (l.tile + TILE_CAPTION) / height.max(1.);
        grid.virtual_grid_cols(l.cols)
            .virtual_overscan(row, row * 0.5)
    }

    fn album_card(
        &self,
        it: &Item,
        size: f32,
        star: String,
        year_only: bool,
        source: Credits,
    ) -> El {
        let cover = size - 2. * CONTENT_INSET;
        let mut caption = line().min_w(0.).w_full();
        if !year_only {
            caption = caption.child(row_credits(it, 13., DIM, source).shrink());
        }
        let has_artist = !year_only && !it.artist.is_empty();
        if !it.year.is_empty() && (!has_artist || cover >= 148.) {
            if has_artist {
                caption = caption.child(label(" • ", 13., DIM));
            }
            caption = caption.child(label(&it.year, 13., DIM));
        }
        col()
            .hover_group()
            .cursor(Cursor::Pointer)
            .label(&it.title)
            .size(size, size + TILE_CAPTION)
            .radius(13.)
            .padding(CONTENT_INSET)
            .hover_fill(rgb(HOVER))
            .child(self.art(it, cover).key("card-cover"))
            .child(
                line()
                    .mt(8.)
                    .h(24.)
                    .w_full()
                    .child(
                        weight(&it.title, 15., INK, 560.)
                            .help(&it.title)
                            .grow(1.)
                            .min_w(0.),
                    )
                    .child(
                        self.heart(star, Media::Album, it)
                            .size(24., 24.)
                            .group_opacity(0., 1.),
                    ),
            )
            .child(caption.help(it.caption()))
    }

    pub(crate) fn tile(&self, i: usize, n: f32) -> El {
        let key = format!("tile-{i}");
        let Some(it) = self.m.item(i) else {
            return el().key(key).size(n, n + TILE_CAPTION);
        };
        let year_only = matches!(self.m.view, View::Artist { .. })
            && self
                .m
                .detail
                .as_ref()
                .is_some_and(|artist| i < artist.own_albums)
            && it.credits.len() <= 1;
        let selected = self.m.selected.rows.contains(&i);
        let mut tile = self
            .album_card(it, n, format!("tile-star-{i}"), year_only, Credits::Row(i))
            .key(key)
            .role("option")
            .a11y_selected(selected);
        if selected {
            tile = tile.fill(rgb(SELECT)).hover_fill(rgb(SELECT));
        }
        if selected || self.m.selected.cursor == Some(i) {
            tile = tile.border(1., rgb(QUIET));
        }
        let source = Source::Album(it.id.clone(), Some(i));
        let tile = tile.child(
            self.more_button(format!("more-tile-{i}"), source.clone())
                .absolute(n - CONTENT_INSET - 38., CONTENT_INSET + 6.)
                .fill(rgb(PANEL)),
        );
        self.draggable(tile, source)
    }

    // The shelf owns horizontal drags. A short press anywhere on the card
    // except its artist links and favorite button opens the album.
    fn home_entry(&self, list: usize, j: usize, it: &Item, width: f32, step: f32) -> El {
        let star = format!("home-star-{list}-{j}");
        let entry = if list == 0 {
            self.album_card(it, width, star, false, Credits::Home(list, j))
                .child(
                    self.more_button(
                        format!("more-home-{list}-{j}"),
                        Source::Album(it.id.clone(), None),
                    )
                    .absolute(width - CONTENT_INSET - 38., CONTENT_INSET + 6.)
                    .fill(rgb(PANEL)),
                )
        } else {
            let mut row = Self::media_row(step - 4.)
                .w(width)
                .px(CONTENT_INSET)
                .label(&it.title)
                .child(figure(format!("{:02}", j + 1), QUIET).w(20.))
                .child(
                    self.media_info(it, step - 18., false, Credits::Home(list, j), None)
                        .grow(1.)
                        .shrink(),
                );
            if width >= 340.
                && let Some(n) = self.m.plays(Media::Album, &it.id)
            {
                row = row.child(figure(compact_play_label(n), DIM).help(play_label(n)));
            }
            row.child(self.heart(star, Media::Album, it))
                .child(self.more_button(
                    format!("more-home-{list}-{j}"),
                    Source::Album(it.id.clone(), None),
                ))
        };
        let open = A::Open(View::Album {
            id: it.id.clone(),
            name: it.title.clone(),
        });
        let album = it.id.clone();
        button_action(entry.key(format!("home-{list}-{j}")), open).on_secondary_press(
            move |s: &mut Self, p, tx| s.open_menu(Source::Album(album.clone(), None), p, tx),
        )
    }

    fn home_shelf(&self, list: usize, l: Layout, tile: f32, ranks: usize, step: f32) -> El {
        let inset = l.gutter - CONTENT_INSET;
        let width = l.main - inset;
        let albums = &self.m.home[list];
        if albums.is_empty() {
            return label("No albums yet", 14., DIM).pl(l.gutter).py(10.);
        }
        let recent = list == 0;
        let columns = ((width / 360.) as usize).clamp(1, 3);
        let per_col = if recent {
            1
        } else {
            ranks.min(albums.len().div_ceil(columns))
        };
        let count = albums.len().div_ceil(per_col);
        let gap = if recent { TILE_GAP } else { 16. };
        // Make the next rank and the edge of its cover visible after the gap.
        let peek = if count > columns {
            96_f32.min(width * 0.19)
        } else {
            0.
        };
        let cell = if recent {
            tile
        } else {
            (width + gap - peek) / columns as f32 - gap
        };
        let shelf_height = if recent {
            tile + TILE_CAPTION
        } else {
            per_col as f32 * step - 4.
        };
        // Home requests only 20 albums per shelf. Stable columns avoid reusing
        // virtual list paint data when switching from a playing album to Home.
        // Keep one spare column on either side without fetching distant covers.
        let stride = cell + gap;
        let first = (self.home_offsets[list] / stride) as usize;
        let render = first.saturating_sub(1)..=first + (width / stride).ceil() as usize + 1;
        let mut items = row().key(format!("home-columns-{list}")).px(inset).gap(gap);
        for (c, chunk) in albums.chunks(per_col).enumerate() {
            let mut column = col()
                .key(format!("home-column-{list}-{c}"))
                .size(cell, shelf_height)
                .gap(4.);
            if render.contains(&c) {
                let start = c * per_col;
                for (i, it) in chunk.iter().enumerate() {
                    column = column.child(self.home_entry(list, start + i, it, cell, step));
                }
            }
            items = items.child(column);
        }
        row()
            .key(format!("home-shelf-{list}"))
            .size(l.main, shelf_height + SCROLL_SPACE)
            .scroll_x()
            .scroll_x_wheel(true)
            .scroll_mouse_drag(true)
            .on_scroll_offset_state(move |s: &mut Self, pos, tx| {
                s.home_offsets[list] = pos.offset[0];
                if (pos.offset[0] / stride) as usize != first {
                    s.refresh_library();
                } else {
                    tx.live_only();
                }
            })
            .child(items)
            .scroll_bar_styled(bar_style().horizontal().track_offset(inset, 0.))
    }

    pub(crate) fn home(&self, l: Layout, height: f32) -> El {
        // Both gutters belong to the scrolling content, never the viewport.
        let mut page = self.viewport(0.);
        let width = l.main - l.gutter + CONTENT_INSET;
        if self.m.home.iter().all(Vec::is_empty) {
            page = page.px(l.gutter).child(self.empty_library());
        } else {
            let compact = height < 650.;
            let pads = [CONTENT_INSET - 4., if compact { 2. } else { 10. }];
            let gaps = if compact { [0., 6.] } else { [4., 12.] };
            let title_height = if compact { 26. } else { 30. };
            let step = if compact { 54. } else { 64. };
            let headers = pads.iter().sum::<f32>() + gaps.iter().sum::<f32>() + 2. * title_height;
            let space = height - TOP - PLAYER - headers - TILE_CAPTION - 2. * SCROLL_SPACE - 8.;
            let recent_cols =
                (((width + TILE_GAP) / if compact { 152. } else { 178. }) as usize).max(2);
            // Show a piece of the next cover to make the scroll direction clear.
            let peek = if self.m.home[0].len() > recent_cols {
                0.34
            } else {
                0.
            };
            let tile = ((width + TILE_GAP) / (recent_cols as f32 + peek) - TILE_GAP)
                .min((space - 2. * step).max(112.));
            let ranks = (((space - tile) / step) as usize).clamp(2, 6);
            for (i, title) in ["Recently played", "Frequently played"]
                .into_iter()
                .enumerate()
            {
                page = page.child(
                    col()
                        .key(format!("home-section-{i}"))
                        .pt(pads[i])
                        .gap(gaps[i])
                        .child(
                            weight(title, if compact { 19. } else { 21. }, INK, 640.)
                                .pl(l.gutter)
                                .h(title_height),
                        )
                        .child(self.home_shelf(i, l, tile, ranks, step)),
                );
            }
        }
        col()
            .grow(1.)
            .min_h(0.)
            .child(page.pb(PLAYER + 12.).scroll_bar_styled(library_bar()))
    }
}
