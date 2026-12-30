#!/usr/bin/env bash
# Optional Qt bridge. Keep the installed player usable without a compiler.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d bin/.video-budget.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
moc="$(pkg-config --variable=libexecdir Qt6Core)/moc"
flags=$(pkg-config --cflags Qt6Qml libavutil)
libs=$(pkg-config --libs Qt6Qml libavutil)
"$moc" $flags tools/video-budget.cpp -o "$tmp/video-budget.moc"
c++ -std=c++17 -O2 -Wall -Wextra -fPIC -shared -I"$tmp" $flags \
    tools/video-budget.cpp -o "$tmp/libwebbvideo.so" $libs
if [[ ${1:-} == --test ]]; then
    cp bin/video-budget/{qmldir,Budget.qml} "$tmp/"
    c++ -std=c++17 -Wall -Wextra -fPIC $flags test/video-budget.cpp -o "$tmp/check" $libs
    "$tmp/check" "$PWD/$tmp/Budget.qml"
else
    mv -f "$tmp/libwebbvideo.so" bin/video-budget/
fi
