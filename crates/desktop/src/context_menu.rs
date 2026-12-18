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
        let mut menu = col()
            .key("context-menu")
            .w(246.)
            .max_h(330.)
            .padding(6.)
            .gap(3.)
            .radius(10.)
            .fill(rgb(PANEL))
            .border(1., rgb(TRACK))
            .modal_tx(false, |s: &mut Self, tx| s.act(A::Cancel, tx));
        let item = |id, name, a| click(id, a).h(32.).px(10.).child(label(name, 14., INK));
        if let Source::Playlist(id) = &self.target {
            if self.m.entries.iter().any(|p| &p.id == id && !p.readonly) {
                menu = menu
                    .child(item("edit-list", "Edit playlist", A::Edit(id.clone())))
                    .child(item(
                        "delete-list",
                        "Delete playlist",
                        A::Delete(id.clone()),
                    ));
            }
            menu = menu.child(item("new", "New playlist", A::Create));
        } else {
            let add = |key: String, title: &str, id: Option<String>| {
                line()
                    .key(key)
                    .h(32.)
                    .px(10.)
                    .radius(6.)
                    .hover_fill(rgb(SELECT))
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
                    return menu.absolute(x as f32, y as f32).child(
                        line()
                            .key("add-album")
                            .h(32.)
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
                    new,
                ));
            match self.target {
                Source::Rows(_) if self.m.current_playlist().is_some_and(|p| !p.readonly) => {
                    menu = menu.child(item(
                        "remove-tracks",
                        "Remove from playlist",
                        A::RemoveSongs,
                    ))
                }
                Source::Queued(k) if !self.manual_selection(k).is_empty() => {
                    menu = menu.child(item(
                        "remove-tracks",
                        "Remove from queue",
                        A::RemoveQueued(self.manual_selection(k)),
                    ))
                }
                _ => (),
            }
            let mut lists = col()
                .key("add-list")
                .max_h(200.)
                .scroll(ScrollSpec::default());
            for (i, p) in self
                .m
                .entries
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.readonly)
            {
                lists = lists.child(add(
                    format!("append-{i}"),
                    &format!("Add to {}", p.name),
                    Some(p.id.clone()),
                ));
            }
            menu = menu.child(lists)
        }
        menu.absolute((x as f32).min(width - 250.), (y as f32).min(height - 336.))
    }
}
