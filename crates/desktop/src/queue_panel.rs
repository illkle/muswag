use super::*;
use std::collections::HashSet;

// Keys identify occurrences. Reordering or playing a row must never silently
// shift the selection to another song with the same id.
#[derive(Default)]
pub(super) struct QueueSelection {
    keys: HashSet<u64>,
    cursor: Option<u64>,
    anchor: Option<u64>,
}
impl QueueSelection {
    pub fn cursor(&self) -> Option<u64> {
        self.cursor
    }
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
    pub(super) fn queue_key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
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
                self.queue_scroll.scroll_to_item_with_offset(
                    i + 1
                        + usize::from(self.m.now.is_some() && i > 0)
                        + usize::from(
                            !self.m.manual_keys.is_empty()
                                && i >= self.m.manual_keys.len()
                                    + usize::from(self.m.now.is_some()),
                        ),
                    ScrollStrategy::Nearest,
                    1,
                );
            }
            _ => return false,
        }
        true
    }
    fn queue_lengths(&self) -> [usize; 3] {
        [
            usize::from(self.m.now.is_some()),
            self.m.manual_keys.len(),
            self.m.upcoming.len(),
        ]
    }
    fn queue_row(&self, mut index: usize, cx: &Ctx) -> Div {
        let outer = div().h(px(ROW)).w_full();
        let is_first = index == 0;
        for (section, len) in self.queue_lengths().into_iter().enumerate() {
            if len == 0 {
                continue;
            }
            if index > len {
                index -= len + 1;
                continue;
            }
            if index == 0 {
                let name = match section {
                    0 => "Now playing".into(),
                    1 => "Next in queue".into(),
                    _ => {
                        let mut title = if self.m.source_name.is_empty() {
                            "Next up".into()
                        } else {
                            format!("Next from {}", self.m.source_name)
                        };
                        if self.m.shuffle {
                            title.push_str(" · shuffled");
                        }
                        title
                    }
                };
                return outer.child(
                    line()
                        .h_full()
                        .child(
                            label(name, 14., INK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1(),
                        )
                        .when(is_first, |v| {
                            v.child(
                                click(cx, "clear-queue", A::ClearQueue)
                                    .aria_label("Clear queue and stop playback")
                                    .child(label("Clear", 13., DIM)),
                            )
                        }),
                );
            }
            let j = index - 1;
            let it = match section {
                0 => self.m.now.as_ref(),
                1 => self.m.manual_item(j),
                _ => self.m.upcoming.get(j),
            };
            let Some(it) = it else { return outer };
            let key = it.key;
            let manual = section == 1;
            let selected = self.queue_selection.keys.contains(&key);
            let row = line()
                .id(("q", key as usize))
                .test_support()
                .rounded(px(7.))
                .size_full()
                .gap(px(10.))
                .pr(px(6.))
                .role(gpui::Role::ListBoxOption)
                .aria_label(format!("{} by {}", it.title, it.artist))
                .aria_selected(selected)
                .when(self.queue_selection.cursor == Some(key), |v| {
                    v.aria_active_descendant()
                })
                .when(selected, |d| d.bg(rgb(SELECT)))
                .when(!selected, |d| d.hover(|v| v.bg(rgb(HOVER))))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |s, e, w, cx| s.open_menu(Target::Queued(key), e, w, cx)),
                )
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                    s.focus.focus(w, cx);
                    if e.click_count() == 1 {
                        let mods = e.modifiers();
                        let order = if mods.shift { s.queue_order() } else { vec![] };
                        s.queue_selection.select(
                            &order,
                            key,
                            mods.shift,
                            mods.control || mods.platform,
                        );
                    } else {
                        s.queue_selection.clear();
                        s.m.act(A::Queue(key));
                    }
                    cx.notify()
                }))
                .when(it.unavailable, |v| v.opacity(0.55))
                .child(self.art(it, 40.))
                .child(self.track_info(it, section == 0, &format!("queue-credits-{key}"), cx));
            let drag = Drag {
                source: Source::Queued(key),
                generation: self.m.generation,
                label: if selected && self.queue_selection.keys.len() > 1 {
                    format!("{} songs", self.queue_selection.keys.len())
                } else {
                    it.title.clone()
                },
            };
            let row = row.cursor_grab().on_drag(drag, preview);
            return outer.child(if manual {
                row.child(
                    control(cx, ("remove", j), A::RemoveQueued(vec![key]))
                        .size(px(24.))
                        .justify_center()
                        .hover(|v| v.bg(rgb(TRACK)))
                        .child(self.icon(X, DIM)),
                )
            } else {
                row.child(label(&it.time, 12., DIM))
            });
        }
        outer.child(label("More tracks load as playback continues.", 12., DIM).pt_2())
    }
    pub(super) fn queue(&self, window: &Window, cx: &Ctx) -> gpui::Stateful<Div> {
        let count = self
            .queue_lengths()
            .into_iter()
            .filter(|n| *n > 0)
            .map(|n| n + 1)
            .sum::<usize>()
            + usize::from(self.m.has_more);
        let body = if count == 0 {
            label("Nothing is playing.", 12., DIM).pt(px(TOP + 12.))
        } else {
            div().size_full().child(
                uniform_list(
                    "queue-scroll",
                    count,
                    cx.processor(|s, r: std::ops::Range<usize>, _, cx| {
                        r.map(|i| s.queue_row(i, cx)).collect()
                    }),
                )
                .pt(px(TOP))
                .track_scroll(&self.queue_scroll)
                .size_full(),
            )
        };
        stack()
            .id("queue")
            .role(gpui::Role::ListBox)
            .aria_label("Play queue")
            .w(px(QUEUE))
            .flex_shrink_0()
            .bg(rgb(SIDE))
            .border_l_1()
            .border_color(rgb(0x1e1e1e))
            .px(px(16.))
            .relative()
            .child(body)
            .when(count > 0, |v| {
                v.child(scrollbar(&self.queue_scroll, "queue-bar"))
            })
            .children(self.drop_marker(window, DropList::Queue))
            .child(
                title_drag()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(TOP))
                    .bg(fade(SIDE)),
            )
            .drag_over::<Drag>(|v, d, _, _| {
                if matches!(d.source, Source::Queued(..)) {
                    v
                } else {
                    v.bg(rgb(SELECT))
                }
            })
            .on_drop(cx.listener(Self::drop_queue))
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
