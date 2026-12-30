#!/usr/bin/env bash
# Only tune the "always" policy measured on this host. Respect explicit
# allocator settings, and never replace or clear an existing preload.
set -eu
qs=$1
repo=$2
lib=$repo/bin/webb-allocator.so
policy=/sys/kernel/mm/transparent_hugepage/enabled
# The loader splits preload paths on spaces/colons and expands $ tokens.
if [[ -z ${LD_PRELOAD+x} && -z ${MALLOC_CONF+x} && -f $lib && -r $lib && -r $policy &&
      $lib != *[[:space:]:]* && $lib != *'$'* ]] &&
   read -r mode < "$policy" && [[ $mode == *'[always]'* ]]; then
    export LD_PRELOAD="$lib"
fi
# Force VAAPI for video-wallpaper decode when the host has a VAAPI driver and
# a render node. Left to Qt's default, the FFmpeg backend brings up NVIDIA
# CUDA surfaces, which cost roughly 200 MB more and wake the offload-only
# dGPU. Without this the software fallback still works, just dearer.
if [[ -z ${QT_FFMPEG_DECODING_HW_DEVICE_TYPES+x} && -e /dev/dri/renderD128 ]] &&
   compgen -G '/usr/lib/dri/*_drv_video.so' >/dev/null; then
    export QT_FFMPEG_DECODING_HW_DEVICE_TYPES=vaapi
    # Qt also probes encoders during playback. Leaving this list automatic
    # loads CUDA even when every decoded frame uses the integrated GPU.
    if [[ -z ${QT_FFMPEG_ENCODING_HW_DEVICE_TYPES+x} ]]; then
        export QT_FFMPEG_ENCODING_HW_DEVICE_TYPES=vaapi
    fi
fi
exec "$qs" -p "$repo"
