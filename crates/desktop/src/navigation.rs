use super::*;

// Store offsets independently of loaded pages. Navigation may briefly render
// zero rows while the database is loading the destination.
#[derive(Default)]
pub(super) struct History {
    active: Option<PageKey>,
    positions: Vec<(PageKey, Position)>,
    pending: Option<Position>,
}
#[derive(PartialEq)]
struct PageKey {
    view: View,
    order: Option<AlbumOrder>,
}
enum Position {
    List(f32),
    Grid { first: usize, fraction: f32 },
}
impl History {
    fn switch(&mut self, view: &View, order: AlbumOrder, position: impl FnOnce(&View) -> Position) {
        if self
            .active
            .as_ref()
            .is_some_and(|p| &p.view == view && p.order.is_none_or(|v| v == order))
        {
            return;
        }
        if let Some(old) = self.active.take() {
            let at = self.pending.take().unwrap_or_else(|| position(&old.view));
            self.positions.push((old, at));
        }
        let next = PageKey {
            view: view.clone(),
            order: matches!(view, View::Albums { .. }).then_some(order),
        };
        self.pending = self
            .positions
            .iter()
            .position(|(key, _)| *key == next)
            .map(|i| self.positions.remove(i).1);
        if self.positions.len() > 32 {
            self.positions.remove(0);
        }
        self.active = Some(next);
    }
}
impl Music {
    pub(super) fn restore_inner_lists(&self, tx: &mut Tx) {
        if self.m.view == View::Home {
            for (list, offset) in self.home_offsets.into_iter().enumerate() {
                tx.scroll_to_instant(format!("home-shelf-{list}"), offset, 0.);
            }
        } else if let View::Discography { id, favorites, .. } = &self.m.view
            && let Some(i) = self
                .m
                .artist_index(*favorites)
                .iter()
                .position(|a| a.id == *id)
        {
            tx.scroll_center_unless_visible_in("artist-list", format!("artist-{i}"));
        }
    }

    pub(super) fn scroll(&mut self, tx: &mut Tx) {
        self.navigate(tx);
        // Keep the destination until its viewport exists, including a history
        // entry whose cached first page was evicted.
        if self.m.loading && self.m.total == 0 {
            return;
        }
        if let Some(i) = self.m.scroll.take() {
            if i == 0 {
                tx.scroll_to("viewport", 0., 0.)
            } else {
                tx.scroll_center_unless_visible_in(
                    "viewport",
                    if matches!(self.m.view, View::Discography { .. }) {
                        format!("release-row-{i}")
                    } else if self.m.view.tile_grid() {
                        format!("tile-{i}")
                    } else {
                        format!("row-{i}")
                    },
                )
            }
        }
    }
    pub(super) fn navigate(&mut self, tx: &mut Tx) {
        let (cols, height) = self.layout.get().grid();
        let y = self.offset.get().offset[1];
        if self
            .history
            .active
            .as_ref()
            .is_none_or(|p| p.view != self.m.view)
        {
            self.restore_inner_lists(tx);
        }
        self.history
            .switch(&self.m.view, self.m.prefs.album_order, |old| {
                if matches!(old, View::Albums { .. }) {
                    let at = y / height;
                    Position::Grid {
                        first: at as usize * cols,
                        fraction: at.fract(),
                    }
                } else {
                    Position::List(y)
                }
            });
        if !self.m.loading
            && let Some(p) = self.history.pending.take()
            && self.m.scroll == Some(0)
            && self.m.selected.cursor.is_none()
        {
            self.m.scroll = None;
            let y = match p {
                Position::List(y) => y,
                Position::Grid { first, fraction } => ((first / cols) as f32 + fraction) * height,
            };
            tx.scroll_to_instant("viewport", 0., y)
        }
    }
    // The top bar covers the viewport's leading spacer. Only the content
    // below it contributes to the offset of the first fully visible song.
    pub(super) fn first_track(&self, mut offset: f32) -> usize {
        let m = &self.m;
        if m.selected.cursor.is_some() || m.search.focused || offset <= 0. {
            return 0;
        }
        if m.view.is_search() {
            return (offset / top_bar::RESULT_HEIGHT).ceil() as usize;
        }
        if matches!(m.view, View::Discography { .. }) {
            offset -= ARTIST_ACTIONS;
            for i in 0..m.total {
                if m.releases.contains_key(&i) {
                    offset -= RELEASE;
                }
                if offset <= 0. {
                    return i;
                }
                offset -= ROW;
            }
            return m.total.saturating_sub(1);
        }
        if m.detail.is_some() {
            offset -= self.layout.get().hero_height();
        }
        ((offset - COLUMNS) / ROW).ceil() as usize
    }

    fn first_tile(&self, cols: usize, height: f32) -> usize {
        let mut y = self.offset.get().offset[1];
        let mut start = 0;
        if let View::Artist { .. } = self.m.view
            && let Some(artist) = &self.m.detail
        {
            y -= self.layout.get().hero_height() + ARTIST_SECTION;
            let own = artist.own_albums;
            let own_height = own.div_ceil(cols) as f32 * height;
            if own > 0 && own < self.m.total && y >= own_height {
                start = own;
                y -= own_height + ARTIST_SECTION;
            }
        }
        start + (y / height) as usize * cols
    }

    pub(super) fn album_key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
        if !self.m.view.tile_grid() || self.m.search.focused || self.m.total == 0 {
            return false;
        }
        let last = self.m.total - 1;
        let (cols, height) = self.layout.get().grid();
        let at = self.m.selected.cursor.unwrap_or(0);
        let page = ((self.offset.get().viewport[1] - PLAYER - TOP) / height)
            .floor()
            .max(1.) as usize
            * cols;
        let target = match key {
            "home" => 0,
            "end" => last,
            "left" => at.saturating_sub(1),
            "right" => at + 1,
            "up" => at.saturating_sub(cols),
            "down" => at + cols,
            "pageup" => at.saturating_sub(page),
            "pagedown" => at + page,
            _ => return false,
        };
        let i = if self.m.selected.cursor.is_none() && !matches!(key, "home" | "end") {
            self.first_tile(cols, height).min(last)
        } else {
            target.min(last)
        };
        if cmd {
            self.m.selected.cursor = Some(i);
        } else {
            self.m.selected.select(i, shift, false);
        }
        self.m.scroll = Some(i);
        true
    }
}
