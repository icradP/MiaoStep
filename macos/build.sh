#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
set -euo pipefail
cd "$(dirname "$0")/.."

# Opt in per checkout, never store an Apple ID or certificate in the tree.
# A distribution build always uses a separate output and signing policy.
universal=false
mode=""
for arg in "$@"; do
    case "$arg" in
        --universal) universal=true ;;
        --development|--distribution)
            if [[ -n "$mode" ]]; then echo "Choose one signing mode." >&2; exit 2; fi
            mode="$arg" ;;
        *) echo "usage: $0 [--universal] [--development|--distribution]" >&2; exit 2 ;;
    esac
done
if [[ -z "$mode" && -e .git ]]; then
    if [[ "$(git config --local --bool --get miaostep.developmentSigning || true)" == true ]]; then
        mode=--development
    fi
fi

output=dist
identity=-
if [[ "$mode" == --development ]]; then
    # Fail closed when a renewal or an additional certificate makes the
    # choice ambiguous. Falling back to ad hoc would lose the TCC identity.
    identity="$(security find-identity -v -p codesigning |
        awk -v key="${MIAOSTEP_DEVELOPMENT_IDENTITY:-}" '/"Apple Development:/ && (key=="" || toupper(key)==$2) {print $2}')"
    if [[ ! "$identity" =~ ^[[:xdigit:]]{40}$ ]]; then
        echo 'Select one valid Apple Development certificate with MIAOSTEP_DEVELOPMENT_IDENTITY.' >&2
        exit 1
    fi
elif [[ "$mode" == --distribution ]]; then
    output=dist/distribution
    if [[ -n "${MIAOSTEP_DISTRIBUTION_IDENTITY:-}" ]]; then
        identity="$(security find-identity -v -p codesigning |
            awk -v key="$MIAOSTEP_DISTRIBUTION_IDENTITY" '/"Developer ID Application:/ && toupper(key)==$2 {print $2}')"
        if [[ ! "$identity" =~ ^[[:xdigit:]]{40}$ ]]; then
            echo 'MIAOSTEP_DISTRIBUTION_IDENTITY must identify a valid Developer ID Application certificate.' >&2
            exit 1
        fi
    fi
fi

# Keep caches and both architecture builds isolated from the source tree.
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
if [[ "$universal" == true ]]; then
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
if [[ "$mode" == --distribution && "$identity" != - ]]; then
    codesign --force --sign "$identity" --options runtime --timestamp "$app"
else
    codesign --force --sign "$identity" --timestamp=none "$app"
fi
codesign --verify --strict --all-architectures "$app"
if [[ "$mode" == --development ]]; then
    # This check also prevents a team-less local build on a misconfigured Mac.
    codesign --verify --strict --all-architectures \
        -R='identifier "app.miaostep.desktop" and anchor apple generic and certificate leaf[subject.OU] exists' "$app"
fi

# Stage the signed app beside the destination. Replacing it must not
# discard existing Windows packages or any other files under dist.
mkdir -p "$output"
stage="$(mktemp -d "$output/.package.XXXXXX")"
ditto "$app" "$stage/MiaoStep.app"
codesign --verify --strict "$stage/MiaoStep.app"
if [[ -e "$output/MiaoStep.app" ]]; then
    mv "$output/MiaoStep.app" "$stage/previous.app"
fi
if ! mv "$stage/MiaoStep.app" "$output/MiaoStep.app"; then
    if [[ -d "$stage/previous.app" ]]; then mv "$stage/previous.app" "$output/MiaoStep.app"; fi
    exit 1
fi
rm -r "$stage"
echo "$PWD/$output/MiaoStep.app"
