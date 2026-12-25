use super::*;

mod detail;
mod shelves;

// Match the animated spinner while the shader warms up or if it is unavailable.
fn still_dots(mut slot: El) -> El {
    for i in 0..12 {
        let angle = std::f32::consts::TAU * i as f32 / 12.;
        let size = 2. + i as f32 / 8.;
        let center = 16. - size * 0.5;
        slot = slot.child(
            el().absolute(center + 8. * angle.cos(), center + 8. * angle.sin())
                .size(size, size)
                .radius(size * 0.5)
                .fill(rgb(INK).alpha(0.3 + i as f32 * 0.06)),
        );
    }
    slot
}

// Isolate only the decoration. Text, covers and pointer targets stay in the normal row.
impl Music {
    fn playing_layer(&self, i: usize, use_shader: bool) -> El {
        let layer = el().absolute(0., 0.).w_full().h_full().radius(8.);
        if !use_shader {
            // Keep a neutral highlight while the shader warms up or if unavailable.
            return layer
                .key(format!("static-highlight-{i}"))
                .fill(rgb(INK).alpha(if self.m.playing { 0.1 } else { 0.055 }));
        }
        let shader = self
            .indicator
            .shader(self.playing_palette(), self.m.playing);
        layer
            .key(format!("playing-wave-{i}"))
            .on_visible(move |s: &mut Music, on, tx| {
                s.visible = tx.window_visible();
                if on {
                    s.playing_rows.get_mut().insert(i, false);
                } else {
                    s.playing_rows.get_mut().remove(&i);
                }
            })
            .fill(rgb(INK).alpha(0.1))
            .shader(shader)
    }

    pub(super) fn shuffle_button(&self, compact: bool) -> El {
        let button = secondary(click("shuffle", A::ShuffleSource))
            .h(34.)
            .radius(7.)
            .center()
            .gap(7.)
            .disabled(self.m.total == 0)
            .opacity(if self.m.total == 0 { 0.5 } else { 1. })
            .child(self.icon(Shuffle, INK));
        if compact {
            button.w(36.)
        } else {
            button.px(13.).child(weight("Shuffle", 14., INK, 520.))
        }
    }

    pub(super) fn empty_library(&self) -> El {
        let m = &self.m;
        if m.loading || !m.error.is_empty() || !m.progress.is_empty() || !m.online {
            let (icon, color) = if m.error.is_empty() {
                (ArrowsClockwise, DIM)
            } else {
                (WarningCircle, theme::DANGER)
            };
            return col().grow(1.).center().pb(24.).child(
                line()
                    .gap(10.)
                    .padding(14.)
                    .max_w(480.)
                    .child(self.icon_at(icon, color, 19.))
                    .child(panel::prose(m.status(), 14., color).key("status").shrink()),
            );
        }
        let favorites = |title| (Heart, title, "Use the heart to save your favorites here.");
        let (icon, title, caption) = match m.view {
            View::Songs {
                favorites: true, ..
            } => favorites("No favorite songs yet"),
            View::Albums { favorites: true } => favorites("No favorite albums yet"),
            View::Artists { favorites: true } => favorites("No favorite artists yet"),
            View::Playlist { .. } => (
                Playlist,
                "This playlist is empty",
                if m.current_playlist().is_some_and(|p| p.readonly) {
                    "Songs added by the owner will appear here."
                } else {
                    "Drag songs onto the playlist in the sidebar."
                },
            ),
            View::Home => (
                VinylRecord,
                "No listening history",
                "Albums you play will appear here.",
            ),
            View::Albums { .. } | View::Songs { .. } | View::Artists { .. } => (
                MusicNotes,
                "Your library is empty",
                "Sync your server to check for new music.",
            ),
            _ => (
                MusicNotes,
                "No songs found",
                "Check your library for available tracks.",
            ),
        };
        let mut state = col()
            .key("status")
            .grow(1.)
            .center()
            .pt(20.)
            .pb(44.)
            .gap(8.)
            .child(
                line()
                    .size(56., 56.)
                    .radius(28.)
                    .center()
                    .fill(rgb(SELECT))
                    .child(self.icon_at(icon, INK, 26.)),
            )
            .child(weight(title, 19., INK, 600.).pt(6.))
            .child(label(caption, 14., DIM));
        if !m.view.favorites()
            && matches!(
                m.view,
                View::Songs { .. } | View::Albums { .. } | View::Artists { .. }
            )
        {
            state = state
                .child(panel::button("sync-empty", "Sync library", A::SyncLibrary, false).mt(10.));
        }
        state
    }

    pub(super) fn heading(&self, l: Layout) -> El {
        let m = &self.m;
        let mut bar = col().w_full().key(if m.detail.is_some() {
            "hero"
        } else {
            "table-head"
        });
        if let Some(it) = &m.detail {
            bar = bar.child(self.hero(it, l));
        }
        if m.total == 0 && !matches!(m.view, View::Playlist { .. }) {
            return bar;
        }
        let sort = |field: SongField| {
            let (key, name) = match field {
                SongField::Title => ("title", "Title"),
                SongField::Artist => ("artist", "Artist"),
                SongField::Album => ("album", "Album"),
            };
            if !matches!(m.view, View::Songs { .. }) {
                return weight(name, 12., DIM, 520.);
            }
            let arrow = m.sort_icon(field);
            let mut cell = click(key, A::Sort(field)).h(28.).gap(3.).child(weight(
                name,
                12.,
                if arrow.is_some() { INK } else { DIM },
                540.,
            ));
            if let Some(i) = arrow {
                cell = cell.child(self.icon_at(i, INK, 13.));
            }
            cell
        };
        let mut headers = line()
            .gap(12.)
            .px(8.)
            .h(COLUMNS - 6.)
            .child(line().w(32.).center().child(figure("#", DIM)));
        let detail = matches!(m.view, View::Album { .. });
        if detail {
            headers = headers.child(weight("Title", 12., DIM, 520.).w(l.title));
            if l.album > 0. {
                headers = headers.child(
                    weight("Artist", 12., DIM, 520.)
                        .key("artist-column")
                        .w(l.album),
                );
            }
        } else {
            let mut title = line().w(l.title).gap(6.).child(sort(SongField::Title));
            if matches!(m.view, View::Songs { .. }) {
                title = title
                    .child(label("/", 12., QUIET))
                    .child(sort(SongField::Artist));
                if l.album == 0. {
                    title = title
                        .child(label("/", 12., QUIET))
                        .child(sort(SongField::Album))
                }
            }
            headers = headers.child(el().w(40.)).child(title);
            if l.album > 0. {
                headers = headers.child(line().w(l.album).child(sort(SongField::Album)));
            }
        }
        headers = headers
            .child(el().w(28.))
            .child(right("Time", 48.).key("time-column"));
        if l.show_plays() {
            headers = headers.child(right("Plays", 44.).key("plays-column"));
        }
        bar.child(headers.key(if detail {
            "album-columns"
        } else {
            "song-columns"
        }))
        .child(popovers::divider())
        .pb(5.)
    }
    pub(super) fn track(&self, i: usize, l: Layout, use_shader: bool) -> El {
        let outer = col().key(format!("row-{i}")).w_full().h(ROW).padding(2.);
        let Some(it) = self.m.item(i) else {
            return outer;
        };
        let selected = self.m.selected.rows.contains(&i);
        let playing = self.m.now.as_ref().is_some_and(|n| n.id == it.id);

        let detail = matches!(self.m.view, View::Album { .. } | View::Discography { .. });
        let number = if detail {
            it.track.unwrap_or(i + 1)
        } else {
            i + 1
        };
        let mut song = line()
            .hover_group()
            .w_full()
            .h(ROW - 4.)
            .px(6.)
            .gap(12.)
            .radius(8.);
        if !selected && self.m.selected.cursor == Some(i) {
            song = song.border(1., rgb(QUIET));
        }
        if playing {
            song = song.child(self.playing_layer(i, use_shader));
        }
        song = song.child(if playing {
            let status = if !self.m.playing {
                "Paused"
            } else if self.m.recovering || self.m.buffering {
                "Buffering"
            } else {
                "Playing"
            };
            let slot = line()
                .size(32., 32.)
                .center()
                .key(format!("play-status-{i}"))
                .label(status);
            if use_shader {
                slot
            } else if self.m.playing {
                still_dots(slot)
            } else {
                slot.child(self.icon(PauseFill, INK))
            }
        } else if it.unavailable || self.m.unplayable.contains(&it.id) {
            line()
                .key(format!("row-number-{i}"))
                .w(32.)
                .center()
                .child(self.icon(WarningCircle, theme::DANGER))
        } else {
            line()
                .key(format!("row-number-{i}"))
                .w(32.)
                .h(32.)
                .center()
                .child(
                    figure(number.to_string(), if selected { INK } else { QUIET })
                        .group_opacity(1., 0.),
                )
                .child(
                    click(format!("play-row-{i}"), A::Activate(i))
                        .label(format!("Play {}", it.title))
                        .absolute(0., 0.)
                        .size(32., 32.)
                        .center()
                        .group_opacity(0., 1.)
                        .child(self.icon(PlayFill, INK)),
                )
        });
        if detail {
            let title = if self.m.show_credits && l.album == 0. && !it.hide_credit {
                track_info(it, playing)
            } else {
                row_title(&it.title, playing)
            };
            song = song.child(title.key("track-title").w(l.title));
            if l.album > 0. {
                let credits = if it.hide_credit {
                    el().key("empty-credits")
                } else {
                    row_credits(it, 14., row_metadata(playing)).key("track-credits")
                };
                song = song.child(credits.w(l.album));
            }
        } else {
            song = song
                .child(self.art(it, 40.).key("track-art"))
                .child(track_info(it, playing).key("track-info").w(l.title));
            if l.album > 0. {
                let album = link(&it.album, &it.album_id, false, 14., row_metadata(playing));
                song = song.child(line().key("track-album").w(l.album).child(album));
            }
        }
        song = song
            .child(if it.unavailable {
                el().w(28.)
            } else {
                self.heart(format!("track-star-{i}"), Media::Song, it)
            })
            .child(row_time(&it.time, playing).key("track-time"));
        if l.show_plays() {
            song = song.child(
                right(
                    self.m
                        .plays(Media::Song, &it.id)
                        .map_or_else(|| "–".into(), |n| n.to_string()),
                    44.,
                )
                .key("play-count"),
            );
        }
        let outer = outer
            .label(format!("{} by {}", it.title, it.artist))
            .role("option")
            .a11y_selected(selected)
            .data(DropTarget::Row(i))
            .child(if selected {
                song.fill(rgb(SELECT)).child(
                    el().absolute(0., 12.)
                        .size(3., ROW - 28.)
                        .radius(1.5)
                        .fill(rgb(INK)),
                )
            } else {
                song.hover_fill(rgb(HOVER))
            });
        self.draggable(outer, Source::Rows(i))
    }
}

fn play_label(n: i64) -> String {
    format!("{n} {}", if n == 1 { "play" } else { "plays" })
}
impl Music {
    pub(super) fn heart(&self, key: impl Into<String>, kind: Media, it: &Item) -> El {
        let on = self.m.starred(kind, &it.id);
        let hint = if on {
            format!("Remove {} from favorites", it.title)
        } else {
            format!("Add {} to favorites", it.title)
        };
        click(key, A::SetStar(kind, it.id.clone(), !on))
            .size(28., 28.)
            .center()
            .label(&hint)
            .help(&hint)
            .disabled(it.id.is_empty())
            .child(self.icon(
                if on { HeartFill } else { Heart },
                if on { INK } else { QUIET },
            ))
    }
}
