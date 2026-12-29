#!/usr/bin/env bash
# Check the actual exec path without starting another desktop shell.
set -euo pipefail
fixture=$1
unset MALLOC_CONF LD_PRELOAD
cc -Wall -Wextra -x c - -o "$fixture/qs" -ldl <<'C'
#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
    const char **conf = dlsym(RTLD_DEFAULT, "malloc_conf");
    if (argc != 3 || strcmp(argv[1], "-p") || strcmp(argv[2], getenv("repo")))
        return 1;
    const char *preload = getenv("LD_PRELOAD");
    if (getenv("expect_empty") ? (!preload || *preload) : preload != NULL) return 2;
    if (getenv("expect_tuned"))
        return !conf || strcmp(*conf, "thp:never,narenas:4");
    return conf != NULL;
}
C
export repo=$fixture
export expect_tuned=1
LD_PRELOAD="$fixture/bin/webb-allocator.so" "$fixture/qs" -p "$repo"
if ! grep -qsF '[always]' /sys/kernel/mm/transparent_hugepage/enabled; then
    unset expect_tuned
fi
bin/start-shell.sh "$fixture/qs" "$repo"
unset expect_tuned
MALLOC_CONF=narenas:2 bin/start-shell.sh "$fixture/qs" "$repo"
expect_empty=1 LD_PRELOAD= bin/start-shell.sh "$fixture/qs" "$repo"
repo="$fixture/without-library"
bin/start-shell.sh "$fixture/qs" "$repo"
