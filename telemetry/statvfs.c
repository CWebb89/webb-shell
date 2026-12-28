// Keep the libc-specific struct layout out of the Rust worker.
#define _FILE_OFFSET_BITS 64
#include <stdint.h>
#include <sys/statvfs.h>

int webb_statvfs(const char *path, uint64_t *blocks, uint64_t *free_blocks,
                 uint64_t *unit) {
    struct statvfs fs;
    if (statvfs(path, &fs) != 0)
        return -1;
    *blocks = fs.f_blocks;
    *free_blocks = fs.f_bfree;
    *unit = fs.f_frsize ? fs.f_frsize : fs.f_bsize;
    return 0;
}
