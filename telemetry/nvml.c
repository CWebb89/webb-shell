// Optional NVIDIA Management Library C ABI. Do not link or initialize it at
// worker startup: even enumerating devices can bring a sleeping GPU out of D3.
#include <dlfcn.h>
#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/wait.h>
#include <unistd.h>

#ifndef WEBB_NVML_LIBRARY
#define WEBB_NVML_LIBRARY "libnvidia-ml.so.1"
#endif

typedef struct nvmlDevice_st *device_t;
typedef struct { unsigned gpu, memory; } utilization_t;

struct readings {
    char name[96];
    uint32_t temp, load, milliwatts;
    int status;
};

static int query(const char *pci, int state_fd, struct readings *out) {
    void *lib = dlopen(WEBB_NVML_LIBRARY, RTLD_NOW | RTLD_LOCAL);
    if (!lib)
        return -1;

    int (*init)(unsigned) = dlsym(lib, "nvmlInitWithFlags");
    int (*shutdown)(void) = dlsym(lib, "nvmlShutdown");
    int (*by_pci)(const char *, device_t *) = dlsym(lib, "nvmlDeviceGetHandleByPciBusId_v2");
    int (*model)(device_t, char *, unsigned) = dlsym(lib, "nvmlDeviceGetName");
    int (*temperature)(device_t, int, unsigned *) = dlsym(lib, "nvmlDeviceGetTemperature");
    int (*usage)(device_t, utilization_t *) = dlsym(lib, "nvmlDeviceGetUtilizationRates");
    int (*power)(device_t, unsigned *) = dlsym(lib, "nvmlDeviceGetPowerUsage");

    // Rust checks runtime power on every bound GPU before calling us.
    // NO_GPUS (2) leaves even an awake PCI device unfindable on driver 620.
    // Check again after loading the library, immediately before init.
    char state[16];
    int result = -2;
    if (!init || !shutdown || !by_pci)
        goto done;
    result = -4;
    if (pread(state_fd, state, sizeof state, 0) != 7 || memcmp(state, "active\n", 7))
        goto done;
    result = init(0);
    if (result == 0) {
        device_t gpu;
        result = by_pci(pci, &gpu);
        if (result == 0) {
            unsigned value;
            utilization_t rates;
            if (!model || model(gpu, out->name, sizeof out->name) != 0)
                out->name[0] = '\0';
            if (temperature && temperature(gpu, 0, &value) == 0)
                out->temp = value;
            if (usage && usage(gpu, &rates) == 0)
                out->load = rates.gpu;
            if (power && power(gpu, &value) == 0)
                out->milliwatts = value;
        }
        shutdown();
    }
done:
    dlclose(lib);
    return result;
}

// Driver 620 keeps libcuda mapped even after shutdown + dlclose. Isolate
// only awake reads in a short-lived child of the single-threaded worker.
// No shell, persistent helper, or retained driver state between requests.
void webb_nvml(const char *pci, int state_fd, struct readings *out) {
    out->status = -3;
    struct readings *shared = mmap(NULL, sizeof *shared, PROT_READ | PROT_WRITE,
                                   MAP_ANONYMOUS | MAP_SHARED, -1, 0);
    if (shared == MAP_FAILED)
        return;
    *shared = *out;
    pid_t parent = getpid();
    pid_t child = fork();
    if (!child) {
        // A worker deadline must not strand an NVML client.
        if (prctl(PR_SET_PDEATHSIG, SIGKILL) || getppid() != parent)
            _exit(1);
        shared->status = query(pci, state_fd, shared);
        _exit(0);
    }
    if (child > 0) {
        int status;
        pid_t waited;
        do {
            waited = waitpid(child, &status, 0);
        } while (waited < 0 && errno == EINTR);
        if (waited == child && WIFEXITED(status) && WEXITSTATUS(status) == 0)
            *out = *shared;
    }
    munmap(shared, sizeof *shared);
}
