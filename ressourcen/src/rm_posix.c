/* rm_posix.c - Uhr, Warten, Dateien und Eigenverbrauch fuer Linux und macOS. */
#include "rm.h"

#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static volatile sig_atomic_t g_ende = 0;

static void ende(int signal)
{
    (void)signal;
    g_ende = 1;
}

void rm_signale_abfangen(void)
{
    struct sigaction a;
    memset(&a, 0, sizeof a);
    a.sa_handler = ende;
    sigemptyset(&a.sa_mask);
    sigaction(SIGINT, &a, NULL);
    sigaction(SIGTERM, &a, NULL);
    sigaction(SIGHUP, &a, NULL);
}

int64_t rm_utc_us(void)
{
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    return (int64_t)t.tv_sec * 1000000 + t.tv_nsec / 1000;
}

uint64_t rm_monoton_us(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000u + (uint64_t)t.tv_nsec / 1000u;
}

RmEnde rm_warten(uint64_t bis_us, bool eingabe)
{
    for (;;) {
        uint64_t jetzt = rm_monoton_us();
        struct pollfd p = {0, POLLIN, 0};
        int ms, r;
        if (g_ende) {
            return RM_ENDE_SIGNAL;
        }
        if (jetzt >= bis_us) {
            return RM_WEITER;
        }
        /* aufgerundet, hoechstens 1 s: so lange dauert es, falls ein Signal kurz vor poll kam */
        ms = bis_us - jetzt > 1000000u ? 1000 : (int)((bis_us - jetzt + 999u) / 1000u);
        r = poll(&p, eingabe ? 1 : 0, ms);
        if (r > 0) {
            char puffer[256];
            ssize_t n = read(0, puffer, sizeof puffer);
            if (n == 0 || (n < 0 && errno != EINTR && errno != EAGAIN)) {
                return RM_ENDE_EINGABE;
            }
        }
    }
}

FILE *rm_datei_neu(const char *pfad)
{
    int f = open(pfad, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    FILE *d;
    if (f < 0) {
        return NULL;
    }
    d = fdopen(f, "wb");
    if (d == NULL) {
        close(f);
    }
    return d;
}

void rm_eigenverbrauch(RmMenge *cpu_us, RmMenge *ram_bytes)
{
    struct rusage u;
    *cpu_us = RM_KEINE_MENGE;
    *ram_bytes = rm_eigene_ram_spitze();
    if (getrusage(RUSAGE_SELF, &u) == 0) {
        *cpu_us = RM_MENGE((uint64_t)(u.ru_utime.tv_sec + u.ru_stime.tv_sec) * 1000000u +
                           (uint64_t)(u.ru_utime.tv_usec + u.ru_stime.tv_usec));
    }
}

void *rm_bibliothek_oeffnen(const char *pfad)
{
#ifdef __APPLE__
    /* Auf dem Mac gibt es keine NVIDIA-Bibliothek */
    return pfad == NULL ? NULL : dlopen(pfad, RTLD_NOW | RTLD_LOCAL);
#else
    return dlopen(pfad == NULL ? "libnvidia-ml.so.1" : pfad, RTLD_NOW | RTLD_LOCAL);
#endif
}

bool rm_bibliothek_funktion(void *b, const char *name, void *ziel, size_t groesse)
{
    void *f = dlsym(b, name);
    if (f == NULL || groesse != sizeof f) {
        return false;
    }
    memcpy(ziel, &f, sizeof f);
    return true;
}

void rm_bibliothek_schliessen(void *b)
{
    dlclose(b);
}
