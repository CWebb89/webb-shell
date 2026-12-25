#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

echo "Rebuilding NixOS..."
echo

if ! sudo flock -n /run/webb-package.lock \
    nixos-rebuild switch --flake "/etc/nixos#$(uname -n)"; then
    echo "Another package operation is already running or the rebuild failed." >&2
    exit 1
fi
