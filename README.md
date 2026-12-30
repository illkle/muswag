# muswag

A native Rust music player for Subsonic servers. Rune draws the desktop, SQLite stores the local library and mpv plays the original streams. No JavaScript runtime or development server is needed.

## Nightly updates

Electron installations on the **Nightly** channel receive the native application through their existing updater. Sync edits before quitting Electron. The upgrade replaces the app and leaves the old profile on disk. Stable remains on Electron. The standalone Rust canary has no updater, so install the nightly from [GitHub Releases](https://github.com/illkle/muswag/releases) if you only have the canary.

Nightly checks at launch and automatically downloads newer signed nightlies. Open **Settings → General** to check manually or follow the download. When **Update ready** appears in the sidebar, quit normally or choose **Install and restart** in General. Debian installs need confirmation through the system installer. The Apple silicon app uses the project's original certificate without Apple notarization. Windows installers have no Authenticode signature. The Rust updater authenticates all packages against the project's pinned RSA key.

On Windows, close muswag before uninstalling. If the player is still running, close it and choose **Retry**. Silent uninstall returns an error while the player is in use. After an update, the next nightly launch removes the temporary installer once Windows releases it.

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

## Windows and Linux packaging

The `muswag-package` workspace tool packages an existing x64 executable. Windows uses NSIS 3. Linux uses `dpkg-deb`, `squashfs-tools` and a pinned AppImage runtime verified by SHA-256. Packaging requires neither Node.js nor npm.

To exercise packaging locally, build the debug executable with `cargo build --locked -p muswag`. In Bash, set `RUNNER_OS` to `Linux` or `Windows` and run the following command from the repository root.

```sh
MUSWAG_NIGHTLY_VERSION=0.6.0-nightly.20000101.1 bash .github/scripts/package-nightly.sh target/debug
```

Files appear in `target/packaging/dist`. The test version applies only to the packages. These unsigned builds are for disposable test machines and can replace an installed copy. Only the protected nightly workflow signs and publishes updates.

## First launch

The native profile lives in the `muswag/native` directory under the OS configuration directory. On first launch only, muswag looks for a signed login in the previous installation's `muswag/library.db`. It reads the server URL, username, salt and token, then fetches the library and playlists from the server. If no login is available, enter the server URL, username and password. LMS uses an API key in the password field.

Finish syncing pending edits in the old app before switching. Local playlist edits, queue, playback position, preferences and artwork from the old installation stay there. Signing out of the native app clears its saved session and library. It will never automatically reimport the login into that profile.

Only one running copy of muswag can use a native profile at a time. If the library is already open, close the other window and choose **Try again** or press Enter. You can also retry after restoring access to the profile directory.

For an isolated development profile, set `MUSWAG_HOME` to a new directory. This disables automatic login import unless `MUSWAG_IMPORT_DB` also points to a source database. A separate local profile still uses the real server. Playlist edits affect that account.

## Audio cache and visualizer

Open **Settings → Playback → Audio cache**. The default limit is 1 GB (1,000 MB). Press Enter or leave the field to apply the new limit. Committing 0 clears the automatic cache and disables disk caching. Signing out revokes playback access and clears all local audio. If another program has a file open, muswag removes the other files first and retries automatically. Press Enter again in the cache limit field to retry immediately.

Muswag starts downloading the current recording while mpv starts up. A private loopback server gives mpv access to the growing file as soon as the first bytes arrive. Closing a player request or seeking leaves the download running. A seek into a missing section requests that section first if the server supports byte ranges. Otherwise playback waits for the original stream to reach it. Completed tracks can replay and seek offline. With disk caching disabled, insufficient space or unavailable storage, the loopback server can relay the stream directly.

Muswag prepares up to two upcoming tracks. The first can start when the current recording is complete or has about 20 seconds of audio ahead. Preloading backs off when the lead drops below 8 seconds or playback stalls. The second follows when both earlier recordings are complete. Skipping ahead reuses the bytes already on disk. Leaving the playback queue window releases unfinished downloads.

The native profile keeps recordings under `audio/` in their original format without encryption. The automatic budget includes completed recordings and space reserved for downloads. The separate `audio.sqlite` index stores opaque track keys, sizes, duration, listen order and a flag for recordings excluded from automatic eviction. The library can pin a complete recording without copying it. Manual saving is not exposed in the player yet. Startup removes abandoned downloads, orphan files and entries with missing or truncated audio. Eviction uses the least recent listen first. Prefetching a track does not count as a listen.

When the synced source size changes or the duration changes by more than one second, muswag requests a fresh copy the next time it opens the recording. It keeps playing an already open file and leaves pinned recordings alone. If the server is unavailable when the request starts, the previous copy remains playable. A replacement becomes the cached copy only after the download completes. Servers that reuse an ID and report the same size and duration can leave a replacement undetected.

The playing row shows a soft gradient with three slowly orbiting highlights. Bass, mids and treble brighten and expand them independently. Two groups of six dots take turns spreading out from the centre and fading at the edge. The dots keep a steady rhythm even in silence. On pause, they ease from their current positions into two vertical bars. The gradient dims and stops moving.

The seek bar shows played audio in the foreground and downloaded sections in a muted shade. Gaps show sections still missing after a seek. The mapping from file bytes to time is approximate for variable bitrate recordings. When the file size is unknown or disk caching is off, the bar uses mpv’s seekable time ranges if available. If playback has to wait for 250 ms, a soft highlight travels from left to right along the bar. It turns red during reconnection and stays still with reduced motion. Background downloads, quick seeks and cache hits skip the animation. The title and artist remain visible throughout.

The disk cache stores full covers and thumbnails together under a 512 MB limit per profile. It removes the least recently used covers first. When you view a cover after seven days, muswag shows the cached copy while it checks for a replacement. If the server is offline, the cached copy stays available. To remove all cached covers in this profile, open **Settings → Server & sync → Cover cache → Clear cache**. Visible artwork downloads again on demand.

Album cards use covers sized for the display scale and app zoom. The in-memory cache keeps one decoded image per cover used by the current view, including about one extra row above and below the album grid for scrolling. Covers leave memory when they move outside that area and no other part of the window uses them.

The shared artwork cache supplies cover pixels for Material Color Utilities’ Celebi quantizer and Score ranking. A background worker keeps the ranked colours and tonal accents in memory by server session and cover ID. Missing, loading and monochrome covers use neutral greys.

An mpv audio filter measures twelve frequency bands during playback, including Opus and cached recordings. The filter also works with disk caching disabled. The visualizer keeps running when another window has focus. Muswag removes the filter when Rune reports the window as hidden or fully covered, the playing row scrolls away, playback pauses or stalls, or reduced motion is enabled. Builds of mpv without the required filters retain the idle animation. Reduced motion uses a static ring of dots. No analysis data is saved.

See the [live filter measurements and reproduction steps](docs/benchmarks/mpv-live.md).

## Controls

- Use the mouse Back and Forward buttons, browser navigation keys or Alt with the left and right arrows to revisit pages. On macOS, use Option with the arrows outside text fields.
- Media buttons and Windows system playback controls follow the muswag queue. A track change while paused leaves the new track paused. Previous restarts the current song after five seconds of playback.
- On Windows, use the buttons at the top right to minimize, maximize, restore or close the window. Drag empty space in the top bar to move the window or double-click to maximize or restore it.
- Drag the inner edge of the sidebar or queue to resize it. Double-click the divider to restore its default width. Muswag remembers both widths and leaves room for the library in narrow windows.
- In Home, scroll **Recently played** and **Frequently played** independently with a horizontal swipe, a mouse wheel or a drag. Play counts appear in **Frequently played**.
- In Albums, Artists or Songs, select **Favorites** to keep only starred items. Select **All** to show everything. The artist index and discography stay together. With keyboard focus on the filter, use the arrow keys to switch.
- In **Favorite songs**, click **Date added** (**Added** in narrow windows) for the most recently starred songs first. Click again for the oldest first. Songs without a known date come last in both directions. **All** keeps the regular song order.
- Hover over an album cover or focus its heart with Tab to add or remove a favorite. In a narrow window the heart beside **All** stands for **Favorites**.
- In Artists, **Play** beside a release plays that album. Starting from a track continues through the discography.
- In quick search, press Enter with no result highlighted or click **View all results**. Filter the full list by Songs, Albums, Artists or Playlists. Command or Ctrl with F selects the query for editing. With a result highlighted, Enter opens it. Click a song to reveal it in its album or in Songs, or use its play button to listen without leaving the results. Back and Forward restore the query and filter.
- Click Title, Artist or Album to sort. Type in Songs to jump to a prefix. Double-click a track, click its play icon or press Enter to play. Click the current track’s indicator to pause or resume. Enter and Space activate a button with keyboard focus. Otherwise Space pauses or resumes.
- Use Shift and Command or Ctrl for selection. Command or Ctrl with the arrow keys moves the cursor without changing the selection. Command or Ctrl with Enter toggles the current row. Add Shift to that shortcut to enqueue the selection.
- Hover over a track or album and click **•••**, right-click it or press Shift+F10 on a selection. The same actions are available in quick search and full results. Hover over **Add to playlist** to search editable playlists or create one. Use the arrow keys and Enter to choose a destination. Escape returns to the main menu. Selected albums are added in grid order, with tracks in album order. Right-click a sidebar playlist to edit or delete it.
- Clicking or tabbing into the queue clears the library selection and vice versa. Delete and Backspace leave both lists unchanged while a button has keyboard focus. After removal, the queue keeps keyboard focus even when empty. Press Escape or select a library row to return.
- **Play next** puts the selection immediately after the current song, ahead of any manual additions. **Add to queue** puts tracks at the end of **Next in queue**, ahead of the playback source. **Clear** removes only the tracks in that section. **Clear upcoming** in the current queue row's menu removes everything after the current song.
- Command or Ctrl with A selects the whole list, including pages still to load. The queue shows the selection count. Delete and Backspace keep the playing song and remove selected upcoming tracks.
- Click **Undo** after removing tracks from a playlist or queue, or press Command or Ctrl with Z outside text fields. Up to ten removals are kept during the session. A playlist edit can be undone after sync. If the order has changed incompatibly, Muswag leaves it intact.
- The play and shuffle icons together start the displayed collection in random order. The single shuffle icon in the player changes the order of the current queue.
- Drag songs, albums, playlists or the current track into either section. The insertion line shows where they will land. Move one or more tracks together, hover to remove a track or press Delete to remove the selection. These changes apply only to playback. Songs, favorite songs and playlists load 50 more tracks as you scroll or play near the end, including while dragging.
- Drag selected songs within a playlist to reorder them. Drop onto a writable sidebar playlist to append songs. Escape cancels a drag.
- In narrow windows, play counts, album names and dates disappear as space gets tight. Use **Added** to sort favorite songs even when the dates are hidden. Hover over the cover to play a song. Click the speaker to show the volume slider and mute button.
- Use Command or Ctrl with F for search, N for a playlist, R for sync and comma for settings. Zoom with Command or Ctrl and +, − or 0. Settings shows the current zoom and, if limited by the window, the preferred zoom. Tab cycles through controls and Escape closes a dialog.
- In Albums, open the sort menu to switch between year, artist and recently added or change cover size. Click a credit to open that artist, or click the current title or cover to open the album. Back restores your place in the list or grid.
- Open **Settings → Playback → Options** to check mpv or choose a binary. The audio cache limit is in **Playback**. The app checks for mpv 0.38 or newer. When available, **Copy and open terminal** puts the install command on the clipboard and opens a terminal for you to review and run it. `MUSWAG_MPV_PATH` (or `MUSWAG_MPV`) and `MUSWAG_AUDIO_DEVICE` override saved choices.

## Settings

Click the server name in the sidebar or press Command or Ctrl with comma. Scroll through settings or click a sidebar heading to jump there. The highlight follows the current section. **Server & sync** shows your server and account, with controls for logout, sync, cover caching and page refreshes. Opening settings checks the connection in the background. Click the connection status to check again. Album sorting and cover size stay in Albums.

**General → Favorites in sidebar** lets you add or hide **Favorite albums**, **Favorite artists** and **Favorite songs** independently. Only the song shortcut is on by default. Each shortcut opens the corresponding section with its filter on.

Both light and dark themes use different shades from the album artwork for the Play and Shuffle buttons. The current track and playback progress bar also use colours from the cover. Green tones are skipped when choosing accents. The artwork itself keeps its original colours.

Changes save automatically. Numeric fields for the audio cache and refresh intervals apply when you press Enter or leave the field. Pausing while typing has no effect. Invalid input leaves the last valid value in place. Choose **Reset to defaults** in the sidebar and confirm with **Reset settings**. All settings will be reset except for your account, queue, and album display preferences. Use Escape or **Back to library** to return.

## Sync and offline edits

Open **Settings → Server & sync** to sync now or set the refresh interval. Choose **Never** to turn off automatic sync or **Custom** to enter an interval in minutes. New profiles sync on first launch and default to a week between automatic refreshes. **Library → Refresh playlists** (Command or Ctrl with Shift+P) checks playlists independently.

The sync row shows the current step. When the server requires individual album requests, the progress bar counts those albums. The catalog and playlists can finish separately. If one fails, the row shows which part needs attention while the other continues.

Browsing, search, playlist edits and playback of fully cached tracks work offline. Other tracks require the server.

When the server supplies a matching scan identifier, the catalog refresh can skip reading unchanged albums’ tracks. Choose **Full rescan** to bypass that identifier. The first sync after upgrading also rereads the song list once. A failed song request leaves the previous catalog intact. If the server only supports album reads, muswag keeps standalone tracks and retries song enumeration on the next sync.

During a bulk update, playback controls and browsing remain available. Local edits wait in memory for the database writer. Normal shutdown waits for those edits to be saved.

### Page refreshes

In **Settings → Server & sync → Page refresh**, choose an interval for each page. **Always** refreshes a page every time you open it. **Custom** accepts a number of minutes. Use **Library → Refresh page** (Command or Ctrl with Shift+R) to bypass the timer. **Saved data** means a request failed and muswag is showing the local copy.

| Page | Default | Server requests when the cache expires |
| --- | --- | --- |
| Album | 0 min | One `getAlbum` for the album and its tracks |
| Artist | 0 min | One `getArtist` for the artist and releases |
| Home | 0 min | Two `getAlbumList2` requests for up to 20 recent and 20 frequent albums |
| Favorites | 1 min | One `getStarred2` shared by Songs, Albums and Artists |

The three Favorites filters share a timer that is also checked at startup. Subsonic returns all favorites in one response. muswag processes it in the background and reads pages from the indexed local copy. Opening an album or artist updates its hearts and play counts without scanning the library. A complete album response also updates track order and credits. A missing or mismatched song count leaves the previous list and timer intact.

Timers start when the app receives a successful response and survive a restart. Overlapping catalog and detail reads use their request start times to protect newer changes from delayed replies.

### Playback and pending changes

Starting playback from Songs or a playlist saves the track order across catalog refreshes and restarts, including in Shuffle. If Favorites is on, playback follows the filtered order. Start playback again to pick up changes to the list. Editing a playlist can change tracks beyond the page already loaded in the queue. Playing or adding a new favorite album loads its tracks on demand. Removing a favorite keeps track details needed by a playlist or the saved queue.

Favorite edits survive a restart and take priority during refresh. A rejected change stays in **Settings → Server & sync** for review while other edits continue. Choose **Retry** to send it again or **Use server** to discard the local change.

For tracks longer than 30 seconds, muswag submits a listen after half the duration or four minutes of playback, whichever comes first. Pauses and seek jumps do not count. Offline submissions keep the original start time. If the server denies access, muswag pauses submissions and keeps the backlog until access returns.

You can retry an explicitly rejected listen in **Settings → Server & sync**. If the server may have received a submission but its response was lost, muswag keeps the local entry and skips automatic resubmission to avoid duplicates. Choose **Keep local** to acknowledge it without sending it again.

Pending playlist edits survive restart and catalog refresh. After an interrupted write, muswag checks the server before retrying. Independent changes to the name and description merge automatically. Conflicting changes to the same field or an unconfirmed description stay available for review. A dot appears on **Settings** when a playlist or favorite edit has been waiting to sync for a minute. You can review pending changes and listens at any time in **Settings → Server & sync**. **Save as copy** keeps a separate playlist and **Use server** discards your pending edit. **Sync and log out** waits for playlists, favorites and listens. If changes remain unresolved, muswag keeps you signed in. **Discard changes and log out** clears the reviewed local changes.

### Search

Search combines titles, artists, albums and years. Exact titles come first. A match at the start of a word ranks above a match inside a word, so `radi` finds Radiohead ahead of Paradise. Albums lead matches of similar quality. Quick search shows up to 20 results and hides tracks matched only through an album already shown. Full results include those tracks.

Search ignores case, accents and punctuation such as the slash in `AC/DC`. It allows one typo in words of four or more characters and leaves numbers such as release years unchanged. Russian transliteration and keyboard layout correction work per word, so both `kino live` and `rbyj live` can find live recordings by Кино. Initials such as `RHCP` also find Red Hot Chili Peppers alongside titles containing the abbreviation.

The search thread reopens a local Tantivy index until the indexed fields or catalog membership change. A cover-only update reuses the index. A short-lived helper builds a missing index and releases its memory when it exits. If the helper is unavailable, the search thread builds the index itself. A small in-memory index keeps playlist names current without rebuilding the catalog. Tantivy ranks both indexes together. Full results reuse the ranked IDs for each type filter and load records in pages of 100.

## Verification and preview limits

The headless Rune tests exercise keyboard and pointer input, selection, focus, scroll restoration and rendering during playback. Most use a disconnected model. The profile tests run the desktop worker with temporary SQLite databases and loopback HTTP fixtures. They reopen the profile to verify playlist conflict resolution, favorite retries, logout and queue order.

```sh
cargo test --locked -p muswag --features snap --bin muswag
```

The playback tests use a local server with controlled pauses, a silent WAV and mpv’s null output. They cover manual and automatic track changes, seeking while the original request is blocked and a connection closing before the end of a recording.

```sh
cargo test --locked -p muswag-library --lib audio::
cargo test --locked -p muswag --lib worker::playback -- --ignored
cargo test --locked -p muswag --features snap --bin muswag scene_tests:: -- --ignored --test-threads=1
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

Use a debug build on macOS, Windows or Linux with Docker, ffmpeg and mpv on PATH. The runner starts its own loopback server and desktop process, uses a temporary profile and plays to null audio. It ignores account and profile overrides. The runner uses Rune’s JSON-RPC inspector over stdin. The inspector is disabled in release builds.

```sh
cargo build --locked -p muswag -p muswag-e2e
target/debug/muswag-e2e navidrome
```

Replace `navidrome` with `gonic` or `lms` to run the same journey against another implementation. On Linux use `xvfb-run -a target/debug/muswag-e2e navidrome` with Mesa Vulkan installed. The runner captures frames through Rune’s inspector. Rebuild both binaries after editing the app or the runner.

The journey checks all three Favorites filters, sidebar shortcuts, edits from a second client and the number of page requests. It verifies that opening Home, artist and album pages leaves the catalog scan count unchanged. It filters full search results by album, plays through a transient stream failure, seeks while paused, advances and uses **Play next** in quick search. It checks playlist order directly on the server after a drag, removal and undo. It then edits offline, restarts, verifies cached artwork and checks that the server eventually receives the edit.

The runner retries a stale album after reconnecting, plays a 32-second track, verifies its play count directly on the server and checks both Home lists. A second profile imports the signed login, resyncs and stays signed out after logout and restart. A separate profile loses the responses to playlist creation, a playlist append and a scrobble after the server processes them. The runner restarts the app and checks the server for duplicate playlists, tracks and plays.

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
