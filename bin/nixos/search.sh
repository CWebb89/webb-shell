#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

source "$script_dir/common.sh"

query="${1:-}"

if [[ -z "$query" ]]; then
    echo "Usage: search.sh <query>" >&2
    exit 1
fi

source_path="$(nixpkgs_path)"

nix search --json --no-write-lock-file \
    "path:$source_path" -- "$query" |
    jq --arg query "$query" '
        ($query | ascii_downcase) as $q

        | to_entries

        | map({
            attribute: (
                .key
                | sub("^legacyPackages\\.[^.]+\\."; "")
                | sub("^packages\\.[^.]+\\."; "")
            ),
            name: .value.pname,
            version: .value.version,
            description: (.value.description // "")
        })

        | map(
            (.attribute | ascii_downcase) as $attr
            | ((.name // "") | ascii_downcase) as $name

            | . + {
                rank: (
                    if $attr == $q then 0
                    elif ($attr | contains(".")) then 4
                    elif $name == $q then 1
                    elif ($attr | startswith($q)) then 2
                    else 3
                    end
                )
            }
        )

        | sort_by(.rank, .attribute)
        | map(del(.rank))
    '
