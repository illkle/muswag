//! Keep long-running operations beside the controls that started them.
use super::*;
use updates::Status;

const DETAIL_HEIGHT: f32 = 20.;

impl Music {
    fn task_row(&self, compact: bool, icon: El, title: &str, detail: El, action: El) -> El {
        let copy = col()
            .grow(1.)
            .min_w(0.)
            .gap(3.)
            .child(weight(title, 15., INK, 550.))
            .child(detail.min_h(DETAIL_HEIGHT));
        let info = line().gap(12.).child(icon).child(copy.role("status"));
        if compact {
            col()
                .gap(10.)
                .child(info)
                .child(line().min_h(36.).justify_end().child(action))
        } else {
            line().gap(16.).child(info.grow(1.).min_w(0.)).child(action)
        }
    }

    pub(super) fn updates_row(&self, compact: bool) -> El {
        let installed = updates::INSTALLED_VERSION.unwrap_or_default();
        let ready = self.updates.ready();
        let (title, detail) = match &self.updates {
            Status::Local => ("Updates", "Automatic updates are off in local builds."),
            Status::Checking => ("Software updates", installed),
            Status::Current => ("Up to date", installed),
            Status::Downloading {
                version,
                received: 0,
                total: None,
            } => ("Update available", version.as_str()),
            Status::Downloading { version, .. } => ("Downloading update", version.as_str()),
            Status::Verifying(version) => ("Preparing update", version.as_str()),
            Status::Ready(version, _) => ("Update ready", version.as_str()),
            Status::Failed(_) => ("Update failed", installed),
        };
        let icon = if self.updates.busy() {
            self.activity(21.).key("update-spinner")
        } else {
            match self.updates {
                Status::Failed(_) => self.icon_at(WarningCircle, theme::DANGER, 21.),
                Status::Current => self.icon_at(CheckCircle, INK, 21.),
                Status::Ready(..) => self.icon_at(Package, BG, 22.),
                _ => self.icon_at(Package, INK, 21.),
            }
        };
        let action = match &self.updates {
            Status::Local => label("Local preview", 14., DIM),
            Status::Downloading {
                received, total, ..
            } => download_meter(*received, *total),
            _ => {
                let name = match self.updates {
                    Status::Ready(..) => "Install and restart",
                    Status::Failed(_) => "Try again",
                    Status::Verifying(_) => "Verifying…",
                    Status::Checking => "Checking…",
                    _ => "Check for updates",
                };
                let node = line()
                    .key("update-now")
                    .role("button")
                    .label(name)
                    .focusable(true)
                    .radius(9.)
                    .w(164.)
                    .h(36.)
                    .center()
                    .cursor(Cursor::Pointer)
                    .disabled(self.updates.busy())
                    .child(weight(name, 14., if ready { BG } else { INK }, 500.))
                    .on_press(|s: &mut Self, tx: &mut Tx| s.update_now(tx));
                if ready {
                    primary(node)
                } else {
                    secondary(node)
                }
            }
        };
        let row = self.task_row(
            compact,
            tile(icon, ready),
            title,
            description(detail),
            action,
        );
        let mut group = col().key("updates").gap(8.).child(row);
        if let Status::Failed(error) = &self.updates {
            group = group.child(failure(error));
        }
        group
    }

    // A new error can push the last control below the viewport without the user
    // scrolling. Discount that extra height when highlighting the current section.
    pub(super) fn sync_error_height(&self, cx: &Cx<Self>) -> f32 {
        let reserved = if self.m.sync.active() {
            0.
        } else {
            DETAIL_HEIGHT
        };
        cx.window_layout_with("sync-errors", move |rect| (rect[3] - reserved).max(0.))
            .unwrap_or_default()
    }

    pub(super) fn sync_row(&self, compact: bool) -> El {
        let m = &self.m;
        let sync = &m.sync;
        let busy = sync.active();
        let mut errors = match (&sync.catalog_error, &sync.playlist_error) {
            (None, None) => None,
            (Some(a), Some(b)) if a == b => Some(failure(&format!("Library and playlists · {a}"))),
            (library, playlists) => {
                let mut messages = col().gap(4.);
                for (area, error) in [("Library", library), ("Playlists", playlists)] {
                    if let Some(message) = error {
                        messages = messages.child(failure(&format!("{area} · {message}")));
                    }
                }
                Some(messages)
            }
        };
        let (title, detail, icon) = if busy {
            let title = match &sync.catalog {
                Some(scan) if scan.force => "Rescanning library",
                Some(_) => "Syncing library",
                None => "Syncing playlists",
            };
            let detail = match sync.catalog.as_ref().and_then(|scan| scan.stage) {
                Some(CatalogProgress::AlbumTracks { completed, total }) if total > 0 => col()
                    .gap(1.)
                    .max_w(280.)
                    .child(figure(&m.progress, theme::DESCRIPTION))
                    .child(meter(
                        "album-progress",
                        "Reading albums",
                        completed as f64 / total as f64,
                        3.,
                    )),
                _ => description(&m.progress),
            };
            (title, detail, self.activity(21.).key("sync-spinner"))
        } else if let Some(messages) = errors.take() {
            (
                "Sync incomplete",
                messages.key("sync-errors"),
                self.icon_at(WarningCircle, theme::DANGER, 21.),
            )
        } else {
            let icon = if m.synced_at == 0 {
                ArrowsClockwise
            } else {
                CheckCircle
            };
            (
                "Library sync",
                description(&self.last_sync()),
                self.icon_at(icon, INK, 21.),
            )
        };
        let actions = line()
            .gap(8.)
            .child(
                button("sync-full", "Full rescan", A::RescanLibrary, false)
                    .disabled(busy)
                    .help("Read the entire library from the server"),
            )
            .child(button("sync-now", "Sync now", A::SyncLibrary, false).disabled(busy))
            .opacity(if busy { 0.5 } else { 1. });
        let row = self.task_row(compact, tile(icon, false), title, detail, actions);
        let mut group = col().key("library-sync").child(row);
        // Keep the remaining job's progress visible after a partial failure.
        if let Some(messages) = errors {
            group = group.child(messages.key("sync-errors").pt(8.));
        }
        group
    }
}

fn tile(icon: El, highlight: bool) -> El {
    line()
        .size(40., 40.)
        .radius(10.)
        .center()
        .fill(rgb(if highlight { PRIMARY } else { SELECT }))
        .child(icon)
}

fn description(text: &str) -> El {
    prose(text, 13.5, theme::DESCRIPTION).wrap_anywhere()
}

fn failure(error: &str) -> El {
    prose(error, 13., theme::DANGER)
        .wrap_anywhere()
        .role("alert")
}

fn download_meter(received: u64, total: Option<u64>) -> El {
    let mb = |bytes: u64| bytes as f64 / 1_000_000.;
    let Some(total) = total.filter(|&n| n > 0) else {
        return figure(
            if received == 0 {
                "Starting download…".into()
            } else {
                format!("{:.1} MB received", mb(received))
            },
            INK,
        );
    };
    let fraction = (received as f64 / total as f64).min(1.);
    let percent = received.min(total) * 100 / total;
    col()
        .w(180.)
        .gap(6.)
        .child(
            line()
                .child(figure(
                    format!("{:.1} / {:.1} MB", mb(received), mb(total)),
                    theme::DESCRIPTION,
                ))
                .child(el().grow(1.))
                .child(figure(format!("{percent}%"), INK)),
        )
        .child(meter("update-progress", "Downloading update", fraction, 4.))
}

fn meter(key: &'static str, label: &'static str, fraction: f64, height: f32) -> El {
    row()
        .key(key)
        .role("progressbar")
        .label(label)
        .range_value(fraction, 0., 1.)
        .h(height)
        .radius(height / 2.)
        .fill(rgb(TRACK))
        .child(
            el().key("meter-fill")
                .w_frac(fraction as f32)
                .h_full()
                .radius(height / 2.)
                .fill(rgb(INK)),
        )
}
