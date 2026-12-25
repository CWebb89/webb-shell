#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

mode="${1:-search}"

case "$mode" in
    search|install)
        read -r -p "Search Nixpkgs: " query

        [[ -n "$query" ]] || exit 0

        echo "Searching pinned Nixpkgs..." >&2

        results="$("$script_dir/search.sh" "$query")"

        if [[ "$(printf '%s\n' "$results" | jq 'length')" -eq 0 ]]; then
            echo "No matching packages found."
            exit 0
        fi

        selected="$(
            printf '%s\n' "$results" |
                jq -r '.[] | [.attribute, .version, .description] | @tsv' |
                fzf \
                    --no-sort \
                    --delimiter=$'\t' \
                    --header="Nixpkgs | Select a package" \
                    --layout=reverse \
                    --border \
                    --height=90%
        )" || exit 0

        package="${selected%%$'\t'*}"

        if [[ "$mode" == "install" ]]; then
            "$script_dir/install.sh" "$package"
        else
            printf '%s\n' "$results" |
                jq --arg pkg "$package" \
                    '.[] | select(.attribute == $pkg)'
        fi
        ;;

    remove)
        packages="$("$script_dir/installed.sh")"

        if [[ "$(printf '%s\n' "$packages" | jq 'length')" -eq 0 ]]; then
            echo "No packages are currently managed by Webb-shell."
            exit 0
        fi

        selected="$(
            printf '%s\n' "$packages" |
                jq -r '.[]' |
                fzf \
                    --header="Select a package to remove" \
                    --layout=reverse \
                    --border \
                    --height=90%
        )" || exit 0

        [[ -n "$selected" ]] || exit 0

        "$script_dir/remove.sh" "$selected"
        ;;

    *)
        echo "Usage: picker.sh [search|install|remove]" >&2
        exit 1
        ;;
esac
