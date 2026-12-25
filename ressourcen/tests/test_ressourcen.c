/*
 * test_ressourcen.c - Tests des Messprogramms: Umrechnung, Ausgabe, Zeitplan, Aufruf und zwei echte
 * Messlaeufe auf diesem Rechner. Grafikkarten ueber einen Ersatz fuer die NVIDIA-Bibliothek.
 *
 *   test_ressourcen <nvml_ersatz> <ordner fuer Dateien>
 */
#include "rm.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>

#ifdef __linux__
#include "rm_linux.h"
#endif
#ifdef _WIN32
#include "rm_windows.h"
#endif

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                         \
    do {                                                                                    \
        ++g_geprueft;                                                                       \
        if (!(bed)) {                                                                       \
            ++g_fehler;                                                                     \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                \
        }                                                                                   \
    } while (0)

static char g_text[1u << 20];

/* Schreibt mit `f` in eine Hilfsdatei und liest den Text zurueck. */
#define ALS_TEXT(aufruf)                                                                    \
    do {                                                                                    \
        FILE *d = tmpfile();                                                                \
        size_t l = 0;                                                                       \
        g_text[0] = '\0';                                                                   \
        if (d != NULL) {                                                                    \
            aufruf;                                                                         \
            rewind(d);                                                                      \
            l = fread(g_text, 1, sizeof g_text - 1, d);                                     \
            fclose(d);                                                                      \
        }                                                                                   \
        g_text[l] = '\0';                                                                   \
    } while (0)

static bool datei_lesen(const char *pfad)
{
    FILE *d = fopen(pfad, "rb");
    size_t l;
    if (d == NULL) {
        return false;
    }
    l = fread(g_text, 1, sizeof g_text - 1, d);
    g_text[l] = '\0';
    fclose(d);
    return true;
}

static unsigned wie_oft(const char *text, const char *muster)
{
    unsigned n = 0;
    const char *p = text;
    while ((p = strstr(p, muster)) != NULL) {
        ++n;
        p += strlen(muster);
    }
    return n;
}

static void umrechnung(void)
{
    RmZaehler a = {true, 100, 1000}, b = {true, 350, 2000}, fehlt = {false, 0, 0};
    RmZahl z = rm_anteil(a, b);
    PRUEFE(z.da && fabs(z.wert - 25.0) < 1e-9);
    /* Kein Vorgaenger, kein Fortschritt oder ein Zaehler rueckwaerts: kein Wert, keine 0 */
    PRUEFE(!rm_anteil(fehlt, b).da);
    PRUEFE(!rm_anteil(a, fehlt).da);
    PRUEFE(!rm_anteil(a, a).da);
    PRUEFE(!rm_anteil(b, a).da);
    PRUEFE(!rm_anteil(b, (RmZaehler){true, 100, 3000}).da);
}

static void prozesse(void)
{
    static RmMessung m;
    static RmProzessStaende alt, neu, dritter;
    RmProzess p = {42, "x", {true, 1000}, {false, 0.0}};
    memset(&m, 0, sizeof m);
    rm_prozess_dazu(&m, &alt, &neu, &p, 7, RM_MENGE(500000), 1000000);
    PRUEFE(m.prozesse == 1 && !m.prozess[0].cpu.da); /* erste Messung: noch kein Anteil */
    /* 1,5 s Rechenzeit in 1 s: anderthalb Kerne */
    rm_prozess_dazu(&m, &neu, &dritter, &p, 7, RM_MENGE(2000000), 2000000);
    PRUEFE(m.prozess[1].cpu.da && fabs(m.prozess[1].cpu.wert - 150.0) < 1e-9);
    /* gleiche PID, anderer Prozess */
    rm_prozess_dazu(&m, &neu, &dritter, &p, 8, RM_MENGE(2000000), 2000000);
    PRUEFE(!m.prozess[2].cpu.da);
    /* kein Zugriff auf die Zeiten */
    rm_prozess_dazu(&m, &neu, &dritter, &p, 7, RM_KEINE_MENGE, 3000000);
    PRUEFE(!m.prozess[3].cpu.da && m.prozess[3].ram_bytes.wert == 1000);
}

static void namen(void)
{
    static RmNamen n;
    strcpy(n.name[0], "proxy-sandbox-broker");
    strcpy(n.name[1], "vmmemWSL");
    n.anzahl = 2;
    PRUEFE(rm_name_passt(&n, "VMMEMWSL", 128));
    PRUEFE(rm_name_passt(&n, "proxy-sandbox-broker", 128));
    PRUEFE(!rm_name_passt(&n, "proxy-sandbox-b", 128));
    PRUEFE(rm_name_passt(&n, "proxy-sandbox-b", 15)); /* Linux kennt nur 15 Zeichen */
    PRUEFE(!rm_name_passt(&n, "vmmem", 15));
    PRUEFE(!rm_name_passt(&n, "vmmemWSL2", 15));
    PRUEFE(!rm_name_passt(&n, "", 15));
    PRUEFE(!rm_name_passt(&n, "firefox", 128));
}

static void ausgabe(void)
{
    static RmMessung m;
    ALS_TEXT(rm_json_text(d, "a\"b\\c\n\x01"));
    PRUEFE(strcmp(g_text, "\"a\\\"b\\\\c\\u000a\\u0001\"") == 0);
    ALS_TEXT(rm_json_zahl(d, RM_KEINE_ZAHL));
    PRUEFE(strcmp(g_text, "null") == 0);
    ALS_TEXT(rm_json_zahl(d, RM_ZAHL(NAN)));
    PRUEFE(strcmp(g_text, "null") == 0);
    ALS_TEXT(rm_json_zahl(d, RM_ZAHL(12.34)));
    PRUEFE(strcmp(g_text, "12.3") == 0);
    memset(&m, 0, sizeof m);
    m.kerne = 2;
    m.kern[1] = RM_ZAHL(50);
    m.gpus = 1;
    m.gpu[0].last = RM_ZAHL(0);
    ALS_TEXT(rm_json_messung(d, 5, &m));
    PRUEFE(strcmp(g_text,
                  "{\"art\":\"messung\",\"t_us\":5,\"cpu\":null,\"kerne\":[null,50.0],"
                  "\"ram_belegt_bytes\":null,\"ram_frei_bytes\":null,\"gpu\":[{\"nr\":0,\"last\":0.0,"
                  "\"vram_bytes\":null,\"temperatur_c\":null,\"leistung_w\":null}],\"prozesse\":[]}\n") == 0);
}

static void zeitplan(void)
{
    PRUEFE(rm_naechster(1000, 500, 0) == 1000);
    PRUEFE(rm_naechster(1000, 500, 1000) == 1500);
    PRUEFE(rm_naechster(1000, 500, 1499) == 1500);
    /* Kam eine Messung zu spaet, geht es im Raster weiter, ohne Nachholen */
    PRUEFE(rm_naechster(1000, 500, 2600) == 3000);
}

static bool opt(RmOptionen *o, int n, const char *const *a)
{
    char fehler[256];
    char *argv[12];
    int i;
    for (i = 0; i < n; ++i) {
        argv[i] = (char *)(uintptr_t)a[i];
    }
    return rm_optionen(n, argv, o, fehler, sizeof fehler);
}

static void aufruf(void)
{
    RmOptionen o;
    const char *gut[] = {"p", "--aus", "x", "--abstand-ms", "100", "--dauer-s", "3", "--prozess", "a",
                         "--ohne-gpu"};
    const char *falsch[][4] = {
        {"p", "--aus", "", NULL},          {"p", "--aus", NULL, NULL},      {"p", "--abstand-ms", "100", NULL},
        {"p", "--unbekannt", "1", NULL},   {"p", "--prozess", "", NULL},
    };
    const char *zahlen[] = {"99", "60001", "-5", "5x", "", " 500", "99999999999"};
    size_t i;
    PRUEFE(opt(&o, 10, gut) && o.abstand_ms == 100 && o.dauer_s == 3 && o.ohne_gpu && !o.ende_mit_eingabe);
    PRUEFE(o.namen.anzahl == 1);
    PRUEFE(opt(&o, 3, gut) && o.abstand_ms == 500 && o.dauer_s == 0 && o.namen.anzahl == 5);
    for (i = 0; i < sizeof falsch / sizeof falsch[0]; ++i) {
        int n = 0;
        while (n < 4 && falsch[i][n] != NULL) {
            ++n;
        }
        PRUEFE(!opt(&o, n, falsch[i]));
    }
    for (i = 0; i < sizeof zahlen / sizeof zahlen[0]; ++i) {
        const char *a[] = {"p", "--aus", "x", "--abstand-ms", zahlen[i]};
        PRUEFE(!opt(&o, 5, a));
    }
}

static void karten(const char *ersatz)
{
    static RmMessung m;
    RmFehltListe fehlt = {0};
    RmGpu *g = rm_gpu_oeffnen("/gibt/es/nicht/nvml", &fehlt);
    PRUEFE(g == NULL && fehlt.anzahl == 1 && strstr(fehlt.eintrag[0].grund, "NVML") != NULL);
    memset(&fehlt, 0, sizeof fehlt);
    g = rm_gpu_oeffnen(ersatz, &fehlt);
    PRUEFE(g != NULL);
    if (g == NULL) {
        return;
    }
    PRUEFE(rm_gpu_anzahl(g) == 2);
    PRUEFE(strcmp(rm_gpu_karte(g, 0)->name, "Testkarte A") == 0);
    PRUEFE(strcmp(rm_gpu_karte(g, 1)->name, "Testkarte B") == 0);
    PRUEFE(rm_gpu_karte(g, 0)->vram_bytes.wert == 16ull << 30);
    /* Was Karte B nicht kann, steht einmal mit Grund da */
    PRUEFE(fehlt.anzahl == 1 && strcmp(fehlt.eintrag[0].wert, "GPU 2, Leistung") == 0);
    rm_gpu_messen(g, &m);
    PRUEFE(m.gpus == 2);
    PRUEFE(m.gpu[0].last.wert == 1.0 && m.gpu[1].last.wert == 70.0); /* getrennt */
    PRUEFE(m.gpu[0].vram_bytes.wert == 3ull << 30 && m.gpu[1].vram_bytes.wert == 5ull << 30);
    PRUEFE(m.gpu[0].temperatur_c.wert == 61.0 && m.gpu[1].temperatur_c.wert == 54.0);
    PRUEFE(m.gpu[0].leistung_w.da && fabs(m.gpu[0].leistung_w.wert - 201.5) < 1e-9);
    PRUEFE(!m.gpu[1].leistung_w.da);
    rm_gpu_schliessen(g);
}

#ifdef __linux__
static void proc_texte(void)
{
    RmZaehler gesamt, kern[4];
    uint64_t ticks = 0, beginn = 0;
    RmMenge w;
    /* Kern 1 ist abgeschaltet */
    unsigned n = rm_linux_stat("cpu  10 0 10 70 10 0 0 0 5 0\ncpu0 5 0 5 40 0 0 0 0 0 0\n"
                               "cpu2 5 0 5 30 10 0 0 0 0 0\nintr 5\n",
                               &gesamt, kern, 4);
    PRUEFE(n == 3 && gesamt.da && gesamt.arbeit == 20 && gesamt.ganz == 100);
    PRUEFE(kern[0].da && !kern[1].da && kern[2].da && kern[2].ganz == 50);
    PRUEFE(rm_linux_stat("intr 5\n", &gesamt, kern, 4) == 0 && !gesamt.da);
    w = rm_linux_meminfo("MemTotal:       2048 kB\nMemAvailable:    1024 kB\n", "MemAvailable");
    PRUEFE(w.da && w.wert == 1024 * 1024);
    PRUEFE(!rm_linux_meminfo("MemTotal: 5 kB\n", "MemAvailable").da);
    w = rm_linux_meminfo("Name:\tx\nVmPeak:\t    9000 kB\nVmHWM:\t    2048 kB\n", "VmHWM");
    PRUEFE(w.da && w.wert == 2048 * 1024);
    PRUEFE(rm_linux_prozess("7 (a) b) S 1 2 3 4 5 6 7 8 9 10 30 12 0 0 20 0 1 0 999 5 6", &ticks, &beginn));
    PRUEFE(ticks == 42 && beginn == 999);
    PRUEFE(!rm_linux_prozess("7 (a", &ticks, &beginn));
}
#endif

#ifdef _WIN32
static void zaehler_namen(void)
{
    unsigned g = 9, n = 9;
    PRUEFE(rm_windows_kern(L"0,3", &g, &n) && g == 0 && n == 3);
    PRUEFE(rm_windows_kern(L"1,63", &g, &n) && g == 1 && n == 63);
    PRUEFE(!rm_windows_kern(L"_Total", &g, &n));
    PRUEFE(!rm_windows_kern(L"0,_Total", &g, &n));
    PRUEFE(!rm_windows_kern(L"0,3#1", &g, &n));
    PRUEFE(!rm_windows_kern(L"7", &g, &n));
}
#endif

/* Arbeitet, damit der eigene Prozess eine messbare Last hat. */
static double arbeiten(uint64_t us)
{
    uint64_t bis = rm_monoton_us() + us;
    volatile double x = 1.0;
    while (rm_monoton_us() < bis) {
        x = x * 1.0000001 + 0.1;
    }
    return x;
}

/* Echte Messung dieses Rechners: plausibel, und der eigene Prozess ist unter Last. */
static void dieser_rechner(void)
{
    static RmMessung m;
    static RmNamen n;
    RmFehltListe fehlt = {0};
    RmSystem *s = rm_system_oeffnen(&fehlt);
    unsigned i;
    bool gefunden = false;
    PRUEFE(s != NULL);
    if (s == NULL) {
        return;
    }
    strcpy(n.name[0], "test_ressourcen");
    n.anzahl = 1;
    PRUEFE(rm_system_kerne(s) >= 1 && rm_system_kerne(s) <= RM_MAX_KERNE);
    PRUEFE(rm_system_ram(s).da && rm_system_ram(s).wert > (256ull << 20));
    PRUEFE(fehlt.anzahl >= 1); /* CPU-Temperatur */
    memset(&m, 0, sizeof m);
    rm_system_messen(s, &n, &m);
    arbeiten(600000);
    memset(&m, 0, sizeof m);
    rm_system_messen(s, &n, &m);
    PRUEFE(m.cpu.da && m.cpu.wert > 0.0 && m.cpu.wert <= 100.0);
    PRUEFE(m.kerne == rm_system_kerne(s));
    for (i = 0; i < m.kerne; ++i) {
        PRUEFE(!m.kern[i].da || (m.kern[i].wert >= 0.0 && m.kern[i].wert <= 100.0));
    }
    PRUEFE(m.ram_belegt.da && m.ram_frei.da && m.ram_belegt.wert > 0);
    PRUEFE(m.ram_belegt.wert + m.ram_frei.wert <= rm_system_ram(s).wert);
    for (i = 0; i < m.prozesse; ++i) {
        const RmProzess *p = &m.prozess[i];
        if (p->cpu.da && p->cpu.wert > 50.0) {
            gefunden = p->ram_bytes.da && p->ram_bytes.wert > (100u << 10) && p->cpu.wert < 130.0;
        }
    }
    PRUEFE(gefunden);
    PRUEFE(m.gpus == 0);
    rm_system_schliessen(s);
}

static void ganzer_lauf(const char *ersatz, const char *ordner)
{
    char pfad[1024];
    RmOptionen o;
    uint64_t t0;
    unsigned zeilen;
    const char *p;
    double vorher = -1.0;
    memset(&o, 0, sizeof o);
    snprintf(pfad, sizeof pfad, "%s/lauf.jsonl", ordner);
    remove(pfad);
    o.aus = pfad;
    o.abstand_ms = 100;
    o.dauer_s = 2;
    strcpy(o.namen.name[0], "test_ressourcen");
    o.namen.anzahl = 1;
    t0 = rm_monoton_us();
    PRUEFE(rm_lauf(&o, ersatz) == 0);
    PRUEFE(rm_monoton_us() - t0 < 4000000u);
    PRUEFE(datei_lesen(pfad));
    zeilen = wie_oft(g_text, "\n");
    PRUEFE(strncmp(g_text, "{\"art\":\"kopf\",\"v\":1,", 20) == 0);
    /* 20 Messungen; auf einem belegten Rechner duerfen einige fehlen, nie zu viele sein */
    PRUEFE(zeilen >= 7 && zeilen <= 22);
    PRUEFE(wie_oft(g_text, "\"art\":\"messung\"") == zeilen - 2);
    PRUEFE(strstr(g_text, "\"art\":\"schluss\"") != NULL && strstr(g_text, "\"grund\":\"dauer\"") != NULL);
    PRUEFE(wie_oft(g_text, "\"last\":70.0") == zeilen - 2);
    PRUEFE(strstr(g_text, "GPU 2, Leistung") != NULL);
    for (p = g_text; (p = strstr(p, "\"t_us\":")) != NULL; p += 7) {
        double t = strtod(p + 7, NULL);
        PRUEFE(t > vorher);
        vorher = t;
    }
    /* Eine vorhandene Datei bleibt, wie sie ist */
    PRUEFE(rm_lauf(&o, ersatz) == 1);
    PRUEFE(datei_lesen(pfad) && wie_oft(g_text, "\n") == zeilen);
    remove(pfad);
    /* Ohne Grafikkarten laeuft alles andere */
    o.ohne_gpu = true;
    o.dauer_s = 1;
    PRUEFE(rm_lauf(&o, NULL) == 0);
    PRUEFE(datei_lesen(pfad) && strstr(g_text, "\"gpus\":[]") != NULL &&
           strstr(g_text, "--ohne-gpu") != NULL && strstr(g_text, "\"ram_belegt_bytes\":null") == NULL);
    remove(pfad);
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "Aufruf: test_ressourcen <nvml_ersatz> <ordner>\n");
        return 2;
    }
    umrechnung();
    prozesse();
    namen();
    ausgabe();
    zeitplan();
    aufruf();
    karten(argv[1]);
#ifdef __linux__
    proc_texte();
#endif
#ifdef _WIN32
    zaehler_namen();
#endif
    dieser_rechner();
    ganzer_lauf(argv[1], argv[2]);
    printf("%d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
