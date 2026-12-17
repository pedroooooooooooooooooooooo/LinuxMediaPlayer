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

# Prepare an isolated source tree; do not delete user-owned vendor or Cargo config.
STAGE="$(mktemp -d)"
trap 'rm -rf -- "$STAGE"' EXIT
mkdir -p "$STAGE/.cargo"
cp -a "$ROOT_DIR/src" "$ROOT_DIR/packaging" "$ROOT_DIR/Cargo.toml" "$ROOT_DIR/build.rs" "$ROOT_DIR/LICENSE" "$STAGE/"
if [[ -f "$ROOT_DIR/Cargo.lock" ]]; then
    cp "$ROOT_DIR/Cargo.lock" "$STAGE/"
fi
echo "Vendoring Cargo crates for offline Flatpak build..."
(
    cd "$STAGE"
    if [[ ! -f Cargo.lock ]]; then cargo generate-lockfile; fi
    cargo vendor --locked vendor > .cargo/config.toml
)
MANIFEST="$STAGE/packaging/${APP_ID}.yml"

mkdir -p "$ROOT_DIR/target"
echo "Running flatpak-builder..."
flatpak-builder \
    --state-dir="$ROOT_DIR/target/flatpak-state" \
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
