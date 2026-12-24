use super::*;

pub(super) fn divider() -> El {
    el().h(1.).fill(rgb(BORDER))
}

fn popup(key: &str, width: f32) -> El {
    col()
        .key(key)
        .w(width)
        .padding(6.)
        .gap(2.)
        .radius(10.)
        .fill(rgb(PANEL))
        .border(1., rgb(TRACK))
        .modal_tx(true, |s: &mut Music, tx| s.act(A::Cancel, tx))
}

fn segment(key: impl Into<String>, action: A, on: bool) -> El {
    let node = click(key, action)
        .grow(1.)
        .h(26.)
        .center()
        .radius(5.)
        .hover_fill(rgb(TRACK));
    if on { node.fill(rgb(TRACK)) } else { node }
}

impl Music {
    pub(super) fn album_menu(&self) -> El {
        let prefs = &self.m.prefs;
        let mut menu = popup("panel-AlbumMenu", 228.)
            .absolute(NAV + 8., TOP)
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
                        label(*size, 13., if prefs.tile_size == i { INK } else { DIM }),
                    ),
                );
        }
        menu.child(el().h(4.))
            .child(divider())
            .child(weight("Cover size", 12., DIM, 500.).px(8.).py(4.))
            .child(sizes)
    }
}
