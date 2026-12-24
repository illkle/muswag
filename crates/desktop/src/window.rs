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

    fn library_content(&self, l: Layout, show_glow: bool) -> El {
        let m = &self.m;
        let albums = matches!(m.view, View::Albums | View::Favorites(Media::Album));
        if m.view == View::Home {
            self.home(l)
        } else if matches!(m.view, View::Discography { .. }) {
            self.discography(l, show_glow)
        } else if matches!(m.view, View::Artist { .. }) {
            self.artist_page(l)
        } else {
            let mut content = col().grow(1.).min_h(0.);
            let heading = if let View::Favorites(kind) = m.view {
                let tabs = self.favorite_tabs(kind);
                if kind == Media::Song {
                    tabs.child(self.heading(l))
                } else {
                    tabs
                }
            } else if albums || m.view == View::Artists {
                el().h(0.)
            } else {
                self.heading(l)
            };

            if m.total > 0 {
                let list = col().key("items").w_full().growth(GrowthSpec::default());
                let body = if albums {
                    list.virtual_grid(
                        m.total + l.cols,
                        (l.tile, l.tile + 44.),
                        |_: &Self, i| format!("tile-{i}").into(),
                        move |s, i| s.tile(i, l.tile),
                    )
                } else {
                    list.virtual_rows(
                        m.total + 2,
                        ROW,
                        |_: &Self, i| format!("row-{i}").into(),
                        move |s, i| s.track(i, l, show_glow),
                    )
                }
                .virtual_rows_version(m.generation);
                content = content.child(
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
                        .pl(8.)
                        .pr(if albums { 24. } else { 18. })
                        .child(el().h(TOP))
                        .child(heading)
                        .child(body)
                        .scroll_bar_styled(library_bar()),
                )
            } else {
                content = content
                    .pt(TOP)
                    .pl(8.)
                    .pr(18.)
                    .child(heading)
                    .child(label(m.status(), 14., DIM).key("status").padding(8.))
            }
            content
        }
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
        if let Some(section) = m.settings {
            cx.focus_ring(1.5, 2., rgb(NAV_INK));
            self.set_meter(false);
            return self
                .settings(cx, section, width, h)
                .origin(0., 0.)
                .scale(zoom);
        }
        let l = m.layout(width);
        self.grid.set((l.cols, l.tile + 44.));
        self.queue_left.set(NAV + l.main);
        let mut library = col().key("library").w(l.main).scroll_bar_hover("viewport");
        let show_glow = m.now.is_some() && cx.is_shader_ready(&playing::SHADER);
        let running =
            show_glow && !cx.is_reduced_motion() && (m.playing || !self.indicator.paused());

        self.update_meter(cx, h, running);
        let version = (
            show_glow,
            running,
            self.revision,
            m.generation,
            l.main.to_bits(),
            h.to_bits(),
            theme::color(INK),
        );

        let content = rune::memo("library-content", version, || {
            self.library_content(l, show_glow)
        });
        library = library.child(content).child(self.top(l)).child(self.player(
            l,
            h,
            cx.is_reduced_motion(),
        ));
        if m.search.visible() {
            library = library.child(self.results(l))
        }
        if !m.error.is_empty() && m.total > 0 {
            library = library.child(
                label(&m.error, 14., INK)
                    .absolute(16., h - 128.)
                    .padding(8.)
                    .fill(rgb(SELECT))
                    .radius(6.),
            )
        }
        let app = row()
            .key("root")
            .size(width, h)
            .origin(0., 0.)
            .scale(zoom)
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
                    .fill(rgb(ACCENT)),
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
        if let Some(dialog) = m.dialog {
            app.child(self.panel(dialog, width, h))
        } else {
            app
        }
    }
}
