#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

packages_file="$NIXOS_CONFIG/modules/software/packages.json"

if [[ ! -f "$packages_file" ]]; then
    echo "Package selection file not found: $packages_file" >&2
    exit 1
fi

jq -e '
    if type != "array" then
        error("Expected a package array")
    elif any(.[]; type != "string") then
        error("Expected package attribute strings")
    else
        unique | sort
    end
' "$packages_file"
