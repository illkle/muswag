//! Geometry shared with the desktop renderer, in logical pixels.
use crate::{Model, View};

pub const BG: u32 = 0x0b0b0b;
pub const SIDE: u32 = 0x050505;
pub const PANEL: u32 = 0x171717;
pub const HOVER: u32 = 0x1a1a1a;
pub const SELECT: u32 = 0x262626;
pub const INK: u32 = 0xfafafa;
pub const DIM: u32 = 0xa1a1a1;
pub const NAV_INK: u32 = 0xb5b5b5;
pub const QUIET: u32 = 0x838383;
pub const ACCENT: u32 = 0x7ccf00;
pub const PRIMARY: u32 = 0xe5e5e5;
pub const BORDER: u32 = 0x252525;
pub const TRACK: u32 = 0x343434;
pub const WIDTH: f32 = 1180.;
pub const HEIGHT: f32 = 760.;
pub const ROW: f32 = 48.;
pub const QUEUE: f32 = 288.;
pub const NAV: f32 = 256.;
pub const TOP: f32 = 42.;
pub const PLAYER: f32 = 82.;

#[derive(Clone, Copy)]
pub struct Layout {
    pub main: f32,
    pub list: f32,
    pub cols: usize,
    pub tile: f32,
    pub title: f32,
    pub album: f32,
    pub search: f32,
    pub player_inset: f32,
}
impl Layout {
    pub fn new(width: f32, queue: bool, detail: bool) -> Self {
        let main = width - NAV - if queue { QUEUE } else { 0. };
        let list = (main - 26.).max(1.);
        let cols = (((main - 32.) / 180.) as usize).max(1);
        let tile = (main - 32.) / cols as f32;
        // Two equal flexible cells in Songs. Album detail has no thumbnail
        // and gives the artist 0.45fr with a 120px minimum.
        let album = if detail {
            ((list - 132.) * 0.45 / 1.45).max(120.)
        } else {
            (list - 184.) / 2.
        };
        let title = if detail { list - 132. - album } else { album };
        Self {
            main,
            list,
            cols,
            tile,
            title,
            album,
            player_inset: ((main - 960.) / 2.).max(16.),
            search: (main / 3. + 2.).max(258.),
        }
    }
}

impl<I> Model<I> {
    pub fn layout(&self, width: f32) -> Layout {
        let artist = matches!(self.view, View::Discography { .. });
        let mut layout = Layout::new(
            width,
            self.prefs.queue_open,
            artist || matches!(self.view, View::Album { .. }),
        );
        if matches!(self.view, View::Album { .. }) && !self.show_credits {
            layout.title += layout.album + 12.;
            layout.album = 0.;
        }
        if self.view.album_grid() {
            let width = [130., 180., 240., 300.][self.prefs.tile_size.min(3)];
            layout.cols = (((layout.main - 32.) / width) as usize).max(1);
            layout.tile = (layout.main - 32.) / layout.cols as f32;
        }
        if artist && layout.main >= 600. {
            let compact = Layout::new(width - NAV, self.prefs.queue_open, true);
            layout.title = compact.title;
            layout.album = compact.album;
            layout.list = compact.list;
        }
        let reserved = if layout.list >= 470. { 96. } else { 40. };
        // Preserve the center of wide rows as a drag target. Otherwise the
        // album link takes over playlist reordering at the row midpoint.
        let from_album = if artist || matches!(self.view, View::Album { .. }) {
            (reserved / 2.0_f32).min(layout.album)
        } else {
            (layout.album - 96.).clamp(reserved / 2., reserved)
        };
        layout.title -= reserved - from_album;
        layout.album -= from_album;
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn album_size_and_queue_preferences_keep_the_grid_inside_the_window() {
        let mut model = Model::<()>::with_worker(crate::worker::test_worker().0);
        model.view = View::Albums;
        for width in [900., WIDTH, 1920.] {
            for queue in [false, true] {
                model.prefs.queue_open = queue;
                let [small, medium, large, huge] = [0, 1, 2, 3].map(|size| {
                    model.prefs.tile_size = size;
                    let grid = model.layout(width);
                    let available = width - NAV - if queue { QUEUE } else { 0. };
                    assert!(grid.cols >= 1 && grid.tile > 0.);
                    assert!(grid.tile * grid.cols as f32 <= available);
                    // The unused gutter must be narrower than another tile.
                    assert!(grid.tile * (grid.cols + 1) as f32 > available);
                    grid.cols
                });
                assert!(small >= medium && medium >= large && large >= huge);
                assert!(small > huge);
            }
        }
    }
}
