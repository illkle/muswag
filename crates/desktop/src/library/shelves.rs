//! Cover grids share their typography and hit areas with Home.
use super::*;

impl Music {
    fn record_caption(
        &self,
        it: &Item,
        caption: String,
        width: f32,
        key: String,
        open: Option<(String, A)>,
    ) -> El {
        let title = weight(&it.title, 15., INK, 560.).help(&it.title).shrink();
        let title = if let Some((id, action)) = open {
            click(id, action).grow(1.).min_w(0.).child(title)
        } else {
            title.grow(1.)
        };
        let short = if width < 148. && !it.artist.is_empty() && caption != it.year {
            &it.artist
        } else {
            &caption
        };
        col()
            .pt(8.)
            .child(
                line().h(24.).w_full().child(title).child(
                    self.heart(key, Media::Album, it)
                        .size(24., 24.)
                        .group_opacity(0., 1.),
                ),
            )
            .child(label(short, 13., DIM).help(&caption).w_full())
    }

    pub(crate) fn tile(&self, i: usize, n: f32) -> El {
        let mut tile = col()
            .key(format!("tile-{i}"))
            .hover_group()
            .size(n, n + TILE_CAPTION)
            .radius(13.)
            .padding(8.)
            .hover_fill(rgb(HOVER));
        let Some(it) = self.m.item(i) else {
            return tile;
        };
        let selected = self.m.selected.rows.contains(&i);
        if selected {
            tile = tile.fill(rgb(SELECT));
        }
        if selected || self.m.selected.cursor == Some(i) {
            tile = tile.border(1., rgb(QUIET));
        }
        let tile = tile.role("option").label(&it.title).a11y_selected(selected);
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
            tile.cursor(Cursor::Pointer)
                .child(self.art(it, n - 16.))
                .child(self.record_caption(it, caption, n - 16., format!("tile-star-{i}"), None)),
            Source::Album(it.id.clone(), Some(i)),
        )
    }

    fn recent(&self, j: usize, it: &Item, width: f32) -> El {
        let open = A::Open(View::Album {
            id: it.id.clone(),
            name: it.title.clone(),
        });
        col()
            .w(width)
            .hover_group()
            .child(
                click(format!("home-0-{j}"), open.clone())
                    .label(&it.title)
                    .child(self.art(it, width)),
            )
            .child(self.record_caption(
                it,
                it.artist.clone(),
                width,
                format!("home-star-0-{j}"),
                Some((format!("home-title-0-{j}"), open)),
            ))
    }

    fn frequent(&self, j: usize, it: &Item, width: f32, step: f32) -> El {
        let open = A::Open(View::Album {
            id: it.id.clone(),
            name: it.title.clone(),
        });
        let mut entry = click(format!("home-1-{j}"), open)
            .label(&it.title)
            .grow(1.)
            .min_w(0.)
            .h(step - 4.)
            .gap(12.)
            .child(figure(format!("{:02}", j + 1), QUIET).w(20.))
            .child(self.art(it, step - 18.))
            .child(info(it, false).grow(1.).shrink());
        if width >= 340.
            && let Some(n) = self.m.plays(Media::Album, &it.id)
        {
            entry = entry.child(figure(play_label(n), DIM));
        }
        line().w(width).gap(12.).child(entry).child(self.heart(
            format!("home-star-1-{j}"),
            Media::Album,
            it,
        ))
    }

    fn home_shelf(&self, list: usize, width: f32, tile: f32, ranks: usize, step: f32) -> El {
        let albums = &self.m.home[list];
        if albums.is_empty() {
            return label("No albums yet", 14., DIM).py(10.);
        }
        let recent = list == 0;
        let columns = ((width / 360.) as usize).clamp(1, 3);
        let per_col = if recent {
            1
        } else {
            ranks.min(albums.len().div_ceil(columns))
        };
        let count = albums.len().div_ceil(per_col);
        let gap = if recent { 18. } else { 32. };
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
            per_col as f32 * step + 4.
        };
        // Home requests only 20 albums per shelf. Stable columns avoid reusing
        // virtual list paint data when switching from a playing album to Home.
        // Keep one spare column on either side without fetching distant covers.
        let stride = cell + gap;
        let first = (self.home_offsets[list] / stride) as usize;
        let render = first.saturating_sub(1)..=first + (width / stride).ceil() as usize + 1;
        let mut items = row().key(format!("home-columns-{list}")).gap(gap);
        for (c, chunk) in albums.chunks(per_col).enumerate() {
            let mut column = col()
                .key(format!("home-column-{list}-{c}"))
                .size(cell, shelf_height)
                .gap(4.);
            if render.contains(&c) {
                let start = c * per_col;
                if recent {
                    column = column.child(self.recent(start, &chunk[0], cell));
                } else {
                    for (i, it) in chunk.iter().enumerate() {
                        column = column.child(self.frequent(start + i, it, cell, step));
                    }
                }
            }
            items = items.child(column);
        }
        row()
            .key(format!("home-shelf-{list}"))
            .size(width, shelf_height)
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
            .scroll_bar_styled(bar_style().horizontal())
    }

    pub(crate) fn home(&self, l: Layout, height: f32) -> El {
        // Keep the left edge aligned with the rest of the library, then
        // let the next column run all the way to the window or queue.
        let mut page = self.viewport(0.).pl(l.gutter);
        let width = l.main - l.gutter;
        if self.m.home.iter().all(Vec::is_empty) {
            page = page.pr(l.gutter).child(self.empty_library());
        } else {
            let compact = height < 650.;
            let pads = if compact { [2., 8.] } else { [10., 20.] };
            let gap = if compact { 8. } else { 12. };
            let title_height = if compact { 26. } else { 30. };
            let step = if compact { 54. } else { 64. };
            let headers = pads[0] + pads[1] + 2. * (title_height + gap);
            let space = height - TOP - PLAYER - headers - TILE_CAPTION - 16.;
            let recent_cols = (((width + 18.) / if compact { 152. } else { 178. }) as usize).max(2);
            // Show a piece of the next cover to make the scroll direction clear.
            let peek = if self.m.home[0].len() > recent_cols {
                0.34
            } else {
                0.
            };
            let tile = ((width + 18.) / (recent_cols as f32 + peek) - 18.)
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
                        .gap(gap)
                        .child(
                            weight(title, if compact { 19. } else { 21. }, INK, 640.)
                                .h(title_height),
                        )
                        .child(self.home_shelf(i, width, tile, ranks, step)),
                );
            }
        }
        col()
            .grow(1.)
            .min_h(0.)
            .child(page.pb(PLAYER + 12.).scroll_bar_styled(library_bar()))
    }
}
