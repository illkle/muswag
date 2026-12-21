use super::*;
use std::collections::HashSet;

// Keys identify occurrences. Reordering or playing a row must never silently
// shift the selection to another song with the same id.
#[derive(Default)]
pub(super) struct QueueSelection {
    keys: HashSet<u64>,
    pub(super) cursor: Option<u64>,
    anchor: Option<u64>,
}
impl QueueSelection {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn select(&mut self, order: &[u64], key: u64, shift: bool, toggle: bool) {
        if shift
            && let Some(a) = order.iter().position(|k| Some(*k) == self.anchor)
            && let Some(b) = order.iter().position(|k| *k == key)
        {
            self.keys = order[a.min(b)..=a.max(b)].iter().copied().collect();
        } else {
            self.anchor = Some(key);
            if !toggle {
                self.keys.clear();
            }
            if !self.keys.insert(key) {
                self.keys.remove(&key);
            }
        }
        self.cursor = Some(key);
    }
    fn ordered(&self, order: &[u64]) -> Vec<u64> {
        order
            .iter()
            .filter(|k| self.keys.contains(k))
            .copied()
            .collect()
    }
}

impl Music {
    fn queue_order(&self) -> Vec<u64> {
        self.m
            .now
            .iter()
            .map(|it| it.key)
            .chain(self.m.manual_keys.iter().copied())
            .chain(self.m.upcoming.iter().map(|it| it.key))
            .collect()
    }
    pub(super) fn manual_selection(&self, key: u64) -> Vec<u64> {
        if self.queue_selection.keys.contains(&key) {
            self.queue_selection.ordered(&self.m.manual_keys)
        } else if self.m.manual_keys.contains(&key) {
            vec![key]
        } else {
            vec![]
        }
    }
    pub(super) fn queue_keys(&self, key: u64) -> Vec<u64> {
        if self.queue_selection.keys.contains(&key) {
            self.queue_selection.ordered(&self.queue_order())
        } else {
            vec![key]
        }
    }
    pub(super) fn queue_key(&mut self, key: &str, shift: bool, cmd: bool, tx: &mut Tx) -> bool {
        if self.queue_selection.cursor.is_none() {
            return false;
        }
        let order = &self.queue_order();
        let q = &mut self.queue_selection;
        let Some(at) = order.iter().position(|k| Some(*k) == q.cursor) else {
            q.clear();
            return false;
        };
        match key {
            "a" if cmd => q.keys.extend(order.iter().copied()),
            "escape" => q.clear(),
            "delete" | "backspace" => {
                let keys = q.ordered(&self.m.manual_keys);
                if !keys.is_empty() {
                    self.m.act(A::RemoveQueued(keys));
                }
                q.clear();
            }
            "enter" if cmd && shift => self.m.enqueue_queued(q.ordered(order)),
            "enter" if cmd => q.select(order, order[at], false, true),
            "enter" => self.m.act(A::Queue(order[at])),
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                let i = match key {
                    "home" => 0,
                    "end" => order.len() - 1,
                    "up" => at.saturating_sub(1),
                    "pageup" => at.saturating_sub(10),
                    "pagedown" => at + 10,
                    _ => at + 1,
                }
                .min(order.len() - 1);
                if cmd {
                    q.cursor = Some(order[i]);
                } else {
                    q.select(order, order[i], shift, false);
                }
                let index = i
                    + 1
                    + usize::from(self.m.now.is_some() && i > 0)
                    + usize::from(
                        !self.m.manual_keys.is_empty()
                            && i >= self.m.manual_keys.len() + usize::from(self.m.now.is_some()),
                    );
                tx.scroll_center_unless_visible_in_instant(
                    "queue-scroll",
                    format!("queue-row-{index}"),
                );
            }
            _ => return false,
        }
        true
    }
    pub(super) fn queue(&self) -> El {
        let count = self
            .queue_lengths()
            .into_iter()
            .filter(|n| *n > 0)
            .map(|n| n + 1)
            .sum::<usize>();
        let body = if count == 0 {
            label("Queue is empty", 14., DIM).pl(17.).pt(TOP + 12.)
        } else {
            col()
                .key("queue-scroll")
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .scroll_margin(TOP)
                // Leave room for the selection background outside the content.
                .pl(13.)
                .pr(12.)
                .child(el().h(TOP))
                .on_scroll_offset({
                    let position = self.queue_offset.clone();
                    move |p| position.set(p)
                })
                .child(
                    col()
                        .key("queue-items")
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            count,
                            ROW,
                            |_: &Self, i| format!("queue-row-{i}").into(),
                            |s, i| s.queue_row(i),
                        ),
                )
                .scroll_bar_styled(bar_style().track_offset(TOP, 0.))
        };
        let background = rgb(if self.dragging.is_some() {
            SELECT
        } else {
            SIDE
        });
        col()
            .key("queue")
            .data(DropTarget::Queue)
            .w(QUEUE)
            .fill(background)
            .child(body)
            .child(
                el().key("queue-fade")
                    .absolute(0., 0.)
                    .w_full()
                    .h(TOP)
                    .window_drag()
                    .wheel_passes_below()
                    .gradient(background, background.alpha(0.)),
            )
            .child(el().absolute(0., 0.).w(1.).h_full().fill(rgb(0x1e1e1e)))
    }
    fn queue_lengths(&self) -> [usize; 3] {
        [
            usize::from(self.m.now.is_some()),
            self.m.manual_keys.len(),
            self.m.upcoming.len(),
        ]
    }
    pub(super) fn select_queue(&mut self, key: u64, mods: rune::Mods) {
        self.queue_selection
            .select(&self.queue_order(), key, mods.shift, mods.cmd || mods.ctrl);
    }
    fn queue_row(&self, index: usize) -> El {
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
                let name = match section {
                    0 => "Now playing".into(),
                    1 => "Next in queue".into(),
                    _ if self.m.source_name.is_empty() => "Next up".into(),
                    _ => format!(
                        "Next from {}{}",
                        self.m.source_name,
                        if self.m.shuffle { " · shuffled" } else { "" }
                    ),
                };
                let mut header = line()
                    .h(ROW)
                    .px(4.)
                    .child(weight(name, 14., INK, 600.).grow(1.).shrink());
                if section == 1 {
                    header = header
                        .child(click("clear-queue", A::ClearQueue).child(label("Clear", 13., DIM)))
                }
                return outer.child(header);
            }
            let j = at - 1;
            let Some(it) = (match section {
                0 => self.m.now.as_ref(),
                1 => self.m.manual_item(j),
                _ => self.m.upcoming.get(j),
            }) else {
                return outer;
            };
            let mut item = line()
                .h(ROW)
                .px(4.)
                .gap(10.)
                .radius(7.)
                .hover_fill(rgb(HOVER))
                .child(self.art(it, 40.).key(format!("queue-cover-{}", it.key)))
                .child(info(it, section == 0).grow(1.).shrink());
            if self.queue_selection.keys.contains(&it.key) {
                item = item.fill(rgb(SELECT))
            }
            if section == 1 {
                item = item.data(DropTarget::Manual(j)).child(
                    click(format!("remove-{j}"), A::RemoveQueued(vec![it.key]))
                        .child(self.icon(X, DIM)),
                );
            } else {
                item = item.child(label(&it.time, 12., DIM))
            }
            return outer
                .child(self.draggable(item.key(format!("q-{}", it.key)), Source::Queued(it.key)));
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
