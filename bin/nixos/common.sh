#!/usr/bin/env bash

set -euo pipefail

NIXOS_CONFIG="${WEBB_NIXOS_CONFIG:-/etc/nixos}"
NIXOS_HOST="${WEBB_NIXOS_HOST:-$(uname -n)}"

require_nixos() {
    local os="unknown"

    if [[ -r /etc/os-release ]]; then
        os=$(source /etc/os-release; printf '%s' "${ID:-unknown}")
    fi

    if [[ "$os" != "nixos" ]]; then
        echo "This operation requires NixOS." >&2
        return 1
    fi
}

require_flake() {
    if [[ ! -f "$NIXOS_CONFIG/flake.nix" ]]; then
        echo "NixOS flake not found: $NIXOS_CONFIG" >&2
        return 1
    fi

    if [[ ! -f "$NIXOS_CONFIG/flake.lock" ]]; then
        echo "NixOS flake lock not found." >&2
        return 1
    fi
}

nixpkgs_path() {
    nix eval --raw --no-write-lock-file \
        "$NIXOS_CONFIG#nixosConfigurations.$NIXOS_HOST.pkgs.path"
}

require_nixos
require_flake
