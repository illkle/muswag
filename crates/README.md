# Muswag native desktop

The Rust workspace starts with the SQLite library. Run `cargo test --workspace --locked` from the repository root. The Electron desktop remains the reference for behavior and layout. The GPUI window is still a prototype using the development bridge.

## First launch

The desktop will locate Electron's user data directory and call `Library::open_profile` with a separate native directory. It must distinguish a new installation from a path it cannot read. Development builds should use their worktree's database and a dedicated development profile.

- An existing native profile always wins. A broken native profile needs recovery. Silently importing again could overwrite newer edits.
- For an existing installation, copy a consistent SQLite snapshot, including committed WAL pages, and the player, sync and update settings. Apply outstanding Electron migrations to that copy and validate it before renaming the staging directory. A failed import can be retried. Older password-based installations require a fresh login, just as in Electron.
- The snapshot preserves local queue state, resume position, playlists, pending operations and uncertain server writes. The Electron copy is a point-in-time fallback. Later changes are independent.
- Before enabling uploads, arrange a single writer across the upgrade. Close Electron before the final snapshot and reconcile pending attempts against server state before retrying. An operation with a lost reply may already have succeeded. The Rust library currently performs no network writes.
- Chromium preferences and cover files are outside SQLite. Plan a small preference export from Electron for theme, view and panel choices. Reuse cached covers where available and fetch missing images on demand.

## Porting order

1. Connect the GPUI Songs view to Rust queries on a background worker. Keep the existing sort, virtual scrolling, keyboard selection, typeahead, and player overlap behavior. Compare against Electron with the same library, viewport, theme and scale.
2. Port queue and mpv playback. Test duplicate occurrences, shuffle and resume across restarts, seeking, output selection and process shutdown. Isolate executable discovery, Unix sockets and Windows named pipes from the queue.
3. Bring across album, artist, playlist and search views, artwork, onboarding and settings. Compare search results on representative queries before changing the ranking implementation.
4. Port Subsonic reads, sync, playlist reconciliation and edits. Require the existing Navidrome, gonic and LMS scenarios plus offline and interrupted-write tests before allowing real server changes.
5. Verify native menus, keyboard shortcuts, window controls, data locations, packaging and updates on macOS, Windows and Linux. Preserve the macOS signing identity and both update channels.

Keep domain logic independent of GPUI. Use typed Rust calls and change notifications in one process. Keep SQLite and mpv. For remote UI reviews, use captures or private screen sharing of the native window. A second browser renderer would need its own layout, input and accessibility tests.
