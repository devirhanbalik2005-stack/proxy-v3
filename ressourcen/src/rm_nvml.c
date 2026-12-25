/*
 * rm_nvml.c - Grafikkarten ueber die NVIDIA-Bibliothek NVML, die der Grafiktreiber mitbringt.
 *
 * Nur zur Laufzeit geladen; Namen, Typen und Werte nach der oeffentlichen Beschreibung
 * (https://docs.nvidia.com/deploy/nvml-api/). Kein Bestandteil von NVIDIA im Repository.
 */
#include "rm.h"

#include <stdlib.h>
#include <string.h>

typedef void *NvmlKarte;
typedef struct {
    unsigned long long gesamt, frei, belegt;
} NvmlSpeicher;
typedef struct {
    unsigned int gpu, speicher;
} NvmlLast;

#define NVML_GUT 0
#define NVML_GPU_TEMPERATUR 0

typedef struct {
    int (*beginn)(void);
    int (*ende)(void);
    int (*anzahl)(unsigned int *);
    int (*karte)(unsigned int, NvmlKarte *);
    int (*name)(NvmlKarte, char *, unsigned int);
    int (*speicher)(NvmlKarte, NvmlSpeicher *);
    int (*last)(NvmlKarte, NvmlLast *);
    int (*temperatur)(NvmlKarte, int, unsigned int *);
    int (*leistung)(NvmlKarte, unsigned int *);
} Nvml;

struct RmGpu {
    void *bibliothek;
    Nvml f;
    unsigned anzahl;
    NvmlKarte griff[RM_MAX_GPUS];
    RmKarte karte[RM_MAX_GPUS];
};

static const char *nvml_grund(int r)
{
    switch (r) {
    case 3:
        return "von der Karte oder dem Treiber nicht unterstuetzt (NVML 3)";
    case 4:
        return "dafuer fehlen Rechte (NVML 4)";
    case 9:
        return "der Grafiktreiber laeuft nicht (NVML 9)";
    case 15:
        return "die Karte ist nicht mehr erreichbar (NVML 15)";
    default:
        return "die NVIDIA-Bibliothek meldete einen Fehler";
    }
}

static void messen_eine(RmGpu *g, unsigned i, RmGpuWert *w, int fehler[4])
{
    NvmlLast last = {0, 0};
    NvmlSpeicher speicher = {0, 0, 0};
    unsigned int grad = 0, milliwatt = 0;
    NvmlKarte k = g->griff[i];
    memset(w, 0, sizeof *w);
    fehler[0] = g->f.last(k, &last);
    if (fehler[0] == NVML_GUT) {
        w->last = RM_ZAHL(last.gpu);
    }
    fehler[1] = g->f.speicher(k, &speicher);
    if (fehler[1] == NVML_GUT) {
        w->vram_bytes = RM_MENGE(speicher.belegt);
    }
    fehler[2] = g->f.temperatur(k, NVML_GPU_TEMPERATUR, &grad);
    if (fehler[2] == NVML_GUT) {
        w->temperatur_c = RM_ZAHL(grad);
    }
    fehler[3] = g->f.leistung(k, &milliwatt);
    if (fehler[3] == NVML_GUT) {
        w->leistung_w = RM_ZAHL(milliwatt / 1000.0);
    }
}

RmGpu *rm_gpu_oeffnen(const char *pfad, RmFehltListe *fehlt)
{
    static const char *const WERTE[4] = {"Auslastung", "belegter Speicher", "Temperatur", "Leistung"};
    RmGpu *g = calloc(1, sizeof *g);
    unsigned int n = 0, i;
    int r;
    if (g == NULL) {
        return NULL;
    }
    g->bibliothek = rm_bibliothek_oeffnen(pfad);
    if (g->bibliothek == NULL) {
        rm_fehlt(fehlt, "Grafikkarten",
                 "keine NVIDIA-Bibliothek (NVML) gefunden; andere Hersteller werden noch nicht gemessen");
        free(g);
        return NULL;
    }
#define F(feld, name) rm_bibliothek_funktion(g->bibliothek, name, &g->f.feld, sizeof g->f.feld)
    if (!(F(beginn, "nvmlInit_v2") && F(ende, "nvmlShutdown") && F(anzahl, "nvmlDeviceGetCount_v2") &&
          F(karte, "nvmlDeviceGetHandleByIndex_v2") && F(name, "nvmlDeviceGetName") &&
          F(speicher, "nvmlDeviceGetMemoryInfo") && F(last, "nvmlDeviceGetUtilizationRates") &&
          F(temperatur, "nvmlDeviceGetTemperature") && F(leistung, "nvmlDeviceGetPowerUsage"))) {
        rm_fehlt(fehlt, "Grafikkarten", "die NVIDIA-Bibliothek kennt eine der benoetigten Funktionen nicht");
        rm_bibliothek_schliessen(g->bibliothek);
        free(g);
        return NULL;
    }
#undef F
    r = g->f.beginn();
    if (r != NVML_GUT) {
        rm_fehlt(fehlt, "Grafikkarten", nvml_grund(r));
        rm_bibliothek_schliessen(g->bibliothek);
        free(g);
        return NULL;
    }
    r = g->f.anzahl(&n);
    if (r != NVML_GUT || n == 0) {
        rm_fehlt(fehlt, "Grafikkarten", r != NVML_GUT ? nvml_grund(r) : "keine NVIDIA-Karte vorhanden");
        rm_gpu_schliessen(g);
        return NULL;
    }
    if (n > RM_MAX_GPUS) {
        rm_fehlt(fehlt, "Grafikkarten ab der 17.", "das Programm misst hoechstens 16");
        n = RM_MAX_GPUS;
    }
    for (i = 0; i < n; ++i) {
        RmGpuWert w;
        NvmlSpeicher speicher = {0, 0, 0};
        int fehler[4], k;
        char wert[64];
        r = g->f.karte(i, &g->griff[i]);
        if (r != NVML_GUT) {
            snprintf(wert, sizeof wert, "GPU %u", i + 1);
            rm_fehlt(fehlt, wert, nvml_grund(r));
            g->griff[i] = NULL;
            snprintf(g->karte[i].name, RM_NAME, "unbekannt");
            continue;
        }
        if (g->f.name(g->griff[i], g->karte[i].name, RM_NAME) != NVML_GUT) {
            snprintf(g->karte[i].name, RM_NAME, "unbekannt");
        }
        g->karte[i].name[RM_NAME - 1] = '\0';
        if (g->f.speicher(g->griff[i], &speicher) == NVML_GUT) {
            g->karte[i].vram_bytes = RM_MENGE(speicher.gesamt);
        }
        /* Einmal probieren: Was eine Karte nicht kann, steht mit Grund im Kopf */
        messen_eine(g, i, &w, fehler);
        for (k = 0; k < 4; ++k) {
            if (fehler[k] != NVML_GUT) {
                snprintf(wert, sizeof wert, "GPU %u, %s", i + 1, WERTE[k]);
                rm_fehlt(fehlt, wert, nvml_grund(fehler[k]));
            }
        }
    }
    g->anzahl = n;
    return g;
}

void rm_gpu_schliessen(RmGpu *g)
{
    if (g != NULL) {
        g->f.ende();
        rm_bibliothek_schliessen(g->bibliothek);
        free(g);
    }
}

unsigned rm_gpu_anzahl(const RmGpu *g)
{
    return g->anzahl;
}

const RmKarte *rm_gpu_karte(const RmGpu *g, unsigned nr)
{
    return &g->karte[nr];
}

void rm_gpu_messen(RmGpu *g, RmMessung *m)
{
    unsigned i;
    int fehler[4];
    m->gpus = g->anzahl;
    for (i = 0; i < g->anzahl; ++i) {
        if (g->griff[i] != NULL) {
            messen_eine(g, i, &m->gpu[i], fehler);
        }
    }
}
