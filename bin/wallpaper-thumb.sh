#!/usr/bin/env bash
# Cache a poster frame for a video wallpaper so the wallpaper picker can draw a
# card for it without decoding video in the picker: the frame is a still JPEG at
# card resolution, keyed by path, mtime, size and width, and reused afterwards.
# Prints the poster path, or nothing when no frame could be extracted (the
# picker then falls back to its placeholder card). The shell's background
# wallpaper still plays the clip through BackgroundVideo.qml as before.
# Usage: wallpaper-thumb.sh <video-path> [width]
set -euo pipefail

src="${1:-}"
[[ -n $src && -f $src ]] || exit 0

width="${2:-562}"
umask 077
if [[ $width == classic ]]; then
    filter="crop='min(iw,ih*25/16)':'min(ih,iw*16/25)',scale=750:480"
elif [[ $width == card ]]; then
    # Bound both axes even for a panorama or a tall portrait. Crop before scaling.
    filter="crop='min(iw,ih*15/7)':'min(ih,iw*7/15)',scale=900:420"
else
    [[ $width =~ ^[0-9]{2,4}$ ]] || exit 2
    filter="scale='min($width,iw)':-2"
fi
cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/webb-shell/wallpaper-thumbs"
mkdir -p "$cache_dir"

key="$(printf '%s|%s|%s|%s' "$(realpath -- "$src")" "$(stat -c '%y:%s' -- "$src")" "$width" | sha1sum | cut -d' ' -f1)"
out="$cache_dir/$key.jpg"

if [[ ! -s $out ]]; then
    # PathView creates several cards together. Serialize new decodes (even
    # across picker reloads) and check again after acquiring the lock.
    exec 9>"$cache_dir/.decode.lock"
    flock -w 8 9 || exit 0
    if [[ ! -s $out ]]; then
        tmp="$(mktemp "$cache_dir/.tmp.XXXXXX.jpg")"
        trap 'rm -f -- "$tmp"' EXIT
        # Only the first frame: no seek through a long GOP. Keep the
        # decoder, filter and JPEG encoder at one thread each.
        timeout -k 1 4 nice -n 15 ffmpeg -v error -nostdin -y \
            -threads 1 -filter_threads 1 -max_pixels 35389440 -protocol_whitelist file,pipe -i "$src" \
            -map 0:V:0 -an -sn -dn -frames:v 1 -threads 1 \
            -vf "$filter" -q:v 3 "$tmp" >/dev/null 2>&1 || exit 0
        [[ -s $tmp ]] || exit 0
        mv -f "$tmp" "$out"
        # Only evict our own hashed previews. Serialize eviction with decoding.
        python3 -B - "$cache_dir" "$out" <<'PY'
from pathlib import Path
import re, sys
root, current = map(Path, sys.argv[1:])
files = [p for p in root.iterdir() if re.fullmatch(r"[0-9a-f]{40}\.jpg", p.name) and p.is_file()]
total = 0
for i, p in enumerate(sorted(files, key=lambda p: (p != current, -p.stat().st_mtime_ns))):
    total += p.stat().st_size
    if i >= 384 or total > 96 << 20:
        p.unlink(missing_ok=True)
PY
    fi
fi

printf '%s\n' "$out"
