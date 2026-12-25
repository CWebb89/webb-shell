#!/usr/bin/env bash

set -euo pipefail

if [[ -r /etc/os-release ]]; then
    source /etc/os-release
    printf '%s\n' "${ID:-unknown}"
else
    printf '%s\n' "unknown"
fi
