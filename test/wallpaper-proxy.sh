#!/usr/bin/env bash
# Opt-in (ffmpeg with libvpx, ffprobe and jq): bash test/wallpaper-proxy.sh
set -euo pipefail
cd "$(dirname "$0")/.."
d=$(mktemp -d)
trap 'rm -rf -- "$d"' EXIT
export XDG_CACHE_HOME="$d/cache"
src="$d/wide clip.mp4"
ffmpeg -v error -f lavfi -i testsrc2=size=384x216:rate=24 -frames:v 12 \
    -threads 2 -c:v mpeg4 "$src"
playback() { bash bin/wallpaper-proxy.sh "$src" "$1"; }
proxy() { bash bin/wallpaper-proxy.sh "$src" "$1" --build; }

# A picker cache miss must not even probe or encode the file.
mkdir "$d/no-encode"
printf '#!/bin/sh\ntouch "$XDG_CACHE_HOME.called"\nexit 1\n' > "$d/no-encode/ffprobe"
chmod +x "$d/no-encode/ffprobe"
ln -s ffprobe "$d/no-encode/ffmpeg"
[[ $(PATH="$d/no-encode:$PATH" playback 160x108) == "$src" ]]
[[ ! -e $XDG_CACHE_HOME.called && ! -d $XDG_CACHE_HOME ]]

# Native, small and invalid targets use the untouched file. So does a clip
# whose height is needed in full for PreserveAspectCrop.
[[ $(proxy 384x216) == "$src" ]]
[[ $(proxy 768x432) == "$src" ]]
[[ $(proxy 100x216) == "$src" ]]
[[ $(proxy 0x0) == "$src" ]]

# Still cards and video posters share a bounded format. Reopening a
# prepared card must not start a decoder, even for unusual file names.
still="$d/wide #1.png"
ffmpeg -v error -i "$src" -frames:v 1 -threads 1 "$still"
for input in "$src" "$still"; do
    card=$(bash bin/wallpaper-thumb.sh "$input" card)
    [[ -s $card ]]
    [[ $(ffprobe -v error -select_streams v -show_entries stream=width,height -of csv=p=0 "$card") == 900,420 ]]
    [[ $(PATH="$d/no-encode:$PATH" bash bin/wallpaper-thumb.sh "$input" card) == "$card" ]]
    classic=$(bash bin/wallpaper-thumb.sh "$input" classic)
    [[ $(ffprobe -v error -select_streams v -show_entries stream=width,height -of csv=p=0 "$classic") == 750,480 ]]
    [[ $(PATH="$d/no-encode:$PATH" bash bin/wallpaper-thumb.sh "$input" classic) == "$classic" ]]
    [[ ! -e $XDG_CACHE_HOME.called ]]
done

out=$(proxy 160x108)
[[ $out != "$src" && -s $out ]]
[[ $(playback 160x108) == "$out" ]]
# Fit to cover, not inside: retain all 108 vertical pixels and crop at
# display time. Compare every decoded plane and frame timestamp.
ffmpeg -v error -i "$src" -vf scale=192:108:flags=lanczos -f framemd5 "$d/source"
ffmpeg -v error -i "$out" -f framemd5 "$d/proxy"
cmp "$d/source" "$d/proxy"
other=$(proxy 192x90)
[[ $other != "$out" && $other != "$src" && -s $other ]]

# A failed encode must not publish a partial file or block playback.
mkdir "$d/mock"
printf '#!/bin/sh\nexit 1\n' > "$d/mock/ffmpeg"
chmod +x "$d/mock/ffmpeg"
[[ $(PATH="$d/mock:$PATH" proxy 128x72) == "$src" ]]
[[ $(proxy 128x72) != "$src" ]]
echo 'PASS  lossless wallpaper scaling, timestamps, cache and fallback'
