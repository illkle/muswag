# muswag

A native Rust music player for Subsonic servers. GPUI draws the desktop with GPUI Kit controls, SQLite stores the local library and mpv plays the original streams. No JavaScript runtime or development server is needed.

## Run

Install stable Rust, the platform's native build tools and mpv. On macOS, install the Xcode command line tools and run `brew install mpv`. The Linux build dependencies are listed in [CI](.github/workflows/rust.yml).

```sh
cargo run --locked --release -p muswag
```

On macOS, create a local preview app after building the release executable.

```sh
cargo build --locked --release -p muswag
cargo run --locked --release -p muswag --example bundle_macos
open target/release/muswag.app
```

The preview has a separate bundle identifier. Keep the signed app installed until native releases and updates are available.

## First launch

The native profile lives in the `muswag/native` directory under the OS configuration directory. On first launch only, muswag looks for a signed login in the previous installation's `muswag/library.db`. It reads the server URL, username, salt and token, then fetches the library and playlists from the server. If no login is available, enter the server URL, username and password. LMS uses an API key in the password field.

Finish syncing pending edits in the old app before switching. Local playlist edits, queue, playback position, preferences and artwork from the old installation stay there. Signing out of the native app clears its saved session and library. It will never automatically reimport the login into that profile.

For an isolated development profile, set `MUSWAG_HOME` to a new directory. This disables automatic login import unless `MUSWAG_IMPORT_DB` also points to a source database. A separate local profile still uses the real server. Playlist edits affect that account.

## Controls

- Click Title, Artist or Album to sort. Type in Songs to jump to a prefix. Double-click or press Enter to play. Space pauses or resumes.
- Use Shift and Command or Ctrl for selection. Drag songs, album covers or the current track into a sidebar playlist or the queue. Command or Ctrl with Enter adds the selection to the queue.
- Drag selected songs within a playlist to reorder them. The line marks where they will land. Right-click or press Delete to remove them. Drag individual tracks in **Next in queue** to reorder the queue. Escape cancels a drag.
- Use Command or Ctrl with F for search, N for a playlist, R for sync and comma for settings. Tab cycles form fields and Escape closes a dialog.
- In Albums, open the sort menu to switch between year, artist and recently added or change cover size. Click a credit to open that artist, or click the current title or cover to open the album.
- Click the server name to open the account menu. The gear beside **Sync library** controls the refresh interval. New profiles sync on first launch and default to a week between automatic refreshes. Use **Sync library** to refresh immediately.
- Open **Playback engine** to check mpv, choose a binary or set an audio device. The app checks for mpv 0.38 or newer. `MUSWAG_MPV_PATH` (or `MUSWAG_MPV`) and `MUSWAG_AUDIO_DEVICE` override the saved choices.
- After an interrupted playlist write, review pending edits in server settings. Retry checks the server first. **Use server** discards the local edit.

## Preview limits

Sync refreshes the full catalog and publishes it in one transaction. Local browsing works while offline. Streaming requires the server. Search uses accent-insensitive matching and ordered character matching. Playlist conflicts use explicit review and a single pending edit per playlist. The preview still has a smaller set of context menus and drag interactions. Signed installers, stable and nightly updates, and desktop verification on Windows and Linux remain open.

See [the development notes](AGENTS.md) for tests and release requirements.
