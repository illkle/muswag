use super::*;
use rune::{Curve, Easing};

const SHUFFLE_GAP: f32 = 7.;
const SHUFFLE_MOTION: Curve = Curve::tween(0.25, Easing::EASE_OUT);

// Keys identify occurrences. Reordering or playing a row must never silently
// shift the selection to another song with the same id.
#[derive(Default)]
pub(super) struct QueueSelection {
    // The pane still owns list shortcuts after its last row disappears.
    pub(super) focused: bool,
    pub(super) cursor: Option<u64>,
    anchor: Option<u64>,
    rows: std::collections::BTreeSet<u64>,
    include_tail: bool,
}
impl QueueSelection {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn deselect(&mut self) {
        *self = Self {
            focused: self.focused,
            ..Self::default()
        };
    }
    fn select_all(&mut self, order: &[u64], tail: QueueTail) {
        self.anchor = order.first().copied();
        self.cursor = self.anchor;
        self.rows = order.iter().copied().collect();
        self.include_tail = tail.count > 0;
    }
    pub fn select(&mut self, order: &[u64], key: u64, shift: bool, toggle: bool) {
        self.include_tail &= toggle && !shift;
        if shift
            && let Some(anchor) = self.anchor
            && let Some(a) = order.iter().position(|&k| k == anchor)
            && let Some(b) = order.iter().position(|&k| k == key)
        {
            self.rows = order[a.min(b)..=a.max(b)].iter().copied().collect();
        } else {
            self.anchor = Some(key);
            if shift || !toggle {
                self.rows.clear();
            }
            if !self.rows.insert(key) {
                self.rows.remove(&key);
            }
        }
        self.cursor = Some(key);
    }
    pub fn contains(&self, key: u64) -> bool {
        self.rows.contains(&key)
    }
    fn ordered(&self, order: &[u64]) -> Vec<u64> {
        order
            .iter()
            .copied()
            .filter(|k| self.contains(*k))
            .collect()
    }
    fn capture(&self, order: &[u64], m: &Model<Pixels>) -> QueueRows {
        QueueRows {
            keys: self.ordered(order),
            remaining: self
                .include_tail
                .then(|| (m.queue_keys.clone(), m.queue_tail)),
        }
    }

    pub(super) fn count(&self, tail: QueueTail) -> usize {
        self.rows.len() + if self.include_tail { tail.count } else { 0 }
    }

    pub(super) fn reconcile(&mut self, m: &Model<Pixels>, next: &Transport) {
        if !self.focused {
            return;
        }
        let current = next.now.as_ref().map(|it| it.key);
        if current == m.now.as_ref().map(|it| it.key)
            && let Some(page) = next.queue_keys.strip_prefix(&*m.queue_keys)
            && next.queue_tail.follows(m.queue_tail, page.len())
        {
            if self.include_tail {
                self.rows.extend(page);
                self.include_tail = next.queue_tail.count > 0;
            }
            return;
        }
        // A new order can keep selected occurrences, never unseen additions.
        self.include_tail = false;
        let present: std::collections::HashSet<_> = current
            .into_iter()
            .chain(next.queue_keys.iter().copied())
            .collect();
        self.rows.retain(|k| present.contains(k));
        if self.cursor.is_some_and(|k| !present.contains(&k)) {
            self.cursor = self.rows.first().copied();
        }
    }
}

impl Music {
    pub(super) fn focus_queue(&mut self) {
        if !self.queue_selection.focused {
            if self.m.selected.cursor.is_some() {
                self.refresh_library();
            }
            self.m.clear_library_selection();
            self.queue_selection.focused = true;
        }
    }

    fn queue_order(&self) -> Vec<u64> {
        self.m
            .now
            .iter()
            .map(|it| it.key)
            .chain(self.m.queue_keys.iter().copied())
            .collect()
    }
    pub(super) fn pending_selection(&self, key: u64) -> QueueRows {
        if self.queue_selection.contains(key) {
            self.queue_selection.capture(&self.m.queue_keys, &self.m)
        } else if self.m.queue_keys.contains(&key) {
            vec![key].into()
        } else {
            QueueRows::default()
        }
    }
    pub(super) fn queue_keys(&self, key: u64) -> QueueRows {
        if self.queue_selection.contains(key) {
            self.queue_selection.capture(&self.queue_order(), &self.m)
        } else {
            vec![key].into()
        }
    }
    pub(super) fn queue_key(&mut self, key: &str, shift: bool, cmd: bool, tx: &mut Tx) -> bool {
        if !self.queue_selection.focused {
            return false;
        }
        let order = &self.queue_order();
        let q = &mut self.queue_selection;
        let at = q.cursor.and_then(|k| order.iter().position(|&id| id == k));
        if q.cursor.is_some() && at.is_none() {
            q.deselect();
        }
        match key {
            "a" if cmd => {
                q.select_all(order, self.m.queue_tail);
            }
            "escape" => q.clear(),
            "delete" | "backspace" => {
                let keys = q.capture(&self.m.queue_keys, &self.m);
                if !keys.is_empty() {
                    self.m.act(A::RemoveQueued(keys));
                    // Keep a cursor nearby, but do not select a new deletion target.
                    let at = at.unwrap_or(0);
                    let next = order[at..]
                        .iter()
                        .chain(order[..at].iter().rev())
                        .find(|k| !q.rows.contains(k))
                        .copied();
                    q.deselect();
                    q.cursor = next;
                }
            }
            "enter" => {
                if let Some(cursor) = q.cursor {
                    if cmd && shift {
                        self.m.add_rows(
                            SelectedRows::Queued(q.capture(order, &self.m)),
                            AddTo::Queue(QueueGap::Enqueue),
                        );
                    } else if cmd {
                        q.select(order, cursor, false, true);
                    } else {
                        self.m.act(A::Queue(cursor));
                    }
                }
            }
            "left" | "right" => (),
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                if order.is_empty() {
                    return true;
                }
                let i = match (key, at) {
                    ("end", _) => order.len() - 1,
                    ("home", _) | (_, None) => 0,
                    ("up", Some(at)) => at.saturating_sub(1),
                    ("pageup", Some(at)) => at.saturating_sub(10),
                    ("pagedown", Some(at)) => at + 10,
                    (_, Some(at)) => at + 1,
                }
                .min(order.len() - 1);
                if cmd {
                    q.cursor = Some(order[i]);
                } else {
                    q.select(order, order[i], shift, false);
                }
                let index = self.queue_row_index(i);
                if matches!(key, "up" | "down") {
                    tx.animated();
                }
                if index < self.pinned_queue_rows() {
                    tx.scroll_to("queue-scroll", 0., 0.);
                } else {
                    tx.scroll_center_unless_visible_in(
                        "queue-scroll",
                        format!("queue-row-{index}"),
                    );
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) fn queue(&self, layout: Layout, reduced_motion: bool) -> El {
        let width = layout.queue;
        // Live bindings let just the header animate through instant transport updates.
        let shown = f32::from(self.m.shuffle);
        for (signal, target) in [
            (&self.shuffle_width, (16. + SHUFFLE_GAP) * shown),
            (&self.shuffle_opacity, shown),
        ] {
            if reduced_motion {
                signal.snap(target);
            } else {
                signal.set(target);
            }
        }
        let count = self
            .queue_lengths()
            .into_iter()
            .filter(|n| *n > 0)
            .map(|n| n + 1)
            .sum::<usize>();
        let background = rgb(if self.dragging.is_some() {
            SELECT
        } else {
            SIDE
        });
        let body = if count == 0 {
            col()
                .grow(1.)
                .center()
                .gap(8.)
                .child(self.close_queue().pin(None, Some(11.), Some(16.), None))
                .child(self.icon_at(Queue, DIM, 28.))
                .child(weight("Queue is empty", 17., INK, 590.))
                .child(label("Drag music here to play it next.", 13., DIM))
        } else {
            let pinned = self.pinned_queue_rows();
            let mut header = col().pl(13.).pr(12.);
            for i in 0..pinned {
                header = header.child(self.queue_row(i, background));
            }
            let scroll = col()
                .key("queue-scroll")
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                // Leave room for the selection background outside the content.
                .pl(13.)
                .pr(12.)
                .on_scroll_offset({
                    let position = self.queue_offset.clone();
                    move |p| position.set(p)
                })
                .child(
                    col()
                        .key("queue-items")
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            count - pinned,
                            ROW,
                            move |_: &Self, i| format!("queue-row-{}", i + pinned).into(),
                            move |s, i| s.queue_row(i + pinned, background),
                        ),
                )
                .scroll_bar_styled(bar_style());
            col().grow(1.).min_h(0.).child(header).child(scroll)
        };
        let panel = if reduced_motion {
            col().instant_changes()
        } else {
            col()
        };
        panel
            .key("queue")
            .on_focus_within_change(|s: &mut Self, within, _| {
                if within {
                    s.focus_queue();
                }
            })
            .data(DropTarget::Queue(count))
            .w(width)
            .fill(background)
            .child(el().h(layout.caption_height).window_drag())
            .child(body)
            .child(el().absolute(0., 0.).w(1.).h_full().fill(rgb(BORDER)))
            .child(self.resize_handle(Pane::Queue, width))
    }
    fn close_queue(&self) -> El {
        click("close-queue", A::ShowQueue)
            .label("Close queue")
            .help("Close queue")
            .size(30., 30.)
            .center()
            .child(self.icon(X, NAV_INK))
    }
    // Keep the close button and the song under “Now playing” together.
    pub(super) fn pinned_queue_rows(&self) -> usize {
        1 + usize::from(self.m.now.is_some())
    }
    fn queue_lengths(&self) -> [usize; 3] {
        [
            usize::from(self.m.now.is_some()),
            self.m.manual_len,
            self.m.queue_keys.len() - self.m.manual_len,
        ]
    }
    // Keyboard selection counts occurrences. Virtual rows also count the
    // header of every nonempty section up to the selected occurrence.
    fn queue_row_index(&self, index: usize) -> usize {
        let mut row = index;
        let mut start = 0;
        for len in self.queue_lengths() {
            if len > 0 && start <= index {
                row += 1;
            }
            start += len;
        }
        row
    }
    pub(super) fn select_queue(&mut self, key: u64, mods: rune::Mods) {
        self.focus_queue();
        self.queue_selection
            .select(&self.queue_order(), key, mods.shift, mods.cmd || mods.ctrl);
    }
    fn queue_row(&self, index: usize, background: Color) -> El {
        let outer = col().key(format!("queue-row-{index}")).h(ROW).w_full();
        let mut at = index;
        for (section, len) in self.queue_lengths().into_iter().enumerate() {
            if len == 0 {
                continue;
            }
            if at > len {
                at -= len + 1;
                continue;
            }
            if at == 0 {
                let selected = self.queue_selection.count(self.m.queue_tail);
                let name = match section {
                    _ if index == 0 && selected > 1 => format!("{selected} selected"),
                    0 => "Now playing".into(),
                    1 => "Next in queue".into(),
                    _ if self.m.source_name.is_empty() => "Next up".into(),
                    _ => format!("Next from {}", self.m.source_name),
                };
                let mut header = line().h(ROW).px(4.);
                let mut title = weight(&name, if index == 0 { 16. } else { 14. }, INK, 600.)
                    .help(&name)
                    .grow(1.)
                    .shrink()
                    .min_w(0.);
                if index == 0 && selected > 1 {
                    title = title
                        .key("queue-selected")
                        .help("Delete removes only upcoming tracks");
                }
                if section == 2 {
                    let icon = self
                        .icon(Icon::Shuffle, INK)
                        .key("queue-shuffle")
                        .mr(SHUFFLE_GAP)
                        .live_opacity(self.shuffle_opacity.smooth_with(SHUFFLE_MOTION));
                    // The icon follows the label's leading edge in both directions.
                    header = header.clip_x().child(
                        line()
                            .min_w(0.)
                            .h(16.)
                            .justify_end()
                            .live_width(self.shuffle_width.smooth_with(SHUFFLE_MOTION))
                            .child(if self.m.shuffle {
                                icon.label("Shuffle on")
                            } else {
                                icon.a11y_hidden()
                            }),
                    );
                    title = title.key("queue-source-title");
                }
                header = header.child(title);
                if section == 1 {
                    header = header.child(
                        click("clear-queue", A::ClearQueue)
                            .h(28.)
                            .px(8.)
                            .radius(8.)
                            .fill(rgb(PANEL))
                            .border(1., rgb(BORDER))
                            .child(weight("Clear", 12., NAV_INK, 500.)),
                    );
                }
                if index == 0 {
                    header = header.window_drag().child(self.close_queue().ml(6.));
                }
                return outer.child(header);
            }
            let j = at - 1 + if section == 2 { self.m.manual_len } else { 0 };
            let Some(it) = (match section {
                0 => self.m.now.as_ref(),
                _ => self.m.queue_item(j),
            }) else {
                // IDs arrive before metadata. Keep the drop gap anchored even
                // while the worker is resolving titles and artwork.
                return outer.data(DropTarget::Queued(self.m.queue_keys[j]));
            };
            let mut item = line()
                .h(ROW)
                .px(6.)
                .gap(10.)
                .radius(7.)
                .hover_fill(rgb(HOVER));
            let selected = self.queue_selection.contains(it.key);
            if selected {
                item = item.fill(rgb(SELECT)).a11y_selected(true);
            } else if section == 0 {
                item = item
                    .fill(rgb(PANEL))
                    .child(self.artwork_glow(it, [190., 64.], [0., 0.5]).radius(7.));
            }
            item = item
                .child(self.art(it, 40.).key(format!("queue-cover-{}", it.key)))
                .child(
                    track_info(
                        it,
                        section == 0,
                        if section == 0 {
                            Credits::QueueNow(it.key)
                        } else {
                            Credits::Queue(j, it.key)
                        },
                    )
                    .grow(1.)
                    .shrink(),
                );
            if !selected && self.queue_selection.cursor == Some(it.key) {
                item = item.border(1., rgb(QUIET));
            }
            if section != 0 {
                item = item.hover_group().data(DropTarget::Queued(it.key)).child(
                    line()
                        .size(TIME_WIDTH, 32.)
                        .justify_end()
                        .child(figure(&it.time, DIM).group_opacity(1., 0.))
                        .child(
                            self.more_button(
                                format!("more-queue-{}", it.key),
                                Source::Queued(it.key),
                            )
                            .absolute(0., 0.),
                        )
                        .child(
                            click(format!("remove-{j}"), A::RemoveQueued(vec![it.key].into()))
                                .pin(None, Some(0.), Some(0.), None)
                                .size(32., 32.)
                                .center()
                                .group_opacity(0., 1.)
                                .child(self.icon(X, DIM)),
                        ),
                );
            } else {
                let width = if it.time.len() > 5 { TIME_WIDTH } else { 40. };
                item = item.hover_group().child(
                    line()
                        .size(width, 32.)
                        .justify_end()
                        .child(figure(&it.time, DIM).group_opacity(1., 0.))
                        .child(
                            self.more_button(
                                format!("more-queue-{}", it.key),
                                Source::Queued(it.key),
                            )
                            .absolute(width - 32., 0.),
                        ),
                )
            }
            let item = self.draggable(item.key(format!("q-{}", it.key)), Source::Queued(it.key));
            if section == 2 {
                // Keep the virtual slot fixed while Rune fades its old and new contents.
                // Include the background so overlapping labels don't add up at full brightness.
                return outer.child(
                    col()
                        .key(format!("queue-source-{j}-{}", self.m.shuffle))
                        .w_full()
                        .h(ROW)
                        .fill(background)
                        .transition(rune::Transition::opacity())
                        .transition_motion(SHUFFLE_MOTION, SHUFFLE_MOTION)
                        .child(item),
                );
            }
            return outer.child(item);
        }
        outer
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_survives_moves_and_ignores_removed_keys() {
        let mut q = QueueSelection::default();
        let order = [4, 8, 2, 5];
        q.select(&order, 2, false, false);
        q.select(&order, 4, true, false);
        assert_eq!(q.ordered(&order), [4, 8, 2]);
        q.select(&order, 8, false, true);
        assert_eq!(q.ordered(&[2, 5, 4, 8]), [2, 4]);
        assert_eq!(q.ordered(&[2, 5, 8]), [2]);
    }
}
