use super::*;
use rune_kit_core::ScrollBarStyle;

// Bind visibility to the whole library, including the floating transport.
pub(super) fn library_bar() -> ScrollBarStyle {
    bar_style().track_offset(TOP, 0.).hover_target()
}
pub(super) fn bar_style() -> ScrollBarStyle {
    ScrollBarStyle::native(rgb(0x454545), rgb(QUIET))
        .inside()
        .webkit_parts(10., 3., 0.)
        .min_thumb(40.)
}

impl Music {
    pub(super) fn icon(&self, i: Icon, c: u32) -> El {
        el().size(16., 16.)
            .pixels_fit(&self.icons.get(i, theme::color(c)), rune::SurfaceFit::Fill)
    }
    pub(super) fn art(&self, it: &Item, n: f32) -> El {
        let d = el()
            .size(n, n)
            .radius(if it.portrait { n / 2. } else { 4. })
            .fill(rgb(SELECT))
            .center();
        if let Some(pic) = self.m.artwork(it, n > 60.) {
            d.pixels_fit(pic, rune::SurfaceFit::Fill)
        } else if !self.m.cover_id(it).is_empty() && !self.m.cover_failed(it) {
            d
        } else if n >= 100. && !it.portrait {
            col()
                .size(n, n)
                .radius(4.)
                .fill(rgb(SELECT))
                .padding(n * 0.08)
                .justify_end()
                .child(weight(
                    if it.album.is_empty() {
                        &it.title
                    } else {
                        &it.album
                    },
                    (n * 0.11).max(14.),
                    NAV_INK,
                    600.,
                ))
                .child(label(&it.artist, (n * 0.065).max(12.), DIM))
        } else {
            d.border(1., rgb(0x3c3c3c))
                .child(weight(it.initial(), 18., DIM, 600.))
        }
    }
}

pub(super) fn line() -> El {
    row().items_center()
}
pub(super) fn weight(t: impl Into<String>, size: f32, c: u32, weight: f32) -> El {
    let mut font = TextStyle::new(size, weight);
    font.line_height = if size == 12. { 16. } else { size + 6. };
    text(t.into()).font(font).color(rgb(c)).truncate()
}
pub(super) fn label(t: impl Into<String>, size: f32, c: u32) -> El {
    weight(t, size, c, 400.)
}
pub(super) fn right(t: impl Into<String>, w: f32) -> El {
    line().w(w).justify_end().child(label(t, 12., DIM))
}
pub(super) fn row_title(name: &str, playing: bool) -> El {
    weight(name, 14., INK, if playing { 550. } else { 400. })
}
pub(super) fn row_metadata(playing: bool) -> u32 {
    if playing { theme::ROW_TEXT } else { DIM }
}
pub(super) fn row_time(time: &str, playing: bool) -> El {
    line()
        .w(48.)
        .justify_end()
        .child(label(time, 12., row_metadata(playing)))
}
pub(super) fn link(name: &str, id: &str, artist: bool, size: f32, color: u32) -> El {
    let entry = label(name, size, color).min_w(0.).shrink();
    if id.is_empty() {
        return entry;
    }
    let target = if artist {
        View::Artist {
            id: id.into(),
            name: name.into(),
        }
    } else {
        View::Album {
            id: id.into(),
            name: name.into(),
        }
    };
    line()
        .hover_group()
        .label(name)
        .min_w(0.)
        .shrink()
        .child(entry.group_color(rgb(INK)))
        .child(
            el().key("link-underline")
                .absolute(0., size + 2.)
                .w_full()
                .h(1.)
                .fill(rgb(INK))
                .group_opacity(0., 1.),
        )
        .role("link")
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut Music, tx: &mut Tx| s.act(A::Open(target.clone()), tx))
}
pub(super) fn credits(it: &Item, size: f32) -> El {
    row_credits(it, size, DIM)
}
pub(super) fn row_credits(it: &Item, size: f32, color: u32) -> El {
    let mut row = line().min_w(0.);
    if it.credits.is_empty() {
        return row.child(
            link(&it.artist, &it.artist_id, true, size, color)
                .key(format!("artist-0-{}", it.artist_id)),
        );
    }
    for (i, (id, name)) in it.credits.iter().enumerate() {
        if i != 0 {
            row = row.child(label(", ", size, color).key(format!("comma-{i}")))
        }
        row = row.child(link(name, id, true, size, color).key(format!("artist-{i}-{id}")))
    }
    row
}
pub(super) fn track_info(it: &Item, active: bool) -> El {
    col()
        .min_w(0.)
        .child(row_title(&it.title, active))
        .child(row_credits(it, 12., row_metadata(active)))
}
pub(super) fn info(it: &Item, active: bool) -> El {
    col()
        .min_w(0.)
        .child(row_title(&it.title, active))
        .child(label(&it.artist, 12., DIM))
}
pub(super) fn primary(node: El) -> El {
    node.fill(rgb(PRIMARY))
        .hover_fill(rgb(theme::PRIMARY_HOVER))
        .press_fill(rgb(theme::PRIMARY_PRESS))
}
pub(super) fn secondary(node: El) -> El {
    node.fill(rgb(SELECT))
        .hover_fill(rgb(TRACK))
        .press_fill(rgb(BORDER))
}
pub(super) fn click(key: impl Into<String>, a: A) -> El {
    let node = line().key(key.into()).role("button").focusable(true);
    let node = if let Some(hint) = commands::hint(&a) {
        node.help(hint).label(hint)
    } else {
        node
    };
    node.radius(7.)
        .cursor(Cursor::Pointer)
        .hover_fill(rgb(HOVER))
        .on_press(move |s: &mut Music, tx: &mut Tx| s.act(a.clone(), tx))
}
