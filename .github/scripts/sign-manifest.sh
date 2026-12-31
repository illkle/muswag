#!/usr/bin/env bash
# Run only in the protected release job. The private key stays in the pipe.
set -euo pipefail
version="$MUSWAG_RELEASE_VERSION"
channel=nightly
extra=()
if [[ "$version" != *-nightly.* ]]; then
  channel=latest
  extra=("muswag-$version-arm64-mac.zip.blockmap" "muswag-$version-arm64.dmg" "muswag-$version-arm64.dmg.blockmap")
fi
sha256sum "muswag-$version-arm64-mac.zip" "muswag-Setup-$version.exe" \
  "muswag-$version-x86_64.AppImage" "muswag-$version-amd64.deb" \
  "muswag-Setup-$version.exe.blockmap" "$channel-mac.yml" "$channel.yml" "$channel-linux.yml" \
  "${extra[@]}" > SHA256SUMS
printf %s "$MACOS_SIGNING_P12" | base64 --decode |
  openssl pkcs12 -legacy -passin env:MACOS_SIGNING_PASSWORD -nocerts -nodes |
  openssl dgst -sha256 -sign /dev/stdin -out SHA256SUMS.sig SHA256SUMS
openssl rsa -RSAPublicKey_in -inform DER -in ../crates/desktop/nightly-rsa.der -pubout -out "$RUNNER_TEMP/nightly.pem"
openssl dgst -sha256 -verify "$RUNNER_TEMP/nightly.pem" -signature SHA256SUMS.sig SHA256SUMS
