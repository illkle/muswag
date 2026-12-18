#!/usr/bin/env bash
# Keep the original NSIS uninstall key, Linux package names, block maps and
# updater manifests. --prepackaged takes only the already compiled Rust binary.
set -euo pipefail

mkdir -p target/packaging/{native/resources,build}
cp crates/desktop/icons/icon.png target/packaging/build/icon.png
cp .github/scripts/installer.yml target/packaging/
cd target/packaging
cat > package.json <<JSON
{
  "name": "@muswag/desktop",
  "version": "$MUSWAG_NIGHTLY_VERSION",
  "description": "Native music player for Subsonic servers",
  "homepage": "https://github.com/illkle/muswag",
  "author": "illkle <kelolov@gmail.com>"
}
JSON

if [[ "$RUNNER_OS" == Windows ]]; then
  cp ../release/muswag.exe native/
  platform=--win
else
  cp ../release/muswag native/
  platform=--linux
fi
npx --yes electron-builder@26.15.3 --config installer.yml --prepackaged native "$platform" --x64 --publish never
if [[ "$RUNNER_OS" == Windows ]]; then
  test -s "dist/muswag-Setup-$MUSWAG_NIGHTLY_VERSION.exe"
  test -s dist/nightly.yml
else
  test -s dist/nightly-linux.yml
  dpkg-deb -x dist/*.deb deb-check
  cmp native/muswag deb-check/opt/muswag/muswag
  chmod +x dist/*.AppImage
  dist/*.AppImage --appimage-extract >/dev/null
  cmp native/muswag squashfs-root/muswag
fi
