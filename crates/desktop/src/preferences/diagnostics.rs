use super::*;
use muswag_library::personal::{Diagnostic, ListenStatus};

impl Music {
    pub(super) fn diagnostic_settings(&self, body: El) -> El {
        let heading = line()
            .gap(12.)
            .child(weight("Listen sync", 16., INK, 560.).grow(1.))
            .child(button("open-log", "View log", A::OpenDiagnosticLog, false));
        let metric = |key, title, count: Option<i64>| {
            col()
                .key(key)
                .grow(1.)
                .min_w(0.)
                .gap(5.)
                .child(label(title, 14., theme::DESCRIPTION))
                .child(weight(
                    count.map(grouped).unwrap_or_else(|| "—".into()),
                    28.,
                    INK,
                    600.,
                ))
        };
        let stats = self
            .m
            .diagnostic_stats
            .as_ref()
            .and_then(|r| r.as_ref().ok());
        let counts = line()
            .key("diagnostic-counts")
            .role("status")
            .gap(24.)
            .child(metric(
                "errors-total",
                "Total errors",
                stats.map(|s| s.total),
            ))
            .child(el().w(1.).h(46.).fill(rgb(BORDER)))
            .child(metric(
                "errors-day",
                "Last 24 hours",
                stats.map(|s| s.last_24h),
            ));
        let body = body.child(heading).child(divider()).child(counts);
        match self.m.diagnostic_stats {
            Some(Err(error)) => body.child(prose(error, 14., theme::DANGER).role("alert")),
            _ => body,
        }
    }

    pub(crate) fn diagnostic_log(&self, width: f32, height: f32) -> El {
        let mut heading = line().pl(24.).pr(16.).py(18.).gap(12.).child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(4.)
                .child(weight("Error log", 20., INK, 650.))
                .child(prose(
                    "Up to 100 recent listen sync errors in local time.",
                    13.5,
                    theme::DESCRIPTION,
                )),
        );
        // Reserve the expected space while the worker fetches details. Once
        // loaded, let the actual rows (including wrapped titles) set the height.
        let limit = (height - 166.).min(574.);
        let message = |node| col().h(104.).center().child(node);
        let contents = match &self.m.diagnostics {
            None => {
                let count = self
                    .m
                    .diagnostic_stats
                    .and_then(Result::ok)
                    .map_or(1, |stats| stats.total.max(1));
                message(label("Loading errors…", 14., DIM).role("status"))
                    .h((count as f32 * 103.).min(limit))
            }
            Some(Err(error)) => message(prose(*error, 14., theme::DANGER).role("alert")),
            Some(Ok(rows)) if rows.is_empty() => message(
                line()
                    .key("diagnostics-empty")
                    .gap(8.)
                    .child(self.icon(CheckCircle, DIM))
                    .child(label("No errors recorded", 14., DIM)),
            ),
            Some(Ok(rows)) => {
                heading = heading.child(
                    button("clear-diagnostics", "Clear log", A::ClearDiagnostics, false)
                        .help("Clear the log and reset both error counts"),
                );
                Self::diagnostic_entries(rows, limit)
            }
        };
        heading = heading.child(
            click("close-log", A::Cancel)
                .label("Close error log")
                .help("Close error log")
                .size(32., 32.)
                .center()
                .hover_fill(rgb(SELECT))
                .child(self.icon(X, DIM)),
        );
        surface(col())
            .key("diagnostic-log")
            .role("dialog")
            .label("Error log")
            .w((width - 48.).min(728.))
            .child(heading)
            .child(divider())
            .child(contents)
    }

    fn diagnostic_entries(rows: &[Diagnostic], limit: f32) -> El {
        let mut body = col()
            .key("log-scroll")
            .max_h(limit)
            .px(24.)
            .py(16.)
            .gap(16.)
            .scroll(ScrollSpec::default());
        for (i, entry) in rows.iter().enumerate() {
            if i != 0 {
                body = body.child(divider().key(format!("diagnostic-rule-{i}")));
            }
            let (status, help) = match entry.status {
                ListenStatus::Local => (
                    "Kept locally",
                    "Muswag won’t resend this listen. A missing reply can mean the server already counted it.",
                ),
                ListenStatus::Queued => (
                    "Queued for retry",
                    "Muswag will try again when it can reach the server and has permission.",
                ),
                ListenStatus::Retrying => ("Retrying", "Muswag is sending this listen again."),
                ListenStatus::Recovered => (
                    "Synced on retry",
                    "The server confirmed this listen on a later attempt.",
                ),
            };
            let mut time = match &entry.recorded {
                Some(when) => format!("Logged {when}"),
                None => "Event time unavailable".to_owned(),
            };
            if let Some(ms) = entry.elapsed_ms {
                time.push_str(&format!(" · {} ms", grouped(ms)));
            }
            let mut title = format!("Playback started {}", entry.started);
            if let Some(track) = entry.track.as_ref().filter(|s| !s.is_empty()) {
                title = format!("{track} · {title}");
            }
            let event = col()
                .key(format!("diagnostic-{i}"))
                .gap(5.)
                .child(
                    line()
                        .gap(12.)
                        .child(
                            weight(&entry.reason, 15., INK, 550.)
                                .wrap_anywhere()
                                .grow(1.)
                                .min_w(0.),
                        )
                        .child(weight(status, 13., theme::DESCRIPTION, 500.).help(help)),
                )
                .child(prose(title, 13.5, theme::DESCRIPTION).wrap_anywhere())
                .child(label(time, 13., DIM));
            body = body.child(event);
        }
        body.scroll_bar_styled(bar_style())
    }
}
