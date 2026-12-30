use super::*;

pub(super) const MAX_HEIGHT: f32 = 300.;
const SEARCH: &str = "playlist-filter";
const BUTTON: &str = "add-to-playlist";

#[derive(Default)]
pub(crate) struct PlaylistMenu {
    filter: TextEdit,
    cursor: Option<usize>,
    version: u64,
}

impl PlaylistMenu {
    fn matching(&self, m: &Model<Pixels>) -> Vec<usize> {
        let term = self.filter.text.trim().to_lowercase();
        m.entries
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                !p.readonly && (term.is_empty() || p.name.to_lowercase().contains(&term))
            })
            .map(|(i, _)| i)
            .collect()
    }
}

impl Music {
    pub(super) fn open_playlists(&mut self, tx: &mut Tx) {
        if self.playlist_menu.is_none() {
            self.playlist_menu = Some(PlaylistMenu::default());
        }
        tx.instant();
        tx.focus(SEARCH, false);
    }

    pub(crate) fn playlist_menu_key(&mut self, key: &str, tx: &mut Tx) -> bool {
        if tx.focused() == Some(BUTTON) && matches!(key, "right" | "left" | "enter") {
            self.open_playlists(tx);
            return true;
        }
        let Some(menu) = &mut self.playlist_menu else {
            return false;
        };
        if key == "escape" || (key == "left" && menu.filter.text.is_empty()) {
            self.playlist_menu = None;
            tx.focus(BUTTON, true);
            return true;
        }
        if tx.focused() != Some(SEARCH) || !matches!(key, "up" | "down" | "enter") {
            return false;
        }
        let indices = menu.matching(&self.m);
        let n = indices.len();
        if n == 0 {
            return true;
        }
        let at = menu.cursor.filter(|&j| j < n);
        if key == "enter" {
            if let Some(j) = at.or_else(|| (!menu.filter.text.trim().is_empty()).then_some(0)) {
                let id = self.m.entries[indices[j]].id.clone();
                self.send_to(Some(id), QueueGap::Enqueue, tx);
            }
        } else {
            let j = match key {
                "down" => at.map_or(0, |j| (j + 1) % n),
                _ => (at.unwrap_or(0) + n - 1) % n,
            };
            menu.cursor = Some(j);
            tx.scroll_center_unless_visible_in("add-list", format!("append-{}", indices[j]));
        }
        true
    }

    fn destination(&self, i: usize, active: bool) -> El {
        let Some(p) = self.m.entries.get(i).filter(|p| !p.readonly) else {
            return el().h(ITEM_HEIGHT);
        };
        let id = p.id.clone();
        let entry = line()
            .key(format!("append-{i}"))
            .role("menuitem")
            .focusable(true)
            .press_on_return()
            .a11y_selected(active)
            .label(format!("Add to {}", p.name))
            .cursor(Cursor::Pointer)
            .h(ITEM_HEIGHT)
            .gap(10.)
            .px(10.)
            .radius(7.)
            .hover_fill(rgb(SELECT))
            .child(self.icon(Playlist, NAV_INK))
            .child(
                label(&p.name, 14., INK)
                    .truncate_middle()
                    .help_when_truncated(&p.name)
                    .shrink(),
            )
            .on_press(move |s: &mut Self, tx: &mut Tx| {
                s.send_to(Some(id.clone()), QueueGap::Enqueue, tx)
            });
        if active {
            entry.fill(rgb(SELECT))
        } else {
            entry
        }
    }

    pub(super) fn playlist_picker(&self, menu: &PlaylistMenu) -> El {
        let input = rune::text_input(&menu.filter, TextStyle::new(14., 400.))
            .key(SEARCH)
            .label("Search playlists")
            .placeholder("Search playlists", rgb(DIM))
            .color(rgb(INK))
            .single_line()
            .h(24.)
            .py(3.)
            .grow(1.)
            .min_w(0.)
            .on_edit_opt(|s: &mut Self| s.playlist_menu.as_mut().map(|menu| &mut menu.filter))
            .on_input_change(|s: &mut Self, tx: &mut Tx| {
                if let Some(menu) = &mut s.playlist_menu {
                    menu.cursor = None;
                    menu.version += 1;
                    tx.instant();
                    tx.scroll_to_instant("add-list", 0., 0.);
                }
            });
        let mut picker = surface(col())
            .key("playlist-picker")
            .role("menu")
            .label("Add to playlist")
            .w(SUB_WIDTH)
            .padding(6.)
            .gap(4.)
            .on_press(|_: &mut Music| {})
            .child(
                line()
                    .h(34.)
                    .px(10.)
                    .gap(8.)
                    .radius(7.)
                    .fill(rgb(BG))
                    .child(self.icon(MagnifyingGlass, DIM))
                    .child(input),
            )
            .child(self.command(
                "new-from-selection",
                "New playlist…",
                Plus,
                Command::Act(self.new_playlist_action()),
            ))
            .child(popovers::divider());
        let writable: Rc<[_]> = menu.matching(&self.m).into();
        if writable.is_empty() {
            let message = if menu.filter.text.trim().is_empty() {
                "No editable playlists"
            } else {
                "No matching playlists"
            };
            picker = picker.child(
                line()
                    .h(ITEM_HEIGHT)
                    .px(10.)
                    .child(label(message, 13., DIM).key("no-playlists")),
            );
        } else {
            let visible = writable.len().min(6);
            let indices = writable.clone();
            let entries = col()
                .key("add-items")
                .growth(GrowthSpec::default())
                .virtual_rows(
                    writable.len(),
                    ITEM_HEIGHT,
                    move |_: &Self, j| format!("append-{}", indices[j]).into(),
                    move |s, j| {
                        s.destination(
                            writable[j],
                            s.playlist_menu
                                .as_ref()
                                .is_some_and(|p| p.cursor == Some(j)),
                        )
                    },
                )
                .virtual_rows_version(menu.version);
            picker = picker.child(
                col()
                    .key("add-list")
                    .h(ITEM_HEIGHT * visible as f32)
                    .scroll(ScrollSpec::default())
                    .child(entries)
                    .scroll_bar_styled(bar_style()),
            );
        }
        picker
    }
}
