use super::*;
use rune::Shortcut;
use std::sync::LazyLock;

struct Command {
    title: &'static str,
    key: Shortcut,
    hint: String,
}

impl Command {
    fn new(title: &'static str, binding: &str) -> Self {
        let key: Shortcut = binding.parse().unwrap();
        let hint = format!("{} · {}", title.trim_end_matches('…'), key.menu_display());
        Self { title, key, hint }
    }
}

fn command(action: &A) -> Option<&'static Command> {
    // Parse once per command, even when the button is rendered every frame.
    macro_rules! bind {
        ($title:literal, $key:literal) => {{
            static CMD: LazyLock<Command> = LazyLock::new(|| Command::new($title, $key));
            &*CMD
        }};
    }
    Some(match action {
        A::Create => bind!("New playlist…", "mod+n"),
        A::SyncLibrary => bind!("Sync library", "mod+r"),
        A::RefreshPersonal => bind!("Refresh page", "mod+shift+r"),
        A::ReloadPlaylists => bind!("Refresh playlists", "mod+shift+p"),
        A::FocusSearch => bind!("Find music", "mod+f"),
        A::Settings(Section::General) => bind!("Settings…", "mod+comma"),
        A::UndoRemoval => bind!("Undo removal", "mod+z"),
        _ => return None,
    })
}

pub(super) fn hint(a: &A) -> Option<&'static str> {
    Some(match a {
        A::Back if cfg!(target_os = "macos") => "Go back · ⌥←",
        A::Forward if cfg!(target_os = "macos") => "Go forward · ⌥→",
        A::Back => "Go back · Alt+←",
        A::Forward => "Go forward · Alt+→",
        A::Edit(_) => "Edit playlist",
        A::Delete(_) => "Delete playlist",
        A::Settings(Section::ServerSync) => "Server and sync settings",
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
        _ => &command(a)?.hint,
    })
}

pub(super) fn menus(mut app: App<Music>) -> App<Music> {
    use rune::MenuItem;
    for (menu, action) in [
        ("Library", A::Create),
        ("Library", A::SyncLibrary),
        ("Library", A::RefreshPersonal),
        ("Library", A::ReloadPlaylists),
        ("Edit", A::FocusSearch),
        ("Library", A::Settings(Section::General)),
    ] {
        let cmd = command(&action).expect("menu command");
        let settings = matches!(action, A::Settings(_));
        let item = MenuItem::with_action(cmd.title, move |s: &mut Music, tx| {
            if s.m.dialog.is_none() && s.m.settings.is_none() {
                s.act(action.clone(), tx);
            }
        })
        .key_equivalent(cmd.key.clone());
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
