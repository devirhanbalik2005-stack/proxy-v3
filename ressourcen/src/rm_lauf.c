/* rm_lauf.c - Aufruf, Zeitplan und Ablauf; fuer alle Systeme gleich. */
#include "rm.h"

#include <inttypes.h>
#include <stdlib.h>
#include <string.h>

#define FORMAT 1
#define ABSTAND_STANDARD 500u
#define ABSTAND_MIN 100u
#define ABSTAND_MAX 60000u
/* Sieben Tage; so lange dauert kein Messblock. */
#define DAUER_MAX 604800u
/* Danach endet das Programm von selbst, damit ein vergessener Lauf die Platte nicht fuellt. */
#define DATEI_MAX (256L * 1024L * 1024L)

/* Prozesse des Proxy und des Modellservers; `vmmemWSL` steht unter Windows fuer die VM. */
static const char *const NAMEN[] = {"proxy-goose", "proxy-sandbox-broker", "llama-server", "vmmemWSL",
                                    "proxy-ressourcen"};

static const char HILFE[] =
    "proxy-ressourcen --aus <datei.jsonl> [--abstand-ms 500] [--dauer-s <n>] [--ende-mit-eingabe]\n"
    "                 [--prozess <name>]... [--ohne-gpu]\n"
    "\n"
    "Misst CPU, Arbeitsspeicher und Grafikkarten in festen Abstaenden und schreibt eine JSON-Zeile je\n"
    "Messung in eine neue Datei. Liest nur; startet nichts und braucht keine erhoehten Rechte.\n"
    "\n"
    "  --aus               neue Datei; eine vorhandene wird nie ueberschrieben\n"
    "  --abstand-ms        100 bis 60000, Standard 500\n"
    "  --dauer-s           endet nach so vielen Sekunden; sonst mit Strg+C\n"
    "  --ende-mit-eingabe  endet auch, wenn die Standardeingabe geschlossen wird\n"
    "  --prozess           nur Prozesse dieses Namens (ohne .exe) einzeln messen, mehrfach moeglich;\n"
    "                      Standard: Proxy, Broker, Modellserver, WSL und dieses Programm\n"
    "  --ohne-gpu          Grafikkarten nicht messen\n";

uint64_t rm_naechster(uint64_t start, uint64_t abstand, uint64_t jetzt)
{
    if (jetzt < start) {
        return start;
    }
    return start + ((jetzt - start) / abstand + 1) * abstand;
}

static bool zahl(const char *text, uint32_t min, uint32_t max, uint32_t *aus)
{
    char *ende = NULL;
    unsigned long w;
    if (text[0] < '0' || text[0] > '9') {
        return false;
    }
    w = strtoul(text, &ende, 10);
    if (*ende != '\0' || strlen(text) > 9 || w < min || w > max) {
        return false;
    }
    *aus = (uint32_t)w;
    return true;
}

static bool name_dazu(RmNamen *n, const char *name)
{
    size_t l = strlen(name);
    if (l == 0 || l >= RM_NAME || n->anzahl >= RM_MAX_NAMEN) {
        return false;
    }
    memcpy(n->name[n->anzahl++], name, l + 1);
    return true;
}

bool rm_optionen(int argc, char *const *argv, RmOptionen *o, char *fehler, size_t n)
{
    int i;
    size_t k;
    memset(o, 0, sizeof *o);
    o->abstand_ms = ABSTAND_STANDARD;
    for (i = 1; i < argc; ++i) {
        const char *a = argv[i];
        const char *w = i + 1 < argc ? argv[i + 1] : NULL;
        bool gut = true;
        if (strcmp(a, "--ende-mit-eingabe") == 0) {
            o->ende_mit_eingabe = true;
            continue;
        }
        if (strcmp(a, "--ohne-gpu") == 0) {
            o->ohne_gpu = true;
            continue;
        }
        if (strcmp(a, "--aus") == 0) {
            gut = w != NULL && w[0] != '\0' && o->aus == NULL;
            o->aus = w;
        } else if (strcmp(a, "--abstand-ms") == 0) {
            gut = w != NULL && zahl(w, ABSTAND_MIN, ABSTAND_MAX, &o->abstand_ms);
        } else if (strcmp(a, "--dauer-s") == 0) {
            gut = w != NULL && zahl(w, 1, DAUER_MAX, &o->dauer_s);
        } else if (strcmp(a, "--prozess") == 0) {
            gut = w != NULL && name_dazu(&o->namen, w);
        } else {
            snprintf(fehler, n, "unbekannte Angabe: %s", a);
            return false;
        }
        if (!gut) {
            snprintf(fehler, n, "%s: Angabe fehlt oder ist ungueltig", a);
            return false;
        }
        ++i;
    }
    if (o->aus == NULL) {
        snprintf(fehler, n, "--aus fehlt");
        return false;
    }
    if (o->namen.anzahl == 0) {
        for (k = 0; k < sizeof NAMEN / sizeof NAMEN[0]; ++k) {
            (void)name_dazu(&o->namen, NAMEN[k]);
        }
    }
    return true;
}

static void kopf(FILE *d, const RmOptionen *o, const RmSystem *s, const RmGpu *g, const RmFehltListe *fehlt,
                 int64_t utc)
{
    size_t i;
    unsigned k;
    fprintf(d,
            "{\"art\":\"kopf\",\"v\":%d,\"programm\":\"proxy-ressourcen\",\"version\":\"%s\",\"os\":\"%s\","
            "\"utc_us\":%" PRId64 ",\"intervall_ms\":%" PRIu32 ",\"kerne\":%u,\"ram_bytes\":",
            FORMAT, RM_VERSION, rm_system_name(), utc, o->abstand_ms, rm_system_kerne(s));
    rm_json_menge(d, rm_system_ram(s));
    fputs(",\"gpus\":[", d);
    for (k = 0; g != NULL && k < rm_gpu_anzahl(g); ++k) {
        const RmKarte *karte = rm_gpu_karte(g, k);
        fprintf(d, "%s{\"nr\":%u,\"name\":", k == 0 ? "" : ",", k);
        rm_json_text(d, karte->name);
        fputs(",\"vram_bytes\":", d);
        rm_json_menge(d, karte->vram_bytes);
        fputc('}', d);
    }
    fputs("],\"nv\":[", d);
    for (i = 0; i < fehlt->anzahl; ++i) {
        fputs(i == 0 ? "{\"wert\":" : ",{\"wert\":", d);
        rm_json_text(d, fehlt->eintrag[i].wert);
        fputs(",\"grund\":", d);
        rm_json_text(d, fehlt->eintrag[i].grund);
        fputc('}', d);
    }
    fputs("]}\n", d);
}

int rm_lauf(const RmOptionen *o, const char *gpu_pfad)
{
    static RmMessung m;
    RmFehltListe fehlt = {0};
    RmMenge cpu, ram;
    RmSystem *s;
    RmGpu *g = NULL;
    FILE *d;
    uint64_t start, plan, ende_um, jetzt, abstand = (uint64_t)o->abstand_ms * 1000u;
    uint64_t messungen = 0, verspaetet = 0;
    const char *grund = "dauer";
    bool schreibfehler = false;

    s = rm_system_oeffnen(&fehlt);
    if (s == NULL) {
        fputs("proxy-ressourcen: Messquelle des Systems nicht verfuegbar\n", stderr);
        return 1;
    }
    if (o->ohne_gpu) {
        rm_fehlt(&fehlt, "Grafikkarten", "mit --ohne-gpu abgeschaltet");
    } else {
        g = rm_gpu_oeffnen(gpu_pfad, &fehlt);
    }
    d = rm_datei_neu(o->aus);
    if (d == NULL) {
        fprintf(stderr, "proxy-ressourcen: %s laesst sich nicht neu anlegen\n", o->aus);
        rm_gpu_schliessen(g);
        rm_system_schliessen(s);
        return 1;
    }
    rm_signale_abfangen();
    /* Der erste Stand der Zaehler ist noch keine Messung */
    memset(&m, 0, sizeof m);
    rm_system_messen(s, &o->namen, &m);
    kopf(d, o, s, g, &fehlt, rm_utc_us());
    start = rm_monoton_us();
    schreibfehler = fflush(d) != 0;
    ende_um = o->dauer_s == 0 ? UINT64_MAX : start + (uint64_t)o->dauer_s * 1000000u;
    plan = start + abstand;
    while (!schreibfehler && plan <= ende_um) {
        RmEnde e = rm_warten(plan, o->ende_mit_eingabe);
        if (e != RM_WEITER) {
            grund = e == RM_ENDE_SIGNAL ? "signal" : "eingabe";
            break;
        }
        memset(&m, 0, sizeof m);
        rm_system_messen(s, &o->namen, &m);
        if (g != NULL) {
            rm_gpu_messen(g, &m);
        }
        jetzt = rm_monoton_us();
        rm_json_messung(d, jetzt - start, &m);
        /* Jede Zeile sofort: Nach einem harten Ende fehlt hoechstens die letzte */
        schreibfehler = fflush(d) != 0 || ferror(d);
        ++messungen;
        if (jetzt > plan + abstand / 2) {
            ++verspaetet;
        }
        if (ftell(d) > DATEI_MAX) {
            grund = "groesse";
            break;
        }
        plan = rm_naechster(start, abstand, jetzt);
    }
    rm_eigenverbrauch(&cpu, &ram);
    fprintf(d,
            "{\"art\":\"schluss\",\"t_us\":%" PRIu64 ",\"grund\":\"%s\",\"messungen\":%" PRIu64
            ",\"verspaetet\":%" PRIu64 ",\"eigen_cpu_us\":",
            rm_monoton_us() - start, schreibfehler ? "schreibfehler" : grund, messungen, verspaetet);
    rm_json_menge(d, cpu);
    fputs(",\"eigen_ram_bytes\":", d);
    rm_json_menge(d, ram);
    fputs("}\n", d);
    if (fclose(d) != 0) {
        schreibfehler = true;
    }
    rm_gpu_schliessen(g);
    rm_system_schliessen(s);
    if (schreibfehler) {
        fprintf(stderr, "proxy-ressourcen: %s: Schreibfehler\n", o->aus);
        return 1;
    }
    return 0;
}

int rm_programm(int argc, char *const *argv)
{
    RmOptionen o;
    char fehler[256];
    if (argc == 2 && (strcmp(argv[1], "--help") == 0 || strcmp(argv[1], "-h") == 0)) {
        fputs(HILFE, stdout);
        return 0;
    }
    if (argc == 2 && strcmp(argv[1], "--version") == 0) {
        printf("proxy-ressourcen %s\n", RM_VERSION);
        return 0;
    }
    if (!rm_optionen(argc, argv, &o, fehler, sizeof fehler)) {
        fprintf(stderr, "proxy-ressourcen: %s\n%s", fehler, HILFE);
        return 1;
    }
    return rm_lauf(&o, NULL);
}
