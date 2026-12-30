use super::*;
pub(super) fn hint(a: &A) -> Option<&'static str> {
    Some(match a {
        A::UndoRemoval => {
            if cfg!(target_os = "macos") {
                "Undo removal · ⌘Z"
            } else {
                "Undo removal · Ctrl+Z"
            }
        }
        A::Back if cfg!(target_os = "macos") => "Go back · ⌥←",
        A::Forward if cfg!(target_os = "macos") => "Go forward · ⌥→",
        A::Back => "Go back · Alt+←",
        A::Forward => "Go forward · Alt+→",
        A::Create => {
            if cfg!(target_os = "macos") {
                "New playlist · ⌘N"
            } else {
                "New playlist · Ctrl+N"
            }
        }
        A::ReloadPlaylists => {
            if cfg!(target_os = "macos") {
                "Refresh playlists · ⇧⌘P"
            } else {
                "Refresh playlists · Ctrl+Shift+P"
            }
        }
        A::Edit(_) => "Edit playlist",
        A::Delete(_) => "Delete playlist",
        A::Settings(Section::ServerSync) => "Server and sync settings",
        A::Settings(Section::General) => {
            if cfg!(target_os = "macos") {
                "Settings · ⌘,"
            } else {
                "Settings · Ctrl+,"
            }
        }
        A::SyncLibrary => {
            if cfg!(target_os = "macos") {
                "Sync library · ⌘R"
            } else {
                "Sync library · Ctrl+R"
            }
        }
        A::RefreshPersonal => {
            if cfg!(target_os = "macos") {
                "Refresh page · ⇧⌘R"
            } else {
                "Refresh page · Ctrl+Shift+R"
            }
        }
        A::ClearSearch => "Clear search",
        A::AlbumMenu => "Album display options",
        A::ShowQueue => "Show or hide queue",
        A::PlaySource => "Play",
        A::PlayAlbum(..) => "Play album",
        A::ShuffleSource => "Play in shuffle mode",
        A::Shuffle => "Toggle shuffle for the current queue",
        A::Previous => "Previous track",
        A::Toggle => "Play or pause · Space",
        A::Next => "Next track",
        A::VolumeMenu => "Volume",
        A::Mute => "Mute or unmute",
        A::RemoveQueued(_) => "Remove from queue",
        A::ClearQueue => "Clear manually queued tracks",
        _ => return None,
    })
}

pub(super) fn menus(mut app: App<Music>) -> App<Music> {
    use rune::MenuItem;
    for (menu, title, key, action) in [
        ("Library", "New playlist…", "mod+n", A::Create),
        ("Library", "Sync library", "mod+r", A::SyncLibrary),
        ("Library", "Refresh page", "mod+shift+r", A::RefreshPersonal),
        (
            "Library",
            "Refresh playlists",
            "mod+shift+p",
            A::ReloadPlaylists,
        ),
        ("Edit", "Find music", "mod+f", A::FocusSearch),
        (
            "Library",
            "Settings…",
            "mod+comma",
            A::Settings(Section::General),
        ),
    ] {
        let settings = matches!(action, A::Settings(_));
        let item = MenuItem::with_action(title, move |s: &mut Music, tx| {
            if s.m.dialog.is_none() && s.m.settings.is_none() {
                s.act(action.clone(), tx);
            }
        })
        .key_equivalent(key.parse().unwrap());
        app = app.menu_item(if cfg!(target_os = "macos") && settings {
            item
        } else {
            item.menu(menu)
        });
    }
    for (title, key, step) in [
        ("Actual Size", "mod+0", 0),
        ("Zoom In", "mod+equal", 1),
        ("Zoom Out", "mod+minus", -1),
    ] {
        app = app.menu_item(
            MenuItem::with_action(title, move |s: &mut Music, tx| {
                tx.instant();
                s.m.change_zoom(step)
            })
            .menu("View")
            .key_equivalent(key.parse().unwrap()),
        );
    }
    if !cfg!(target_os = "macos") {
        app = app.menu_item(MenuItem::new("Minimize", |_, tx| tx.minimize()).menu("Window"));
    }
    app.menu_item(MenuItem::new("Toggle Full Screen", |_, tx| tx.toggle_full_screen()).menu("View"))
        .menu_item(MenuItem::new("Zoom", |_, tx| tx.toggle_maximized()).menu("Window"))
}
