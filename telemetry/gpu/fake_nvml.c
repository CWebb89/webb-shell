// Driver 620: NO_GPUS succeeds but leaves PCI lookup unable to find the GPU.
#include <stdio.h>
#include <string.h>

static int attached;

int nvmlInitWithFlags(unsigned flags) {
    attached = !(flags & 2);
    return 0;
}

int nvmlShutdown(void) {
    attached = 0;
    return 0;
}

int nvmlDeviceGetHandleByPciBusId_v2(const char *pci, void **device) {
    if (!attached || strcmp(pci, "0000:01:00.0"))
        return 6;
    *device = &attached;
    return 0;
}

int nvmlDeviceGetName(void *device, char *name, unsigned capacity) {
    if (device != &attached)
        return 2;
    snprintf(name, capacity, "Quadro T1000");
    return 0;
}

int nvmlDeviceGetTemperature(void *device, int sensor, unsigned *temp) {
    if (device != &attached || sensor != 0)
        return 2;
    *temp = 52;
    return 0;
}

int nvmlDeviceGetUtilizationRates(void *device, unsigned *rates) {
    if (device != &attached)
        return 2;
    rates[0] = 0; // Real idle reading, unlike unsupported power (symbol absent).
    return 0;
}
