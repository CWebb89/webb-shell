#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d bin/.allocator.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/bin"
lib="$tmp/bin/webb-allocator.so"
cc -O2 -Wall -Wextra -fPIC -shared tools/allocator.c -o "$lib"
if [[ ${1:-} == --test ]]; then
    bash test/allocator.sh "$PWD/$tmp"
else
    mv -f "$lib" bin/webb-allocator.so
fi
