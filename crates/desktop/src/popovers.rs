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
        for (key, name) in [
            ("year", "Year"),
            ("artist", "Artist"),
            ("added", "Recently added"),
        ] {
            let on = prefs.album_order.trim_end_matches("-desc") == key;
            let order = if on && key != "added" && prefs.album_order == key {
                if key == "year" {
                    "year-desc"
                } else {
                    "artist-desc"
                }
            } else {
                key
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

    pub(super) fn last_sync(&self) -> String {
        if self.m.synced_at == 0 {
            return "Never".into();
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let sec = now.saturating_sub(self.m.synced_at);
        match sec {
            0..60 => "Just now".into(),
            60..3600 => format!("{}m ago", sec / 60),
            3600..86400 => format!("{}h ago", sec / 3600),
            _ => format!("{}d ago", sec / 86400),
        }
    }

    pub(super) fn account_menu(&self, height: f32) -> El {
        let m = &self.m;
        let item = |key: &str, a: A, icon, name: &str| {
            click(key, a)
                .px(8.)
                .h(32.)
                .gap(8.)
                .hover_fill(rgb(SELECT))
                .child(self.icon(icon, DIM))
                .child(label(name, 14., INK).grow(1.).min_w(0.))
        };
        let mut modes = line()
            .w(104.)
            .gap(2.)
            .padding(2.)
            .fill(rgb(SELECT))
            .radius(7.);
        for (key, icon, t) in [
            ("light", Sun, Theme::Light),
            ("dark", Moon, Theme::Dark),
            ("system", Laptop, Theme::System),
        ] {
            let on = m.prefs.theme == t;
            modes = modes.child(
                segment(key, A::Appearance(t), on)
                    .label(key)
                    .child(self.icon(icon, if on { INK } else { DIM })),
            );
        }
        let engine = match &m.engine {
            Some(Ok(e)) => format!("mpv {}", e.version.split('-').next().unwrap_or_default()),
            Some(Err(_)) => "Unavailable".into(),
            None => "Checking…".into(),
        };
        let version = match self.updates {
            updates::Status::Ready(..) => "Ready",
            updates::Status::Local => "Preview",
            updates::Status::Checking => "Checking…",
            updates::Status::Failed(_) => "Failed",
            _ => "Nightly",
        };
        let separator = || col().py(4.).child(divider());
        popup("panel-Settings", NAV - 17.)
            .pin(Some(8.), None, None, Some(64.))
            .max_h(height - 80.)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .px(8.)
                    .py(4.)
                    .child(label("Signed in as", 12., DIM))
                    .child(label(&m.username, 14., INK)),
            )
            .child(separator())
            .child(
                line()
                    .gap(2.)
                    .child(
                        item(
                            "sync",
                            A::SyncLibrary,
                            ArrowsClockwise,
                            if m.progress.is_empty() {
                                "Sync library"
                            } else {
                                "Syncing…"
                            },
                        )
                        .grow(1.)
                        .child(label(self.last_sync(), 12., DIM)),
                    )
                    .child(el().size(1., 16.).fill(rgb(TRACK)))
                    .child(
                        click("interval", A::SyncSettings)
                            .size(32., 32.)
                            .center()
                            .hover_fill(rgb(SELECT))
                            .child(self.icon(GearSix, DIM)),
                    ),
            )
            .child(separator())
            .child(
                item(
                    "playback-settings",
                    A::PlaybackSettings,
                    Waveform,
                    "Playback engine",
                )
                .child(label(engine, 12., DIM).max_w(78.)),
            )
            .child(item("updates", A::About, Package, "Updates").child(label(version, 12., DIM)))
            .child(
                line()
                    .px(8.)
                    .gap(8.)
                    .h(34.)
                    .child(self.icon(CircleHalf, DIM))
                    .child(label("Theme", 14., INK).grow(1.))
                    .child(modes),
            )
            .child(separator())
            .child(item("signin", A::SignIn, HardDrives, "Update login…"))
            .child(item("logout", A::Logout, SignOut, "Log out…"))
    }
}
