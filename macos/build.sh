#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
set -euo pipefail
cd "$(dirname "$0")/.."

# Keep caches and both architecture builds isolated from the source tree.
case "${1:-}" in
    ""|--universal) ;;
    *) echo "usage: $0 [--universal]" >&2; exit 2 ;;
esac
root="${MIAOSTEP_BUILD_ROOT:-${TMPDIR:-$(getconf DARWIN_USER_TEMP_DIR)}}"
mkdir -p "$root"
root="$(cd "$root" && pwd -P)"
scratch="$(mktemp -d "$root/miaostep-release.XXXXXX")"
cleanup() {
    rm -r "$scratch"
}
trap cleanup EXIT

export TMPDIR="$scratch/"
export CARGO_TARGET_DIR="$scratch/target"
export CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
export CLANG_MODULE_CACHE_PATH="$scratch/modules"
export SWIFTPM_MODULECACHE_OVERRIDE="$scratch/swift-cache"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"

# Keep source, registry and temporary paths out of diagnostics embedded
# in the shipped executable. Encoded flags also handle spaces in paths.
flags="${CARGO_ENCODED_RUSTFLAGS:-}"
if [[ -z "$flags" && -n "${RUSTFLAGS:-}" ]]; then
    flags="${RUSTFLAGS// /$'\x1f'}"
fi
# The Rust toolchain may live on a different volume from Cargo and HOME.
sysroot="$(rustc --print sysroot)"
for prefix in "$HOME" "${CARGO_HOME:-$HOME/.cargo}" "$sysroot" "$scratch" "$PWD"; do
    flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$prefix=."
done
export CARGO_ENCODED_RUSTFLAGS="$flags"

app="$scratch/MiaoStep.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/cats"
exe="$app/Contents/MacOS/MiaoStep"
if [[ "${1:-}" == --universal ]]; then
    for triple in aarch64-apple-darwin x86_64-apple-darwin; do
        cargo build --release --locked --features macos-app --target "$triple"
    done
    xcrun lipo -create "$CARGO_TARGET_DIR"/{aarch64,x86_64}-apple-darwin/release/MiaoStep -output "$exe"
    xcrun lipo "$exe" -verify_arch arm64 x86_64
else
    cargo build --release --locked --features macos-app
    cp "$CARGO_TARGET_DIR/release/MiaoStep" "$exe"
fi
cp cats/*.json "$app/Contents/Resources/cats/"
cp macos/Info.plist "$app/Contents/"
# A Windows-only release may have changed the crate version since the last
# Mac package. The updater expects both bundle versions to match the tag.
version="$(cargo metadata --locked --no-deps --format-version 1 | /usr/bin/plutil -extract packages.0.version raw -o - -)"
for key in CFBundleVersion CFBundleShortVersionString; do
    /usr/bin/plutil -replace "$key" -string "$version" "$app/Contents/Info.plist"
done
sips -s format icns cat.ico --out "$app/Contents/Resources/MiaoStep.icns" >/dev/null
codesign --force --sign - "$app"
codesign --verify --strict "$app"

# Stage the signed app beside the destination. Replacing it must not
# discard existing Windows packages or any other files under dist.
mkdir -p dist
stage="$(mktemp -d dist/.package.XXXXXX)"
ditto "$app" "$stage/MiaoStep.app"
codesign --verify --strict "$stage/MiaoStep.app"
if [[ -e dist/MiaoStep.app ]]; then
    mv dist/MiaoStep.app "$stage/previous.app"
fi
if ! mv "$stage/MiaoStep.app" dist/MiaoStep.app; then
    if [[ -d "$stage/previous.app" ]]; then mv "$stage/previous.app" dist/MiaoStep.app; fi
    exit 1
fi
rm -r "$stage"
echo "$PWD/dist/MiaoStep.app"
