use super::*;
use gpui::{Menu, MenuItem as Entry, OsAction};
use gpui_kit::base::input;

gpui::actions!(
    muswag,
    [
        Quit,
        ZoomIn,
        ZoomOut,
        ActualSize,
        FullScreen,
        Minimize,
        ZoomWindow,
        FindMusic,
        NewPlaylist,
        SyncLibrary,
        Settings
    ]
);

pub(super) fn install(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    macro_rules! bind {
        ($key:literal) => {
            if cfg!(target_os = "macos") {
                concat!("cmd-", $key)
            } else {
                concat!("ctrl-", $key)
            }
        };
    }
    cx.bind_keys([
        gpui::KeyBinding::new(bind!("q"), Quit, None),
        gpui::KeyBinding::new(bind!("="), ZoomIn, None),
        gpui::KeyBinding::new(bind!("+"), ZoomIn, None),
        gpui::KeyBinding::new(bind!("shift-="), ZoomIn, None),
        gpui::KeyBinding::new(bind!("-"), ZoomOut, None),
        gpui::KeyBinding::new(bind!("0"), ActualSize, None),
        gpui::KeyBinding::new(bind!("f"), FindMusic, None),
        gpui::KeyBinding::new(bind!("n"), NewPlaylist, None),
        gpui::KeyBinding::new(bind!("r"), SyncLibrary, None),
        gpui::KeyBinding::new(bind!(","), Settings, None),
    ]);
    cx.set_menus([
        Menu::new("muswag").items([
            Entry::action("Settings…", Settings),
            Entry::separator(),
            Entry::action("Quit muswag", Quit),
        ]),
        Menu::new("Library").items([
            Entry::action("New playlist…", NewPlaylist),
            Entry::action("Sync library", SyncLibrary),
        ]),
        Menu::new("Edit").items([
            Entry::os_action("Undo", input::Undo, OsAction::Undo),
            Entry::os_action("Redo", input::Redo, OsAction::Redo),
            Entry::separator(),
            Entry::os_action("Cut", input::Cut, OsAction::Cut),
            Entry::os_action("Copy", input::Copy, OsAction::Copy),
            Entry::os_action("Paste", input::Paste, OsAction::Paste),
            Entry::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            Entry::separator(),
            Entry::action("Find music", FindMusic),
        ]),
        Menu::new("View").items([
            Entry::action("Actual Size", ActualSize),
            Entry::action("Zoom In", ZoomIn),
            Entry::action("Zoom Out", ZoomOut),
            Entry::separator(),
            Entry::action("Toggle Full Screen", FullScreen),
        ]),
        Menu::new("Window").items([
            Entry::action("Minimize", Minimize),
            Entry::action("Zoom", ZoomWindow),
        ]),
    ]);
}
impl Music {
    pub(super) fn commands(&self, root: Div, cx: &Ctx) -> Div {
        root.on_action(cx.listener(|s, _: &ZoomIn, _, cx| {
            s.m.change_zoom(1);
            cx.notify()
        }))
        .on_action(cx.listener(|s, _: &ZoomOut, _, cx| {
            s.m.change_zoom(-1);
            cx.notify()
        }))
        .on_action(cx.listener(|s, _: &ActualSize, _, cx| {
            s.m.change_zoom(0);
            cx.notify()
        }))
        .on_action(|_: &Minimize, w, _| w.minimize_window())
        .on_action(|_: &FullScreen, w, _| w.toggle_fullscreen())
        .on_action(|_: &ZoomWindow, w, _| w.zoom_window())
        .when(self.m.dialog.is_none(), |v| {
            v.on_action(cx.listener(|s, _: &FindMusic, w, cx| s.action(A::FocusSearch, w, cx)))
                .on_action(cx.listener(|s, _: &NewPlaylist, w, cx| s.action(A::Create, w, cx)))
                .on_action(cx.listener(|s, _: &Settings, w, cx| s.action(A::Settings, w, cx)))
                .on_action(cx.listener(|s, _: &SyncLibrary, w, cx| s.action(A::SyncLibrary, w, cx)))
                .on_action(cx.listener(|s, _: &input::SelectAll, _, cx| {
                    if !s.queue_key("a", false, true) {
                        s.m.key("a", false, true);
                    }
                    cx.notify()
                }))
        })
    }
}
pub(super) struct Hint(pub &'static str);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.0, 12., INK)
            .px_2()
            .py_1()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(TRACK))
            .rounded_md()
            .shadow_md()
    }
}
pub(super) fn hint(a: &A) -> Option<&'static str> {
    Some(match a {
        A::Back => "Go back",
        A::Forward => "Go forward",
        A::Create => "New playlist",
        A::ReloadPlaylists => "Refresh playlists",
        A::Edit(_) => "Edit playlist",
        A::Delete(_) => "Delete playlist",
        A::SyncSettings => "Library sync settings",
        A::ClearSearch => "Clear search",
        A::AlbumMenu => "Album display options",
        A::ShowQueue => "Show or hide queue",
        A::Shuffle => "Toggle shuffle",
        A::Previous => "Previous track",
        A::Toggle => "Play or pause",
        A::Next => "Next track",
        A::Mute => "Mute or unmute",
        A::RemoveQueued(_) => "Remove from queue",
        _ => return None,
    })
}
