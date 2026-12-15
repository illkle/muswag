use super::*;

fn button(
    cx: &Ctx,
    id: impl Into<gpui::ElementId>,
    title: &str,
    action: A,
    primary: bool,
) -> gpui::Stateful<Div> {
    click(cx, id, action)
        .h(px(32.))
        .px_3()
        .justify_center()
        .bg(rgb(if primary { PRIMARY } else { SELECT }))
        .child(label(title, 14., if primary { BG } else { INK }).font_weight(FontWeight::MEDIUM))
}
impl Music {
    pub fn panel(&self, d: Dialog, cx: &Ctx) -> Div {
        let m = &self.m;
        let (heading, submit) = match d {
            Dialog::Login => ("Sign in to muswag", "Sign in"),
            Dialog::Create => ("New playlist", "Create"),
            Dialog::Edit => ("Edit playlist", "Save"),
            Dialog::Delete => ("Delete playlist?", "Delete"),
            Dialog::Logout => ("Sign out and clear this library?", "Sign out"),
            Dialog::Playback => ("Playback", "Save"),
            Dialog::Settings => ("Server & library", "Done"),
        };
        let mut panel = stack()
            .p_6()
            .gap_3()
            .w(px(440.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(TRACK))
            .rounded_xl()
            .child(label(heading, 22., INK).font_weight(FontWeight::SEMIBOLD));
        if d == Dialog::Login {
            panel = panel.child(label("Connect to your Subsonic music server.", 14., DIM));
        }
        if d == Dialog::Playback {
            panel = panel.child(label("Leave blank for automatic detection.", 14., DIM));
        }
        if d == Dialog::Delete {
            panel = panel.child(label(
                "This also deletes the playlist on your server.",
                14.,
                DIM,
            ));
        }
        if d == Dialog::Logout {
            panel = panel.child(label(
                "Your music and playlists stay on the server.",
                14.,
                DIM,
            ));
        }
        if d == Dialog::Settings {
            panel = panel
                .child(label(format!("{}  •  {}", m.username, m.server), 14., DIM))
                .child(
                    line()
                        .gap_2()
                        .child(button(cx, "sync", "Sync now", A::ReloadPlaylists, false))
                        .child(button(cx, "signin", "Update login", A::SignIn, false))
                        .child(button(cx, "logout", "Sign out", A::Logout, false)),
                );
            let mut themes = line().gap_1().child(label("Theme", 14., DIM).flex_1());
            for (name, t) in [
                ("System", Theme::System),
                ("Dark", Theme::Dark),
                ("Light", Theme::Light),
            ] {
                themes = themes.child(button(cx, name, name, A::Appearance(t), m.prefs.theme == t))
            }
            let interval = match m.prefs.interval {
                0 => "Off".to_owned(),
                n => format!("Every {n} minutes"),
            };
            panel = panel.child(themes).child(
                line()
                    .child(label("Periodic sync", 14., DIM).flex_1())
                    .child(button(cx, "interval", &interval, A::CycleSync, false)),
            );
            panel = panel.child(button(
                cx,
                "playback-settings",
                "Playback settings",
                A::PlaybackSettings,
                false,
            ));
            if !m.pending_changes.is_empty() {
                let mut pending = stack()
                    .id("changes")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .gap_2();
                for (i, c) in m.pending_changes.iter().enumerate() {
                    let p = c.local.as_ref().or(c.base.as_ref()).unwrap();
                    pending = pending.child(
                        line()
                            .gap_2()
                            .child(label(&p.name, 14., INK).flex_1())
                            .child(button(
                                cx,
                                ("retry", i),
                                "Retry",
                                A::Retry(c.id().into()),
                                false,
                            ))
                            .child(button(
                                cx,
                                ("discard", i),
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
        for (i, (title, value)) in m.form.fields.iter().enumerate() {
            let focused = i == m.form.focus;
            let mut shown = if d == Dialog::Login && i == 2 {
                "•".repeat(value.chars().count())
            } else {
                value.clone()
            };
            if focused {
                shown.push('│')
            }
            panel = panel.child(
                stack().gap_1().child(label(*title, 13., DIM)).child(
                    click(cx, ("field", i), A::Field(i))
                        .h(px(38.))
                        .w_full()
                        .px_3()
                        .bg(rgb(BG))
                        .border_1()
                        .border_color(rgb(if focused { ACCENT } else { TRACK }))
                        .child(
                            label(shown, 15., INK)
                                .when(focused && m.form.select_all, |v| v.bg(rgb(0x356272))),
                        ),
                ),
            );
        }
        if !m.progress.is_empty() {
            panel = panel.child(label(&m.progress, 13., DIM))
        }
        if !m.error.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(0xffaaaa))
                    .child(m.error.clone()),
            )
        }
        let mut buttons = line().mt_2().justify_end().gap_2();
        if !m.url.is_empty() && d != Dialog::Settings {
            buttons = buttons.child(button(cx, "cancel", "Cancel", A::Cancel, false))
        }
        panel = panel.child(buttons.child(button(cx, "submit", submit, A::Submit, true)));
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_center()
            .occlude()
            .bg(if m.url.is_empty() {
                rgb(BG)
            } else {
                gpui::rgba(0x000000aa)
            })
            .child(panel)
    }
}
