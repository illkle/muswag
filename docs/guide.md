# muswag guide

[Setup](#setup) · [Shortcuts](#shortcuts) · [Search and queue](#search-and-queue) · [Sync and offline use](#sync-and-offline-use) · [Development](#development) · [Tests](#tests) · [Packaging](#packaging)

## Setup

1. Download the [latest stable release](https://github.com/illkle/muswag/releases/latest) or a [nightly](https://github.com/illkle/muswag/releases). Choose the Apple silicon DMG or ZIP, Windows x64 Setup installer, or Linux x64 AppImage or Debian package.
2. Install mpv 0.38 or newer for playback. On macOS, use `brew install mpv`. If muswag can't find mpv, click **Choose mpv…** on first launch or open **Settings → Playback → Playback engine → Options** later.
3. Enter your server URL, username and password. For LMS, put your API key in the password field. The first sync downloads the library metadata and playlists.

**Upgrading from Electron?** Sync pending edits before quitting the old app. On first launch, muswag imports the saved login from `muswag/library.db` and fetches the library from the server. Your local edits, queue, playback position and preferences stay in the old profile. If you've already used the native preview, muswag opens that profile.

The gear at the bottom of the sidebar opens **Settings** over the library. Press Escape or click the close button to return to the same place. The arrows beside the gear sync the library without opening settings.

Stable and nightly builds check their own channel at launch and verify the signature before installing an update. A dot on the gear means an update is ready. Quit normally or choose **Settings → General → Install and restart**. Debian packages require confirmation in the system installer. On Windows, close muswag before uninstalling.

## Shortcuts

Use Command in place of Ctrl and Option in place of Alt on macOS.

| Action | Shortcut |
| --- | --- |
| Search | Ctrl+F |
| Back or forward | Alt+← or Alt+→ |
| Play the selected track | Enter |
| Pause or resume outside buttons and text fields | Space |
| Toggle the current row in a selection | Ctrl+Enter |
| Add the selection to the queue | Ctrl+Shift+Enter |
| Open the selection's menu | Shift+F10 |
| Create a playlist | Ctrl+N |
| Undo a removal from the queue or a playlist | Ctrl+Z outside text fields |
| Sync the library | Ctrl+R |
| Refresh just the current page | Ctrl+Shift+R |
| Refresh playlists | Ctrl+Shift+P |
| Open settings | Ctrl+, |
| Zoom in, out or reset | Ctrl+Plus, Ctrl+Minus or Ctrl+0 |

## Search and queue

Press Enter with no result highlighted to see all matches. Filter by Songs, Albums, Artists or Playlists. Click a song to find it in the library or use its play button to stay in search.

Search handles typos, accents, initials and Russian keyboard layout mistakes. For example, both `kino live` and `rbyj live` can find live recordings by Кино.

Right-click a track or album to choose where it goes.

- **Play next** inserts it immediately after the current track.
- **Add to queue** puts it after your other manual additions, before playback returns to the original list.
- **Add to playlist** lets you search for a writable playlist or create one. You can also drag songs onto a playlist in the sidebar.

Drag tracks to reorder them. **Clear** removes only manual additions. **Clear upcoming** in the current track's menu removes everything after it. Use **Undo** to recover a removal, even after a playlist has synced if its order is still compatible.

## Sync and offline use

Browse, search and edit playlists offline. Fully cached tracks also play offline. Open **Settings → Server & sync** to change the weekly sync interval, turn off automatic sync with **Never**, or run a **Full rescan** if the server missed a change.

**Page refresh** controls how often muswag asks for fresh details when you reopen a page. Albums, artists and Home refresh on every visit by default. The three Favorites filters share a one-minute timer. **Saved data** means a request failed and you're seeing the local copy.

### Pending changes

Playlist edits and favorites survive restarts and catalog refreshes. A dot on the sync arrows means an edit has been waiting for at least a minute. If an edit fails, review it in **Settings → Server & sync**. **Retry** sends it again. **Use server** discards your local change. For playlist conflicts, **Save as copy** keeps a separate playlist. Another client can still change a playlist during an update, so keep a copy of important edits.

### Listen sync and diagnostics

For tracks longer than 30 seconds, muswag submits a listen after half the track or four minutes of playback, whichever comes first. This happens in the background. Listen sync never asks you to resolve a conflict or holds up logout.

**Settings → Diagnostics** shows the total number of listen sync errors on this device since the last reset and the number in the last 24 hours. Each failed attempt counts once, even if a retry succeeds. Errors without a recorded time count only toward the total.

Select **View log** to open the 100 most recent errors in a separate dialog. This limit only applies to the details. Entries show the reason, current status and, when available, the local event time, request duration and track. The playback start time is separate. Press Escape to return to the counts. **Clear log** removes the entries and resets both counts without changing your listening history or retry queue.

When a request could not be sent, muswag queues it for retry. A proxy can return HTTP 502 even after the server counted the play. If the result is unknown, muswag keeps the listen locally and skips automatic resubmission to avoid a duplicate. Older profiles may have entries with no recorded cause or event time.

### Logging out

Open **Settings → Server & sync → Log out**. You can resolve rejected favorites and playlist conflicts in the confirmation. **Sync and log out** waits for those edits to finish. If an edit fails, you stay signed in. **Discard and log out** drops the pending edits shown in the confirmation.

Logging out clears the saved login, local library, cached audio, queue, listening history (including any unsent listens) and diagnostics on this device. Music and saved changes stay on the server. The old Electron login won’t be imported again.

### Storage

- **Settings → Playback → Audio cache** defaults to 1,000 MB. Press Enter or leave the field to apply a change. Set it to 0 to clear and disable the automatic cache. Tracks are stored unencrypted in the profile's `audio/` directory. The least recently played tracks are evicted first.
- **Settings → Server & sync → Cover cache** holds up to 512 MB. After seven days, muswag checks for updated artwork when you view it. **Clear cache** removes the local covers.

## Development

Install stable Rust, native build tools and mpv. On macOS, install the Xcode command line tools. See the [desktop workflow](../.github/workflows/rust.yml) for Linux dependencies. Run commands from the repository root. Shell examples use Bash.

The default profile is `muswag/native` under the OS configuration directory. Only one process can open it at a time. Local builds share it with the nightly. To start with an empty profile and silent playback, run

```sh
MUSWAG_HOME="$(mktemp -d)" MUSWAG_AUDIO_DEVICE=null make run
```

**A separate profile still writes to the account you sign in with.** Use disposable servers for write tests. Setting `MUSWAG_HOME` disables automatic login import. Set `MUSWAG_IMPORT_DB` only to test importing a signed login into a fresh profile.

`make run` runs `cargo run --locked -p muswag`. Add `--release` to the Cargo command for an optimized build. Set `MUSWAG_MPV_PATH` or `MUSWAG_MPV` to override the saved mpv path.

## Tests

Run `make check` for formatting, Clippy, workspace tests, headless Rune tests and the mpv player tests. For UI changes, use `make snap` or `make snap FILTER=scene_tests`. See the [UI stress gallery](break-ui.md) for visual checks.

The extra streaming tests require mpv. The rendering tests require a GPU and skip gallery generation.

```sh
MUSWAG_AUDIO_DEVICE=null cargo test --locked -p muswag --lib worker::playback::tests -- --ignored
cargo test --locked -p muswag --features snap --bin muswag scene_tests:: -- --ignored --skip stress_gallery --test-threads=1
```

For performance measurements, see [search](benchmarks/search-memory.md), [audio caching](benchmarks/audio-cache.md) and [mpv filters](benchmarks/mpv-live.md).

Debug builds can replay [UI scripts](../crates/desktop/scenes). For this example, sync a disposable profile with a test server first. Start in Songs with the queue closed.

```sh
MUSWAG_HOME=/path/to/test-profile MUSWAG_AUDIO_DEVICE=null cargo run --locked -p muswag -- --realtime --script crates/desktop/scenes/navigation.json --at 4.5 --scale 1 --snap navigation.png
```

### Server tests

Install Docker, ffmpeg and mpv. Each run starts a disposable server, syncs its library, checks artwork and playback, then creates, edits and deletes a playlist. No account credentials are needed.

```sh
(
  for server in navidrome gonic lms; do
    MUSWAG_TEST_SERVER="$server" MUSWAG_AUDIO_DEVICE=null cargo test --locked -p muswag-library --test server -- --ignored || exit 1
  done
)
```

### Native end-to-end checks

With the same dependencies, build both debug binaries. The runner launches the desktop with a temporary profile and null audio, then drives it through Rune's stdin inspector. It checks playback, offline edits, recovery after a restart and the resulting server state.

The runner also simulates two identical HTTP 502 replies. In one case the proxy stops the request before it reaches the server. In the other it replaces a successful reply. The test checks the server's play count, both diagnostic entries and logout without a duplicate submission.

```sh
cargo build --locked -p muswag -p muswag-e2e
target/debug/muswag-e2e navidrome
```

Repeat with `gonic` and `lms`. On headless Linux, install Mesa Vulkan and run `xvfb-run -a target/debug/muswag-e2e navidrome`. Rebuild both binaries after changes. Release builds disable the inspector.

On macOS, test the packaged debug app after building both binaries.

```sh
cargo run --locked -p muswag --example bundle_macos
target/debug/muswag-e2e --bundle-smoke
```

## Packaging

### macOS

Build a local preview with a separate bundle identifier and automatic updates disabled. It still shares the native profile by default.

```sh
cargo build --locked --release -p muswag
cargo run --locked --release -p muswag --example bundle_macos
open target/release/muswag.app
```

### Windows and Linux

Install NSIS 3 on Windows or `dpkg-deb` and `squashfs-tools` on Linux. The [packaging script](../.github/scripts/package-nightly.sh) wraps an existing x64 executable. On Linux it also downloads and verifies the AppImage runtime. In Bash, use `RUNNER_OS=Windows` or `RUNNER_OS=Linux` as appropriate.

```sh
cargo build --locked -p muswag
RUNNER_OS=Linux MUSWAG_NIGHTLY_VERSION=0.6.0-nightly.20000101.1 bash .github/scripts/package-nightly.sh target/debug
```

The unsigned packages in `target/packaging/dist` can replace an installed copy. Test them on a disposable machine. The [release workflow](../.github/workflows/nightly.yml) signs both channels on `master`. Leave `stable_version` empty for a nightly. For a stable release, update the [release notes](../.github/stable.md) and enter a higher version such as `0.6.0`. Verify the draft as described in [AGENTS.md](../AGENTS.md#distribution) before publishing it as Latest.
