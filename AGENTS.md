# Notes for agents

## Workspace

Use stable Rust. Run `cargo run --locked -p muswag` locally. Keep Rune in `crates/desktop`. The library crate owns Subsonic, SQLite, queue ordering and mpv IPC. Keep network and database work off the Rune thread. The desktop has no browser bridge.

For an isolated run, set `MUSWAG_HOME` to a fresh directory. Set `MUSWAG_IMPORT_DB` only when testing first-launch credentials import. Never print tokens, signed stream URLs or passwords. A test profile with a real account can still modify that account's server playlists. Use disposable fixtures for write tests. Set `MUSWAG_AUDIO_DEVICE=null` for silent playback.

The initial schema is `crates/library/src/schema.sql`. Add upgrades in the transaction in `profile.rs` for existing native profiles. Keep login import restricted to version zero. Preserve pending edits across catalog refreshes.

## Checks

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p muswag-library --lib player::tests -- --ignored
```

The last test requires mpv and uses null audio. Rune debug builds can replay the scripts in `crates/desktop/scenes`. Use a disposable profile synced with a test server. Start with Songs and the queue closed. The detail scene needs `MUSWAG_VIEW=albums`, and the search scenes use a song named Cloud Cursor.

```sh
cargo build --locked -p muswag
MUSWAG_HOME=/path/to/disposable/profile MUSWAG_AUDIO_DEVICE=null target/debug/muswag --realtime --script crates/desktop/scenes/navigation.json --at 4.5 --scale 1 --snap /tmp/muswag-rune.png
```

After changing Subsonic or sync behavior, check Navidrome, gonic and LMS separately. Use a disposable loopback fixture with artwork, a track longer than ten seconds, and a user who can manage playlists. Set `MUSWAG_TEST_URL`, `MUSWAG_TEST_USER` and `MUSWAG_TEST_PASSWORD` for that server. LMS takes an API key. The server test streams via mpv, creates a playlist, updates it and deletes it.

```sh
cargo test --locked -p muswag-library --test server -- --ignored
```

The first-launch test reads the signed login at `MUSWAG_IMPORT_DB` and performs a read-only server sync into a temporary profile. Run it with `cargo test --locked -p muswag-library --test first_launch -- --ignored`.

The Docker engine is shared. Copy fixtures into containers or use tmpfs. Avoid database bind mounts from /tmp and remove only the containers you created.

## Distribution

CI checks the Rust workspace on macOS, Windows and Linux. The macOS bundler creates a local preview only. Never publish that bundle as a signed update.

Preserve the existing macOS signing certificate for any future stable or nightly updates. Its SHA-1 fingerprint is `7341BDEE4BFD60D3F17072BE8F6A2038C67808F1`. The certificate is in 1Password and in `MACOS_SIGNING_P12` and `MACOS_SIGNING_PASSWORD` in the protected release environment. Existing installs require the original signing identity and production bundle ID `com.muswag.desktop`. Keep release credentials restricted to master and version tags.
