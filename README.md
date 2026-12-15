# muswag for Rune

A native Rust music player for Subsonic servers. [Rune](https://github.com/anomalyco/rune) draws the desktop, SQLite stores the local library and mpv plays the original streams. No JavaScript runtime or development server is needed.

## Run

Install stable Rust, the platform's native build tools and mpv. On macOS, install the Xcode command line tools and run `brew install mpv`. The Linux build dependencies are listed in [CI](.github/workflows/rust.yml).

```sh
cargo run --locked --release -p muswag
```

On macOS, create a local preview app after building the release executable.

```sh
cargo build --locked --release -p muswag
cargo run --locked --release -p muswag --example bundle_macos
open 'target/release/muswag Rune.app'
```

The Rune preview has its own bundle identifier and can run alongside the GPUI preview. Keep the signed app installed until native releases and updates are available.

## First launch

The Rune profile lives in `muswag/rune` under the OS configuration directory. On first launch, Rune looks for a signed login in the GPUI profile at `muswag/native/muswag.db`. If that file does not exist, it checks the Electron profile at `muswag/library.db`. A signed-out GPUI profile stays signed out. Rune copies only the server URL, username, salt and token, then fetches the library and playlists from the server. If no login is available, enter the server URL, username and password. LMS uses an API key in the password field.

Finish syncing pending edits in the old app before switching. Local playlist edits, queue, playback position, preferences and artwork from the old installation stay there. Signing out of Rune clears its saved session and library. It will never automatically reimport the login into that profile.

For an isolated development profile, set `MUSWAG_HOME` to a new directory. This disables automatic login import unless `MUSWAG_IMPORT_DB` also points to a source database. A separate local profile still uses the real server. Playlist edits affect that account.

## Controls

- Click Title, Artist or Album to sort. Type in Songs to jump to a prefix. Double-click or press Enter to play. Space pauses or resumes.
- Use Shift and Command or Ctrl for selection. Drag songs into a sidebar playlist or the queue. Command or Ctrl with Enter adds the selection to the queue.
- Use Command or Ctrl with F for search, N for a playlist, R for sync and comma for settings. Tab cycles form fields and Escape closes a dialog.
- The server button opens account, theme, sync and playback settings. Set a custom mpv path or audio device there. The environment overrides are `MUSWAG_MPV` and `MUSWAG_AUDIO_DEVICE`.
- After an interrupted playlist write, review pending edits in server settings. Retry checks the server first. **Use server** discards the local edit.

## Preview limits

Sync refreshes the full catalog and publishes it in one transaction. Local browsing works while offline. Streaming requires the server. Search uses accent-insensitive matching and ordered character matching. Playlist conflicts use explicit review and a single pending edit per playlist. The preview uses Rune text fields and has a smaller set of menus and drag interactions than the Electron app. Signed installers, stable and nightly updates, and desktop verification on Windows and Linux remain open.

See [the development notes](AGENTS.md) for tests and release requirements.
