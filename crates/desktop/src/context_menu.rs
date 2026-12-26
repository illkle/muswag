use super::*;
impl Music {
    pub(super) fn open_menu(&mut self, source: Source, p: rune::PointerPress, tx: &mut Tx) {
        if let Source::Playlist(id) = &source
            && self.m.entries.iter().any(|p| &p.id == id && p.readonly)
        {
            return;
        }
        self.refresh_library();
        tx.instant();
        tx.blur();
        if let Source::Rows(i) = source {
            self.queue_selection.clear();
            if !self.m.selected.rows.contains(&i) {
                self.m.selected.select(i, false, false)
            }
        }
        let (x, y) = (
            (p.x / self.zoom.get()) as i32,
            (p.y / self.zoom.get()) as i32,
        );
        self.m.dialog = Some(if matches!(source, Source::Playlist(_)) {
            Dialog::SidebarMenu(x, y)
        } else {
            Dialog::TrackMenu(x, y)
        });
        self.target = source;
    }
    pub(super) fn menu(&self, x: i32, y: i32, width: f32, height: f32) -> El {
        const WIDTH: f32 = 262.;
        const HEIGHT: f32 = 342.;
        let left = (x as f32).clamp(4., width - WIDTH - 4.);
        let mut menu = surface(col())
            .key("context-menu")
            .transition(rune::Transition::none())
            .w(WIDTH)
            .max_h(HEIGHT)
            .padding(6.)
            .gap(2.)
            .modal_tx(true, |s: &mut Self, tx| s.act(A::Cancel, tx));
        let item = |id, name, icon, a| {
            let color = if matches!(id, "delete-list" | "remove-tracks") {
                theme::DANGER
            } else {
                INK
            };
            click(id, a)
                .h(34.)
                .px(10.)
                .gap(10.)
                .hover_fill(rgb(SELECT))
                .child(self.icon(icon, color))
                .child(label(name, 14., color).shrink())
        };
        if let Source::Playlist(id) = &self.target {
            if self.m.entries.iter().any(|p| &p.id == id && !p.readonly) {
                menu = menu
                    .child(item(
                        "edit-list",
                        "Edit playlist",
                        PencilSimple,
                        A::Edit(id.clone()),
                    ))
                    .child(item(
                        "delete-list",
                        "Delete playlist",
                        Trash,
                        A::Delete(id.clone()),
                    ));
            }
            menu =
                menu.child(popovers::divider())
                    .child(item("new", "New playlist", Plus, A::Create));
        } else {
            let add = |key: String, title: &str, id: Option<String>| {
                let (name, icon) = if id.is_some() {
                    (format!("Add to {title}"), Playlist)
                } else {
                    (title.to_owned(), Queue)
                };
                line()
                    .key(key)
                    .role("button")
                    .focusable(true)
                    .label(&name)
                    .cursor(Cursor::Pointer)
                    .h(34.)
                    .gap(10.)
                    .px(10.)
                    .radius(7.)
                    .hover_fill(rgb(SELECT))
                    .child(self.icon(icon, NAV_INK))
                    .child(label(title, 14., INK).shrink())
                    .on_press(move |s: &mut Self, tx: &mut Tx| {
                        tx.instant();
                        s.m.dialog = None;
                        s.add_to(&s.target.clone(), id.clone())
                    })
            };
            let new = match &self.target {
                Source::Rows(_) => A::CreateSelected,
                Source::Queued(k) => A::CreateQueued(self.queue_keys(*k)),
                Source::Track(id) => A::CreateWithSongs(vec![id.clone()]),
                Source::Album(id, _) => {
                    let id = id.clone();
                    return menu
                        .absolute(left, (y as f32).clamp(4., height - 52.))
                        .child(
                            line()
                                .key("add-album")
                                .role("button")
                                .focusable(true)
                                .cursor(Cursor::Pointer)
                                .px(10.)
                                .gap(10.)
                                .radius(7.)
                                .hover_fill(rgb(SELECT))
                                .h(34.)
                                .child(self.icon(Queue, NAV_INK))
                                .child(label("Add album to queue", 14., INK))
                                .on_press(move |s: &mut Self, tx: &mut Tx| {
                                    s.m.drop_album(id.clone(), None);
                                    s.act(A::Cancel, tx)
                                }),
                        );
                }
                Source::Playlist(_) => unreachable!(),
            };
            menu = menu
                .child(add("add-queue".into(), "Add to queue", None))
                .child(item(
                    "new-from-selection",
                    "New playlist from selection",
                    Plus,
                    new,
                ));
            match self.target {
                Source::Rows(_) if self.m.current_playlist().is_some_and(|p| !p.readonly) => {
                    menu = menu.child(item(
                        "remove-tracks",
                        "Remove from playlist",
                        Trash,
                        A::RemoveSongs,
                    ))
                }
                Source::Queued(k) if !self.pending_selection(k).is_empty() => {
                    menu = menu.child(item(
                        "remove-tracks",
                        "Remove from queue",
                        Trash,
                        A::RemoveQueued(self.pending_selection(k)),
                    ))
                }
                _ => (),
            }
            let mut lists = col()
                .key("add-list")
                .max_h(180.)
                .scroll(ScrollSpec::default());
            for (i, p) in self
                .m
                .entries
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.readonly)
            {
                lists = lists.child(add(format!("append-{i}"), &p.name, Some(p.id.clone())));
            }
            if self.m.entries.iter().any(|p| !p.readonly) {
                menu = menu
                    .child(popovers::divider())
                    .child(weight("Add to playlist", 12., DIM, 520.).px(10.).py(5.))
                    .child(lists.scroll_bar_styled(bar_style()))
            }
        }
        if y as f32 + HEIGHT + 4. > height {
            menu.pin(
                Some(left),
                None,
                None,
                Some((height - y as f32).clamp(4., height - HEIGHT - 4.)),
            )
        } else {
            menu.absolute(left, y as f32)
        }
    }
}
