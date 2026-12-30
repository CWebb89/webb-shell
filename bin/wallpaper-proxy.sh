#!/usr/bin/env bash
# Print an existing display-sized copy or the original. Playback must never
# wait for an encode. Only an explicit --build may create a lossless copy.
# Usage: wallpaper-proxy.sh <video> [WxH] [--build]
set -euo pipefail

src="${1:-}"
[[ -n $src && -f $src ]] || exit 1
original() { printf '%s\n' "$src"; exit 0; }

box="${2:-1920x1080}"
[[ $box =~ ^([1-9][0-9]{0,4})x([1-9][0-9]{0,4})$ ]] || original
max_w=${BASH_REMATCH[1]}
max_h=${BASH_REMATCH[2]}

cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/webb-shell/wallpaper-proxies"
real="$(realpath -- "$src")" || original
stamp="$(stat -Lc '%y:%s' -- "$real")" || original
key="$(printf '%s\0' "$real" "$stamp" "$box" | sha256sum | cut -d' ' -f1)" || original
out="$cache_dir/vp9-lossless-$key.mp4"
if [[ -s $out ]]; then
    printf '%s\n' "$out"
    exit 0
fi

[[ ${3:-} == --build ]] || original
mkdir -p "$cache_dir" || original

# Only resize square-pixel, unrotated 8-bit 4:2:0. Do not silently convert
# HDR, drop bit depth or change the geometry of an anamorphic source.
dims="$(ffprobe -v error -select_streams V:0 -show_entries \
    stream=width,height,pix_fmt,sample_aspect_ratio,color_transfer:stream_side_data=rotation \
    -of json "$real" 2>/dev/null | jq -er '
    .streams[0] | select(.pix_fmt == "yuv420p" and
        (.sample_aspect_ratio // "1:1") == "1:1" and
        .color_transfer != "smpte2084" and .color_transfer != "arib-std-b67" and
        all(.side_data_list[]?; (.rotation // 0) == 0)) |
    "\(.width) \(.height)"')" || original
read -r iw ih <<< "$dims"
# PreserveAspectCrop needs BOTH axes at least as large as the output.
# Round up to even pixels; never upscale or re-encode native-size clips.
(( iw > max_w && ih > max_h )) || original
if (( iw * max_h > ih * max_w )); then
    h=$(( (max_h + 1) / 2 * 2 ))
    w=$(( (iw * h + 2 * ih - 1) / (2 * ih) * 2 ))
else
    w=$(( (max_w + 1) / 2 * 2 ))
    h=$(( (ih * w + 2 * iw - 1) / (2 * iw) * 2 ))
fi
(( w < iw && h < ih )) || original

# Bound first-use RAM, work and disk. A file-size limit fails the encode
# rather than letting ffmpeg publish a successful but truncated loop (-fs).
tmp="$(mktemp "$cache_dir/.tmp.XXXXXX.mp4")" || original
trap 'rm -f -- "$tmp"' EXIT
trap 'kill "$worker" 2>/dev/null || true; exit 1' TERM INT HUP
(
    ulimit -f 524288
    exec timeout 900 nice -n 10 ffmpeg -v error -nostdin -y -xerror \
        -threads 2 -filter_threads 2 -i "$real" -map 0:V:0 -an -sn -dn \
        -vf "scale=$w:$h:flags=lanczos" -fps_mode passthrough \
        -c:v libvpx-vp9 -lossless 1 -deadline realtime -cpu-used 7 \
        -row-mt 1 -tile-columns 2 -threads 3 -lag-in-frames 0 "$tmp"
) >/dev/null 2>&1 &
worker=$!
wait "$worker" || original
trap - TERM INT HUP
[[ -s $tmp ]] && mv -f -- "$tmp" "$out" || original
find "$cache_dir" -maxdepth 1 -name 'vp9-lossless-*.mp4' -mtime +30 -delete 2>/dev/null || true
printf '%s\n' "$out"
