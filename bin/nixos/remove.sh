#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

package="${1:-}"

if [[ -z "$package" ]]; then
    echo "Usage: remove.sh <package>"
    exit 1
fi

if [[ ! "$package" =~ ^[a-zA-Z0-9_-]+(\.[a-zA-Z0-9_-]+)*$ ]]; then
    echo "Invalid package attribute." >&2
    exit 1
fi

if ! "$script_dir/installed.sh" |
    jq -e --arg pkg "$package" \
        'index($pkg) != null' >/dev/null; then

    echo "$package is not managed by Webb-shell."
    exit 1
fi

echo "NixOS Package Removal"
echo "====================="
echo
echo "Package: $package"
echo

read -r -p "Remove this package from your configuration? [y/N]: " answer

case "$answer" in
    y|Y|yes|YES)
        sudo webb-package remove "$package"
        ;;
    *)
        echo "Removal cancelled."
        exit 0
        ;;
esac

echo

read -r -p "Rebuild NixOS now? [y/N]: " answer

case "$answer" in
    y|Y|yes|YES)
        "$script_dir/rebuild.sh"
        ;;
    *)
        echo "Package selection saved."
        echo "Rebuild later to complete removal."
        ;;
esac
