#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

os="unknown"

if [[ -r /etc/os-release ]]; then
    os="$(source /etc/os-release; printf '%s' "${ID:-unknown}")"
fi

action="${1:-}"
argument="${2:-}"

case "$action" in
    capabilities|preview-operation|request-operation|operation|active-operation|recent-operations|cancel-operation)
        exec "$script_dir/packages-dbus.sh" "$@"
        ;;
esac

# Prefer the Rust D-Bus backend for supported operations.

if [[ "$os" == "nixos" || "$os" == "arch" ]]; then
    case "$action" in
        info|installed)
            if response="$("$script_dir/packages-dbus.sh" "$action")"; then
                printf '%s\n' "$response"
                exit 0
            fi

            echo "Rust backend unavailable; using shell backend." >&2
            ;;

        search)
            if [[ -z "$argument" ]]; then
                echo "[]"
                exit 0
            fi

            if "$script_dir/packages-dbus.sh" supports-search; then
                exec "$script_dir/packages-dbus.sh" search "$argument"
            fi

            echo "Rust search unavailable; using shell backend." >&2
            ;;

        generations)
            if [[ "$os" == "nixos" ]] &&
                "$script_dir/packages-dbus.sh" supports-generations; then
                exec "$script_dir/packages-dbus.sh" generations
            fi

            echo "Rust generations unavailable; using shell backend." >&2
            ;;
    esac
fi

# Existing shell backend.

case "$action" in
    info)
        jq -n --arg os "$os" '
            {
                os: $os,
                backend: (
                    if $os == "nixos" then "nix"
                    elif $os == "arch" then "pacman"
                    else "unsupported"
                    end
                ),
                supported: ($os == "nixos"),
                declarative: ($os == "nixos"),
                search: ($os == "nixos"),
                selectedPackages: ($os == "nixos"),
                selectedPackagesScope: "unsupported",
                generations: ($os == "nixos"),
                operations: [],
                transport: "shell",
                adminAvailable: false,
                adminError: "admin_unavailable: shell fallback cannot perform native operations"
            }
        '
        ;;

    search|installed|generations)
        if [[ "$os" != "nixos" ]]; then
            echo "Backend not implemented for $os" >&2
            exit 1
        fi

        case "$action" in
            search)
                if [[ -z "$argument" ]]; then
                    echo "[]"
                    exit 0
                fi

                exec "$script_dir/nixos/search.sh" "$argument"
                ;;

            installed)
                exec "$script_dir/nixos/installed.sh"
                ;;

            generations)
                exec "$script_dir/nixos/generations.sh" --json
                ;;
        esac
        ;;

    *)
        echo "Usage: packages.sh info|search|installed|generations" >&2
        exit 1
        ;;
esac
