use super::panel::{button, prose};
use super::popovers::divider;
use super::theme::FIELD;
use super::*;

fn setting(title: &str, detail: &str, action: El) -> El {
    line()
        .gap(12.)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .child(label(title, 14., INK))
                .child(label(detail, 12., DIM)),
        )
        .child(action)
}
impl Music {
    pub(super) fn sync_panel(&self, mut panel: El) -> El {
        let m = &self.m;
        panel = panel
            .child(setting(
                "Library",
                &format!("Last sync · {}", self.last_sync()),
                button("sync-now", "Sync now", A::SyncLibrary, false),
            ))
            .child(divider());
        let mut units = line().gap(2.).padding(2.).radius(7.).fill(rgb(FIELD));
        for (i, (unit, _)) in SYNC_UNITS.iter().enumerate() {
            let on = m.form.unit == i;
            units = units.child(
                line()
                    .key(format!("unit-{i}"))
                    .px(6.)
                    .h(28.)
                    .radius(5.)
                    .cursor(Cursor::Pointer)
                    .fill(rgb(if on { TRACK } else { FIELD }))
                    .hover_fill(rgb(TRACK))
                    .child(label(*unit, 13., if on { INK } else { DIM }))
                    .on_press(move |s: &mut Self| s.m.form.unit = i),
            );
        }
        panel = panel.child(
            col()
                .gap(8.)
                .child(label("Sync automatically every", 14., INK))
                .child(
                    line()
                        .gap(8.)
                        .child(self.form_input(0, "", false).w(86.))
                        .child(units),
                )
                .child(label("Enter 0 to turn off automatic sync.", 12., DIM)),
        );
        panel = panel.child(divider()).child(setting(
            "Cover cache",
            if m.covers_cleared {
                "Cache cleared"
            } else {
                "512 MB · Refresh after 7 days"
            },
            button("clear-covers", "Clear cache", A::ClearCovers, false),
        ));
        let mut cache = col()
            .gap(8.)
            .child(weight("Page cache", 14., INK, 550.))
            .child(prose(
                "Refresh on open after this many minutes. Enter 0 to refresh every time.",
                13.,
                DIM,
            ));
        for (i, (name, _)) in m.form.fields.iter().enumerate().skip(1) {
            cache = cache.child(
                line()
                    .gap(10.)
                    .child(label(*name, 14., INK).grow(1.))
                    .child(self.form_input(i, "0", false).w(86.))
                    .child(label("min", 13., DIM)),
            );
        }
        panel = panel.child(divider()).child(cache);
        let outbox = &m.personal_pending;
        if !outbox.is_empty() {
            panel = panel
                .child(divider())
                .child(weight("Favorites and listens", 14., INK, 550.))
                .child(label(
                    format!(
                        "{} favorite changes · {} listens pending",
                        outbox.edits, outbox.listens
                    ),
                    13.,
                    DIM,
                ));
            if outbox.issues.iter().any(|issue| !issue.retryable) {
                panel = panel.child(prose(
                    "The server may have received these listens. Keep them locally to avoid sending duplicates.",
                    13., DIM,
                ));
            }
            for (i, issue) in outbox.issues.iter().enumerate() {
                let mut actions = line()
                    .gap(6.)
                    .child(label(&issue.title, 13., INK).grow(1.).shrink());
                if issue.retryable {
                    actions = actions.child(button(
                        format!("retry-favorite-{i}"),
                        "Retry",
                        A::ResolvePersonal(issue.clone(), true),
                        false,
                    ));
                }
                panel = panel
                    .child(label(
                        if !issue.retryable {
                            "Unconfirmed listen"
                        } else if issue.listen {
                            "Listen rejected"
                        } else {
                            "Favorite change rejected"
                        },
                        12.,
                        DIM,
                    ))
                    .child(actions.child(button(
                        format!("resolve-personal-{i}"),
                        if issue.listen {
                            "Keep local"
                        } else {
                            "Use server"
                        },
                        A::ResolvePersonal(issue.clone(), false),
                        false,
                    )));
            }
        }
        if !m.pending_changes.is_empty() {
            let mut pending = col()
                .key("pending-list")
                .max_h(135.)
                .scroll(ScrollSpec::default())
                .gap(8.);
            for (i, c) in m.pending_changes.iter().enumerate() {
                let Some(p) = c.local.as_ref().or(c.base.as_ref()) else {
                    continue;
                };
                if let Some(issue) = m.playlist_issues.get(c.id()) {
                    pending = pending.child(label(issue, 12., DIM));
                }
                if c.local.is_some() {
                    pending = pending.child(button(
                        format!("copy-{i}"),
                        "Save as copy",
                        A::CopyPlaylist(c.id().into()),
                        false,
                    ));
                }
                pending = pending.child(
                    line()
                        .gap(8.)
                        .child(label(&p.name, 14., INK).grow(1.).shrink())
                        .child(button(
                            format!("retry-{i}"),
                            "Retry",
                            A::Retry(c.id().into()),
                            false,
                        ))
                        .child(button(
                            format!("discard-{i}"),
                            "Use server",
                            A::Discard(c.id().into()),
                            false,
                        )),
                );
            }
            panel = panel
                .child(label(
                    "Pending edits  •  Use server discards the local edit",
                    13.,
                    DIM,
                ))
                .child(pending);
        }
        panel
    }
    pub(super) fn engine_panel(&self, mut panel: El) -> El {
        let m = &self.m;
        let (title, details, icon, color) = match &m.engine {
            Some(Ok(e)) => (
                format!("mpv {}", e.version),
                e.source.to_string(),
                CheckCircle,
                ACCENT,
            ),
            Some(Err(e)) => (
                "mpv unavailable".into(),
                e.clone(),
                WarningCircle,
                theme::DANGER,
            ),
            None => (
                "Checking for mpv…".into(),
                String::new(),
                ArrowsClockwise,
                DIM,
            ),
        };
        panel = panel
            .child(
                line()
                    .gap(8.)
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(2.)
                            .child(label(title, 14., INK))
                            .child(
                                line()
                                    .gap(5.)
                                    .child(self.icon(icon, color))
                                    .child(prose(details, 12., DIM).grow(1.).min_w(0.)),
                            ),
                    )
                    .child(button("check", "Check again", A::Discover(None), false)),
            )
            .child(divider())
            .child(setting(
                "Use a different mpv",
                "Choose an installed copy or mpv.app.",
                button("choose", "Choose mpv…", A::PickEngine, false),
            ));
        if !m.prefs.mpv_path.is_empty() {
            panel = panel.child(setting(
                "Selected path",
                &m.prefs.mpv_path,
                button(
                    "reset",
                    "Automatic",
                    A::Discover(Some(String::new())),
                    false,
                ),
            ));
        }
        if !matches!(m.engine, Some(Ok(_))) {
            panel = panel.child(button("install", "Install guide", A::Install, false));
            if m.installers.prerequisite.is_some() {
                panel = panel.child(button(
                    "guide",
                    "Install package manager",
                    A::InstallGuide,
                    false,
                ))
            }
            let mut methods = line().gap(4.);
            for (i, method) in m.installers.methods.iter().enumerate() {
                methods = methods.child(button(
                    format!("method-{i}"),
                    method.name(),
                    A::Installer(i),
                    i == m.installer,
                ))
            }
            if let Some(method) = m.installers.methods.get(m.installer) {
                panel = panel
                    .child(methods)
                    .child(text(method.command()).color(rgb(INK)))
                    .child(button(
                        "copy",
                        if m.copied_install {
                            "Copied"
                        } else {
                            "Copy command"
                        },
                        A::CopyInstall,
                        false,
                    ));
                if m.installers.has_terminal() {
                    panel = panel.child(button(
                        "terminal",
                        "Copy and open terminal",
                        A::CopyAndOpenTerminal,
                        false,
                    ))
                }
            }
        }
        panel
            .child(divider())
            .child(setting(
                "Audio device",
                if m.prefs.audio_device.is_empty() {
                    "Automatic"
                } else {
                    &m.prefs.audio_device
                },
                button("audio", "Change…", A::AudioDevice, false),
            ))
            .child(divider())
            .child(setting(
                "Audio cache",
                &match m.prefs.audio_cache_mb {
                    0 => "Off".into(),
                    n if n.is_multiple_of(1000) => format!("{} GB", n / 1000),
                    n => format!("{n} MB"),
                },
                button("audio-cache", "Change…", A::AudioCache, false),
            ))
    }
    pub(super) fn updates_panel(&self, mut panel: El) -> El {
        use updates::Status;
        let (status, indicator) = match &self.updates {
            Status::Local => ("Updates are off in local builds.".into(), Package),
            Status::Ready(v, _) => (format!("Version {v} is ready"), CheckCircle),
            Status::Checking => ("Checking…".into(), ArrowsClockwise),
            Status::Current => ("Up to date".into(), CheckCircle),
            Status::Failed(e) => (e.clone(), WarningCircle),
        };
        let mut info = line().gap(8.).child(
            col()
                .min_w(0.)
                .grow(1.)
                .child(label(
                    format!("muswag {}", updates::NIGHTLY.unwrap_or("· Local preview")),
                    14.,
                    INK,
                ))
                .child(
                    line()
                        .gap(5.)
                        .child(self.icon(indicator, DIM))
                        .child(prose(status, 12., DIM).grow(1.).min_w(0.)),
                ),
        );
        if !matches!(self.updates, Status::Local) {
            let action = if matches!(self.updates, Status::Ready(..)) {
                "Install and restart"
            } else {
                "Check for updates"
            };
            info = info.child(secondary(
                line()
                    .key("update-now")
                    .role("button")
                    .focusable(true)
                    .radius(7.)
                    .px(10.)
                    .h(34.)
                    .child(label(action, 14., INK))
                    .on_press(|s: &mut Self, tx: &mut Tx| s.update_now(tx)),
            ));
        }
        panel = panel.child(info).child(divider());
        panel.child(setting(
            "Update channel",
            "Determined by the installed build.",
            label(
                if updates::NIGHTLY.is_some() {
                    "Nightly"
                } else {
                    "Preview"
                },
                13.,
                INK,
            )
            .px(10.)
            .py(6.)
            .radius(6.)
            .fill(rgb(SELECT)),
        ))
    }
}
