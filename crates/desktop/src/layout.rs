//! Geometry shared with the desktop renderer, in logical pixels.
use crate::{Model, View};

pub const BG: u32 = 0x101011;
pub const SIDE: u32 = 0x0a0a0b;
pub const PANEL: u32 = 0x19191a;
pub const HOVER: u32 = 0x1f1f21;
pub const SELECT: u32 = 0x2a2a2d;
pub const INK: u32 = 0xf5f5f6;
pub const DIM: u32 = 0xa6a6ad;
pub const NAV_INK: u32 = 0xc3c3c9;
pub const QUIET: u32 = 0x92929a;
pub const PRIMARY: u32 = 0xf7f7f8;
pub const BORDER: u32 = 0x252527;
pub const TRACK: u32 = 0x39393d;
pub const WIDTH: f32 = 1180.;
pub const HEIGHT: f32 = 760.;
pub const ROW: f32 = 52.;
pub const QUEUE: f32 = 288.;
pub const NAV: f32 = 208.;
pub const NAV_MIN: f32 = 184.;
pub const NAV_MAX: f32 = 256.;
pub const QUEUE_MIN: f32 = 248.;
pub const QUEUE_MAX: f32 = 352.;
pub const MAIN_MIN: f32 = 356.;
pub const TOP: f32 = 60.;
pub const PLAYER: f32 = 98.;
pub const CONTENT_INSET: f32 = 8.;
// The number is centered in a 32pt play target. Align the last digit of
// the play count to the mirrored edge of a one-digit track number.
pub const PLAYS_INSET: f32 = 12.;
pub const TILE_CAPTION: f32 = 56.;
pub const TIME_WIDTH: f32 = 64.;
pub const COLUMNS: f32 = 42.;
pub const INDEX_WIDTH: f32 = 216.;
pub const RELEASE: f32 = 152.;
pub const ARTIST_ACTIONS: f32 = 50.;
pub const ARTIST_SECTION: f32 = 46.;

#[derive(Clone, Copy)]
pub enum Pane {
    Sidebar,
    Queue,
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub nav: f32,
    pub queue: f32,
    pub main: f32,
    pub gutter: f32,
    pub list: f32,
    pub cols: usize,
    pub tile: f32,
    pub title: f32,
    pub album: f32,
    pub date_added: f32,
    pub search: f32,
    pub search_x: f32,
    pub header_right: f32,
    pub caption_height: f32,
    pub player_inset: f32,
}

impl Layout {
    pub fn new(width: f32, queue: bool, detail: bool) -> Self {
        Self::with_panels(width, NAV, if queue { QUEUE } else { 0. }, detail, 0.)
    }

    fn with_panels(width: f32, nav: f32, queue: f32, detail: bool, caption: f32) -> Self {
        let main = width - nav - queue;
        let gutter: f32 = if main < 560. { 16. } else { 28. };
        // Both cover tiles and rows have an 8pt inset inside the hit area.
        let list = (main - 2. * (gutter - CONTENT_INSET)).max(1.);
        let cols = ((list / 180.) as usize).max(1);
        let tile = list / cols as f32;
        // Two margins, number, heart and time, including their 12pt gaps.
        // On narrow layouts put the credits below the title and drop the album link.
        let mut available = list - 16. - (32. + 28. + TIME_WIDTH) - 3. * 12.;
        if list >= 500. {
            available -= 44. + 12. + PLAYS_INSET;
        }
        if !detail {
            available -= 40. + 12.;
        }
        let album = if list < 470. {
            0.
        } else if detail {
            (available - 12.) * 0.33
        } else {
            // Keep the row midpoint available for dragging a playlist.
            ((available - 12.) * 0.45).min(list * 0.5 - 170.).max(96.)
        };
        let title = available - album - if album > 0. { 12. } else { 0. };
        // A visible queue takes the caption buttons above its own content.
        // Otherwise fit the library actions between search and the buttons.
        let header_right = if queue > 0. {
            gutter
        } else {
            gutter.max(caption + 8.)
        };
        let space = main - 2. * header_right;
        // A compact sort or shuffle button needs 36 points plus an 8 point gap.
        // Keep search centred until that would leave too little room to type.
        const ACTION: f32 = 36. + 8.;
        let search = (space * 0.46)
            .round()
            .clamp(148., 420.)
            .min((space - 2. * ACTION).max(104.));
        let search_x = ((main - search) / 2.).min(main - header_right - ACTION - search);
        Self {
            nav,
            queue,
            main,
            gutter,
            list,
            cols,
            tile,
            title,
            album,
            date_added: 0.,
            player_inset: ((main - 1100.) / 2.).max(gutter),
            search,
            search_x,
            header_right,
            caption_height: if caption > 0. { TOP } else { 0. },
        }
    }

    pub fn grid(self) -> (usize, f32) {
        (self.cols, self.tile + TILE_CAPTION)
    }

    pub fn short_date(self) -> bool {
        self.date_added > 0. && self.album == 0.
    }

    pub fn show_plays(self) -> bool {
        self.list >= 500.
    }

    pub fn plays_inset(self) -> f32 {
        if self.show_plays() { PLAYS_INSET } else { 0. }
    }

    pub fn index_width(self) -> f32 {
        if self.main < 640. { 108. } else { INDEX_WIDTH }
    }

    pub fn hero_size(self) -> f32 {
        match self.main {
            w if w < 480. => 116.,
            w if w < 640. => 148.,
            w if w < 820. => 184.,
            _ => 208.,
        }
    }

    pub fn hero_height(self) -> f32 {
        self.hero_size().max(144.) + CONTENT_INSET + 20.
    }
}

impl<I> Model<I> {
    pub fn layout(&self, width: f32) -> Layout {
        self.layout_with_caption(width, 0.)
    }

    pub fn layout_with_caption(&self, width: f32, caption: f32) -> Layout {
        let artist = matches!(self.view, View::Discography { .. });
        // Fit a narrow window without overwriting the user's preferred sizes.
        let (nav, queue) = match self.panel_preview {
            Some((Pane::Sidebar, w)) => (w, self.prefs.queue_width),
            Some((Pane::Queue, w)) => (self.prefs.sidebar_width, w),
            None => (self.prefs.sidebar_width, self.prefs.queue_width),
        };
        let available = width - MAIN_MIN;
        let nav = f32::from(nav)
            .clamp(NAV_MIN, NAV_MAX)
            .min(available - if self.prefs.queue_open { QUEUE_MIN } else { 0. });
        let queue = if self.prefs.queue_open {
            f32::from(queue)
                .clamp(QUEUE_MIN, QUEUE_MAX)
                .min(available - nav)
        } else {
            0.
        };
        let mut layout = Layout::with_panels(
            width,
            nav,
            queue,
            artist || matches!(self.view, View::Album { .. }),
            caption,
        );
        if matches!(self.view, View::Album { .. }) && !self.show_credits && layout.album > 0. {
            layout.title += layout.album + 12.;
            layout.album = 0.;
        }
        if matches!(self.view, View::Songs(list) if list.favorites()) {
            if layout.list >= 620. {
                layout.date_added = 108.;
                let reserved = layout.date_added + 12.;
                layout.title -= reserved * 0.55;
                layout.album -= reserved * 0.45;
            } else {
                // In a narrow table keep the date and group the album sort
                // with Title and Artist, as on compact Songs.
                layout.date_added = 62.;
                if layout.album > 0. {
                    layout.title += layout.album + 12.;
                    layout.album = 0.;
                }
                layout.title -= layout.date_added + 12.;
            }
        }
        if self.view.tile_grid() {
            let width = [130., 170., 240., 300.][self.prefs.tile_size.min(3)];
            // Zoom can leave the available width a fraction below a pixel.
            layout.cols = ((layout.list.round() / width) as usize).max(1);
            layout.tile = layout.list / layout.cols as f32;
        }
        if artist {
            let compact = Layout::with_panels(width - layout.index_width(), nav, queue, true, 0.);
            layout.title = compact.title;
            layout.album = compact.album;
            layout.list = compact.list;
        }
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn album_size_and_queue_preferences_keep_the_grid_inside_the_window() {
        let mut model = Model::<()>::with_worker(crate::worker::test_worker().0);
        model.view = View::Albums { favorites: false };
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
