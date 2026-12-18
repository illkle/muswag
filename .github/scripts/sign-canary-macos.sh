#!/usr/bin/env bash
set -euo pipefail

app='target/release/muswag Canary.app'
identity=7341BDEE4BFD60D3F17072BE8F6A2038C67808F1
[[ "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" == com.muswag.desktop.canary ]]
[[ "$(uname -m)" == arm64 ]]

keychain="$RUNNER_TEMP/canary.keychain-db"
p12="$RUNNER_TEMP/canary.p12"
password="$(openssl rand -base64 24)"
security create-keychain -p "$password" "$keychain"
trap 'rm -f "$p12"; security delete-keychain "$keychain"' EXIT
security set-keychain-settings -lut 21600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
printf %s "$MACOS_SIGNING_P12" | base64 --decode > "$p12"
security import "$p12" -k "$keychain" -P "$MACOS_SIGNING_PASSWORD" -T /usr/bin/codesign
rm "$p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
[[ "$(security find-certificate -a -Z "$keychain" | awk '/SHA-1 hash:/ { print $3 }')" == "$identity" ]]

# codesign needs the signing keychain in the user search list on hosted macOS.
keychains=()
while IFS= read -r path; do
    keychains+=("$path")
done < <(security list-keychains -d user | sed -E 's/^[[:space:]]*"//; s/"$//')
security list-keychains -d user -s "$keychain" "${keychains[@]}"

# Trust the self-signed certificate only on this ephemeral runner.
security find-certificate -p "$keychain" > "$RUNNER_TEMP/canary.pem"
sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain "$RUNNER_TEMP/canary.pem"
security find-identity -v -p codesigning "$keychain" | grep -F "$identity"
codesign --force --sign "$identity" --timestamp=none "$app"
codesign --verify --deep --strict "$app"
codesign -d --extract-certificates="$RUNNER_TEMP/leaf" "$app"
[[ "$(shasum -a 1 "$RUNNER_TEMP/leaf0" | awk '{print toupper($1)}')" == "$identity" ]]
