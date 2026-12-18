//! Track drags share a preview and compute the drop gap from the same
//! scroll position used to draw the insertion line.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DropList {
    Playlist,
    Queue,
}
#[derive(Clone)]
pub(super) enum Source {
    Rows(usize),
    Album(String),
    Track(String),
    Queued(u64),
    Playlist(String),
}
#[derive(Clone)]
pub(super) struct Drag {
    pub source: Source,
    pub generation: u64,
    pub label: String,
}
pub(super) struct DragPreview {
    offset: gpui::Point<gpui::Pixels>,
    label: String,
}
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // GPUI anchors a drag view to the source element's original origin.
        // Reapply that offset so the badge follows the pointer, even on a wide row.
        div()
            .pl(self.offset.x + px(12.))
            .pt(self.offset.y + px(12.))
            .child(
                label(&self.label, 14., INK)
                    .max_w(px(280.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(SELECT))
                    .border_1()
                    .border_color(rgb(TRACK))
                    .shadow_lg(),
            )
    }
}
pub(super) fn preview(
    d: &Drag,
    offset: gpui::Point<gpui::Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> gpui::Entity<DragPreview> {
    cx.new(|_| DragPreview {
        offset,
        label: d.label.clone(),
    })
}

impl Music {
    pub(super) fn drag_move(
        &mut self,
        e: &gpui::DragMoveEvent<Drag>,
        _: &mut Window,
        cx: &mut Ctx,
    ) {
        let d = e.drag(cx);
        let allow_playlist = match &d.source {
            Source::Playlist(id) => {
                matches!(&self.m.view, View::Playlist {id: target,..} if id != target)
            }
            Source::Album(_) => false,
            _ => true,
        };
        self.list_drag = Some((d.generation, allow_playlist));
        cx.notify();
    }

    pub(super) fn drop_marker(&self, window: &Window, list: DropList) -> Option<Div> {
        let (generation, allow_playlist) = self.list_drag?;
        if generation != self.m.generation || (list == DropList::Playlist && !allow_playlist) {
            return None;
        }
        let (_, y) = self.drop_gap(window, list, true)?;
        let (left, right) = match list {
            DropList::Playlist => (8., 18.),
            DropList::Queue => (16., 16.),
        };
        Some(
            div()
                .absolute()
                .left(px(left))
                .right(px(right))
                .top(y - px(1.))
                .h(px(2.))
                .bg(rgb(ACCENT)),
        )
    }

    pub(super) fn drop_queue(&mut self, d: &Drag, w: &mut Window, cx: &mut Ctx) {
        if d.generation != self.m.generation {
            return;
        }
        let before = self
            .drop_gap(w, DropList::Queue, false)
            .and_then(|(i, _)| self.m.manual_keys.get(i).copied());
        self.queue_drop(&d.source, before);
        cx.notify();
    }
    fn queue_drop(&mut self, source: &Source, before: Option<u64>) {
        match source {
            Source::Queued(key) => {
                let keys = self.queue_keys(*key);
                if keys.len() == self.manual_selection(*key).len() {
                    self.m.act(A::MoveQueued(keys, before));
                } else {
                    self.m.enqueue_queued_before(keys, before);
                }
            }
            Source::Album(id) => self.m.drop_album_before(id.clone(), before),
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
    pub(super) fn drop_tracks(&mut self, d: &Drag, playlist: Option<String>, cx: &mut Ctx) {
        if self.m.generation != d.generation {
            return;
        }
        if let Some(target) = playlist {
            match &d.source {
                Source::Album(id) => self.m.drop_album(id.clone(), Some(target)),
                Source::Track(id) => self.m.drop_song(id.clone(), Some(target)),
                Source::Queued(k) => self.m.append_queued(self.queue_keys(*k), target),
                Source::Playlist(_) => return,
                Source::Rows(i) => {
                    if !self.m.selected.rows.contains(i) {
                        self.m.selected.select(*i, false, false);
                    }
                    self.m.act(A::Append(target));
                }
            }
        } else {
            self.queue_drop(&d.source, None)
        }
        cx.notify();
    }
    pub(super) fn album_drag(&self, it: &Item) -> Drag {
        Drag {
            source: Source::Album(it.id.clone()),
            generation: self.m.generation,
            label: it.title.clone(),
        }
    }
    fn drop_gap(
        &self,
        window: &Window,
        list: DropList,
        auto_scroll: bool,
    ) -> Option<(usize, gpui::Pixels)> {
        let (scroll, header, count, footer) = if list == DropList::Queue {
            // The current track, when present, has a section label and one row.
            let preceding = if self.m.now.is_some() { 2 } else { 0 };
            (
                &self.queue_scroll,
                (preceding + usize::from(!self.m.manual_keys.is_empty())) as f32 * ROW,
                self.m.manual_keys.len(),
                0.,
            )
        } else {
            (&self.scroll, DETAIL_HEADER, self.m.total, PLAYER)
        };
        let handle = &scroll.0.borrow().base_handle;
        let pointer = window.mouse_position();
        let top = px(TOP);
        let bottom = window.viewport_size().height - px(footer);
        if !handle.bounds().contains(&pointer) || pointer.y < top || pointer.y >= bottom {
            return None;
        }
        let mut offset = handle.offset();
        if auto_scroll {
            let edge = px(48.);
            let speed = ((top + edge - pointer.y).max(px(0.))
                - (pointer.y + edge - bottom).max(px(0.)))
                * 0.25;
            let y = (offset.y + speed).clamp(-handle.max_offset().y, px(0.));
            if y != offset.y {
                offset.y = y;
                handle.set_offset(offset);
                window.request_animation_frame();
            }
        }
        let origin = handle.bounds().top() + offset.y + px(TOP + header);
        let gap = (((pointer.y - origin) / px(ROW)).round() as usize).min(count);
        Some((gap, origin + px(ROW * gap as f32)))
    }

    pub(super) fn playlist_target(&self, list: Div, window: &Window, cx: &Ctx) -> Div {
        let target = list.relative().on_drop(cx.listener(|s, d: &Drag, w, cx| {
            if d.generation != s.m.generation {
                return;
            }
            let Some((gap, _)) = s.drop_gap(w, DropList::Playlist, false) else {
                return;
            };
            match &d.source {
                Source::Rows(i) => {
                    if !s.m.selected.rows.contains(i) {
                        s.m.act(A::Select(*i, false, false));
                    }
                    s.m.act(A::MoveSongs(gap));
                }
                Source::Queued(k) => s.m.insert_queued(s.queue_keys(*k), gap),
                Source::Track(id) => s.m.act(A::InsertSongs(gap, vec![id.clone()])),
                Source::Playlist(id) => {
                    if matches!(&s.m.view, View::Playlist {id: target,..} if id != target)
                        && let Some(p) = s.m.entries.iter().find(|p| &p.id == id)
                    {
                        s.m.act(A::InsertSongs(gap, p.songs.clone()));
                    }
                }
                Source::Album(_) => return,
            }
            cx.notify();
        }));
        target.children(self.drop_marker(window, DropList::Playlist))
    }
}
