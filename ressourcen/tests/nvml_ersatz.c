/* nvml_ersatz.c - Ersatz fuer die NVIDIA-Bibliothek: zwei Karten mit festen Werten, nur fuer Tests. */
#include <stddef.h>
#include <stdio.h>

#ifdef _WIN32
#define NACH_AUSSEN __declspec(dllexport)
#else
#define NACH_AUSSEN
#endif

typedef struct {
    unsigned long long gesamt, frei, belegt;
} Speicher;
typedef struct {
    unsigned int gpu, speicher;
} Last;

static int g_karten[2] = {0, 1};
static unsigned g_abrufe[2];

static int nr(const void *k)
{
    return *(const int *)k;
}

NACH_AUSSEN int nvmlInit_v2(void);
NACH_AUSSEN int nvmlShutdown(void);
NACH_AUSSEN int nvmlDeviceGetCount_v2(unsigned int *n);
NACH_AUSSEN int nvmlDeviceGetHandleByIndex_v2(unsigned int i, void **k);
NACH_AUSSEN int nvmlDeviceGetName(void *k, char *text, unsigned int n);
NACH_AUSSEN int nvmlDeviceGetMemoryInfo(void *k, Speicher *s);
NACH_AUSSEN int nvmlDeviceGetUtilizationRates(void *k, Last *l);
NACH_AUSSEN int nvmlDeviceGetTemperature(void *k, int fuehler, unsigned int *grad);
NACH_AUSSEN int nvmlDeviceGetPowerUsage(void *k, unsigned int *milliwatt);

int nvmlInit_v2(void)
{
    return 0;
}

int nvmlShutdown(void)
{
    return 0;
}

int nvmlDeviceGetCount_v2(unsigned int *n)
{
    *n = 2;
    return 0;
}

int nvmlDeviceGetHandleByIndex_v2(unsigned int i, void **k)
{
    if (i > 1) {
        return 2;
    }
    *k = &g_karten[i];
    return 0;
}

int nvmlDeviceGetName(void *k, char *text, unsigned int n)
{
    snprintf(text, n, "Testkarte %c", 'A' + nr(k));
    return 0;
}

int nvmlDeviceGetMemoryInfo(void *k, Speicher *s)
{
    s->gesamt = 16ull << 30;
    s->belegt = nr(k) == 0 ? 3ull << 30 : 5ull << 30;
    s->frei = s->gesamt - s->belegt;
    return 0;
}

/* Karte A zaehlt hoch, Karte B bleibt bei 70 % */
int nvmlDeviceGetUtilizationRates(void *k, Last *l)
{
    int i = nr(k);
    l->gpu = i == 0 ? g_abrufe[0]++ % 101u : 70u;
    l->speicher = 1;
    return 0;
}

int nvmlDeviceGetTemperature(void *k, int fuehler, unsigned int *grad)
{
    if (fuehler != 0) {
        return 2;
    }
    *grad = nr(k) == 0 ? 61u : 54u;
    return 0;
}

/* Karte B kennt ihre Leistung nicht */
int nvmlDeviceGetPowerUsage(void *k, unsigned int *milliwatt)
{
    if (nr(k) == 1) {
        return 3;
    }
    *milliwatt = 201500u;
    return 0;
}
