#!/usr/bin/env bash
# Build a universal AppImage (works on Ubuntu, Fedora, Arch, openSUSE, Void, etc.)

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

ARCH="$(uname -m)"
command -v cargo >/dev/null || { echo "cargo missing" >&2; exit 1; }
command -v curl >/dev/null || { echo "curl missing" >&2; exit 1; }
APP_NAME="KPlayer"
APP_ID="org.linuxmediaplayer.Player"
APPDIR="$ROOT_DIR/target/AppDir"
DIST_DIR="$ROOT_DIR/dist"

echo "=== Building $APP_NAME AppImage ($ARCH) ==="

# 1. Build release binary
cargo build --release --features "wayland,x11"
BINARY="$ROOT_DIR/target/release/linux-media-player"
if [[ ! -f "$BINARY" ]]; then
    echo "Error: release binary not found at $BINARY"
    exit 1
fi

# 2. Prepare AppDir layout
rm -rf "$APPDIR"
mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/lib" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
    "$APPDIR/usr/share/metainfo"

cp "$BINARY" "$APPDIR/usr/bin/linux-media-player"
chmod +x "$APPDIR/usr/bin/linux-media-player"

cp "$ROOT_DIR/packaging/${APP_ID}.desktop" "$APPDIR/${APP_ID}.desktop"
cp "$ROOT_DIR/packaging/${APP_ID}.desktop" "$APPDIR/usr/share/applications/${APP_ID}.desktop"
cp "$ROOT_DIR/packaging/${APP_ID}.svg" "$APPDIR/${APP_ID}.svg"
cp "$ROOT_DIR/packaging/${APP_ID}.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/${APP_ID}.svg"
cp "$ROOT_DIR/packaging/${APP_ID}.metainfo.xml" "$APPDIR/usr/share/metainfo/${APP_ID}.metainfo.xml"

# 3. Bundle non-core shared libraries (notably libmpv and codec/media deps)
# Exclude glibc, OpenGL/EGL/Wayland/X11/DRM/Vulkan/audio-daemon base libraries
# per AppImage portability best practices so host GPU drivers & display servers work.
EXCLUDE_REGEX='^(linux-vdso|ld-linux|libc\.|libm\.|libdl\.|librt\.|libpthread\.|libresolv\.|libutil\.|libnss_|libnsl\.|libgcc_s\.|libstdc\+\+\.|libGL|libEGL|libGLES|libglapi|libgbm|libdrm|libvulkan|libwayland-|libX11|libXext|libXfixes|libXrender|libXrandr|libXcursor|libXi|libxcb|libxkbcommon|libasound\.|libpulse|libpipewire|libjack|libdbus-1|libsystemd|libexpat|libfontconfig|libfreetype|libz\.|libgmp|libhogweed|libnettle|libgnutls|libp11-kit)'

copy_deps() {
    local target_bin="$1"
    local deps
    deps="$(ldd "$target_bin")"
    if grep -q "not found" <<< "$deps"; then
        echo "Missing library dependency in $target_bin" >&2
        echo "$deps" >&2
        return 1
    fi
    printf "%s\n" "$deps" | awk '/=> \// {print $1, $3}' | while read -r base lib; do
        if [[ "$base" =~ $EXCLUDE_REGEX ]]; then
            continue
        fi
        if [[ -f "$lib" && ! -f "$APPDIR/usr/lib/$base" ]]; then
            cp -L "$lib" "$APPDIR/usr/lib/$base"
            chmod 755 "$APPDIR/usr/lib/$base"
        fi
    done
}

echo "Bundling libmpv and media dependencies..."
copy_deps "$BINARY"

# Second pass for transitive deps of bundled libs (like libavcodec/libass/libplacebo)
for lib in "$APPDIR/usr/lib/"*.so*; do
    [[ -f "$lib" ]] || continue
    copy_deps "$lib"
done

# Keep the Ubuntu VA stack as a fallback, separate from the host's Mesa driver.
mkdir -p "$APPDIR/usr/lib/va-fallback"
for lib in "$APPDIR"/usr/lib/libva{,-drm,-x11,-wayland}.so.2; do
    if [[ -f "$lib" ]]; then mv "$lib" "$APPDIR/usr/lib/va-fallback/"; fi
done

# 4. Create AppRun
cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "$0")")"
# Use the host loader and its distro-specific driver paths when all required
# VA libraries resolve. Otherwise keep the bundled set together.
libs="$HERE/usr/lib"
fallback="$libs/va-fallback"
export LD_LIBRARY_PATH="$libs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export KPLAYER_VA_STACK=system
if [[ -f "$fallback/libva.so.2" ]]; then
    # The dynamic loader lists dependencies without executing the player.
    resolved="$(LD_TRACE_LOADED_OBJECTS=1 "$HERE/usr/bin/linux-media-player" 2>/dev/null)" || resolved=""
    if [[ "$resolved" != *"libva.so.2 => /"* || "$resolved" == *"not found"* ]]; then
        export KPLAYER_VA_STACK=bundled
        export LD_LIBRARY_PATH="$fallback:$LD_LIBRARY_PATH"
        if [[ -z "${LIBVA_DRIVERS_PATH:-}" ]]; then
            case "$(uname -m)" in
                x86_64) multi=x86_64-linux-gnu ;;
                aarch64) multi=aarch64-linux-gnu ;;
                *) multi=unknown ;;
            esac
            paths=""
            for dir in /usr/lib64/dri-nonfree /usr/lib64/dri-freeworld /usr/lib64/dri "/usr/lib/$multi/dri" /usr/lib/dri /usr/local/lib/dri; do
                if [[ -d "$dir" ]]; then paths="${paths:+$paths:}$dir"; fi
            done
            if [[ -n "$paths" ]]; then export LIBVA_DRIVERS_PATH="$paths"; fi
        fi
    fi
fi
export LC_NUMERIC=C
exec "${HERE}/usr/bin/linux-media-player" "$@"
EOF
chmod +x "$APPDIR/AppRun"

# 5. Locate or fetch appimagetool
mkdir -p "$DIST_DIR"
APPIMAGETOOL="$(command -v appimagetool || true)"
if [[ -z "$APPIMAGETOOL" ]]; then
    TOOL_CACHE="$ROOT_DIR/target/appimagetool-${ARCH}.AppImage"
    if [[ ! -x "$TOOL_CACHE" ]]; then
        case "$ARCH" in
            x86_64)  URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage" ;;
            aarch64) URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-aarch64.AppImage" ;;
            *) echo "Unsupported architecture for appimagetool: $ARCH"; exit 1 ;;
        esac
        echo "Downloading appimagetool from $URL..."
        curl -fL "$URL" -o "$TOOL_CACHE"
        chmod +x "$TOOL_CACHE"
    fi
    APPIMAGETOOL="$TOOL_CACHE"
fi

OUT_FILE="$DIST_DIR/${APP_NAME}-${ARCH}.AppImage"
echo "Generating $OUT_FILE..."
ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" "$APPDIR" "$OUT_FILE"
chmod +x "$OUT_FILE"

echo ""
echo "=== AppImage Build Complete ==="
echo "Output: $OUT_FILE"
ls -lh "$OUT_FILE"
