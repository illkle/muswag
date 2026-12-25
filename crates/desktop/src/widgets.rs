use super::*;
use rune_kit_core::ScrollBarStyle;

// Bind visibility to the whole library, including the floating transport.
pub(super) fn library_bar() -> ScrollBarStyle {
    bar_style().track_offset(TOP, 0.).hover_target()
}
pub(super) fn bar_style() -> ScrollBarStyle {
    ScrollBarStyle::native(rgb(theme::SCROLLBAR), rgb(QUIET))
        .inside()
        .webkit_parts(10., 3., 0.)
        .min_thumb(40.)
}

impl Music {
    pub(super) fn icon(&self, i: Icon, c: u32) -> El {
        self.icon_at(i, c, 16.)
    }

    pub(super) fn icon_at(&self, i: Icon, c: u32, size: f32) -> El {
        // Use the two strokes of the outline caret in all navigation controls.
        let (glyph, turn) = match i {
            CaretLeftFill => (CaretDown, std::f32::consts::FRAC_PI_2),
            CaretRightFill => (CaretDown, -std::f32::consts::FRAC_PI_2),
            _ => (i, 0.),
        };
        el().size(size, size)
            .pixels_fit(
                &self.icons.get(glyph, theme::color(c)),
                rune::SurfaceFit::Fill,
            )
            .rotate(turn)
    }

    pub(super) fn art(&self, it: &Item, n: f32) -> El {
        let radius = if it.portrait {
            n / 2.
        } else {
            (n * 0.14).clamp(4., 10.)
        };
        let d = el().size(n, n).radius(radius).fill(rgb(SELECT)).center();
        if let Some(pic) = self.m.artwork(it, n > 60.) {
            d.pixels_fit(pic, rune::SurfaceFit::Fill)
        } else if it.portrait {
            // Keep the avatar distinct from the selected artist's background,
            // including while a portrait is loading.
            d.fill(rgb(PANEL)).border(1., rgb(TRACK)).child(weight(
                it.initial(),
                (n * 0.4).clamp(14., 64.),
                NAV_INK,
                550.,
            ))
        } else if !self.m.cover_id(it).is_empty() && !self.m.cover_failed(it) {
            d
        } else if n >= 100. && !it.portrait {
            // Keep records identifiable even on servers without cover art.
            col()
                .size(n, n)
                .clip_rounded(radius)
                .gradient(rgb(SELECT), rgb(HOVER))
                .border(1., rgb(BORDER))
                .padding(n * 0.09)
                .justify_end()
                .child(record(n * 0.84).absolute(n * 0.34, -n * 0.29))
                .child(weight(
                    if it.album.is_empty() {
                        &it.title
                    } else {
                        &it.album
                    },
                    (n * 0.10).max(14.),
                    INK,
                    640.,
                ))
                .child(label(&it.artist, (n * 0.067).max(12.), DIM))
        } else {
            d.child(weight(it.initial(), (n * 0.4).clamp(14., 64.), DIM, 550.))
        }
    }

    pub(super) fn artwork_glow(&self, it: &Item, radius: [f32; 2], center: [f32; 2]) -> El {
        let colors = self.display_palette(it);
        let shade = Color::srgb(colors.accents[0]);
        let alpha = if colors == palette::NEUTRAL {
            0.085
        } else {
            0.22
        };
        el().key("artwork-glow")
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .radial_gradient(
                center,
                radius,
                [
                    (0., shade.alpha(alpha)),
                    (0.50, shade.alpha(alpha * 0.44)),
                    (1., shade.alpha(0.)),
                ],
            )
    }
}

// A monochrome vinyl placeholder for missing covers and the idle player.
pub(super) fn record(size: f32) -> El {
    let dark = Color::srgb(0x121212);
    let shine = Color::srgb(0x414141);
    let mut disc = el()
        .size(size, size)
        .radius(size / 2.)
        .fill(dark)
        .border(1., Color::WHITE.alpha(0.15))
        .conic_gradient(
            [0.5, 0.5],
            -0.65,
            [
                (0., shine),
                (0.11, dark),
                (0.35, dark),
                (0.5, shine),
                (0.61, dark),
                (0.89, dark),
                (1., shine),
            ],
        );
    let grooves = (size / 13.) as usize;
    for i in 0..grooves {
        let inset = size * (0.025 + 0.29 * i as f32 / grooves as f32);
        let n = size - 2. * inset;
        disc = disc.child(
            el().absolute(inset, inset)
                .size(n, n)
                .radius(n / 2.)
                .border(1., Color::WHITE.alpha(if i % 5 == 0 { 0.13 } else { 0.05 })),
        );
    }
    let label = size * 0.33;
    let hole = (size * 0.036).max(2.);
    disc.child(
        el().absolute((size - label) / 2., (size - label) / 2.)
            .size(label, label)
            .radius(label / 2.)
            .fill(Color::srgb(0xececec))
            .center()
            .child(el().size(hole, hole).radius(hole / 2.).fill(dark)),
    )
}

pub(super) fn surface(node: El) -> El {
    node.radius(13.)
        .fill(rgb(theme::SURFACE))
        .border(1., rgb(theme::OUTLINE))
        .shadow(
            10.,
            32.,
            Color::BLACK.alpha(if theme::light() { 0.15 } else { 0.52 }),
        )
}

pub(super) fn figure(t: impl Into<String>, color: u32) -> El {
    text(t.into())
        .font(TextStyle::new(12., 440.).features("'tnum' 1").lh(16.))
        .color(rgb(color))
        .truncate()
}

pub(super) fn line() -> El {
    row().items_center()
}
pub(super) fn weight(t: impl Into<String>, size: f32, c: u32, weight: f32) -> El {
    let tracking = if size >= 28. {
        -size * 0.035
    } else if size >= 18. {
        -0.44
    } else {
        0.
    };
    let mut font = TextStyle::new(size, weight).tracking(tracking);
    font.line_height = if size == 12. { 16. } else { size + 6. };
    text(t.into()).font(font).color(rgb(c)).truncate()
}
pub(super) fn label(t: impl Into<String>, size: f32, c: u32) -> El {
    weight(t, size, c, 400.)
}
pub(super) fn right(t: impl Into<String>, w: f32) -> El {
    line().w(w).justify_end().child(figure(t, DIM))
}
pub(super) fn row_title(name: &str, playing: bool) -> El {
    weight(name, 14., INK, if playing { 620. } else { 460. })
}
pub(super) fn row_metadata(playing: bool) -> u32 {
    if playing { theme::ROW_TEXT } else { DIM }
}
pub(super) fn row_time(time: &str, playing: bool) -> El {
    line()
        .w(48.)
        .justify_end()
        .child(figure(time, row_metadata(playing)))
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
        .child(row_credits(it, 13., row_metadata(active)))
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
    button_action(line().key(key.into()).radius(9.).hover_fill(rgb(HOVER)), a)
}
pub(super) fn button_action(node: El, a: A) -> El {
    let node = node.role("button").focusable(true);
    let node = if let Some(hint) = commands::hint(&a) {
        node.help(hint).label(hint)
    } else {
        node
    };
    node.cursor(Cursor::Pointer)
        .on_press(move |s: &mut Music, tx: &mut Tx| s.act(a.clone(), tx))
}
