use super::*;

#[derive(Clone)]
pub(super) enum Target {
    Library,
    Queued(u64),
    Track(String),
}

impl Music {
    pub(super) fn library_menu(
        &mut self,
        i: usize,
        e: &gpui::MouseDownEvent,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        if !self.m.selected.rows.contains(&i) {
            self.m.selected.select(i, false, false);
        }
        self.queue_selection.clear();
        self.open_menu(Target::Library, e, w, cx)
    }
    pub(super) fn open_menu(
        &mut self,
        target: Target,
        e: &gpui::MouseDownEvent,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        self.focus.focus(w, cx);
        self.menu_target = target;
        self.m.dialog = Some(Dialog::TrackMenu(
            logical(e.position.x) as i32,
            logical(e.position.y) as i32,
        ));
        cx.stop_propagation();
        cx.notify();
    }
    fn add_target(&mut self, playlist: Option<String>) {
        self.m.dialog = None;
        match &self.menu_target {
            Target::Library => self.m.act(playlist.map_or(A::Add, A::Append)),
            Target::Track(id) => self.m.drop_song(id.clone(), playlist),
            Target::Queued(key) => {
                let keys = self.queue_keys(*key);
                if let Some(id) = playlist {
                    self.m.append_queued(keys, id)
                } else {
                    self.m.enqueue_queued(keys)
                }
            }
        }
    }
    pub(super) fn track_menu(&self, x: i32, y: i32, w: &Window, cx: &Ctx) -> Div {
        let bounds = w.viewport_size();
        let count = match &self.menu_target {
            Target::Library => self.m.selected.rows.len(),
            Target::Queued(key) => self.queue_keys(*key).len(),
            Target::Track(_) => 1,
        };
        let kind = match (
            matches!(self.menu_target, Target::Library) && self.m.view == View::Albums,
            count,
        ) {
            (true, 1) => "album",
            (true, _) => "albums",
            (false, 1) => "song",
            _ => "songs",
        };
        let editable = self.m.entries.iter().filter(|p| !p.readonly).count();
        let height = 154. + editable.clamp(1, 6) as f32 * 32.;
        let mut menu = stack()
            .id("track-menu")
            .absolute()
            .left(px((x as f32).min(logical(bounds.width) - 242.).max(0.)))
            .top(px((y as f32).min(logical(bounds.height) - height).max(0.)))
            .w(px(236.))
            .p_1()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(9.))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.m.act(A::Cancel);
                cx.notify()
            }));
        let item = |id: gpui::ElementId, icon, name: &str| {
            line()
                .id(id)
                .test_support()
                .role(gpui::Role::Button)
                .aria_label(name.to_owned())
                .tab_index(0)
                .cursor_pointer()
                .rounded(px(6.))
                .hover(|v| v.bg(rgb(SELECT)))
                .focus_visible(|v| v.bg(rgb(SELECT)))
                .h(px(32.))
                .flex_shrink_0()
                .px_2()
                .gap_2()
                .child(self.icon(icon, INK))
                .child(label(name, 14., INK).flex_1())
        };
        menu = menu.child(
            label(format!("Add {count} {kind} to"), 12., DIM)
                .h(px(26.))
                .px_2()
                .pt_1(),
        );
        let mut list = stack()
            .id("playlist-picker")
            .max_h(px(192.))
            .overflow_y_scroll();
        if editable == 0 {
            list = list.child(
                label("No editable playlists", 14., DIM)
                    .h(px(32.))
                    .px_2()
                    .pt_1(),
            );
        }
        for (i, p) in self
            .m
            .entries
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.readonly)
        {
            let id = p.id.clone();
            list = list.child(
                item(("append", i).into(), Playlist, &p.name).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.add_target(Some(id.clone()));
                        cx.notify()
                    },
                )),
            );
        }
        menu = menu
            .child(list)
            .child(div().h(px(1.)).bg(rgb(BORDER)).my_1())
            .child(
                item("new-from-selection".into(), Plus, "New playlist…").on_click(cx.listener(
                    |s, _, w, cx| {
                        let create = match &s.menu_target {
                            Target::Library => A::CreateSelected,
                            Target::Queued(k) => A::CreateQueued(s.queue_keys(*k)),
                            Target::Track(id) => A::CreateWithSongs(vec![id.clone()]),
                        };
                        s.action(create, w, cx)
                    },
                )),
            )
            .child(
                item("add-queue".into(), Queue, "Add to queue").on_click(cx.listener(
                    |s, _, _, cx| {
                        s.add_target(None);
                        cx.notify()
                    },
                )),
            );
        let remove = match self.menu_target {
            Target::Queued(k) => {
                let keys = self.manual_selection(k);
                (!keys.is_empty()).then_some(("Remove from queue", A::RemoveQueued(keys)))
            }
            Target::Library if self.m.current_playlist().is_some_and(|p| !p.readonly) => {
                Some(("Remove from playlist", A::RemoveSongs))
            }
            _ => None,
        };
        if let Some((name, a)) = remove {
            menu = menu.child(
                click(cx, "remove-tracks", a)
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .child(self.icon(Trash, 0xffaaaa))
                    .child(label(name, 14., 0xffaaaa)),
            );
        }
        div().absolute().inset_0().occlude().child(menu)
    }
}

impl Music {
    pub(super) fn open_sidebar_menu(
        &mut self,
        playlist: Option<String>,
        e: &gpui::MouseDownEvent,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        self.focus.focus(w, cx);
        self.sidebar_target = playlist;
        self.m.dialog = Some(Dialog::SidebarMenu(
            logical(e.position.x) as i32,
            logical(e.position.y) as i32,
        ));
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn sidebar_menu(&self, x: i32, y: i32, w: &Window, cx: &Ctx) -> Div {
        let row = |id: &'static str, action, icon, name: &'static str, color| {
            click(cx, id, action)
                .h(px(32.))
                .gap_2()
                .px_2()
                .child(self.icon(icon, color))
                .child(label(name, 14., color))
        };
        let mut menu = stack()
            .id("sidebar-menu")
            .absolute()
            .left(px(x as f32))
            .top(px((y as f32).min(logical(w.viewport_size().height) - 84.)))
            .w(px(180.))
            .p_1()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(9.))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.m.act(A::Cancel);
                cx.notify()
            }));
        if let Some(id) = &self.sidebar_target {
            menu = menu
                .child(row(
                    "edit",
                    A::Edit(id.clone()),
                    PencilSimple,
                    "Edit details",
                    INK,
                ))
                .child(row(
                    "delete",
                    A::Delete(id.clone()),
                    Trash,
                    "Delete",
                    0xffaaaa,
                ));
        } else {
            menu = menu.child(row("new", A::Create, Plus, "New playlist", INK));
        }
        div().absolute().inset_0().occlude().child(menu)
    }
}
