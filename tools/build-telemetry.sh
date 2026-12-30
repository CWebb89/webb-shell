#!/usr/bin/env bash
# Build in place, without Cargo, network access or a system installation.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp="$(mktemp -d bin/.telemetry.XXXXXXXX)"
trap 'rm -rf "$tmp"' EXIT
cc -O2 -Wall -Wextra -c telemetry/statvfs.c -o "$tmp/statvfs.o"
nvml_flags=()
if [[ ${1:-} == --test ]]; then
    # Exercise the real shim, never the host's GPUs, even with synthetic active PCI entries.
    cc -Wall -Wextra -shared -fPIC telemetry/gpu/fake_nvml.c -o "$tmp/fake.so"
    nvml_flags+=("-DWEBB_NVML_LIBRARY=\"$PWD/$tmp/fake.so\"")
fi
cc -O2 -Wall -Wextra "${nvml_flags[@]}" -c telemetry/nvml.c -o "$tmp/nvml.o"
export RUSTUP_AUTO_INSTALL=0
args=(--edition=2021 telemetry/main.rs -C "link-arg=$tmp/statvfs.o" -C "link-arg=$tmp/nvml.o" -l dl)
if [[ ${1:-} == --test ]]; then
    rustc "${args[@]}" --test -o "$tmp/tests"
    "$tmp/tests"
else
    rustc "${args[@]}" -O -o "$tmp/webb-telemetry"
    mv -f "$tmp/webb-telemetry" bin/webb-telemetry
fi
