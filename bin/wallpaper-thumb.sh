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
cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/webb-shell/wallpaper-thumbs"
mkdir -p "$cache_dir"

key="$(printf '%s|%s|%s|%s' "$(realpath -- "$src")" "$(stat -c '%Y:%s' -- "$src")" "$width" | sha1sum | cut -d' ' -f1)"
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
            -threads 1 -filter_threads 1 -max_pixels 35389440 -i "$src" \
            -map 0:V:0 -an -sn -dn -frames:v 1 -threads 1 \
            -vf "scale='min($width,iw)':-2" -q:v 3 "$tmp" >/dev/null 2>&1 || exit 0
        [[ -s $tmp ]] || exit 0
        mv -f "$tmp" "$out"
        find "$cache_dir" -maxdepth 1 -name '*.jpg' -mtime +30 -delete 2>/dev/null || true
    fi
fi

printf '%s\n' "$out"
