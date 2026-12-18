#!/usr/bin/env bash
set -euo pipefail

mkdir -p target/packaging/dist
cd target/packaging/dist
zip="muswag-$MUSWAG_NIGHTLY_VERSION-arm64-mac.zip"
ditto -c -k --keepParent ../../release/nightly/muswag.app "$zip"
sha512=$(openssl dgst -sha512 -binary "$zip" | openssl base64 -A)
cat > nightly-mac.yml <<YAML
version: $MUSWAG_NIGHTLY_VERSION
files:
  - url: $zip
    sha512: $sha512
    size: $(stat -f %z "$zip")
path: $zip
sha512: $sha512
releaseDate: '$(date -u +%FT%TZ)'
YAML
