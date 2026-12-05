# shellcheck shell=bash
# Adds the app icon and launcher files to a release archive staging directory.
# Sourced by build-release-assets.sh (Linux) and build-release-mac-win.sh (macOS, Windows).
#
#   release_stage_icons <checkout> <stage-dir> linux|macos|windows [version]
#
# Layout inside the archive (next to the `bilterm` binary):
#   icons/                       PNG sizes (incl. the 16/24/32 small variant), .svg, .icns or .ico
#   bilterm.desktop              Linux: freedesktop launcher (Exec=bilterm, Icon=bilterm)
#   Bilterm.app/                 macOS: app bundle (Info.plist CFBundleIconFile=Bilterm,
#                                Resources/Bilterm.icns, MacOS/bilterm + bilterm-launcher)
# scripts/install.sh installs these icons when it installs from a downloaded archive.
# A tag older than these files has no docs/assets/icons/rgba or packaging/: then only what
# exists is staged and a note is printed.

release_stage_icons() {
    local src="$1" stage="$2" os="$3" version="${4:-}"
    local icons="$src/docs/assets/icons" f
    if [[ ! -f "$icons/bilterm.svg" ]]; then
        echo "[bilterm-release] note: no icons in this checkout; archive ships without them" >&2
        return 0
    fi
    mkdir -p "$stage/icons"
    case "$os" in
        linux)
            for f in "$icons"/bilterm-{16,24,32,48,64,128,256,512}.png "$icons/bilterm.svg"; do
                [[ -f "$f" ]] && cp "$f" "$stage/icons/"
            done
            if [[ -f "$src/packaging/linux/bilterm.desktop" ]]; then
                cp "$src/packaging/linux/bilterm.desktop" "$stage/bilterm.desktop"
            fi
            ;;
        macos)
            for f in "$icons/bilterm.icns" "$icons/bilterm-512.png"; do
                [[ -f "$f" ]] && cp "$f" "$stage/icons/"
            done
            release_make_mac_app "$src" "$stage" "$version"
            ;;
        windows)
            for f in "$icons/bilterm.ico" "$icons/bilterm-256.png"; do
                [[ -f "$f" ]] && cp "$f" "$stage/icons/"
            done
            ;;
        *) echo "release_stage_icons: unknown os '$os'" >&2; return 1 ;;
    esac
}

# Bilterm.app around the staged `bilterm` binary (copied in, so the bundle is self-contained
# and can be dragged to /Applications). Double-click runs `bilterm --gui`.
release_make_mac_app() {
    local src="$1" stage="$2" version="${3:-0.0.0}"
    local app="$stage/Bilterm.app"
    if [[ ! -f "$src/packaging/macos/Info.plist" || ! -f "$stage/bilterm" ]]; then
        echo "[bilterm-release] note: no packaging/macos in this checkout; no Bilterm.app" >&2
        return 0
    fi
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    sed "s/@VERSION@/${version#v}/g" "$src/packaging/macos/Info.plist" > "$app/Contents/Info.plist"
    cp "$src/packaging/macos/bilterm-launcher" "$app/Contents/MacOS/bilterm-launcher"
    cp "$stage/bilterm" "$app/Contents/MacOS/bilterm"
    chmod 0755 "$app/Contents/MacOS/bilterm-launcher" "$app/Contents/MacOS/bilterm"
    cp "$src/docs/assets/icons/bilterm.icns" "$app/Contents/Resources/Bilterm.icns"
    if [[ "$(uname -s)" == Darwin ]] && command -v codesign >/dev/null 2>&1; then
        codesign --force --deep --sign - "$app" >/dev/null 2>&1 || true
    fi
}
