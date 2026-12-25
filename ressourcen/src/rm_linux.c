/* rm_linux.c - Messwerte aus /proc (Linux, auch in der WSL). */
#include "rm_linux.h"

#include <dirent.h>
#include <inttypes.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct RmSystem {
    unsigned kerne;
    uint64_t seite, ticks;
    RmMenge ram;
    RmZaehler gesamt;
    RmZaehler kern[RM_MAX_KERNE];
    RmProzessStaende prozesse;
    char text[1u << 20];
};

/* Liest eine ganze Datei als Text; false auch, wenn sie nicht hineinpasst. */
static bool lesen(const char *pfad, char *text, size_t n)
{
    FILE *d = fopen(pfad, "rbe");
    size_t l;
    bool gut;
    if (d == NULL) {
        return false;
    }
    l = fread(text, 1, n - 1, d);
    text[l] = '\0';
    gut = ferror(d) == 0 && l < n - 1;
    fclose(d);
    return gut;
}

unsigned rm_linux_stat(const char *text, RmZaehler *gesamt, RmZaehler *kern, unsigned max)
{
    const char *z = text;
    unsigned kerne = 0, i;
    *gesamt = (RmZaehler){false, 0, 0};
    for (i = 0; i < max; ++i) {
        kern[i] = (RmZaehler){false, 0, 0};
    }
    while (z != NULL && strncmp(z, "cpu", 3) == 0) {
        /* user nice system idle iowait irq softirq steal; guest steckt schon in user */
        uint64_t w[8] = {0};
        RmZaehler *ziel = gesamt;
        const char *p = z + 3;
        char *q = NULL;
        unsigned long nr = 0;
        int felder = 0;
        if (*p != ' ') {
            nr = strtoul(p, &q, 10);
            p = q;
            ziel = nr < max ? &kern[nr] : NULL;
        }
        while (felder < 8 && *p == ' ') {
            uint64_t x = strtoull(p, &q, 10);
            if (q == p) {
                break;
            }
            w[felder++] = x;
            p = q;
        }
        if (ziel != NULL && felder >= 4) {
            uint64_t ruhe = w[3] + w[4], ganz = 0;
            for (i = 0; i < 8; ++i) {
                ganz += w[i];
            }
            *ziel = (RmZaehler){true, ganz - ruhe, ganz};
            if (ziel != gesamt && nr + 1 > kerne) {
                kerne = (unsigned)nr + 1;
            }
        }
        z = strchr(z, '\n');
        z = z == NULL ? NULL : z + 1;
    }
    return kerne;
}

RmMenge rm_linux_meminfo(const char *text, const char *feld)
{
    size_t l = strlen(feld);
    const char *z = text;
    while (z != NULL) {
        if (strncmp(z, feld, l) == 0 && z[l] == ':') {
            char *ende = NULL;
            uint64_t kb = strtoull(z + l + 1, &ende, 10);
            return strncmp(ende, " kB", 3) == 0 ? RM_MENGE(kb * 1024u) : RM_KEINE_MENGE;
        }
        z = strchr(z, '\n');
        z = z == NULL ? NULL : z + 1;
    }
    return RM_KEINE_MENGE;
}

bool rm_linux_prozess(const char *text, uint64_t *ticks, uint64_t *beginn)
{
    const char *p = strrchr(text, ')');
    unsigned long long nutzer = 0, kern = 0, start = 0;
    /* nach dem Namen: Zustand (Feld 3), utime 14, stime 15, starttime 22 */
    if (p == NULL || sscanf(p + 1,
                            " %*c %*s %*s %*s %*s %*s %*s %*s %*s %*s %*s %llu %llu %*s %*s %*s %*s %*s "
                            "%*s %llu",
                            &nutzer, &kern, &start) != 3) {
        return false;
    }
    *ticks = nutzer + kern;
    *beginn = start;
    return true;
}

const char *rm_system_name(void)
{
    return "linux";
}

RmSystem *rm_system_oeffnen(RmFehltListe *fehlt)
{
    RmSystem *s = calloc(1, sizeof *s);
    long seite = sysconf(_SC_PAGESIZE), ticks = sysconf(_SC_CLK_TCK);
    if (s == NULL || seite <= 0 || ticks <= 0 || !lesen("/proc/stat", s->text, sizeof s->text)) {
        free(s);
        return NULL;
    }
    s->seite = (uint64_t)seite;
    s->ticks = (uint64_t)ticks;
    s->kerne = rm_linux_stat(s->text, &s->gesamt, s->kern, RM_MAX_KERNE);
    if (lesen("/proc/meminfo", s->text, sizeof s->text)) {
        s->ram = rm_linux_meminfo(s->text, "MemTotal");
    }
    rm_fehlt(fehlt, "CPU, Temperatur und Leistung",
             "kein einheitlicher Weg ohne Zusatztreiber oder erhoehte Rechte");
    rm_fehlt(fehlt, "Grafikspeicher je Prozess", "wird nicht gemessen");
    return s;
}

void rm_system_schliessen(RmSystem *s)
{
    free(s);
}

unsigned rm_system_kerne(const RmSystem *s)
{
    return s->kerne;
}

RmMenge rm_system_ram(const RmSystem *s)
{
    return s->ram;
}

static void prozesse(RmSystem *s, const RmNamen *namen, RmMessung *m)
{
    static RmProzessStaende neu;
    DIR *d = opendir("/proc");
    struct dirent *e;
    neu.anzahl = 0;
    while (d != NULL && (e = readdir(d)) != NULL) {
        char pfad[64], text[1024], *nl;
        RmProzess p = {0, "", {false, 0}, {false, 0.0}};
        uint64_t ticks = 0, beginn = 0, zeit;
        unsigned long long belegt = 0;
        RmMenge cpu = RM_KEINE_MENGE;
        char *ende = NULL;
        unsigned long pid = strtoul(e->d_name, &ende, 10);
        if (*ende != '\0' || pid == 0) {
            continue;
        }
        snprintf(pfad, sizeof pfad, "/proc/%lu/comm", pid);
        if (!lesen(pfad, text, sizeof text)) {
            continue; /* inzwischen beendet */
        }
        nl = strchr(text, '\n');
        if (nl != NULL) {
            *nl = '\0';
        }
        /* Das System kennt nur die ersten 15 Zeichen des Namens */
        if (!rm_name_passt(namen, text, 15)) {
            continue;
        }
        p.pid = (uint32_t)pid;
        snprintf(p.name, sizeof p.name, "%.*s", (int)sizeof p.name - 1, text);
        snprintf(pfad, sizeof pfad, "/proc/%lu/statm", pid);
        if (lesen(pfad, text, sizeof text) && sscanf(text, "%*s %llu", &belegt) == 1) {
            p.ram_bytes = RM_MENGE((uint64_t)belegt * s->seite);
        }
        snprintf(pfad, sizeof pfad, "/proc/%lu/stat", pid);
        zeit = rm_monoton_us();
        if (lesen(pfad, text, sizeof text) && rm_linux_prozess(text, &ticks, &beginn)) {
            cpu = RM_MENGE(ticks * 1000000u / s->ticks);
        }
        rm_prozess_dazu(m, &s->prozesse, &neu, &p, beginn, cpu, zeit);
    }
    if (d != NULL) {
        closedir(d);
    }
    s->prozesse = neu;
}

void rm_system_messen(RmSystem *s, const RmNamen *namen, RmMessung *m)
{
    static RmZaehler kern[RM_MAX_KERNE];
    unsigned i;
    m->kerne = s->kerne;
    if (lesen("/proc/stat", s->text, sizeof s->text)) {
        RmZaehler gesamt;
        rm_linux_stat(s->text, &gesamt, kern, RM_MAX_KERNE);
        m->cpu = rm_anteil(s->gesamt, gesamt);
        s->gesamt = gesamt;
        for (i = 0; i < s->kerne; ++i) {
            m->kern[i] = rm_anteil(s->kern[i], kern[i]);
            s->kern[i] = kern[i];
        }
    }
    if (lesen("/proc/meminfo", s->text, sizeof s->text)) {
        m->ram_frei = rm_linux_meminfo(s->text, "MemAvailable");
        if (s->ram.da && m->ram_frei.da && m->ram_frei.wert <= s->ram.wert) {
            m->ram_belegt = RM_MENGE(s->ram.wert - m->ram_frei.wert);
        }
    }
    prozesse(s, namen, m);
}

RmMenge rm_eigene_ram_spitze(void)
{
    char text[8192];
    return lesen("/proc/self/status", text, sizeof text) ? rm_linux_meminfo(text, "VmHWM")
                                                         : RM_KEINE_MENGE;
}
