//! Keep the account, unsaved work and the decision in one place. Only the
//! details scroll, so even a long list of conflicts leaves Cancel in reach.
use super::*;

impl Music {
    pub(super) fn logout_settings(&self, width: f32, height: f32, caption: f32) -> El {
        let m = &self.m;
        let panel_width = (width - 40.).min(592.);
        let title = format!("Log out of {}?", m.server);
        let mut details = col()
            .key("logout-details")
            .max_h((height - caption - 200.).min(440.))
            .scroll(ScrollSpec::default())
            .gap(16.)
            .child(prose(
                "This clears the library, cached audio, queue and listening history on this device. Your music and saved changes stay on the server.",
                14., theme::DESCRIPTION,
            ));
        if !m.error.is_empty() {
            details = details.child(
                prose(&m.error, 13., theme::DANGER)
                    .key("logout-error")
                    .wrap_anywhere()
                    .role("alert"),
            );
        }
        if m.logout_status.is_none()
            && (!m.pending_changes.is_empty() || !m.personal_pending.is_empty())
        {
            details = details.child(divider());
            if m.logout_needs_review() {
                details = details.child(weight(
                    "Review these changes before syncing",
                    15.,
                    INK,
                    560.,
                ));
            }
            details = self.pending_settings(details, true);
        }
        let panel = surface(col())
            .key("logout-panel")
            .role("dialog")
            .label(&title)
            .w(panel_width)
            .padding(24.)
            .gap(18.)
            .child(
                weight(&title, 20., INK, 650.)
                    .truncate_middle()
                    .help_when_truncated(&title),
            )
            .child(details.scroll_bar_styled(bar_style()))
            .child(self.logout_actions());
        col()
            .key(Section::Logout.anchor())
            .size(width, height)
            .fill(rgb(BG))
            .center()
            .child(
                el().absolute(0., 0.)
                    .w_full()
                    .h(caption.max(44.))
                    .window_drag(),
            )
            .child(panel)
    }

    fn logout_actions(&self) -> El {
        let m = &self.m;
        let has_changes = !m.pending_changes.is_empty() || !m.personal_pending.is_empty();
        if let Some(status) = m.logout_status {
            let status = if m.sync.active() {
                "Waiting for library sync…"
            } else {
                status
            };
            return line()
                .key("logout-progress")
                .h(36.)
                .gap(10.)
                .role("status")
                .child(self.activity(18.))
                .child(weight(status, 14., INK, 510.));
        }
        let danger = |key, name, action| {
            click(key, action)
                .h(36.)
                .px(12.)
                .gap(6.)
                .fill(rgb(theme::DANGER).alpha(0.13))
                .hover_fill(rgb(theme::DANGER).alpha(0.25))
                .child(self.icon(SignOut, theme::DANGER))
                .child(weight(name, 14., theme::DANGER, 500.))
        };
        let mut actions = line()
            .key("logout-actions")
            .gap(8.)
            .flex_wrap()
            .justify_end();
        if has_changes {
            actions = actions
                .child(danger(
                    "discard-logout",
                    "Discard and log out",
                    A::DiscardLogout,
                ))
                .child(el().grow(1.));
        }
        actions = actions.child(button("cancel", "Cancel", A::Cancel, false));
        if !has_changes {
            return actions.child(danger("confirm-logout", "Log out", A::ConfirmLogout));
        }
        if m.logout_needs_review() {
            return actions;
        }
        actions.child(button(
            "sync-logout",
            "Sync and log out",
            A::SyncLogout,
            true,
        ))
    }
}
