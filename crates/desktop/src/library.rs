use super::*;

mod detail;
mod shelves;

pub(super) const HEART_SIZE: f32 = 28.;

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

    fn shuffle_icons(&self) -> El {
        line()
            .gap(3.)
            .a11y_hidden()
            .child(self.icon_at(PlayFill, INK, 13.).key("shuffle-play-icon"))
            .child(self.icon_at(Shuffle, INK, 17.).key("shuffle-order-icon"))
    }

    pub(super) fn shuffle_button(&self, compact: bool) -> El {
        let button = secondary(click("shuffle", A::ShuffleSource))
            .h(34.)
            .radius(7.)
            .center()
            .gap(7.)
            .disabled(self.m.total == 0)
            .opacity(if self.m.total == 0 { 0.5 } else { 1. })
            .child(self.shuffle_icons());
        if compact {
            button.w(SHUFFLE_PLAY_WIDTH)
        } else {
            button.px(13.).child(weight("Shuffle", 14., INK, 520.))
        }
    }

    pub(super) fn empty_library(&self) -> El {
        let m = &self.m;
        if !m.error.is_empty() && self.shows_form_feedback() {
            return el().grow(1.);
        }
        if m.loading
            || !m.error.is_empty()
            || !m.progress.is_empty()
            || !m.online
            || m.can_retry_library()
        {
            let (icon, color) = if m.error.is_empty() && !m.can_retry_library() {
                (ArrowsClockwise, DIM)
            } else {
                (WarningCircle, theme::DANGER)
            };
            let status = col().grow(1.).center().pb(24.).child(
                line()
                    .gap(10.)
                    .padding(14.)
                    .max_w(480.)
                    .child(self.icon_at(icon, color, 19.))
                    .child(panel::prose(m.status(), 14., color).key("status").shrink()),
            );
            return if m.can_retry_library() {
                status.child(panel::button(
                    "retry-library",
                    "Try again",
                    A::RetryLibrary,
                    false,
                ))
            } else {
                status
            };
        }
        let favorites = |title| (Heart, title, "Use the heart to save your favorites here.");
        let (icon, title, caption) = match m.view {
            View::Songs(list) if list.favorites() => favorites("No favorite songs yet"),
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
            View::Albums { .. } | View::Songs(_) | View::Artists { .. } => (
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
                View::Songs(_) | View::Albums { .. } | View::Artists { .. }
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
        let sortable = |key: &'static str, name: &'static str, action: A, arrow: Option<Icon>| {
            let mut cell = click(key, action).label(name).h(28.).gap(3.).child(weight(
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
        let sort = |field: SongField| {
            let (key, name) = match field {
                SongField::Title => ("title", "Title"),
                SongField::Artist => ("artist", "Artist"),
                SongField::Album => ("album", "Album"),
            };
            if !matches!(m.view, View::Songs(_)) {
                return weight(name, 12., DIM, 520.);
            }
            sortable(key, name, A::Sort(field), m.sort_icon(field))
        };
        let date = || {
            let arrow = match m.view {
                View::Songs(SongList::ByDateAdded { descending }) => {
                    Some(if descending { CaretDown } else { CaretUp })
                }
                _ => None,
            };
            sortable(
                "date-added",
                if l.album == 0. { "Added" } else { "Date added" },
                A::SortByDateAdded,
                arrow,
            )
            .label("Date added")
            .help(if arrow == Some(CaretDown) {
                "Sort by date added to Favorites · oldest first"
            } else {
                "Sort by date added to Favorites · newest first"
            })
        };
        let mut headers = line()
            .gap(l.row_gap)
            .pl(8.)
            .pr(8. + l.plays_inset())
            .h(COLUMNS - 6.);
        if !l.play_on_cover {
            headers = headers.child(
                line()
                    .key("number-column")
                    .w(32.)
                    .center()
                    .child(figure("#", DIM)),
            );
        }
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
            let title = if l.short_date() || l.play_on_cover {
                line().grow(1.)
            } else {
                headers = headers.child(el().key("cover-column").w(40.));
                line().w(l.title)
            };
            let mut title = title.gap(6.).child(sort(SongField::Title));
            if matches!(m.view, View::Songs(_)) {
                title = title
                    .child(label("/", 12., QUIET))
                    .child(sort(SongField::Artist));
                if l.album == 0. {
                    title = title
                        .child(label("/", 12., QUIET))
                        .child(sort(SongField::Album));
                }
                if m.view.favorites() && l.date_added == 0. {
                    // Sorting remains available even when dates are hidden.
                    title = title.child(label("/", 12., QUIET)).child(date());
                }
            }
            headers = headers.child(title.key("title-column"));
            if l.album > 0. {
                headers = headers.child(
                    line()
                        .key("album-column")
                        .w(l.album)
                        .child(sort(SongField::Album)),
                );
            }
            if l.date_added > 0. {
                headers = headers.child(line().key("date-column").w(l.date_added).child(date()));
            }
        }
        headers = headers
            .child(el().w(28.))
            .child(right("Time", l.time_width).key("time-column"));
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

    fn media_row(height: f32) -> El {
        line()
            .hover_group()
            .h(height)
            .px(6.)
            .gap(12.)
            .radius(8.)
            .hover_fill(rgb(HOVER))
    }

    fn media_info(
        &self,
        it: &Item,
        size: f32,
        playing: bool,
        source: Credits,
        control: Option<El>,
    ) -> El {
        let mut cover = self.art(it, size).key("track-art");
        if let Some(control) = control {
            let inset = (size - 32.) / 2.;
            cover = cover.child(control.absolute(inset, inset));
        }
        line().gap(12.).min_w(0.).child(cover).child(
            track_info(it, playing, source)
                .key("track-info")
                .grow(1.)
                .shrink(),
        )
    }

    pub(super) fn track(&self, i: usize, l: Layout, use_shader: bool) -> El {
        let outer = col().key(format!("row-{i}")).w_full().h(ROW).padding(2.);
        let Some(it) = self.m.item(i) else {
            return outer;
        };
        let selected = self.m.selected.rows.contains(&i);
        let playing = self.m.is_playing_row(i, it);

        let detail = matches!(self.m.view, View::Album { .. } | View::Discography { .. });
        let number = if detail {
            it.track.unwrap_or(i + 1)
        } else {
            i + 1
        };
        // Keep hover active beneath selection. Removing the hover fill while
        // Rune animates a keyboard selection starts the row again at BG.
        let mut song = Self::media_row(ROW - 4.)
            .w_full()
            .gap(l.row_gap)
            .pr(6. + l.plays_inset())
            .child(
                el().key("track-selection")
                    .absolute(0., 0.)
                    .w_full()
                    .h_full()
                    .radius(8.)
                    .fill(rgb(SELECT))
                    .opacity(if selected { 1. } else { 0. }),
            );
        if !selected && self.m.selected.cursor == Some(i) {
            song = song.border(1., rgb(QUIET));
        }
        if playing {
            song = song.child(self.playing_layer(i, use_shader));
        }
        let mut control = if playing {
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
            let slot = if use_shader {
                slot
            } else if self.m.playing {
                still_dots(slot)
            } else {
                slot.child(self.icon(PauseFill, INK))
            };
            let (icon, verb) = if self.m.playing {
                (PauseFill, "Pause")
            } else {
                (PlayFill, "Resume")
            };
            slot.child(
                click(format!("toggle-row-{i}"), A::Toggle)
                    .label(format!("{verb} {}", it.title))
                    .help(verb)
                    .absolute(0., 0.)
                    .size(32., 32.)
                    .center()
                    .fill(rgb(PANEL))
                    .group_opacity(0., 1.)
                    .child(self.icon(icon, INK)),
            )
        } else if it.unavailable || self.m.unplayable.contains(&it.id) {
            line()
                .key(format!("row-number-{i}"))
                .w(32.)
                .center()
                .child(self.icon(WarningCircle, theme::DANGER))
        } else {
            let mut slot = line().key(format!("row-number-{i}")).w(32.).h(32.).center();
            if !l.play_on_cover {
                slot = slot.child(
                    figure(number.to_string(), if selected { INK } else { QUIET })
                        .group_opacity(1., 0.),
                );
            }
            let mut play = click(format!("play-row-{i}"), A::Activate(i))
                .label(format!("Play {}", it.title))
                .help("Play · Enter")
                .absolute(0., 0.)
                .size(32., 32.)
                .center()
                .group_opacity(0., 1.)
                .child(self.icon(PlayFill, INK));
            if l.play_on_cover {
                play = play.fill(rgb(PANEL));
            }
            slot.child(play)
        };
        let overlay = if l.play_on_cover {
            if playing || it.unavailable || self.m.unplayable.contains(&it.id) {
                control = control.h(32.).radius(8.).fill(rgb(PANEL));
            }
            Some(control)
        } else {
            song = song.child(control);
            None
        };
        if detail {
            let title = if self.m.show_credits && l.album == 0. && !it.hide_credit {
                track_info(it, playing, Credits::Row(i))
            } else {
                row_title(&it.title, playing)
            };
            song = song.child(title.key("track-title").w(l.title));
            if l.album > 0. {
                let credits = if it.hide_credit {
                    el().key("empty-credits")
                } else {
                    row_credits(it, 14., row_metadata(playing), Credits::Row(i))
                        .key("track-credits")
                };
                song = song.child(credits.w(l.album));
            }
        } else {
            song = song.child(
                self.media_info(it, 40., playing, Credits::Row(i), overlay)
                    .w(40. + 12. + l.title),
            );
            if l.album > 0. {
                let album = link(&it.album, &it.album_id, false, 14., row_metadata(playing));
                song = song.child(line().key("track-album").w(l.album).child(album));
            }
            if l.date_added > 0. {
                let compact = l.short_date();
                song = song.child(
                    label(
                        it.favorite_date(compact),
                        if compact { 12. } else { 13. },
                        row_metadata(playing),
                    )
                    .key("favorite-date")
                    .w(l.date_added),
                );
            }
        }
        let actions = !it.unavailable || self.m.current_playlist().is_some_and(|p| !p.readonly);
        let mut time = line().size(l.time_width, 32.).justify_end();
        let duration = row_time(&it.time, playing, l.time_width).key("track-time");
        if actions {
            let mut more = self
                .more_button(format!("more-row-{i}"), Source::Rows(i))
                .pin(None, Some(0.), Some(0.), None);
            if it.time.len() > 5 && l.time_width < 56. {
                more = more.help(format!("{} · More actions · Shift+F10", it.time));
            }
            time = time.child(duration.group_opacity(1., 0.)).child(more);
        } else {
            time = time.child(duration);
        }
        song = song
            .child(if it.unavailable {
                el().w(28.)
            } else {
                self.heart(format!("track-star-{i}"), Media::Song, it)
            })
            .child(time);
        if l.show_plays() {
            song = song.child(
                match self.m.plays(Media::Song, &it.id) {
                    Some(n) => right(compact_plays(n), 44.).help(play_label(n)),
                    None => right("–", 44.),
                }
                .key("play-count"),
            );
        }
        if selected {
            song = song.child(
                el().absolute(0., 12.)
                    .size(3., ROW - 28.)
                    .radius(1.5)
                    .fill(rgb(INK)),
            );
        }
        let outer = outer
            .label(format!("{} by {}", it.title, it.artist))
            .role("option")
            .a11y_selected(selected)
            .data(DropTarget::Row(i))
            .child(song);
        self.draggable(outer, Source::Rows(i))
    }
}

// Keep counts through 9999 exact. Round down so a milestone is never shown early.
fn compact_plays(n: i64) -> String {
    if n < 10_000 {
        return n.to_string();
    }
    let group = n.ilog(1000);
    let unit = ["", "k", "m", "b", "t", "q", "qi"][group as usize];
    format!("{}{unit}", n / 1000_i64.pow(group))
}

fn play_label(n: i64) -> String {
    format!("{n} {}", if n == 1 { "play" } else { "plays" })
}

fn compact_play_label(n: i64) -> String {
    if n < 10_000 {
        play_label(n)
    } else {
        format!("{} plays", compact_plays(n))
    }
}

#[test]
fn play_counts_fit_the_column_without_rounding_up() {
    for (n, expected) in [
        (0, "0"),
        (9999, "9999"),
        (10_000, "10k"),
        (10_999, "10k"),
        (200_000, "200k"),
        (999_999, "999k"),
        (1_000_000, "1m"),
        (i64::MAX, "9qi"),
    ] {
        assert_eq!(compact_plays(n), expected);
    }
    assert_eq!(compact_play_label(1), "1 play");
    assert_eq!(compact_play_label(1_000_100), "1m plays");
    assert_eq!(play_label(1_000_100), "1000100 plays");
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
            .size(HEART_SIZE, HEART_SIZE)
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
