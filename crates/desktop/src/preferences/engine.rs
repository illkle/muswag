//! Playback checks and installation options shared with first launch.
use super::*;

impl Music {
    pub(crate) fn engine_panel(&self, mut panel: El) -> El {
        let m = &self.m;
        let (details, icon) = match &m.engine {
            Some(Ok(e)) => (
                format!("mpv {} · {}", e.version, e.source),
                self.icon(CheckCircle, INK),
            ),
            Some(Err(e)) => (
                format!("mpv unavailable · {e}"),
                self.icon(WarningCircle, theme::DANGER),
            ),
            None => (
                "Checking for mpv…".into(),
                self.activity(16.).key("engine-spinner"),
            ),
        };
        let details = line()
            .gap(5.)
            .child(icon)
            .child(prose(details, 13.5, theme::DESCRIPTION).grow(1.).min_w(0.));
        let mut info = col()
            .grow(1.)
            .min_w(0.)
            .gap(3.)
            .child(weight("Playback engine", 15., INK, 530.))
            .child(details);
        let actions = if m.settings.is_some() {
            if !m.prefs.mpv_path.is_empty() {
                info = info.child(label(&m.prefs.mpv_path, 13., DIM).help(&m.prefs.mpv_path));
            }
            self.menu_trigger(Menu::Engine, "Playback engine options")
                .child(weight("Options", 14., INK, 500.))
                .child(self.icon(CaretDown, NAV_INK))
        } else {
            button("check", "Check again", A::Discover(None), false)
        };
        panel = panel.child(line().gap(16.).child(info).child(actions));
        // Setup has no settings menu. Keep the recovery actions directly accessible.
        if m.settings.is_none() {
            panel = panel.child(divider()).child(setting(
                "Custom mpv path",
                if cfg!(windows) {
                    "Choose the installed mpv.exe file."
                } else if cfg!(target_os = "macos") {
                    "Choose an installed copy of mpv or mpv.app."
                } else {
                    "Choose the installed mpv executable."
                },
                button("choose", "Choose mpv…", A::PickEngine, false),
            ));
            if !m.prefs.mpv_path.is_empty() {
                panel = panel.child(divider()).child(setting(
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
        }
        if matches!(m.engine, Some(Err(_))) {
            panel = panel.child(divider()).child(self.installation());
        }
        panel
    }

    fn installation(&self) -> El {
        let m = &self.m;
        let methods = &m.installers.methods;
        let title = match methods.as_slice() {
            [method] => format!("Install with {}", method.name()),
            _ => "Install mpv".to_owned(),
        };
        let mut group = col().key("mpv-installation").gap(10.).child(
            line()
                .child(weight(title, 15., INK, 540.).grow(1.).min_w(0.))
                .child(
                    click("install", A::Install)
                        .label("Open mpv installation guide")
                        .h(30.)
                        .gap(5.)
                        .px(6.)
                        .child(label("Install guide", 13., NAV_INK))
                        .child(self.icon(ArrowSquareOut, NAV_INK)),
                ),
        );
        if m.installers.prerequisite.is_some() {
            group = group.child(button(
                "guide",
                "Install package manager",
                A::InstallGuide,
                false,
            ));
        }
        if methods.len() > 1 {
            let mut tabs = segments();
            for (i, method) in methods.iter().enumerate() {
                let on = i == m.installer;
                let option = click(format!("method-{i}"), A::Installer(i)).a11y_selected(on);
                tabs = tabs.child(segment(option, on, true).child(weight(
                    method.name(),
                    13.,
                    if on { BG } else { NAV_INK },
                    500.,
                )));
            }
            group = group.child(line().child(tabs));
        }
        if let Some(method) = methods.get(m.installer) {
            let (icon, label) = if m.copied_install {
                (Check, "Copied")
            } else {
                (Copy, "Copy command")
            };
            group = group.child(
                line()
                    .gap(10.)
                    .pl(12.)
                    .pr(5.)
                    .py(5.)
                    .fill(rgb(SIDE))
                    .radius(9.)
                    .border(1., rgb(BORDER))
                    .child(
                        text(method.command())
                            .font(TextStyle::new(13., 450.).mono())
                            .color(rgb(INK))
                            .wrap()
                            .grow(1.)
                            .min_w(0.),
                    )
                    .child(
                        click("copy", A::CopyInstall)
                            .label(label)
                            .help(label)
                            .size(32., 32.)
                            .center()
                            .child(self.icon(icon, INK)),
                    ),
            );
            if m.installers.has_terminal() {
                group = group.child(button(
                    "terminal",
                    "Copy and open terminal",
                    A::CopyAndOpenTerminal,
                    false,
                ));
            }
        }
        group
    }
}
