#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

case "${1:-}" in
    --json)
        nixos-rebuild list-generations --json
        ;;
    "")
        nixos-rebuild list-generations
        ;;
    *)
        echo "Usage: generations.sh [--json]" >&2
        exit 1
        ;;
esac
