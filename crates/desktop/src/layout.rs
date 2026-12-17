//! Geometry shared with the desktop renderer, in logical pixels.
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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn electron_grid_and_columns() {
        let full = Layout::new(WIDTH, false, false);
        assert_eq!((full.cols, full.tile, full.title), (4, 223., 357.));
        assert_eq!(full.player_inset, 16.);
        let wide = Layout::new(1920., true, false);
        assert_eq!(wide.main - 2. * wide.player_inset, 960.);
        let compact = Layout::new(WIDTH, true, false);
        assert_eq!((compact.cols, compact.title), (3, 213.));
        assert_eq!(Layout::new(WIDTH, false, true).title.round(), 528.);
    }
}
