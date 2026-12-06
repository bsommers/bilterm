#!/usr/bin/env bash
# Regenerates every bilterm app-icon raster from the two SVG sources.
#
#   docs/assets/icons/bilterm.svg        full icon       -> 48, 64, 128, 256, 512, 1024 px
#   docs/assets/icons/bilterm-small.svg  small variant   -> 16, 24, 32 px
#
# Outputs (all committed; rerun after editing either SVG):
#   docs/assets/icons/bilterm-{16,24,32,48,64,128,256,512,1024}.png
#   docs/assets/icons/bilterm-icon.png     (512 px, kept for existing links)
#   docs/assets/icons/bilterm.ico          16/24/32/48/64/256, PNG entries
#   docs/assets/icons/bilterm.icns         icp4 icp5 icp6 ic07..ic14 (1x and @2x)
#   docs/assets/icons/rgba/bilterm-{16,32,48,128}.rgba
#                                          raw RGBA the X11 GUI embeds for _NET_WM_ICON
#
# Needs: python3 (standard library only) and one SVG rasterizer, tried in this order:
#   rsvg-convert (librsvg2-bin / brew librsvg), inkscape (1.x), magick (ImageMagick 7).
# Force one with BILTERM_ICON_RASTERIZER=rsvg|inkscape|magick. Every PNG is re-encoded by
# gen_icons.py, so output bytes depend only on the rendered pixels.
#
# Usage: scripts/gen-icons.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIR="$ROOT/docs/assets/icons"
PY=(python3 "$ROOT/scripts/gen_icons.py")
FULL="$DIR/bilterm.svg"
SMALL="$DIR/bilterm-small.svg"

pick_rasterizer() {
    local want="${BILTERM_ICON_RASTERIZER:-}"
    for r in rsvg inkscape magick; do
        [[ -n "$want" && "$want" != "$r" ]] && continue
        case "$r" in
            rsvg) command -v rsvg-convert >/dev/null && { echo rsvg; return; } ;;
            inkscape) command -v inkscape >/dev/null && { echo inkscape; return; } ;;
            magick) command -v magick >/dev/null && { echo magick; return; } ;;
        esac
    done
    echo "gen-icons: no SVG rasterizer found (install rsvg-convert, inkscape or ImageMagick 7)" >&2
    exit 1
}

RASTER="$(pick_rasterizer)"
command -v python3 >/dev/null || { echo "gen-icons: python3 is required" >&2; exit 1; }

render() { # svg size out.png
    case "$RASTER" in
        rsvg) rsvg-convert -w "$2" -h "$2" -o "$3" "$1" ;;
        inkscape) inkscape "$1" -w "$2" -h "$2" -o "$3" 2>/dev/null ;;
        magick) magick -background none -density "$(( 96 * $2 / 1024 + 1 ))" "$1" -resize "${2}x${2}!" "PNG32:$3" ;;
    esac
}

echo "gen-icons: rasterizer=$RASTER"
for s in 16 24 32; do render "$SMALL" "$s" "$DIR/bilterm-$s.png"; done
for s in 48 64 128 256 512 1024; do render "$FULL" "$s" "$DIR/bilterm-$s.png"; done
PNGS=()
for s in 16 24 32 48 64 128 256 512 1024; do PNGS+=("$DIR/bilterm-$s.png"); done
"${PY[@]}" normalize "${PNGS[@]}"
for s in 16 24 32 48 64 128 256 512 1024; do "${PY[@]}" check "$DIR/bilterm-$s.png" "$s"; done
cp -f "$DIR/bilterm-512.png" "$DIR/bilterm-icon.png"

"${PY[@]}" ico "$DIR/bilterm.ico" "$DIR"/bilterm-{16,24,32,48,64,256}.png

# icns: 16/32 pt and their @2x use the small variant only where the pixel size is <= 32.
"${PY[@]}" icns "$DIR/bilterm.icns" \
    "icp4=$DIR/bilterm-16.png" "icp5=$DIR/bilterm-32.png" "icp6=$DIR/bilterm-64.png" \
    "ic07=$DIR/bilterm-128.png" "ic08=$DIR/bilterm-256.png" "ic09=$DIR/bilterm-512.png" \
    "ic10=$DIR/bilterm-1024.png" "ic11=$DIR/bilterm-32.png" "ic12=$DIR/bilterm-64.png" \
    "ic13=$DIR/bilterm-256.png" "ic14=$DIR/bilterm-512.png"

mkdir -p "$DIR/rgba"
for s in 16 32 48 128; do "${PY[@]}" rgba "$DIR/bilterm-$s.png" "$DIR/rgba/bilterm-$s.rgba"; done
echo "gen-icons: done ($RASTER)"
