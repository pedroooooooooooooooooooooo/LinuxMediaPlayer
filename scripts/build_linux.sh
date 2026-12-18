#!/usr/bin/env bash
# Linux Media Player - Universal Linux Build Script
# Works across Debian/Ubuntu, Fedora/RHEL, Arch/Manjaro, openSUSE, Void, Alpine, etc.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "=== Linux Media Player - Universal Linux Build ==="

check_cmd() {
    command -v "$1" >/dev/null 2>&1
}

install_deps() {
    if check_cmd apt-get; then
        echo "Detected apt-get (Debian/Ubuntu/Mint/Pop!_OS)..."
        sudo apt-get update
        sudo apt-get install -y \
            build-essential pkg-config cargo rustc \
            libmpv-dev libwayland-dev libxkbcommon-dev libx11-dev \
            libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
            libgl1-mesa-dev libegl1-mesa-dev fonts-noto-core
    elif check_cmd dnf; then
        echo "Detected dnf (Fedora/RHEL/Nobara)..."
        sudo dnf install -y \
            gcc pkgconf-pkg-config cargo rust \
            mpv-libs-devel wayland-devel libxkbcommon-devel libX11-devel \
            libxcb-devel mesa-libGL-devel mesa-libEGL-devel google-noto-sans-fonts
    elif check_cmd pacman; then
        echo "Detected pacman (Arch/Manjaro/EndeavourOS)..."
        sudo pacman -S --needed \
            base-devel pkgconf rust mpv wayland libxkbcommon libx11 \
            libxcb mesa noto-fonts
    elif check_cmd zypper; then
        echo "Detected zypper (openSUSE)..."
        sudo zypper install -y \
            gcc pkg-config cargo rust \
            mpv-devel wayland-devel libxkbcommon-devel libX11-devel \
            libxcb-devel Mesa-libGL-devel Mesa-libEGL-devel noto-sans-fonts
    elif check_cmd xbps-install; then
        echo "Detected xbps-install (Void Linux)..."
        sudo xbps-install -Sy \
            base-devel pkg-config cargo rust \
            mpv-devel wayland-devel libxkbcommon-devel libX11-devel \
            libxcb-devel MesaLib-devel noto-fonts-ttf
    elif check_cmd apk; then
        echo "Detected apk (Alpine Linux)..."
        sudo apk add \
            build-base pkgconf cargo rust \
            mpv-dev wayland-dev libxkbcommon-dev libx11-dev \
            libxcb-dev mesa-dev font-noto
    else
        echo "Could not detect a supported package manager."
        echo "Please ensure the following are installed:"
        echo "  - Rust & Cargo (https://rustup.rs)"
        echo "  - pkg-config & C compiler (gcc/clang)"
        echo "  - libmpv development headers (mpv.pc)"
        echo "  - Wayland, X11, xkbcommon, xcb, OpenGL/EGL dev headers"
        exit 1
    fi
}

# Install dependencies only when explicitly requested.
if [[ "${1:-}" == "--install-deps" ]]; then
    install_deps
fi
if ! check_cmd cargo || ! check_cmd rustc || ! check_cmd pkg-config || ! pkg-config --exists mpv; then
    echo "Required build dependencies missing. Re-run with --install-deps or install them manually." >&2
    exit 1
fi
rustc_version="$(rustc --version | awk '{print $2}')"
IFS=. read -r major minor _ <<< "$rustc_version"
if (( major == 1 && minor < 81 )); then
    echo "Rust $rustc_version is too old; install a current stable toolchain." >&2
    exit 1
fi

echo "Building release binary..."
cargo build --release --features "wayland,x11"

BINARY="target/release/linux-media-player"
if [[ -f "$BINARY" ]]; then
    echo ""
    echo "=== Build Successful ==="
    echo "Binary: $BINARY"
    echo "Size: $(du -h "$BINARY" | cut -f1)"
    echo ""
    echo "To run: ./$BINARY [files...]"
    echo "To package as AppImage: ./scripts/build_appimage.sh"
    echo "To package as Flatpak:  ./scripts/build_flatpak.sh"
else
    echo "Build failed - binary not found"
    exit 1
fi
