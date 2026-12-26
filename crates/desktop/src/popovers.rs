use super::*;

pub(super) fn divider() -> El {
    el().h(1.).fill(rgb(BORDER))
}

fn popup(key: &str, width: f32) -> El {
    surface(col())
        .key(key)
        .w(width)
        .padding(6.)
        .gap(2.)
        .modal_tx(true, |s: &mut Music, tx| {
            s.act(A::Cancel, tx);
            motion::animate(tx);
        })
}

fn segment(key: impl Into<String>, action: A, on: bool) -> El {
    let node = click(key, action)
        .grow(1.)
        .h(26.)
        .center()
        .radius(5.)
        .hover_fill(rgb(TRACK));
    if on { primary(node) } else { node }
}

impl Music {
    pub(super) fn album_menu(&self, reduced: bool) -> El {
        let prefs = &self.m.prefs;
        let mut menu = popup("panel-AlbumMenu", 228.)
            .anchored(
                "album-order-controls",
                rune::Side::Bottom,
                rune::Align::End,
                6.,
            )
            .child(weight("Sort by", 12., DIM, 500.).px(8.).py(4.));
        for (key, name, base) in [
            ("year", "Year", AlbumOrder::Year),
            ("artist", "Artist", AlbumOrder::Artist),
            ("added", "Recently added", AlbumOrder::Added),
        ] {
            let on = prefs.album_order == base || prefs.album_order == base.reversed();
            let order = if prefs.album_order == base {
                base.reversed()
            } else {
                base
            };
            menu = menu.child(
                click(key, A::AlbumOrder(order))
                    .px(8.)
                    .h(30.)
                    .gap(6.)
                    .hover_fill(rgb(SELECT))
                    .child(if on {
                        self.icon(Check, INK)
                    } else {
                        el().w(16.)
                    })
                    .child(label(name, 14., INK)),
            );
        }
        let mut sizes = line().gap(2.).padding(2.).fill(rgb(SELECT)).radius(7.);
        for (i, size) in ["S", "M", "L", "XL"].iter().enumerate() {
            sizes =
                sizes.child(
                    segment(format!("size-{i}"), A::TileSize(i), prefs.tile_size == i).child(
                        label(*size, 13., if prefs.tile_size == i { BG } else { DIM }),
                    ),
                );
        }
        let menu = menu
            .child(el().h(4.))
            .child(divider())
            .child(weight("Cover size", 12., DIM, 500.).px(8.).py(4.))
            .child(sizes);
        motion::Surface::Menu("panel-AlbumMenu").apply(menu, reduced)
    }
}
