// Optional NVIDIA Management Library C ABI. Do not link or initialize it at
// worker startup: even enumerating devices can bring a sleeping GPU out of D3.
#include <dlfcn.h>
#include <stdint.h>

typedef struct nvmlDevice_st *device_t;
typedef struct { unsigned gpu, memory; } utilization_t;

int webb_nvml(const char *pci, char *name, unsigned capacity, uint32_t *temp,
              uint32_t *load, uint32_t *milliwatts) {
    void *lib = dlopen("libnvidia-ml.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!lib)
        return -1;

    int (*init)(unsigned) = dlsym(lib, "nvmlInitWithFlags");
    int (*shutdown)(void) = dlsym(lib, "nvmlShutdown");
    int (*by_pci)(const char *, device_t *) = dlsym(lib, "nvmlDeviceGetHandleByPciBusId_v2");
    int (*model)(device_t, char *, unsigned) = dlsym(lib, "nvmlDeviceGetName");
    int (*temperature)(device_t, int, unsigned *) = dlsym(lib, "nvmlDeviceGetTemperature");
    int (*usage)(device_t, utilization_t *) = dlsym(lib, "nvmlDeviceGetUtilizationRates");
    int (*power)(device_t, unsigned *) = dlsym(lib, "nvmlDeviceGetPowerUsage");

    int result = -1;
    // NVML_INIT_FLAG_NO_GPUS: don't attach to other (possibly sleeping) GPUs.
    if (init && shutdown && by_pci && model && init(2u) == 0) {
        device_t gpu;
        if (by_pci(pci, &gpu) == 0 && model(gpu, name, capacity) == 0) {
            unsigned value;
            utilization_t rates;
            if (temperature && temperature(gpu, 0, &value) == 0)
                *temp = value;
            if (usage && usage(gpu, &rates) == 0)
                *load = rates.gpu;
            if (power && power(gpu, &value) == 0)
                *milliwatts = value;
            result = 0;
        }
        shutdown();
    }
    dlclose(lib);
    return result;
}
