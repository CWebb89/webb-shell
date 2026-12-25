#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

echo "Available system generations:"
echo

nixos-rebuild list-generations

echo
echo "This will activate the previous system generation."
echo "Your source configuration files will not be reverted."
echo

read -r -p "Continue with rollback? [y/N]: " answer

case "$answer" in
    y|Y|yes|YES)
        if ! sudo flock -n /run/webb-package.lock \
            nixos-rebuild switch --rollback; then
            echo "Another package operation is already running or the rollback failed." >&2
            exit 1
        fi
        ;;
    *)
        echo "Rollback cancelled."
        exit 0
        ;;
esac
