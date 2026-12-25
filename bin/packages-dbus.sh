#!/usr/bin/env bash

set -euo pipefail

service="org.webbshell.Packages"
object="/org/webbshell/Packages"
interface="org.webbshell.Packages1"

call() {
    local timeout="$1"
    shift

    busctl --user \
        --json=short \
        --timeout="$timeout" \
        call \
        "$service" \
        "$object" \
        "$interface" \
        "$@"
}

has_method() {
    local member="$1"
    local input_signature="$2"
    local output_signature="$3"
    local methods

    methods="$(busctl --user \
        --timeout=5s \
        introspect \
        "$service" \
        "$object" \
        "$interface" 2>/dev/null)" || return 1

    printf '%s\n' "$methods" | awk \
        -v member=".$member" \
        -v input="$input_signature" \
        -v output="$output_signature" '
        $1 == member &&
        $2 == "method" &&
        $3 == input &&
        $4 == output {
            found = 1
        }

        END {
            exit !found
        }
    '
}

supports_search() {
    has_method Search s s
}

supports_generations() {
    has_method GetGenerations - s
}

supports_capabilities() {
    has_method GetCapabilities - s
}

supports_operations() {
    has_method RequestOperation sss s &&
        has_method GetOperation s s &&
        has_method GetActiveOperation - s &&
        has_method GetRecentOperations u s &&
        has_method CancelOperation s s
}

supports_preview() {
    has_method PreviewOperation ss s
}

case "${1:-}" in
    info)
        if supports_capabilities; then
            call 5s GetCapabilities |
                jq -c '.data[0] | fromjson'
            exit 0
        fi

        os="$(call 5s GetOs | jq -er '.data[0] | strings')"

        backend="$(call 5s GetBackend | jq -er '.data[0] | strings')"

        jq -n \
            --arg os "$os" \
            --arg backend "$backend" \
            '{
                os: $os,
                backend: $backend,
                supported: (
                    $os == "nixos" and $backend == "nix"
                ) || (
                    $os == "arch" and $backend == "pacman"
                ),
                declarative: ($os == "nixos"),
                search: ($os == "nixos" or $os == "arch"),
                selectedPackages: ($os == "nixos" or $os == "arch"),
                selectedPackagesScope: (
                    if $os == "nixos" then "declarative_selection"
                    elif $os == "arch" then "explicit_installed"
                    else "unsupported"
                    end
                ),
                generations: ($os == "nixos"),
                operations: [],
                transport: "dbus",
                adminAvailable: false,
                adminError: "admin_unavailable: administration API not present"
            }'
        ;;

    capabilities)
        if ! supports_capabilities; then
            echo "admin_unavailable: capability interface not supported" >&2
            exit 1
        fi

        call 5s GetCapabilities |
            jq -c '.data[0] | fromjson'
        ;;

    installed)
        call 5s GetSelectedPackages |
            jq -e '.data[0] | arrays'
        ;;

    supports-search)
        supports_search
        ;;

    search)
        query="${2:-}"

        call 180s Search s "$query" |
            jq -e '.data[0] | fromjson | arrays'
        ;;

    supports-generations)
        supports_generations
        ;;

    generations)
        call 40s GetGenerations |
            jq -e '.data[0] | fromjson | arrays'
        ;;

    supports-operations)
        supports_operations
        ;;

    supports-preview)
        supports_preview
        ;;

    preview-operation)
        kind="${2:-}"
        target="${3:-}"

        if [[ -z "$kind" ]]; then
            echo "Usage: packages-dbus.sh preview-operation <kind> <target>" >&2
            exit 1
        fi

        if ! supports_preview; then
            echo "preview_failed: transaction preview interface not supported" >&2
            exit 1
        fi

        call 30s PreviewOperation ss "$kind" "$target" |
            jq -er '.data[0] | strings'
        ;;

    request-operation)
        kind="${2:-}"
        target="${3:-}"
        token="${4:-}"

        if [[ -z "$kind" || -z "$token" ]]; then
            echo "Usage: packages-dbus.sh request-operation <kind> <target> <token>" >&2
            exit 1
        fi

        if ! supports_operations; then
            echo "admin_unavailable: operation interface not supported" >&2
            exit 1
        fi

        call 30s RequestOperation sss "$kind" "$target" "$token" |
            jq -c '.data[0] | fromjson'
        ;;

    operation)
        id="${2:-}"

        if [[ -z "$id" ]]; then
            echo "Usage: packages-dbus.sh operation <id>" >&2
            exit 1
        fi

        call 5s GetOperation s "$id" |
            jq -c '.data[0] | fromjson'
        ;;

    active-operation)
        call 5s GetActiveOperation |
            jq -c '.data[0] | fromjson'
        ;;

    recent-operations)
        limit="${2:-10}"

        if [[ ! "$limit" =~ ^[0-9]+$ ]]; then
            limit=10
        fi

        call 5s GetRecentOperations u "$limit" |
            jq -c '.data[0] | fromjson'
        ;;

    cancel-operation)
        id="${2:-}"

        if [[ -z "$id" ]]; then
            echo "Usage: packages-dbus.sh cancel-operation <id>" >&2
            exit 1
        fi

        call 10s CancelOperation s "$id" |
            jq -c '.data[0] | fromjson'
        ;;

    *)
        echo "Usage: packages-dbus.sh info|capabilities|installed|supports-search|search|supports-generations|generations|supports-operations|supports-preview|preview-operation|request-operation|operation|active-operation|recent-operations|cancel-operation" >&2

        exit 1
        ;;
esac
