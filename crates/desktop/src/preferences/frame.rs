//! A modal window above the live library. Keep popups and nested dialogs
//! outside the rounded frame so they can be positioned against the window.
use super::*;

const SECTIONS: [(Section, &str, &str, Icon); 4] = [
    (Section::General, "general", "General", SlidersHorizontal),
    (Section::Playback, "playback-settings", "Playback", Waveform),
    (
        Section::ServerSync,
        "server-sync",
        "Server & sync",
        ArrowsClockwise,
    ),
    (
        Section::Diagnostics,
        "diagnostics",
        "Diagnostics",
        MagnifyingGlass,
    ),
];

impl Music {
    pub(crate) fn settings(
        &self,
        cx: &Cx<Self>,
        app: El,
        section: Section,
        width: f32,
        height: f32,
        caption: f32,
    ) -> El {
        let reduced = cx.is_reduced_motion();
        let panel = if section == Section::Logout {
            self.logout_settings(width, height, caption)
        } else {
            // Reserve room for native caption buttons even at the largest zoom.
            let w = (width * 0.86).clamp(840., 1280.).min(width - 40.);
            let h = (height - 2. * (height * 0.05).max(caption).max(28.)).min(904.);
            self.settings_frame(cx, section, w, h)
        };
        let scrim = el()
            .key("settings-scrim")
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .backdrop_blur(4.)
            .fill(Color::BLACK.alpha(if theme::light() { 0.26 } else { 0.64 }));
        let layer = col()
            .key("settings-layer")
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .center()
            .child(panel.modal_tx(true, |s: &mut Self, tx| {
                s.act(A::Cancel, tx);
                motion::animate(tx);
            }));
        let app = app
            .child(motion::Surface::Scrim.apply(scrim, reduced))
            .child(motion::Surface::Dialog.apply(layer, reduced));
        if let Some(dialog) = self.m.dialog {
            self.with_panel(app, dialog, width, height, reduced)
        } else if let Some(menu) = self.settings_menu {
            app.child(
                motion::Surface::Menu("settings-menu").apply(self.settings_popup(menu), reduced),
            )
        } else {
            app
        }
    }

    fn active_setting(&self, cx: &Cx<Self>, section: Section) -> Section {
        if section == Section::Diagnostics {
            return section;
        }
        // Read a threshold, not every scroll position. Rune invalidates the
        // highlight only as a heading crosses the top of the reading area.
        let top = cx
            .window_layout_with("settings-scroll", |rect| rect[1])
            .unwrap_or(0.);
        let mut active = Section::General;
        for (page, ..) in SECTIONS {
            if cx.window_layout_with(page.anchor(), move |rect| rect[1] <= top + 84.) == Some(true)
            {
                active = page;
            }
        }
        // A short final section reaches the bottom before its heading can
        // reach the top. Follow the actual viewport, including zoom and errors.
        let extra = self.sync_error_height(cx);
        if let Some(bottom) = cx.window_layout_with("settings-scroll", |[_, y, _, h]| y + h)
            && cx.window_layout_with(Section::ServerSync.anchor(), move |[_, y, _, h]| {
                y + h <= bottom + extra + 1.
            }) == Some(true)
        {
            // In tall windows Playback and Server & sync can share the
            // same final position. Honor the clicked link if both fit.
            active = if cx.window_layout_with(section.anchor(), move |r| r[1] >= top - 1.)
                == Some(true)
            {
                section
            } else {
                Section::ServerSync
            };
        }
        active
    }

    fn settings_frame(&self, cx: &Cx<Self>, section: Section, width: f32, height: f32) -> El {
        let active = self.active_setting(cx, section);
        let diagnostics = section == Section::Diagnostics;
        let nav_width = (width * 0.21).clamp(172., 222.);
        let available = width - nav_width;
        let inset = ((available - 820.) / 2.).max((available * 0.055).clamp(14., 48.));
        let compact = available - 2. * inset < 584.;
        let padding = if compact { 12. } else { 16. };
        let gap = if compact { 12. } else { 15. };
        let mut nav = col()
            .key("settings-nav")
            .w(nav_width)
            .px(9.)
            .py(9.)
            .gap(3.)
            .fill(rgb(SIDE));
        let mut content = col().gap(2.);
        let mut current = "";
        for (page, key, title, icon) in SECTIONS {
            let on = page == active;
            if on {
                current = title;
            }
            let color = if on { INK } else { NAV_INK };
            let mut glyph = self.icon_at(icon, color, 17.);
            if page == Section::ServerSync && self.m.sync.active() {
                glyph = motion::spin(glyph);
            }
            if on {
                glyph = glyph.key("current-section");
            }
            let mut item = click(key, A::Settings(page))
                .label(title)
                .h(35.)
                .radius(7.)
                .px(10.)
                .gap(9.)
                .a11y_selected(on)
                .child(glyph)
                .child(weight(title, 14., color, if on { 570. } else { 440. }));
            if on {
                item = item.fill(rgb(SELECT)).hover_fill(rgb(SELECT));
            }
            if (page == Section::ServerSync && self.pending_badge.visible())
                || (page == Section::General && self.updates.ready())
            {
                item = item
                    .child(el().grow(1.))
                    .child(el().size(6., 6.).radius(3.).fill(rgb(INK)));
            }
            nav = nav.child(item);
            if (page == Section::Diagnostics) != diagnostics {
                continue;
            }
            // Include the top inset in the scroll target for each sidebar link.
            let mut group = col().key(page.anchor()).pt(24.).gap(12.);
            if matches!(page, Section::Playback | Section::ServerSync) {
                group = group.child(weight(title, 17., INK, 600.).pl(padding));
            }
            let block = col()
                .gap(gap)
                .padding(padding)
                .radius(11.)
                .fill(rgb(theme::SURFACE))
                .border(1., rgb(BORDER));
            let fields = match page {
                Section::General => self.general(block, compact),
                Section::Playback => self.playback_settings(block),
                Section::ServerSync => self.server_settings(block, compact, gap),
                Section::Diagnostics => self.diagnostic_settings(block),
                Section::Logout => unreachable!(),
            };
            content = content.child(group.child(fields));
        }
        let scroll = col()
            .key(if diagnostics {
                "diagnostics-scroll"
            } else {
                "settings-scroll"
            })
            .grow(1.)
            .min_h(0.)
            .px(inset)
            .pb(24.)
            .scroll(ScrollSpec::default())
            .child(content)
            .scroll_bar_styled(bar_style());
        let mut main = col()
            .grow(1.)
            .min_w(0.)
            .child(self.settings_header(current, available))
            .child(divider())
            .child(scroll);
        if !self.m.error.is_empty() {
            main = main
                .child(divider())
                .child(prose(&self.m.error, 13., theme::DANGER).px(inset).py(12.));
        }
        surface(row())
            .key("settings")
            .role("dialog")
            .label("Settings")
            .size(width, height)
            .clip_rounded(13.)
            .fill(rgb(BG))
            .child(nav.instant_changes())
            .child(el().w(1.).fill(rgb(BORDER)))
            .child(main.instant_changes())
    }

    fn settings_header(&self, current: &str, width: f32) -> El {
        let mut reset = click("reset-settings", A::ResetSettings)
            .label("Reset to defaults")
            .help("Review settings before resetting to defaults")
            .h(32.)
            .px(8.)
            .gap(6.)
            .child(self.icon(ArrowCounterClockwise, NAV_INK));
        if width >= 480. {
            reset = reset.child(weight("Reset to defaults", 13., NAV_INK, 450.));
        }
        line()
            .key("settings-header")
            .h(52.)
            .pl(20.)
            .pr(10.)
            .gap(6.)
            .child(
                line()
                    .grow(1.)
                    .h_full()
                    .gap(10.)
                    .window_drag()
                    .child(weight("Settings", 14., DIM, 460.))
                    .child(label("/", 14., QUIET))
                    .child(weight(current, 14., INK, 550.)),
            )
            .child(reset)
            .child(
                click("close-settings", A::Cancel)
                    .label("Close settings")
                    .help("Close settings · Esc")
                    .size(32., 32.)
                    .center()
                    .child(self.icon(X, NAV_INK)),
            )
    }
}
