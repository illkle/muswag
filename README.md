# muswag

A native Rust music player for Subsonic servers. Rune draws the desktop, SQLite stores the local library and mpv plays the original streams. No JavaScript runtime or development server is needed.

## Nightly updates

Electron installations on the **Nightly** channel receive the native application through their existing updater. Sync edits before quitting Electron. The upgrade replaces the app and leaves the old profile on disk. Stable remains on Electron. The standalone Rust canary has no updater, so install the nightly from [GitHub Releases](https://github.com/illkle/muswag/releases) if you only have the canary.

Nightly checks at launch and automatically downloads newer signed nightlies. Quit normally or use **Updates → Install and restart**. Debian installs need confirmation through the system installer. The Apple silicon app uses the project's original certificate without Apple notarization. Windows installers have no Authenticode signature. The Rust updater authenticates all packages against the project's pinned RSA key.

## Run

Install stable Rust, the platform's native build tools and mpv. On macOS, install the Xcode command line tools and run `brew install mpv`. The Linux build dependencies are listed in [CI](.github/workflows/rust.yml).

Run `make run` from the repository root for development. For an optimized build, use the following command.

```sh
cargo run --locked --release -p muswag
```

On macOS, create a local preview app after building the release executable.

```sh
cargo build --locked --release -p muswag
cargo run --locked --release -p muswag --example bundle_macos
open target/release/muswag.app
```

The local preview has a separate bundle identifier and automatic updates are disabled. It shares the native profile with the nightly unless you set `MUSWAG_HOME`.

## First launch

The native profile lives in the `muswag/native` directory under the OS configuration directory. On first launch only, muswag looks for a signed login in the previous installation's `muswag/library.db`. It reads the server URL, username, salt and token, then fetches the library and playlists from the server. If no login is available, enter the server URL, username and password. LMS uses an API key in the password field.

Finish syncing pending edits in the old app before switching. Local playlist edits, queue, playback position, preferences and artwork from the old installation stay there. Signing out of the native app clears its saved session and library. It will never automatically reimport the login into that profile.

For an isolated development profile, set `MUSWAG_HOME` to a new directory. This disables automatic login import unless `MUSWAG_IMPORT_DB` also points to a source database. A separate local profile still uses the real server. Playlist edits affect that account.

## Audio cache and visualizer

Open the server menu and choose **Playback engine → Audio cache → Change**. The default limit is 1 GB (1,000 MB). Enter 0 to clear the files and disable disk caching. Changes apply immediately. Signing out clears cached audio.

A local loopback stream saves the bytes requested by mpv. Completed tracks can replay and seek offline. The native profile keeps recordings under `audio/`. The budget includes complete files and in-progress downloads. The separate `audio.sqlite` index stores opaque track keys, sizes and listen order. Startup removes abandoned downloads, files without an index entry and entries with missing or truncated audio. Eviction uses the least recent listen first. Prefetching a track does not count as a listen. Audio is stored in its original format without encryption.

The playing row shows a soft gradient with three slowly orbiting areas of colour. Bass, mids and treble brighten and expand them independently. Dots move outward from the centre during playback.

During buffering, a highlight circles the dots and the gradient moves without reacting to audio. The brighter part fills from left to right with the fraction downloaded when the length is known. When playback stalls, mpv reports the buffer fill needed to resume. If neither source has a measurement, only the dim background moves.

The shared artwork cache supplies cover pixels for Material Color Utilities’ Celebi quantizer and Score ranking. A background worker keeps the ranked colours and tonal accents in memory by server session and cover ID. Missing, loading and monochrome covers use neutral greys.

An mpv audio filter measures five frequency bands during playback, including Opus and cached recordings. The filter also works with disk caching disabled. The visualizer keeps running when another window has focus. Muswag removes the filter when Rune reports the window as hidden or fully covered, the playing row scrolls away, playback pauses or stalls, or reduced motion is enabled. Builds of mpv without the required filters retain the idle animation. Reduced motion uses a static ring of dots. No analysis data is saved.

Open **Visualizers** in the sidebar. **Glow** is the default for track lists. Adjust its response, brightness, spread, decay, drift speed, dot speed and smoothing for this session. **Live** follows the current track. **Demo** simulates a beat and **No signal** lets the effect settle. Neither changes playback. On a wave preview, enable **Use in library** to try that design in track lists. Track lists always use live playback and the full frequency range. Click **In library** or select **Glow** to return to the gradient.

**Liquid + Beats** combines sustained swells with short ripples. Set **Beat mix** to 0% for Liquid or 100% for Beats. **Silk** has three soft strands in cover colours, **Mist** diffuses them into a glow, and **Tide** fills the lower edge. The three previews share one motion simulation. Click a row to adjust its own blur, glow and brightness. **Reset** restores the mix and selected finish. **Enlarge** hides the track text for a closer look. Click a frequency band to isolate it in the lab and click it again to restore the full mix.

**Classic** opens the earlier experiments. **Pulse** sends each attack from left to right with a fading tail. **Together** responds across the full width immediately. **Five waves** carries the five levels to the right, **Mirror** starts in the center, and **Bands** places bass on the left and treble on the right. The moving waves use a rolling 2.4 seconds of data in memory.

**Standing** keeps the peaks in place. Each of the five lines changes height with its own frequency band and settles into a fixed shape in silence. **Accents** shifts the response from sustained levels toward sharp attacks.

Adjust the sliders by dragging or using the arrow keys. **Smoothing** rounds off attacks, **Decay** controls the tail, and **Link bands** blends independent reactions into a shared pulse. Each style keeps its slider values until you quit. **Reset** restores the current style’s defaults. In Classic it also clears the isolated band.

See the [live filter measurements and reproduction steps](docs/benchmarks/mpv-live.md).

## Controls

- Click Title, Artist or Album to sort. Type in Songs to jump to a prefix. Double-click a track, click its play icon or press Enter to play. Space pauses or resumes.
- Use Shift and Command or Ctrl for selection. Command or Ctrl with the arrow keys moves the cursor without changing the selection. Command or Ctrl with Enter toggles the current row. Add Shift to that shortcut to enqueue the selection.
- Right-click a track or use Shift+F10 to add the selection to an existing playlist, a new playlist or the queue. Right-click a sidebar playlist to edit or delete it.
- Drag songs, albums, playlists or the current track to the queue. The insertion line shows where they will land. Select multiple tracks in **Next in queue** to move them together or press Delete to remove them. **Clear** stops playback and clears the whole queue.
- Drag selected songs within a playlist to reorder them. Drop onto a writable sidebar playlist to append songs. Escape cancels a drag.
- Use Command or Ctrl with F for search, N for a playlist, R for sync and comma for settings. Zoom with Command or Ctrl and +, − or 0. Tab cycles through controls and Escape closes a dialog.
- In Albums, open the sort menu to switch between year, artist and recently added or change cover size. Click a credit to open that artist, or click the current title or cover to open the album. Back restores your place in the list or grid.
- Open **Playback engine** to check mpv, choose a binary or set an audio device. The app checks for mpv 0.38 or newer. When available, **Copy and open terminal** puts the install command on the clipboard and opens a terminal for you to review and run it. `MUSWAG_MPV_PATH` (or `MUSWAG_MPV`) and `MUSWAG_AUDIO_DEVICE` override saved choices.

## Sync and offline edits

Click the server name to open the account menu. Use the gear beside **Sync library** to set the refresh interval. New profiles sync on first launch and default to a week between automatic refreshes. The refresh button beside Playlists checks playlists independently.

Browsing, search and playlist edits work offline. Streaming requires the server. Search matches song titles, artists, albums, years and playlist names, including accent-insensitive matches and common typos. When the server supplies a matching scan identifier, the catalog refresh can skip reading unchanged albums’ tracks. Servers without that support require a full read.

Pending playlist edits survive restart and catalog refresh. After an interrupted write, muswag checks the server before retrying. Review unresolved changes in **Library sync** or click **Review playlist edits** in the sidebar. **Save as copy** keeps a separate playlist and **Use server** discards your pending edit. During logout you can sync or explicitly discard remaining edits.

## Verification and preview limits

The headless Rune tests use a disconnected model. They exercise keyboard and pointer input, selection, focus, scroll restoration and rendering during playback.

```sh
cargo test --locked -p muswag --features snap --bin muswag
```

Rune debug builds also replay the scripts in `crates/desktop/scenes`. Use a disposable profile synced with a test server. Start in Songs with the queue closed. The detail script needs `MUSWAG_VIEW=albums` and the search scripts look for “cloud”.

```sh
MUSWAG_HOME=/path/to/test-profile MUSWAG_AUDIO_DEVICE=null cargo run --locked -p muswag -- --realtime --script crates/desktop/scenes/navigation.json --at 4.5 --scale 1 --snap navigation.png
```

With Docker, ffmpeg and mpv installed, run the disposable server tests separately for each backend. These create and delete playlists inside the test containers.

```sh
for server in navidrome gonic lms; do
  MUSWAG_TEST_SERVER="$server" MUSWAG_AUDIO_DEVICE=null cargo test --locked -p muswag-library --test server -- --ignored
done
```

### Native end-to-end checks

Use a debug build on macOS or Linux with Docker, ffmpeg and mpv on PATH. The runner starts its own loopback server and desktop process, uses a temporary profile and plays to null audio. It ignores account and profile overrides. The runner uses Rune’s JSON-RPC inspector over stdin. The inspector is disabled in release builds.

```sh
cargo build --locked -p muswag -p muswag-e2e
target/debug/muswag-e2e navidrome
```

Replace `navidrome` with `gonic` or `lms` to run the same journey against another implementation. On Linux use `xvfb-run -a target/debug/muswag-e2e navidrome` with Mesa Vulkan installed. The runner captures frames through Rune’s inspector on both platforms. Rebuild both binaries after editing the app or the runner.

The journey logs in, searches the synced catalog, plays through a transient stream failure, seeks while paused, then advances and queues a song. It checks playlist order directly on the server, edits offline, restarts, verifies cached artwork and checks that the server eventually receives the edit. A second profile imports the signed login, resyncs and stays signed out after logout and restart.

Keep new assertions focused on user outcomes. Locate controls by accessible label or stable ID, wait for observable changes and derive drag positions from row bounds. The album screenshots check for the fixture artwork and the selected theme at different window sizes. They tolerate changes in typography and spacing. No images are retained after the run.

On macOS, run this after the debug build to test the packaged executable. At the minimum window size, it checks that Command-A and replacement typing change both the value and the visible text of the login field. The GitHub-hosted runner also checks Command-C against the system pasteboard. Local runs leave the clipboard alone.

```sh
cargo run --locked -p muswag --example bundle_macos
target/debug/muswag-e2e --bundle-smoke
```

The [Rust desktop workflow](.github/workflows/rust.yml) runs all three native journeys on Linux for pushes to `rust-rune` and `master`, pull requests and the nightly build. Each run lists per-server elapsed times in the job summary. The desktop jobs run headless interaction tests on all three platforms and the packaged app check on macOS.

### Preview limits

Subsonic servers can accept another client’s write between the final check and a playlist update. Keep a copy of important edits when resolving a conflict. Windows and Linux still need hands-on desktop testing.

See [the development notes](AGENTS.md) for other checks and release requirements.
