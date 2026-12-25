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
        col()
            .key("viewport")
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .scroll_margin(PLAYER)
            .on_scroll_offset({
                let offset = self.offset.clone();
                move |p| offset.set(p)
            })
            .px(inset)
            .child(el().h(TOP))
    }

    fn library_content(&self, l: Layout, height: f32, use_shader: bool) -> El {
        let m = &self.m;
        match m.view {
            View::Home => return self.home(l, height),
            View::Discography { .. } => return self.discography(l, use_shader),
            View::Artist { .. } => return self.artist_page(l),
            _ => (),
        }
        let mut page = self.viewport(l.gutter - 8.);
        if !m.view.tile_grid() && !matches!(m.view, View::Artists { .. }) {
            page = page.child(self.heading(l));
        }
        if m.total == 0 {
            page = page.child(self.empty_library());
        } else {
            let list = col().key("items").w_full().growth(GrowthSpec::default());
            let body = if m.view.tile_grid() {
                list.virtual_grid(
                    m.total,
                    (l.tile, l.tile + TILE_CAPTION),
                    |_: &Self, i| format!("tile-{i}").into(),
                    move |s, i| s.tile(i, l.tile),
                )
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
        theme::update(self.m.prefs.theme, cx.system_dark());
        let (width, h) = cx.window_size();
        let m = &self.m;
        let zoom = (1. + m.prefs.zoom_steps as f32 * 0.1)
            .min(width / (NAV + 356. + if m.prefs.queue_open { QUEUE } else { 0. }))
            .min(h / 540.);
        self.zoom.set(zoom);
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
        if let Some(section) = m.settings {
            self.set_meter(false);
            return scaled(self.settings(cx, section, width, h));
        }
        let l = m.layout(width);
        self.layout.set(l);
        let mut library = col().key("library").w(l.main).scroll_bar_hover("viewport");
        let use_shader = m.now.is_some() && cx.is_shader_ready(&playing::SHADER);
        let running =
            use_shader && !cx.is_reduced_motion() && (m.playing || !self.indicator.paused());

        self.update_meter(cx, h, running);
        let version = (
            use_shader,
            running,
            self.revision,
            m.generation,
            l.main.to_bits(),
            h.to_bits(),
            theme::color(INK),
        );

        let content = rune::memo("library-content", version, || {
            self.library_content(l, h, use_shader)
        });
        let fade = el()
            .key("player-fade")
            .absolute(0., h - PLAYER - 44.)
            .size(l.main, PLAYER + 44.)
            .linear_gradient(
                std::f32::consts::PI,
                [
                    (0., rgb(BG).alpha(0.)),
                    (0.25, rgb(BG).alpha(0.50)),
                    (0.41, rgb(BG)),
                    (1., rgb(BG)),
                ],
            );
        library = library
            .child(content)
            .child(self.top(l, cx.is_reduced_motion()))
            .child(fade)
            .child(self.player(l, h, cx.is_reduced_motion()));
        if m.search.visible() {
            library = library.child(self.results(l))
        }
        let has_content =
            m.total > 0 || (m.view == View::Home && m.home.iter().any(|a| !a.is_empty()));
        if !m.error.is_empty() && has_content {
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
                .on_press(|s: &mut Self| s.m.error.clear());
            library = library.child(
                surface(line())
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
                    .child(close),
            )
        }
        let app = row()
            .key("root")
            .fill(rgb(BG))
            .child(self.sidebar())
            .child(library);
        let app = if m.prefs.queue_open {
            app.child(self.queue(cx.is_reduced_motion()))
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
        let app = if let Some((title, [x, y])) = &self.dragging {
            let y = y / zoom;
            app.child(
                label(title, 14., INK)
                    .key("drag-preview")
                    .absolute(
                        (x / zoom + 12.).min(width - 254.),
                        if y + 52. > h { y - 48. } else { y + 12. },
                    )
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
        scaled(if let Some(dialog) = m.dialog {
            app.child(self.panel(dialog, width, h))
        } else {
            app
        })
    }
}
