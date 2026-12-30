use super::*;
use muswag_library::Kind;

mod playlists;
pub(super) use playlists::PlaylistMenu;

const MENU_WIDTH: f32 = 292.;
const SUB_WIDTH: f32 = 260.;
const ITEM_HEIGHT: f32 = 34.;

#[derive(Clone)]
pub(super) enum Target {
    Source(Source),
    // Keep the actual result even if the index refreshes while the menu is open.
    Hit {
        item: Rc<Item>,
        index: usize,
        quick: bool,
    },
}

impl From<Source> for Target {
    fn from(source: Source) -> Self {
        Self::Source(source)
    }
}

impl Target {
    pub(super) fn hit(item: &Item, index: usize, quick: bool) -> Self {
        Self::Hit {
            item: Rc::new(item.clone()),
            index,
            quick,
        }
    }

    pub(super) fn quick(&self) -> bool {
        matches!(self, Self::Hit { quick: true, .. })
    }

    fn item<'a>(&'a self, m: &'a Model<Pixels>) -> Option<&'a Item> {
        match self {
            Self::Hit { item, .. } => Some(item),
            Self::Source(source) => match source {
                Source::Rows(i) => m.item(*i),
                Source::Track(id) => m.now.as_ref().filter(|it| it.id == *id),
                Source::Queued(key) => m.now.as_ref().filter(|it| it.key == *key).or_else(|| {
                    m.queue_keys
                        .iter()
                        .position(|k| k == key)
                        .and_then(|i| m.queue_item(i))
                }),
                Source::Album(id, Some(i)) => m.item(*i).filter(|it| it.id == *id),
                Source::Album(id, None) => m
                    .home
                    .iter()
                    .flatten()
                    .chain(m.releases.values())
                    .chain(m.detail.iter())
                    .find(|it| it.id == *id),
                Source::Playlist(_) => None,
            },
        }
    }

    fn media(&self) -> Option<Media> {
        match self {
            Self::Source(Source::Album(..)) => Some(Media::Album),
            Self::Source(Source::Playlist(_)) => None,
            Self::Source(_) => Some(Media::Song),
            Self::Hit { item, .. } => match item.search_kind? {
                Kind::Song => Some(Media::Song),
                Kind::Artist => Some(Media::Artist),
                Kind::Album => Some(Media::Album),
                Kind::Playlist => None,
            },
        }
    }
}

enum Command {
    Act(A),
    Next,
    Enqueue,
    Playlists { left: bool },
}

impl Music {
    fn menu_selection(&self) -> Option<(Target, String)> {
        let m = &self.m;
        if m.search.focused {
            let i = m.search.cursor.filter(|_| m.search.current())?;
            let hit = m.search.hits.get(i)?;
            return Some((Target::hit(&hit.item, i, true), format!("hit-{i}")));
        }
        if self.queue_selection.focused {
            let key = self.queue_selection.selected.cursor.filter(|&k| {
                m.now.as_ref().is_some_and(|it| it.key == k) || m.queue_keys.contains(&k)
            })?;
            return Some((Source::Queued(key).into(), format!("q-{key}")));
        }
        let i = m.selected.cursor.unwrap_or(0);
        let item = m.item(i)?;
        if m.view.tile_grid() {
            Some((
                Source::Album(item.id.clone(), Some(i)).into(),
                format!("tile-{i}"),
            ))
        } else if m.view.is_search() {
            Some((Target::hit(item, i, false), format!("row-{i}")))
        } else {
            Some((Source::Rows(i).into(), format!("row-{i}")))
        }
    }

    pub(super) fn open_selected_menu(&mut self, tx: &mut Tx) -> bool {
        let Some((target, anchor)) = self.menu_selection() else {
            return false;
        };
        Self::menu_at_anchor(target, anchor, tx);
        true
    }

    fn menu_at_anchor(target: Target, anchor: String, tx: &mut Tx) {
        tx.read_presented(anchor, move |s: &mut Music, rect, tx| {
            let zoom = s.zoom.get();
            let [x, y, _, h] = rect.map_or(
                [(s.layout.get().nav + 60.) * zoom, 180. * zoom, 0., 0.],
                |(rect, _)| rect,
            );
            s.open_menu(
                target,
                rune::PointerPress {
                    x: x + 12. * zoom,
                    y: y + h,
                },
                tx,
            );
            if matches!(s.m.dialog, Some(Dialog::TrackMenu(..)))
                && let Some(item) = s.target.item(&s.m)
                && !item.unavailable
            {
                tx.focus(
                    if s.multi_target() {
                        "play-next"
                    } else {
                        "play-item"
                    },
                    true,
                );
            }
        });
    }

    fn multi_target(&self) -> bool {
        match &self.target {
            Target::Source(Source::Rows(_) | Source::Album(_, Some(_))) => {
                self.m.selected.rows.len() > 1
            }
            Target::Source(Source::Queued(key)) => {
                self.queue_selection.contains(*key)
                    && self.queue_selection.count(self.m.queue_tail) > 1
            }
            _ => false,
        }
    }

    pub(super) fn open_menu(
        &mut self,
        source: impl Into<Target>,
        p: rune::PointerPress,
        tx: &mut Tx,
    ) {
        let target = source.into();
        if let Target::Source(Source::Rows(i)) = &target
            && self.m.item(*i).is_some_and(|it| it.unavailable)
            && !self.m.current_playlist().is_some_and(|p| !p.readonly)
        {
            return;
        }
        self.credit_menu = None;
        self.playlist_menu = None;
        tx.instant();
        let sidebar = matches!(target, Target::Source(Source::Playlist(_)));
        match &target {
            Target::Source(Source::Playlist(id)) => {
                if !self.m.entries.iter().any(|p| &p.id == id && !p.readonly) {
                    return;
                }
            }
            Target::Source(Source::Queued(key)) => {
                self.focus_queue();
                if !self.queue_selection.contains(*key) {
                    self.select_queue(*key, rune::Mods::default());
                }
            }
            Target::Source(Source::Rows(i) | Source::Album(_, Some(i))) => {
                self.queue_selection.clear();
                if !self.m.selected.rows.contains(i) {
                    self.m.selected.select(*i, false, false)
                }
            }
            Target::Hit { item, index, quick } => {
                let same = |it: &Item| it.search_kind == item.search_kind && it.id == item.id;
                if *quick {
                    if !self.m.search.current()
                        || !self
                            .m
                            .search
                            .hits
                            .get(*index)
                            .is_some_and(|hit| same(&hit.item))
                    {
                        return;
                    }
                    self.m.search.cursor = Some(*index);
                } else if self.m.item(*index).is_some_and(same) {
                    self.m.selected.select(*index, false, false);
                } else {
                    return;
                }
                self.queue_selection.clear();
            }
            _ => self.queue_selection.clear(),
        }
        self.refresh_library();
        tx.blur();
        let (x, y) = (
            (p.x / self.zoom.get()) as i32,
            (p.y / self.zoom.get()) as i32,
        );
        self.m.dialog = Some(if sidebar {
            Dialog::SidebarMenu(x, y)
        } else {
            Dialog::TrackMenu(x, y)
        });
        self.target = target;
        if self.target.quick() {
            self.m.search.focused = true;
        }
    }

    pub(super) fn close_menu(&mut self, tx: &mut Tx) {
        self.m.dialog = None;
        self.playlist_menu = None;
        if self.target.quick() {
            self.m.search.focused = true;
            tx.focus("search", false);
        } else {
            tx.blur();
        }
        tx.instant();
    }

    fn send_to(&mut self, list: Option<String>, gap: QueueGap, tx: &mut Tx) {
        match self.target.clone() {
            Target::Hit { item, .. } => self.m.add_result(&item, list, gap),
            Target::Source(source) if gap == QueueGap::Next => self.queue_drop(&source, gap),
            Target::Source(source) => self.add_to(&source, list),
        }
        self.close_menu(tx);
        self.refresh_library();
    }

    fn new_playlist_action(&self) -> A {
        match &self.target {
            Target::Hit { item, .. } => self
                .target
                .media()
                .map_or(A::Create, |kind| A::CreateWithMedia(kind, item.id.clone())),
            Target::Source(source) => match source {
                Source::Queued(k) => A::CreateQueued(self.queue_keys(*k)),
                Source::Track(id) => A::CreateWithSongs(vec![id.clone()]),
                Source::Album(id, None) => A::CreateWithMedia(Media::Album, id.clone()),
                Source::Album(_, Some(_)) | Source::Rows(_) => A::CreateSelected,
                Source::Playlist(_) => A::Create,
            },
        }
    }

    pub(super) fn more_button(&self, key: String, source: impl Into<Target>) -> El {
        let target = source.into();
        let mut button = line()
            .key(key.clone())
            .role("button")
            .focusable(true)
            .press_on_return()
            .label("More actions")
            .help("More actions · Shift+F10")
            .preserve_focus_on_press(true)
            .cursor(Cursor::Pointer)
            .size(32., 32.)
            .radius(8.)
            .hover_fill(rgb(TRACK))
            .center()
            .gap(3.)
            .group_opacity(0., 1.);
        for _ in 0..3 {
            button = button.child(el().size(4., 4.).radius(2.).fill(rgb(INK)));
        }
        button.on_press(move |s: &mut Music, tx: &mut Tx| {
            if let Some(p) = tx.press_point() {
                s.open_menu(
                    target.clone(),
                    rune::PointerPress {
                        x: p.window_x,
                        y: p.window_y,
                    },
                    tx,
                );
            } else {
                Self::menu_at_anchor(target.clone(), key.clone(), tx);
            }
        })
    }

    fn command(&self, key: &'static str, title: &str, icon: Icon, command: Command) -> El {
        let color = if matches!(key, "delete-list" | "remove-tracks" | "clear-upcoming") {
            theme::DANGER
        } else {
            INK
        };
        let mut entry = line()
            .key(key)
            .role("menuitem")
            .focusable(true)
            .press_on_return()
            .label(title)
            .cursor(Cursor::Pointer)
            .h(ITEM_HEIGHT)
            .gap(10.)
            .px(10.)
            .radius(7.)
            .hover_fill(rgb(SELECT))
            .child(self.icon(icon, color))
            .child(label(title, 14., color).min_w(0.).grow(1.).shrink());
        if let Command::Playlists { left } = command {
            entry = entry
                .on_hover_change(|s: &mut Music, over, tx| {
                    if over {
                        s.open_playlists(tx);
                    }
                })
                .child(self.icon_at(if left { CaretLeftFill } else { CaretRightFill }, DIM, 12.));
            if self.playlist_menu.is_some() {
                entry = entry.fill(rgb(SELECT));
            }
        } else if self.playlist_menu.is_some() && key != "new-from-selection" {
            // Allow diagonal pointer travel from the trigger into the submenu.
            entry = entry
                .hover_delays(
                    std::time::Duration::from_millis(250),
                    std::time::Duration::ZERO,
                )
                .on_hover_change(move |s: &mut Music, over, tx| {
                    if over && s.playlist_menu.take().is_some() {
                        tx.instant();
                        tx.focus(key, false);
                    }
                });
        }
        if let Some(hint) = self.command_hint(key) {
            entry = if key == "add-album" && self.multi_target() {
                entry.help(format!("{title} · {hint}"))
            } else {
                entry.child(label(hint, 11., DIM))
            };
        }
        entry.on_press(move |s: &mut Music, tx: &mut Tx| match &command {
            Command::Next => s.send_to(None, QueueGap::Next, tx),
            Command::Enqueue => s.send_to(None, QueueGap::Enqueue, tx),
            Command::Playlists { .. } => s.open_playlists(tx),
            Command::Act(action) => s.act(action.clone(), tx),
        })
    }

    fn command_hint(&self, key: &str) -> Option<&'static str> {
        match (&self.target, key) {
            (_, "remove-tracks") => Some(if cfg!(target_os = "macos") {
                "⌫"
            } else {
                "Delete"
            }),
            (Target::Source(Source::Queued(key)), "play-item")
                if self.m.now.as_ref().is_some_and(|it| it.key == *key) =>
            {
                Some("Space")
            }
            (Target::Source(Source::Rows(_) | Source::Queued(_)), "play-item") => Some("Enter"),
            (
                Target::Source(Source::Rows(_) | Source::Queued(_) | Source::Album(_, Some(_))),
                "add-queue" | "add-album",
            )
            | (Target::Hit { .. }, "add-queue" | "add-album") => {
                Some(if cfg!(target_os = "macos") {
                    "⇧⌘↵"
                } else {
                    "Ctrl+Shift+Enter"
                })
            }
            _ => None,
        }
    }

    fn media_commands(&self, left: bool) -> Vec<El> {
        use Command::*;
        let m = &self.m;
        let target = &self.target;
        let item = target.item(m);
        let mut rows = vec![];
        let media = target.media();
        let multi = self.multi_target();
        if !item.is_some_and(|it| it.unavailable) {
            if !multi && let Some(it) = item {
                let action = match target {
                    Target::Source(Source::Rows(i)) => A::Activate(*i),
                    Target::Source(Source::Queued(key)) if m.queue_keys.contains(key) => {
                        A::Queue(*key)
                    }
                    Target::Source(Source::Track(_) | Source::Queued(_)) => A::Toggle,
                    Target::Source(Source::Album(id, _)) => {
                        A::PlayAlbum(id.clone(), it.title.clone())
                    }
                    Target::Hit { .. } => A::PlayMedia(
                        it.hit_target().unwrap(),
                        (media == Some(Media::Song)).then(|| it.id.clone()),
                    ),
                    Target::Source(Source::Playlist(_)) => unreachable!(),
                };
                let (title, icon) = if matches!(action, A::Toggle) && m.playing {
                    ("Pause", PauseFill)
                } else {
                    ("Play", PlayFill)
                };
                rows.push(self.command("play-item", title, icon, Act(action)));
            }
            rows.push(self.command("play-next", "Play next", SkipForwardFill, Next));
            if media == Some(Media::Album) {
                let label = if multi {
                    format!("Add {} albums to queue", m.selected.rows.len())
                } else {
                    "Add album to queue".into()
                };
                rows.push(self.command("add-album", &label, Queue, Enqueue));
            } else {
                rows.push(self.command("add-queue", "Add to queue", Queue, Enqueue));
            }
            if media.is_some() {
                rows.push(self.command(
                    "add-to-playlist",
                    "Add to playlist",
                    Playlist,
                    Playlists { left },
                ));
            }
            if !multi && let Some(it) = item {
                if let Some(kind) = media {
                    let starred = m.starred(kind, &it.id);
                    let (name, icon) = if starred {
                        ("Remove from favorites", HeartFill)
                    } else {
                        ("Add to favorites", Heart)
                    };
                    rows.push(self.command(
                        "menu-favorite",
                        name,
                        icon,
                        Act(A::SetStar(kind, it.id.clone(), !starred)),
                    ));
                }
                let destination = match media {
                    Some(Media::Song) if !it.album_id.is_empty() => Some(View::Album {
                        id: it.album_id.clone(),
                        name: it.album.clone(),
                    }),
                    Some(Media::Song) => None,
                    Some(Media::Album) => Some(View::Album {
                        id: it.id.clone(),
                        name: it.title.clone(),
                    }),
                    _ => it.hit_target(),
                };
                if let Some(view) = destination.filter(|v| *v != m.view) {
                    let (name, icon) = match view {
                        View::Playlist { .. } => ("Open playlist", Playlist),
                        View::Artist { .. } => ("Go to artist", MicrophoneStage),
                        _ => ("Go to album", VinylRecord),
                    };
                    rows.push(self.command("menu-open", name, icon, Act(A::Open(view))));
                }
                if !it.artist_id.is_empty() && media != Some(Media::Artist) {
                    let id = it.artist_id.clone();
                    let name = m
                        .artists
                        .iter()
                        .find(|artist| artist.id == id)
                        .map_or_else(|| it.artist.clone(), |artist| artist.title.clone());
                    let view = View::Artist { id, name };
                    if view != m.view {
                        rows.push(self.command(
                            "menu-artist",
                            "Go to artist",
                            MicrophoneStage,
                            Act(A::Open(view)),
                        ));
                    }
                }
            }
        }
        match target {
            Target::Source(Source::Rows(_))
                if m.current_playlist().is_some_and(|p| !p.readonly) =>
            {
                rows.push(self.command(
                    "remove-tracks",
                    "Remove from playlist",
                    Trash,
                    Act(A::RemoveSongs),
                ));
            }
            Target::Source(Source::Queued(k)) => {
                let keys = self.pending_selection(*k);
                let count = keys.len();
                if !keys.is_empty() {
                    let label = if count > 1 {
                        format!("Remove {count} from queue")
                    } else {
                        "Remove from queue".into()
                    };
                    rows.push(self.command(
                        "remove-tracks",
                        &label,
                        Trash,
                        Act(A::RemoveQueued(keys)),
                    ));
                }
                let all = m.queue_keys.len() + m.queue_tail.count;
                if all > count && m.now.as_ref().is_some_and(|it| it.key == *k) {
                    rows.push(self.command(
                        "clear-upcoming",
                        &format!("Clear upcoming ({all})"),
                        Trash,
                        Act(A::RemoveQueued(QueueRows::all(&m.queue_keys, m.queue_tail))),
                    ));
                }
            }
            _ => (),
        }
        rows
    }

    pub(super) fn menu(&self, x: i32, y: i32, width: f32, height: f32) -> El {
        let sidebar = matches!(self.target, Target::Source(Source::Playlist(_)));
        let mut left = (x as f32).clamp(4., (width - MENU_WIDTH - 4.).max(4.));
        let right = width - MENU_WIDTH - left;
        let open_left = right < SUB_WIDTH + 4. && right < left;
        let rows = if let Target::Source(Source::Playlist(id)) = &self.target {
            let mut rows = vec![];
            if self.m.entries.iter().any(|p| &p.id == id && !p.readonly) {
                rows.push(self.command(
                    "edit-list",
                    "Edit playlist",
                    PencilSimple,
                    Command::Act(A::Edit(id.clone())),
                ));
                rows.push(self.command(
                    "delete-list",
                    "Delete playlist",
                    Trash,
                    Command::Act(A::Delete(id.clone())),
                ));
            }
            rows.push(self.command("new", "New playlist", Plus, Command::Act(A::Create)));
            rows
        } else {
            self.media_commands(open_left)
        };
        let h = rows.len() as f32 * (ITEM_HEIGHT + 2.) + 10.;
        let top = (y as f32).clamp(4., (height - h - 4.).max(4.));
        // Reserve room on one side before the hover, so opening the second
        // panel never displaces the pointer from the trigger.
        if !sidebar {
            left = if open_left {
                left.max(SUB_WIDTH + 4.)
            } else {
                left.min(width - MENU_WIDTH - SUB_WIDTH - 4.).max(4.)
            };
        }
        let mut menu = surface(col())
            .key("context-menu")
            .role("menu")
            .transition(rune::Transition::none())
            .absolute(left, top)
            .w(MENU_WIDTH)
            .padding(6.)
            .gap(2.)
            .modal_tx(true, |s: &mut Self, tx| s.close_menu(tx))
            .children(rows);
        if !sidebar && let Some(sub) = &self.playlist_menu {
            let dx = if open_left { -SUB_WIDTH } else { MENU_WIDTH };
            let dy = (top + 72.).min(height - playlists::MAX_HEIGHT - 4.).max(4.) - top;
            menu = menu.child(self.playlist_picker(sub).absolute(dx, dy));
        }
        menu
    }
}
