use super::*;

// Store offsets independently of loaded pages. Navigation may briefly render
// zero rows while the database is loading the destination.
#[derive(Default)]
pub(super) struct History {
    active: Option<PageKey>,
    positions: Vec<(PageKey, Position)>,
    pending: Option<Position>,
    pub songs: Option<View>,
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
            order: (*view == View::Albums).then_some(order),
        };
        if matches!(view, View::Songs(_)) {
            self.songs = Some(view.clone())
        }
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
    pub(super) fn scroll(&mut self, tx: &mut Tx) {
        self.navigate(tx);
        // Keep the destination until its viewport exists, including a history
        // entry whose cached first page was evicted.
        if self.m.loading && self.m.total == 0 {
            return;
        }
        if let Some(i) = self.m.scroll.take() {
            if i == 0 {
                tx.scroll_to_instant("viewport", 0., 0.)
            } else {
                tx.scroll_center_unless_visible_in_instant(
                    "viewport",
                    if matches!(self.m.view, View::Discography { .. }) {
                        format!("release-row-{i}")
                    } else if self.m.view.album_grid() {
                        format!("tile-{i}")
                    } else {
                        format!("row-{i}")
                    },
                )
            }
        }
    }
    pub(super) fn navigate(&mut self, tx: &mut Tx) {
        let (cols, height) = self.grid.get();
        let y = self.offset.get().offset[1];
        self.history
            .switch(&self.m.view, self.m.prefs.album_order, |old| {
                if old == &View::Albums {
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
        {
            self.m.scroll = None;
            let y = match p {
                Position::List(y) => y,
                Position::Grid { first, fraction } => ((first / cols) as f32 + fraction) * height,
            };
            tx.scroll_to_instant("viewport", 0., y)
        }
    }
    pub(super) fn album_key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
        if !self.m.view.album_grid() || self.m.search.focused || self.m.total == 0 {
            return false;
        }
        let last = self.m.total - 1;
        let (cols, height) = self.grid.get();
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
            ((self.offset.get().offset[1] / height) as usize * cols).min(last)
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
