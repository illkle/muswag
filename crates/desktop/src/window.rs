use super::*;

impl Music {
    fn set_meter(&self, enabled: bool) {
        if self.meter.replace(enabled) != enabled {
            self.m.set_meter_visible(enabled);
            if !enabled {
                self.indicator.sample.set(None);
            }
        }
    }

    pub(super) fn visibility(&mut self, visible: bool, tx: &mut Tx) {
        self.visible = visible;
        // A hidden window might never get another frame.
        if !visible {
            self.indicator.suspend(self.m.playing);
            self.set_meter(false);
        } else {
            self.seek_bar.update(&self.m, true, tx);
            self.update_pending_badge(tx);
        }
    }

    fn update_meter(&self, cx: &mut Cx<Self>, h: f32, running: bool) {
        let m = &self.m;
        self.indicator.running.set(running);
        // Virtual rows can unmount without a final on_visible(false). Watch
        // their keys too, including duplicate occurrences in playlists.
        let mut showing = false;
        self.playing_rows.borrow_mut().retain(|i, laid_out| {
            let present = cx
                .window_layout_with(&format!("playing-wave-{i}"), move |[_, y, _, height]| {
                    (TOP..h - PLAYER).contains(&(y + height / 2.))
                });
            // The first layout read can resolve one commit after on_visible.
            if let Some(visible) = present {
                *laid_out = true;
                showing |= visible;
                true
            } else {
                !*laid_out
            }
        });
        // Rune suspends drawing covered windows. Keep the shader mounted and
        // use window visibility only to suspend the separate mpv filter.
        self.set_meter(
            self.visible
                && running
                && showing
                && m.meter_available
                && m.playing
                && !m.buffering
                && !m.recovering,
        );
    }

    pub(super) fn viewport(&self, inset: f32) -> El {
        self.scrollable(inset).child(el().h(TOP))
    }

    pub(super) fn scrollable(&self, inset: f32) -> El {
        col()
            .key("viewport")
            .on_focus_within_change(|s: &mut Self, within, _| {
                if within {
                    s.queue_selection.clear();
                }
            })
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .scroll_margin(PLAYER)
            .on_scroll_offset({
                let offset = self.offset.clone();
                move |p| offset.set(p)
            })
            .px(inset)
    }

    fn library_content(&self, l: Layout, height: f32, use_shader: bool) -> El {
        let m = &self.m;
        match m.view {
            View::Search { ref query, kind } => return self.search_page(l, query, kind),
            View::Home => return self.home(l, height),
            View::Discography { .. } => return self.discography(l, use_shader),
            View::Artist { .. } => return self.artist_page(l, height),
            _ => (),
        }
        let mut page = self.viewport(l.gutter - CONTENT_INSET);
        if !m.view.tile_grid() && !matches!(m.view, View::Artists { .. }) {
            page = page.child(self.heading(l));
        }
        if m.total == 0 {
            page = page.child(self.empty_library());
        } else {
            let list = col().key("items").w_full().growth(GrowthSpec::default());
            let body = if m.view.tile_grid() {
                let grid = list.virtual_grid(
                    m.total,
                    (l.tile, l.tile + TILE_CAPTION),
                    |_: &Self, i| format!("tile-{i}").into(),
                    move |s, i| s.tile(i, l.tile),
                );
                Self::album_grid(grid, l, height)
            } else {
                list.virtual_rows(
                    m.total,
                    ROW,
                    |_: &Self, i| format!("row-{i}").into(),
                    move |s, i| s.track(i, l, use_shader),
                )
            };
            page = page.child(body.virtual_rows_version(m.generation));
        }
        col()
            .grow(1.)
            .min_h(0.)
            .child(page.pb(PLAYER + 8.).scroll_bar_styled(library_bar()))
    }

    pub(super) fn view(&self, cx: &mut Cx<Self>) -> El {
        self.library_dirty.set(false);
        theme::update(self.m.prefs.theme, cx.system_dark());
        let (width, h) = cx.window_size();
        let m = &self.m;
        let zoom = (1. + m.prefs.zoom_steps as f32 * 0.1)
            .min(width / (NAV + MAIN_MIN + if m.prefs.queue_open { QUEUE } else { 0. }))
            .min(h / 540.);
        self.zoom.set(zoom);
        // Rune draws the caption outside our scaled content. Its button
        // widths stay fixed in window points even as the header zooms.
        let caption = if cfg!(windows) {
            cx.caption_color(rgb(INK));
            cx.titlebar_height(TOP * zoom);
            cx.chrome_insets().trailing / zoom
        } else {
            0.
        };
        let (width, h) = (width / zoom, h / zoom);
        cx.focus_ring(1.5, 2., rgb(NAV_INK));
        // Rune sizes the root to the physical viewport. Scale a logical child
        // so the bottom edge and the queue stay in view at every zoom level.
        let scaled = |content: El| {
            el().child(
                content
                    .absolute(0., 0.)
                    .size(width, h)
                    .origin(0., 0.)
                    .scale(zoom),
            )
        };
        let l = m.layout_with_caption(width, caption);
        let pixel_scale = cx.env().scale * zoom;
        m.art.set_layout(pixel_scale, l.tile);
        let resized = self.layout.replace(l).main != l.main;
        let mut library = col()
            .key("library")
            // Isolate Rune's cached paint spans when the sidebar and
            // the library virtualize rows in separate scroll viewports.
            .cache()
            .w(l.main)
            .scroll_bar_hover("viewport");
        if resized || m.view.tile_grid() {
            library = library.instant_changes();
        }
        if matches!(
            m.dialog,
            None | Some(
                Dialog::TrackMenu(..)
                    | Dialog::SidebarMenu(..)
                    | Dialog::AlbumMenu
                    | Dialog::VolumeMenu
            )
        ) {
            cx.press_on_return();
            cx.tab_into_view();
        }
        let use_shader =
            m.settings.is_none() && m.now.is_some() && cx.is_shader_ready(&playing::SHADER);
        let running =
            use_shader && !cx.is_reduced_motion() && (m.playing || !self.indicator.paused());

        self.update_meter(cx, h, running);
        let version = (
            use_shader,
            running,
            self.revision,
            m.generation,
            l.main.to_bits(),
            pixel_scale.to_bits(),
            h.to_bits(),
            theme::color(INK),
        );

        let content = rune::memo("library-content", version, || {
            self.library_content(l, h, use_shader)
        });
        library = library
            .child(content)
            .child(self.top(l, cx.is_reduced_motion()))
            .child(self.player(l, h, cx.is_reduced_motion()));
        if m.search.visible() {
            library = library.child(self.results(l))
        }
        if self.showing_message() {
            let close = line()
                .key("dismiss-error")
                .role("button")
                .focusable(true)
                .label("Dismiss message")
                .size(28., 28.)
                .center()
                .radius(7.)
                .cursor(Cursor::Pointer)
                .hover_fill(rgb(SELECT))
                .child(self.icon(X, DIM))
                .on_press(|s: &mut Self, tx: &mut Tx| {
                    motion::pointer(tx);
                    s.m.error.clear();
                });
            let message = surface(line())
                .animated_changes()
                .key("error-message")
                .pin(Some(l.gutter), None, None, Some(PLAYER + 8.))
                .max_w((l.main - 2. * l.gutter).min(580.))
                .pl(12.)
                .pr(6.)
                .py(6.)
                .gap(10.)
                .on_press(|_: &mut Self| {})
                .child(self.icon_at(WarningCircle, theme::DANGER, 18.))
                .child(
                    label(&m.error, 14., INK)
                        .max_lines(3)
                        .help(&m.error)
                        .shrink(),
                )
                .child(close);
            library =
                library.child(motion::Surface::Message.apply(message, cx.is_reduced_motion()));
        } else if let Some((text, undo, _)) = &self.removal_feedback {
            let mut message = surface(line())
                .key("removal-message")
                .pin(Some(l.gutter), None, None, Some(PLAYER + 8.))
                .max_w(l.main - 2. * l.gutter)
                .px(12.)
                .py(7.)
                .gap(12.)
                .on_press(|_: &mut Self| {})
                .child(label(text, 14., INK).shrink().help_when_truncated(text));
            if *undo {
                message = message
                    .child(panel::button("undo-removal", "Undo", A::UndoRemoval, false).h(30.));
            }
            library =
                library.child(motion::Surface::Message.apply(message, cx.is_reduced_motion()));
        }
        let app = row()
            .key("root")
            .on_button(Self::history_button)
            .fill(rgb(BG))
            .child(self.sidebar(l.nav, cx.is_reduced_motion()))
            .child(library);
        let app = if m.prefs.queue_open {
            app.child(motion::Surface::Queue.apply(
                self.queue(l, cx.is_reduced_motion()),
                cx.is_reduced_motion(),
            ))
        } else {
            app
        };
        let app = if let Some([x, y, w]) = self.marker {
            app.child(
                el().absolute(x / zoom, y / zoom - 1.)
                    .size(w / zoom, 2.)
                    .fill(rgb(INK)),
            )
        } else {
            app
        };
        let app = if let Some(drag) = &self.dragging {
            let [x, y] = drag.point;
            let x = if drag.playlist.is_some() {
                l.nav + 10.
            } else {
                (x / zoom + 12.).min(width - 254.)
            };
            let y = y / zoom;
            app.child(
                label(&drag.title, 14., INK)
                    .key("drag-preview")
                    .absolute(x, if y + 52. > h { y - 48. } else { y + 12. })
                    .max_w(248.)
                    .px(12.)
                    .py(8.)
                    .radius(6.)
                    .fill(rgb(SELECT))
                    .border(1., rgb(TRACK)),
            )
        } else {
            app
        };
        scaled(if let Some(section) = m.settings {
            self.settings(cx, app, section, width, h, l.caption_height)
        } else if let Some(dialog) = m.dialog {
            self.with_panel(app, dialog, width, h, cx.is_reduced_motion())
        } else if let Some(source) = self.credit_menu
            && let Some(menu) = source.menu(self)
        {
            app.child(menu)
        } else {
            app
        })
    }
}
