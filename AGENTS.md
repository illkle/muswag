# Notes for agents

## Workspace

Use stable Rust. Run `make run` from the repository root for `cargo run --locked -p muswag`. The Makefile puts rustup on PATH. If a shell cannot find Cargo for a direct command, run `. "$HOME/.cargo/env"` in that shell.

Keep Rune in `crates/desktop`. The library crate owns Subsonic, SQLite, queue ordering and mpv IPC. Keep network and database work off the Rune thread. The desktop has no browser bridge.

For an isolated run, set `MUSWAG_HOME` to a fresh directory. Set `MUSWAG_IMPORT_DB` only when testing first-launch credentials import. Never print tokens, signed stream URLs or passwords. A test profile with a real account can still modify that account's server playlists. Use disposable fixtures for write tests. Set `MUSWAG_AUDIO_DEVICE=null` for silent playback.

The initial schema is `crates/library/src/schema.sql`. Add upgrades in the transaction in `profile.rs` for existing native profiles. Keep login import restricted to version zero. Preserve pending edits across catalog refreshes.

## Checks

Run `make check` for the five checks below. For UI work, start with `make snap` or narrow it with `make snap FILTER=scene_tests`. Run the relevant test directly and let it build what it needs. Concurrent Cargo builds in the same target directory wait on each other.

Keep each worktree's `target/` separate. Where the common worktree parent configures `sccache` in `.cargo/config.toml`, Cargo reuses dependency builds automatically. Leave incremental builds enabled. Check reuse with `sccache --show-stats` if needed.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p muswag --features snap --bin muswag
cargo test --locked -p muswag-library --lib player::tests -- --ignored
```

The last test requires mpv and uses null audio. The `snap` tests run on Rune’s headless runtime without a server. Debug builds can also replay the scripts in `crates/desktop/scenes` with `--realtime --script` and `--snap`. Use a disposable profile. See the [native end-to-end checks](docs/guide.md#native-end-to-end-checks) for Rune’s stdin inspector.

After changing Subsonic or sync behavior, check Navidrome, gonic and LMS separately. With Docker, ffmpeg and mpv installed, use the [disposable server fixtures](docs/guide.md#server-tests). Set `MUSWAG_TEST_SERVER` to `navidrome`, `gonic` or `lms` for the command below. These fixtures need no account credentials. The server test streams via mpv, creates a playlist, updates it and deletes it.

For an existing disposable loopback fixture instead, unset `MUSWAG_TEST_SERVER` and set `MUSWAG_TEST_URL`, `MUSWAG_TEST_USER` and `MUSWAG_TEST_PASSWORD`. LMS takes an API key. The fixture needs artwork, a track longer than ten seconds and a user who can manage playlists.

```sh
cargo test --locked -p muswag-library --test server -- --ignored
```

The first-launch test reads the signed login at `MUSWAG_IMPORT_DB` and performs a read-only server sync into a temporary profile. Run it with `cargo test --locked -p muswag-library --test first_launch -- --ignored`.

The Docker engine is shared. Copy fixtures into containers or use tmpfs. Avoid database bind mounts from /tmp and remove only the containers you created.

## Distribution

CI checks the Rust workspace on macOS, Windows and Linux. Local macOS builds create a preview. Never publish that bundle as a signed update. The release workflow builds the production app in a separate directory with `MUSWAG_RELEASE_VERSION`. It runs from master on demand and at 06:00 UTC for nightlies when the commit changed. Stable builds require an explicit `stable_version` and always produce a draft. The muswag-package Rust tool wraps the prebuilt Windows and Linux binaries using NSIS, dpkg-deb and SquashFS. Preserve the existing per-user registry key, Debian package name and version ordering, filenames, block maps and both latest and nightly YAML feeds for installed clients.

Sign SHA256SUMS with the release identity and verify it against the public key in `crates/desktop/nightly-rsa.der`. To verify a draft on macOS, download its assets into a fresh directory, set `MUSWAG_UPDATE_FIXTURE` to that directory, and run `cargo test --locked -p muswag --bin muswag signed_nightly_replaces_only_the_fixture -- --ignored`.

Preserve the existing macOS signing certificate for any future stable or nightly updates. Its SHA-1 fingerprint is `7341BDEE4BFD60D3F17072BE8F6A2038C67808F1`. The certificate is in 1Password and in `MACOS_SIGNING_P12` and `MACOS_SIGNING_PASSWORD` in the protected release environment. Existing installs require the original signing identity and production bundle ID `com.muswag.desktop`. Keep release credentials restricted to master and version tags.
