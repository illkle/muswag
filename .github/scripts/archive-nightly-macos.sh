#!/usr/bin/env bash
set -euo pipefail

version="$MUSWAG_RELEASE_VERSION"
app=target/release/production/muswag.app
dist=target/packaging/dist
mkdir -p "$dist"
ditto -c -k --keepParent "$app" "$dist/muswag-$version-arm64-mac.zip"
if [[ "$version" != *-nightly.* ]]; then
  stage=$(mktemp -d)
  trap 'rm -rf "$stage"' EXIT
  ditto "$app" "$stage/muswag.app"
  ln -s /Applications "$stage/Applications"
  hdiutil create -quiet -volname muswag -srcfolder "$stage" -format UDZO "$dist/muswag-$version-arm64.dmg"
fi
cargo run --locked -p muswag-package -- macos "$dist"
