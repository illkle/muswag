use super::*;

pub(super) struct Drag {
    pub title: String,
    pub point: [f32; 2],
    pub playlist: Option<String>,
}

#[derive(Clone)]
pub(super) enum DropTarget {
    Queue(usize),
    Queued(u64),
    Row(usize),
    Playlist(String),
}

#[derive(Clone)]
pub(super) enum Source {
    Rows(usize),
    Album(String, Option<usize>),
    Track(String),
    Queued(u64),
    Playlist(String),
}

impl Music {
    pub(super) fn draggable(&self, node: El, source: Source) -> El {
        let generation = self.m.generation;
        let menu = source.clone();
        node.on_secondary_press(move |s: &mut Self, p, tx| s.open_menu(menu.clone(), p, tx))
            .on_drag(move |s: &mut Self, d, tx| {
                if d.cancelled() || generation != s.m.generation {
                    s.dragging = None;
                    s.marker = None;
                    tx.instant();
                    return;
                }
                match d.phase {
                    Phase::Down => {
                        match source {
                            Source::Queued(_) => s.focus_queue(),
                            Source::Rows(_) | Source::Album(..) => s.queue_selection.clear(),
                            _ => (),
                        }
                        s.dragging = None;
                        s.marker = None;
                    }
                    Phase::Move if s.dragging.is_none() && d.dx.hypot(d.dy) <= 5. => (),
                    Phase::Move | Phase::Up if s.dragging.is_some() || d.dx.hypot(d.dy) > 5. => {
                        let dropping = matches!(d.phase, Phase::Up);
                        s.marker = None;
                        let [x, y] = d.window_point();
                        if dropping {
                            s.dragging = None;
                        } else {
                            if let Some(drag) = &mut s.dragging {
                                drag.point = [x, y];
                                drag.playlist = None;
                            } else {
                                s.dragging = Some(Drag {
                                    title: s.drag_title(&source),
                                    point: [x, y],
                                    playlist: None,
                                });
                            }
                            s.scroll_drag(x, y, tx);
                        }
                        let source = source.clone();
                        tx.elements_at(x, y, move |s: &mut Self, hits, tx| {
                            if generation != s.m.generation {
                                return;
                            }
                            // Use the entire row's midpoint, even when the pointer is over a text child.
                            for hit in hits {
                                let Some(target) = hit.data::<DropTarget>() else {
                                    continue;
                                };
                                let [left, top, width, height] = hit.rect();
                                let after = usize::from(hit.local()[1] >= height / 2.);
                                match target {
                                    DropTarget::Queued(key)
                                        if hit.key().is_some_and(|k| {
                                            k.starts_with("q-") || k.starts_with("queue-row-")
                                        }) =>
                                    {
                                        if dropping {
                                            s.queue_drop(
                                                &source,
                                                if after == 0 {
                                                    QueueGap::Before(*key)
                                                } else {
                                                    QueueGap::After(*key)
                                                },
                                            )
                                        } else {
                                            s.marker =
                                                Some([left, top + after as f32 * height, width]);
                                        }
                                    }
                                    DropTarget::Row(i)
                                        if hit.key().is_some_and(|k| k.starts_with("row-"))
                                            && s.m
                                                .current_playlist()
                                                .is_some_and(|p| !p.readonly) =>
                                    {
                                        if dropping {
                                            s.insert(&source, i + after)
                                        } else if !matches!(source, Source::Album(..)) {
                                            s.marker =
                                                Some([left, top + after as f32 * height, width]);
                                        }
                                    }
                                    DropTarget::Queue(count) if hit.key() == Some("queue") => {
                                        // The blank area below a short list is its final gap.
                                        let zoom = s.zoom.get();
                                        let end = top
                                            + (s.layout.get().caption_height + *count as f32 * ROW)
                                                * zoom;
                                        if let Some(&key) =
                                            s.m.queue_keys.last().filter(|_| y >= end)
                                        {
                                            if dropping {
                                                s.queue_drop(&source, QueueGap::After(key));
                                            } else {
                                                s.marker = Some([
                                                    left + 13. * zoom,
                                                    end,
                                                    width - 25. * zoom,
                                                ]);
                                            }
                                        } else if dropping {
                                            s.queue_drop(&source, QueueGap::Enqueue)
                                        }
                                    }
                                    DropTarget::Playlist(id)
                                        if !matches!(source, Source::Playlist(_)) =>
                                    {
                                        if dropping {
                                            s.add_to(&source, Some(id.clone()))
                                        } else if let Some(drag) = &mut s.dragging {
                                            drag.playlist = Some(id.clone());
                                        }
                                    }
                                    _ => continue,
                                }
                                break;
                            }
                            tx.instant()
                        });
                    }
                    Phase::Move => (),
                    Phase::Up => {
                        let mods = d.press_mods();
                        match &source {
                            Source::Rows(i) => s.act(
                                if d.clicks == 2 {
                                    A::Activate(*i)
                                } else {
                                    A::Select(*i, mods.shift, mods.cmd || mods.ctrl)
                                },
                                tx,
                            ),
                            Source::Queued(k) if d.clicks == 2 => s.act(A::Queue(*k), tx),
                            Source::Queued(k) => s.select_queue(*k, mods),
                            Source::Playlist(id) => {
                                if let Some(p) = s.m.entries.iter().find(|p| &p.id == id) {
                                    s.act(
                                        A::Open(View::Playlist {
                                            id: id.clone(),
                                            name: p.name.clone(),
                                        }),
                                        tx,
                                    )
                                }
                            }
                            Source::Album(_, index) => {
                                if let Some(&i) = index.as_ref() {
                                    s.act(A::Select(i, mods.shift, mods.cmd || mods.ctrl), tx)
                                }
                            }
                            Source::Track(id) => {
                                if let Some(it) =
                                    s.m.now
                                        .as_ref()
                                        .filter(|it| &it.id == id && !it.album_id.is_empty())
                                {
                                    s.act(
                                        A::Open(View::Album {
                                            id: it.album_id.clone(),
                                            name: it.album.clone(),
                                        }),
                                        tx,
                                    )
                                }
                            }
                        }
                    }
                }
            })
    }
    fn drag_title(&self, source: &Source) -> String {
        let m = &self.m;
        let item = match source {
            Source::Rows(i) => {
                if m.selected.rows.contains(i) && m.selected.rows.len() > 1 {
                    return format!("{} songs", m.selected.rows.len());
                }
                m.item(*i)
            }
            Source::Queued(key) => {
                let n = self.queue_keys(*key).keys.len();
                if n > 1 {
                    return format!("{n} songs");
                }
                m.now.as_ref().filter(|it| it.key == *key).or_else(|| {
                    m.queue_keys
                        .iter()
                        .position(|k| k == key)
                        .and_then(|i| m.queue_item(i))
                })
            }
            Source::Track(_) => m.now.as_ref(),
            Source::Album(_, Some(i)) => {
                if let Some(n) = self.selected_albums(*i) {
                    return format!("{n} albums");
                }
                m.item(*i)
            }
            Source::Album(..) => return "Album".into(),
            Source::Playlist(id) => {
                return m
                    .entries
                    .iter()
                    .find(|p| &p.id == id)
                    .map_or_else(|| "Playlist".into(), |p| p.name.clone());
            }
        };
        item.map_or_else(|| "Song".into(), |it| it.title.clone())
    }

    // Keep scrolling while the pointer is stationary at a list edge. Rune
    // refreshes the hit list on each repeat, so the gap follows the rows.
    fn scroll_drag(&self, x: f32, y: f32, tx: &mut Tx) {
        let (x, y) = (x / self.zoom.get(), y / self.zoom.get());
        let layout = self.layout.get();
        let left = layout.nav + layout.main;
        let (key, pos, top, bottom) = if self.m.prefs.queue_open
            && (left..left + layout.queue).contains(&x)
            && (self.m.now.is_some() || !self.m.queue_keys.is_empty())
        {
            let pos = self.queue_offset.get();
            let top = layout.caption_height + ROW * self.pinned_queue_rows() as f32;
            ("queue-scroll", pos, top, top + pos.viewport[1])
        } else if (layout.nav..left).contains(&x)
            && self.m.current_playlist().is_some_and(|p| !p.readonly)
        {
            let pos = self.offset.get();
            ("viewport", pos, TOP, pos.viewport[1] - PLAYER)
        } else {
            return;
        };
        if !(top..bottom).contains(&y) {
            return;
        }
        let delta = ((y + ROW - bottom).max(0.) - (top + ROW - y).max(0.)) * 0.25;
        let next = (pos.offset[1] + delta).clamp(0., pos.max[1]);
        if next != pos.offset[1] {
            tx.scroll_to_instant(key, 0., next);
            tx.drag_repeat_next_frame();
        } else if key == "queue-scroll" && delta > 0. && self.m.queue_tail.count > 0 {
            // Keep the gesture alive while the worker supplies the next page.
            tx.drag_repeat_next_frame();
        }
    }

    pub(super) fn selected_albums(&self, index: usize) -> Option<usize> {
        let rows = &self.m.selected.rows;
        (rows.len() > 1 && rows.contains(&index)).then_some(rows.len())
    }
    pub(super) fn queue_drop(&mut self, source: &Source, before: QueueGap) {
        match source {
            Source::Queued(key) => {
                let keys = self.pending_selection(*key);
                if keys.is_empty() {
                    self.m.enqueue_queued_before(self.queue_keys(*key), before);
                } else {
                    self.m.act(A::MoveQueued(keys, before));
                }
            }
            Source::Album(_, Some(i)) if self.selected_albums(*i).is_some() => {
                self.m.enqueue_before(before)
            }
            Source::Album(id, _) => self.m.drop_album_before(id.clone(), before),
            Source::Track(id) => self.m.drop_song_before(id.clone(), before),
            Source::Playlist(id) => self.m.enqueue_playlist_before(id, before),
            Source::Rows(i) => {
                if !self.m.selected.rows.contains(i) {
                    self.m.selected.select(*i, false, false);
                }
                self.m.enqueue_before(before)
            }
        }
    }
    pub(super) fn add_to(&mut self, source: &Source, playlist: Option<String>) {
        if let Some(target) = playlist {
            match source {
                Source::Album(_, Some(i)) if self.selected_albums(*i).is_some() => {
                    self.m.act(A::Append(target))
                }
                Source::Album(id, _) => self.m.drop_album(id.clone(), Some(target)),
                Source::Track(id) => self.m.drop_song(id.clone(), Some(target)),
                Source::Queued(k) => self.m.append_queued(self.queue_keys(*k), target),
                Source::Playlist(_) => (),
                Source::Rows(i) => {
                    if !self.m.selected.rows.contains(i) {
                        self.m.selected.select(*i, false, false);
                    }
                    self.m.act(A::Append(target));
                }
            }
        } else if let Source::Queued(key) = source {
            self.m.enqueue_queued(self.queue_keys(*key));
        } else {
            self.queue_drop(source, QueueGap::Enqueue)
        }
    }
    fn insert(&mut self, source: &Source, gap: usize) {
        match source {
            Source::Rows(i) => {
                if !self.m.selected.rows.contains(i) {
                    self.m.act(A::Select(*i, false, false));
                }
                self.m.act(A::MoveSongs(gap));
            }
            Source::Queued(k) => self.m.insert_queued(self.queue_keys(*k), gap),
            Source::Track(id) => self.m.act(A::InsertSongs(gap, vec![id.clone()])),
            Source::Playlist(id) => {
                if matches!(&self.m.view, View::Playlist {id: target,..} if id != target)
                    && let Some(p) = self.m.entries.iter().find(|p| &p.id == id)
                {
                    self.m.act(A::InsertSongs(gap, p.songs.clone()));
                }
            }
            Source::Album(..) => return,
        }
        // The playlist will select the inserted rows when the edit is acknowledged.
        self.queue_selection.clear();
    }
}
