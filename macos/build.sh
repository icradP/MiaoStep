#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
set -euo pipefail
cd "$(dirname "$0")/.."
root="${MIAOSTEP_BUILD_ROOT:-${TMPDIR:-$(getconf DARWIN_USER_TEMP_DIR)}}"
mkdir -p "$root"
root="$(cd "$root" && pwd -P)"
scratch="$(mktemp -d "$root/miaostep-release.XXXXXX")"
trap 'rm -r "$scratch"' EXIT
export TMPDIR="$scratch/" XDG_CACHE_HOME="$scratch/cache"
export CARGO_HOME="$scratch/cargo" CARGO_TARGET_DIR="$scratch/target" CARGO_BUILD_BUILD_DIR="$scratch/target"
export CLANG_MODULE_CACHE_PATH="$scratch/modules" SWIFTPM_MODULECACHE_OVERRIDE="$scratch/swift-cache"
export MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --release --locked --features macos-app
app="$scratch/MiaoStep.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -R cats thumbnails "$app/Contents/Resources/"
cp macos/Info.plist "$app/Contents/"
cp "$CARGO_TARGET_DIR/release/MiaoStep" "$app/Contents/MacOS/"
sips -s format icns cat.ico --out "$app/Contents/Resources/MiaoStep.icns" >/dev/null
codesign --force --sign - "$app"
codesign --verify --strict "$app"
mkdir -p dist
ditto "$app" dist/MiaoStep.app
codesign --verify --strict dist/MiaoStep.app
echo "$PWD/dist/MiaoStep.app"
