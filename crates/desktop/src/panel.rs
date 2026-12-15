use super::*;

fn button(key: impl Into<String>, title: &str, action: A, primary: bool) -> El {
    click(key, action)
        .h(32.)
        .px(12.)
        .justify_center()
        .fill(rgb(if primary { PRIMARY } else { SELECT }))
        .hover_fill(rgb(if primary { INK } else { TRACK }))
        .child(weight(title, 14., if primary { BG } else { INK }, 500.))
}

impl Music {
    pub fn panel(&self, d: Dialog) -> El {
        let m = &self.m;
        let (heading, submit, hint) = match d {
            Dialog::Login => (
                "Sign in to muswag",
                "Sign in",
                "Connect to your Subsonic music server.",
            ),
            Dialog::Create => ("New playlist", "Create", ""),
            Dialog::Edit => ("Edit playlist", "Save", ""),
            Dialog::Delete => (
                "Delete playlist?",
                "Delete",
                "This also deletes the playlist on your server.",
            ),
            Dialog::Logout => (
                "Sign out and clear this library?",
                "Sign out",
                "Your music and playlists stay on the server.",
            ),
            Dialog::Playback => ("Playback", "Save", "Leave blank for automatic detection."),
            Dialog::Settings => ("Server & library", "Done", ""),
        };
        let mut panel = col()
            .key(format!("panel-{d:?}"))
            .w(440.)
            .padding(24.)
            .gap(12.)
            .radius(12.)
            .fill(rgb(PANEL))
            .border(1., rgb(TRACK))
            .modal_tx(false, |s: &mut Self, tx| s.act(A::Cancel, tx))
            .child(weight(heading, 22., INK, 600.));
        if !hint.is_empty() {
            panel = panel.child(label(hint, 14., DIM))
        }
        if d == Dialog::Settings {
            panel = panel
                .child(label(format!("{}  •  {}", m.username, m.server), 14., DIM))
                .child(
                    line()
                        .gap(8.)
                        .child(button("sync", "Sync now", A::ReloadPlaylists, false))
                        .child(button("signin", "Update login", A::SignIn, false))
                        .child(button("logout", "Sign out", A::Logout, false)),
                );
            let mut themes = line().gap(4.).child(label("Theme", 14., DIM).grow(1.));
            for (name, t) in [
                ("System", Theme::System),
                ("Dark", Theme::Dark),
                ("Light", Theme::Light),
            ] {
                themes = themes.child(button(name, name, A::Appearance(t), m.prefs.theme == t))
            }
            let interval = match m.prefs.interval {
                0 => "Off".to_owned(),
                n => format!("Every {n} minutes"),
            };
            panel = panel
                .child(themes)
                .child(
                    line()
                        .child(label("Periodic sync", 14., DIM).grow(1.))
                        .child(button("interval", &interval, A::CycleSync, false)),
                )
                .child(button(
                    "playback-settings",
                    "Playback settings",
                    A::PlaybackSettings,
                    false,
                ));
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
        }
        for (i, (title, edit)) in m.form.fields.iter().enumerate() {
            let field = rune::text_input(edit, TextStyle::new(15., 400.))
                .key(format!("field-{i}"))
                .label(*title)
                .single_line()
                .color(rgb(INK))
                .w_full()
                .h(38.)
                .px(12.)
                .py(9.)
                .radius(7.)
                .fill(rgb(BG))
                .border(1., rgb(if edit.focused { ACCENT } else { TRACK }))
                .on_edit_opt(move |s: &mut Self| s.m.form.fields.get_mut(i).map(|(_, edit)| edit))
                .on_submit(|s: &mut Self, tx| s.act(A::Submit, tx));
            panel = panel.child(col().gap(4.).child(label(*title, 13., DIM)).child(field));
        }
        if !m.progress.is_empty() {
            panel = panel.child(label(&m.progress, 13., DIM))
        }
        if !m.error.is_empty() {
            panel = panel.child(
                text(m.error.clone())
                    .font(TextStyle::new(13., 400.))
                    .color(rgb(0xffaaaa)),
            )
        }
        let mut buttons = line().pt(8.).justify_end().gap(8.);
        if !m.url.is_empty() && d != Dialog::Settings {
            buttons = buttons.child(button("cancel", "Cancel", A::Cancel, false))
        }
        panel = panel.child(buttons.child(button("submit", submit, A::Submit, true)));
        col()
            .absolute(0., 0.)
            .key("overlay")
            .w_full()
            .h_full()
            .center()
            .fill(if m.url.is_empty() {
                rgb(BG)
            } else {
                Color::srgb(0).alpha(0.67)
            })
            .child(panel)
    }
}
