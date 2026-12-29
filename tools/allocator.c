#include <stdlib.h>

// jemalloc reads this before main. No allocator functions are interposed.
const char *malloc_conf = "thp:never,narenas:4";

// Don't pass the preload to any of Quickshell's children.
__attribute__((constructor)) static void only_this_process(void) {
    unsetenv("LD_PRELOAD");
}
