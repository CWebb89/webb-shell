#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

config="/etc/nixos"
lock_file="$config/flake.lock"

echo "NixOS Flake Update"
echo "================="
echo
echo "Configuration: $config"
echo
echo "This will update your pinned flake inputs."
echo "Your running system will remain unchanged"
echo "until you perform a rebuild."
echo

if [[ ! -f "$lock_file" ]]; then
    echo "Flake lock file not found." >&2
    exit 1
fi

read -r -p "Update flake inputs? [y/N]: " answer

case "$answer" in
    y|Y|yes|YES)
        ;;
    *)
        echo "Update cancelled."
        exit 0
        ;;
esac

if ! sudo flock -n /run/webb-package.lock bash -euo pipefail -c '
    config="$1"
    lock_file="$config/flake.lock"
    backup="$lock_file.backup-$(date +%Y%m%d-%H%M%S)"

    echo
    echo "Backing up flake.lock..."
    cp -- "$lock_file" "$backup"

    echo
    echo "Updating flake inputs..."

    if nix flake update --flake "$config"; then
        echo
        echo "Flake inputs updated successfully."
        echo
        echo "Previous lock file:"
        echo "$backup"
        echo
        echo "A rebuild is required to apply these changes."
    else
        echo "Flake update failed." >&2
        echo "Restoring previous lock file..." >&2
        cp -- "$backup" "$lock_file"
        exit 1
    fi
' _ "$config"; then
    echo "Another package operation is already running or the update failed." >&2
    exit 1
fi
