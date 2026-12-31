#!/usr/bin/env bash
# The desktop is already compiled. Keep packaging separate from release signing.
set -euo pipefail

input=${1:-target/release}
case "$RUNNER_OS" in
  Windows)
    export PATH="$PATH:/c/Program Files (x86)/NSIS"
    if [[ "${GITHUB_ACTIONS:-}" == true ]] && ! command -v makensis >/dev/null; then
      choco install nsis --yes --no-progress
    fi
    cargo run --locked -p muswag-package -- windows "$input"
    ;;
  Linux)
    mkdir -p target/packaging
    runtime=target/packaging/runtime-x86_64
    curl -fsSL --retry 3 https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 -o "$runtime"
    echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  $runtime" | sha256sum -c -
    cargo run --locked -p muswag-package -- linux "$input"
    version="${MUSWAG_RELEASE_VERSION:-$MUSWAG_NIGHTLY_VERSION}"
    image="$PWD/target/packaging/dist/muswag-$version-x86_64.AppImage"
    check=$(mktemp -d)
    trap 'rm -rf "$check"' EXIT
    (cd "$check" && "$image" --appimage-extract >/dev/null)
    cmp "$input/muswag" "$check/squashfs-root/AppRun"
    ;;
  *) echo "Unsupported runner: $RUNNER_OS" >&2; exit 1 ;;
esac
