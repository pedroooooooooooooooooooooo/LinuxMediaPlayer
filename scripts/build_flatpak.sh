#!/usr/bin/env bash
# Build a universal Flatpak bundle (.flatpak) using flatpak-builder

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

APP_ID="org.linuxmediaplayer.Player"
MANIFEST="$ROOT_DIR/packaging/${APP_ID}.yml"
BUILD_DIR="$ROOT_DIR/target/flatpak-build"
REPO_DIR="$ROOT_DIR/target/flatpak-repo"
DIST_DIR="$ROOT_DIR/dist"
ARCH="$(uname -m)"

echo "=== Building $APP_ID Flatpak ($ARCH) ==="

for cmd in flatpak flatpak-builder cargo; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Missing required command: $cmd"
        echo "Install flatpak and flatpak-builder from your distribution's package manager."
        exit 1
    fi
done

# Ensure Flathub remote and SDK/Platform 24.08 are installed
flatpak remote-add --if-not-exists --user flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user -y flathub \
    org.freedesktop.Platform//24.08 \
    org.freedesktop.Sdk//24.08 \
    org.freedesktop.Sdk.Extension.rust-stable//24.08

# Vendor Cargo dependencies so flatpak-builder can compile offline
mkdir -p "$ROOT_DIR/.cargo"
cleanup_vendor() {
    rm -rf "$ROOT_DIR/vendor" "$ROOT_DIR/.cargo/config.toml"
}
trap cleanup_vendor EXIT

echo "Vendoring Cargo crates for offline Flatpak build..."
cargo vendor "$ROOT_DIR/vendor" > "$ROOT_DIR/.cargo/config.toml"

echo "Running flatpak-builder..."
flatpak-builder \
    --user \
    --force-clean \
    --repo="$REPO_DIR" \
    "$BUILD_DIR" \
    "$MANIFEST"

mkdir -p "$DIST_DIR"
OUT_BUNDLE="$DIST_DIR/LinuxMediaPlayer-${ARCH}.flatpak"
flatpak build-bundle "$REPO_DIR" "$OUT_BUNDLE" "$APP_ID"

echo ""
echo "=== Flatpak Build Complete ==="
echo "Bundle: $OUT_BUNDLE"
echo "Install locally with: flatpak install --user $OUT_BUNDLE"
ls -lh "$OUT_BUNDLE"
