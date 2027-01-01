#!/usr/bin/env bash
# Menu action. Update only the selected field in the watched config.
set -euo pipefail
case ${1-} in
    print|peel|bloom|auto) field=wallpaperTransition ;;
    peeled|filled) field=stickerBacking ;;
    *) exit 2 ;;
esac
cfg=${WEBB_SHELL_CONFIG:-"$HOME/.config/webb-shell/config.json"}
[[ -f $cfg ]] || exit 1
tmp=$(mktemp "$cfg.XXXXXX")
trap 'rm -f -- "$tmp"' EXIT
jq -e --arg field "$field" --arg style "$1" '.[$field] = $style' "$cfg" > "$tmp"
mv -- "$tmp" "$cfg"
