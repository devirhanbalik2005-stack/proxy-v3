#!/usr/bin/env bash
# Prüfplan-Vorlagen der Messung K2 bauen (AP 4.K-a, K-V2, F-K8; ADR-028; AP 4.K-d, V4 und V5;
# Paket 1, MA-03; ADR-033).
#
#   vorlagen_bauen.sh <lokaler-klon-von-clib> <ausgabe-ordner>
#
# Schreibt zwei Vorlagen (PlanVorlage, Prüfplan Version 5) für `proxy-goose plan vorlegen
# --vorlage`:
#   vorlage-core.json  Bibliothek libs/core, Testrahmen mit seinem Selbsttest, sichtbare Tests und
#                      Beispiele und alle Regeln von "clib_meta check" als ein Programm, das im
#                      Container läuft (16 Aufgaben)
#   vorlage-meta.json  tools/clib_meta mit seinen Unit-Tests; Tests, die Dateien öffnen, laufen im
#                      Container nicht und werden genannt (B05)
# `arbeitsordner` ist der Platzhalter @ARBEITSORDNER@; der Messablauf setzt ihn je Aufgabe ein. Ohne
# `max_laeufe` setzt `plan vorlegen` 8 Läufe je Schritt des Arbeitsplans ein (höchstens 32).
#
# Geprüft wird wie im Projekt (MA-03): mit den Warnschaltern aus cmake/ClibWarnings.cmake, und jede
# Datei libs/core/tests/unit/test_*.c, libs/core/examples/*.c und tests/framework/selftest/test_*.c ist
# ein eigenes Testprogramm mit eigenem main, auch wenn das Modell sie erst anlegt. Zu jeder erzeugt der
# Kern eine kleine Quelle (prog_<n>.c) und eine Zeile in programme.inc (Feld testprogramme).
#
# Die festen Dateien (Beigaben) stehen im Plan und gehören so zum freigegebenen Hash:
#   gen/clib/core_{version,export}.h  was CMake aus cmake/clib_*.h.in erzeugt
#   huelle.h                          bindet ein Testprogramm ein und gibt seinem main einen eigenen
#                                     Namen
#   h_register.c                      prüft library.json, Header, Quellen und CMakeLists.txt mit dem
#                                     Code von clib selbst (clib_meta check, ADR-050); liest die
#                                     Dateien beim Übersetzen mit #embed (GCC 15)
#   h_main.c                          (meta) übersetzt main.c von clib_meta neben dem Treiber
#   alle.c                            ruft alle auf und hält beim ersten Fehler an: an das Modell
#                                     geht nur das Ende der Ausgabe
# Kein Teil enthält Wissen aus den versteckten Prüfsätzen (bench/aufgabenpaket/pruefung).
# Braucht git, sed und jq. Gleiche Eingaben ergeben gleiche Dateien.
set -euo pipefail

klon=$(cd "$1" && pwd)
mkdir -p "$2"
aus=$(cd "$2" && pwd)
commit=db1a0e0cc3577a2a8b135818a9267038be735a89
kopfdateien="allocator buffer checked export status version"

# Kopfdatei aus der Vorlage von CMake, mit den Werten aus libs/core/CMakeLists.txt
kopfdatei() {
    local zeile version
    zeile=$(git -C "$klon" show "$commit:libs/core/CMakeLists.txt" | grep -m1 '^ *VERSION ')
    version=$(printf '%s' "$zeile" | sed 's/^ *VERSION *//;s/ *$//')
    printf '%s' "$version" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "FEHLER: VERSION" >&2; exit 1; }
    git -C "$klon" show "$commit:cmake/clib_$1.h.in" | sed \
        -e 's/@CLIB_MODULE_UPPER@/CORE/g' -e 's/@CLIB_MODULE_NAME@/core/g' \
        -e "s/@CLIB_MODULE_MAJOR@/$(printf '%s' "$version" | cut -d. -f1)/g" \
        -e "s/@CLIB_MODULE_MINOR@/$(printf '%s' "$version" | cut -d. -f2)/g" \
        -e "s/@CLIB_MODULE_PATCH@/$(printf '%s' "$version" | cut -d. -f3)/g" \
        -e "s/@CLIB_MODULE_VERSION@/$version/g"
}

# Warnschalter des Projekts für GCC (mit -Werror, wie CI und Presets bauen), eine je Zeile
warnschalter() {
    git -C "$klon" show "$commit:cmake/ClibWarnings.cmake" | grep -oE -- '-W[a-z][a-z0-9=-]*' |
        awk '!gesehen[$0]++'
}
[ "$(warnschalter | grep -cxE -- '-Wall|-Wstrict-prototypes|-Werror')" = 3 ] || {
    echo "FEHLER: Warnschalter in cmake/ClibWarnings.cmake nicht gefunden" >&2
    exit 1
}

# Hülle eines Testprogramms. Nur der Name im Objekt ändert sich (Assembler-Name): Für den Compiler
# bleibt es main, mit denselben Warnungen wie im Projekt und in jeder erlaubten Schreibweise.
huelle() {
    cat <<'C'
/* Check plan: one test program. Its main gets a name of its own, so that all of them fit into the one
   program that the check run starts. The compiler still sees main, with all warnings. */
#define PROGRAMM_TEXT_(x) #x
#define PROGRAMM_TEXT(x) PROGRAMM_TEXT_(x)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wstrict-prototypes"
int main() __asm__("main_" PROGRAMM_TEXT(PROGRAMM_NR));
#pragma GCC diagnostic pop
#include PROGRAMM_DATEI
C
}

# Alle Projektregeln zu library.json: meta_check aus tools/clib_meta/src/check.c, also dieselbe Prüfung,
# die der Bau von clib als "clib_meta check" ausführt, mit den Angaben aus libs/core/CMakeLists.txt.
# Die Dateien stehen als Bytes im Programm, darum liest read_file hier aus ihnen. Dazu kommt, was im
# Projekt CMake merkt: eingetragene Dateien, die fehlen, und Quellen, die niemand eingetragen hat. Fehlt
# ein Test oder Beispiel in der Liste, baut das Projekt trotzdem und führt ihn nur nie aus; das ist
# darum ein Hinweis (NOT CHECKED, ADR-050) und kein Fehler.
# Neue Header und Quellen unter anderen Namen als $kopfdateien kennt die Prüfung nicht.
register() {
    local n
    cat <<'C'
/* Check plan: all rules of "clib_meta check" for libs/core, using the code of tools/clib_meta and the
   lists in libs/core/CMakeLists.txt. The files are read while compiling. */
#include "meta/util.c"

/* Meldet wie diag_error, aber auf stdout und mit dem Pfad ab dem Arbeitsordner. */
static void melden(Diag *d, const char *datei, int zeile, const char *code, const char *text, ...)
    META_PRINTF(5, 6);
static void melden(Diag *d, const char *datei, int zeile, const char *code, const char *text, ...)
{
    va_list args;
    d->errors++;
    printf("%s%s:%d: Fehler [%s]: ",
           str_starts_with(datei, "include/") || str_starts_with(datei, "src/") ? "libs/core/" : "",
           datei, zeile, code);
    va_start(args, text);
    vprintf(text, args);
    va_end(args);
    printf("\n");
}
#define diag_error melden
#include "meta/json.c"
#include "meta/cscan.c"

/* #embed is newer than C11; only the lines that read the files are exempt from -Wpedantic */
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wpedantic"
typedef struct Datei
{
    const char *name; /* ab libs/core/ */
    const unsigned char *inhalt;
    size_t laenge;
} Datei;

static const unsigned char library_json[] = {
#embed "daten/library.inc"
};
static const unsigned char kategorien[] = {
#embed "daten/categories.inc"
};
static const unsigned char tech_debt[] = {
#embed "daten/tech_debt.inc"
};
static const unsigned char cmake_liste[] = {
#embed "daten/cmake.inc"
};
static const unsigned char kopf[] = {
#embed "inc/clib/core.h"
};
C
    for n in $kopfdateien; do
        cat <<C
#if __has_include("inc/clib/core/$n.h")
static const unsigned char kopf_${n}[] = {
#embed "inc/clib/core/$n.h"
};
#define KOPF_$n {"include/clib/core/$n.h", kopf_$n, sizeof kopf_$n},
#else
#define KOPF_$n
#endif
#if __has_include("src/$n.c")
static const unsigned char quelle_${n}[] = {
#embed "src/$n.c"
};
#define QUELLE_$n {"src/$n.c", quelle_$n, sizeof quelle_$n},
#else
#define QUELLE_$n
#endif
C
    done
    echo '#pragma GCC diagnostic pop'
    echo 'static const Datei dateien[] = {'
    echo '    {"library.json", library_json, sizeof library_json},'
    echo '    {"../../schemas/categories.json", kategorien, sizeof kategorien},'
    echo '    {"../../docs/TECH_DEBT.md", tech_debt, sizeof tech_debt},'
    echo '    {"include/clib/core.h", kopf, sizeof kopf},'
    for n in $kopfdateien; do echo "    KOPF_$n QUELLE_$n"; done
    cat <<'C'
};
static const char *const bekannt[] = {
C
    for n in $kopfdateien; do echo "    \"src/$n.c\","; done
    cat <<'C'
};

/* Test programs of this run, with their names in the project */
#define PROGRAMM(nr, name, datei) datei,
static const char *const programme[] = {
#include "programme.inc"
    NULL};
#undef PROGRAMM

static const Datei *finden(const char *pfad)
{
    size_t i;
    if (str_starts_with(pfad, "libs/core/")) pfad += strlen("libs/core/");
    for (i = 0; i < sizeof dateien / sizeof dateien[0]; i++)
    {
        if (strcmp(pfad, dateien[i].name) == 0) return &dateien[i];
    }
    return NULL;
}

static char *lesen(const char *pfad, size_t *laenge)
{
    const Datei *d = finden(pfad);
    if (d == NULL) return NULL;
    *laenge = d->laenge;
    return xstrndup((const char *)d->inhalt, d->laenge);
}

/* "unit/test_x.c" -> "tests/unit/test_x.c", "ex/x.c" -> "examples/x.c", sonst NULL */
static char *im_projekt(const char *programm)
{
    if (str_starts_with(programm, "unit/")) return path_join("tests", programm);
    if (str_starts_with(programm, "ex/")) return path_join("examples", programm + strlen("ex/"));
    return NULL;
}

/* Eine Quelle mit einem Namen, den der Pruefplan nicht kennt, gilt als vorhanden. */
static bool vorhanden(const char *pfad)
{
    size_t i;
    bool da = false;
    if (finden(pfad) != NULL) return true;
    if (str_starts_with(pfad, "libs/core/")) pfad += strlen("libs/core/");
    for (i = 0; programme[i] != NULL && !da; i++)
    {
        char *name = im_projekt(programme[i]);
        da = name != NULL && strcmp(name, pfad) == 0;
        free(name);
    }
    if (da || !str_starts_with(pfad, "src/")) return da;
    for (i = 0; i < sizeof bekannt / sizeof bekannt[0]; i++)
    {
        if (strcmp(pfad, bekannt[i]) == 0) return false;
    }
    return true;
}

#define read_file lesen
#define file_exists vorhanden
#include "meta/check.c"

static const char cmake_name[] = "libs/core/CMakeLists.txt";

/* Die Listen aus clib_add_library(...). */
typedef struct Liste
{
    const char *wort;
    StrList werte;
} Liste;
enum { NAME, VERSION, SOURCES, LEGACY_SOURCES, DEPENDS, SYSTEM_LIBS, TESTS, EXAMPLES, RAW, LISTEN };

static void cmake_lesen(Diag *d, Liste *listen)
{
    static const char aufruf[] = "clib_add_library";
    char *text = xstrndup((const char *)cmake_liste, sizeof cmake_liste);
    char *p;
    Liste *jetzt = NULL;
    int i;
    /* Kommentare durch Leerzeichen ersetzen */
    for (p = text; *p != '\0'; p++)
    {
        if (*p == '#') while (*p != '\0' && *p != '\n') *p++ = ' ';
        if (*p == '\0') break;
    }
    p = strstr(text, aufruf);
    if (p == NULL)
    {
        diag_error(d, cmake_name, 1, "CMAKE", "clib_add_library(...) fehlt");
        free(text);
        return;
    }
    p += strlen(aufruf);
    p += strspn(p, " \t\r\n(");
    while (*p != '\0' && *p != ')')
    {
        size_t n = strcspn(p, " \t\r\n;)");
        char *wort = *p == '"' && n > 1 && p[n - 1] == '"' ? xstrndup(p + 1, n - 2) : xstrndup(p, n);
        Liste *neu = NULL;
        for (i = 0; i < LISTEN; i++)
        {
            if (strcmp(wort, listen[i].wort) == 0) neu = &listen[i];
        }
        if (neu != NULL)
            jetzt = neu;
        else if (strchr(wort, '$') != NULL)
            diag_error(d, cmake_name, 1, "CMAKE", "\"%s\": Dateien bitte einzeln mit Namen nennen", wort);
        else if (jetzt != NULL && strcmp(wort, "NO_INSTALL") != 0)
            sl_add(&jetzt->werte, wort);
        free(wort);
        p += n;
        p += strspn(p, " \t\r\n;");
    }
    free(text);
}

static void alle_hinzu(StrList *zu, const StrList *von)
{
    size_t i;
    for (i = 0; i < von->count; i++) sl_add(zu, von->items[i]);
}

/* CTest-Namen wie in clib_add_library: <vor><Dateiname ohne Endung> */
static void testnamen(StrList *zu, const char *vor, const StrList *von)
{
    size_t i;
    for (i = 0; i < von->count; i++)
    {
        const char *s = strrchr(von->items[i], '/');
        StrBuf b;
        s = s == NULL ? von->items[i] : s + 1;
        sb_init(&b);
        sb_puts(&b, vor);
        sb_putn(&b, s, strcspn(s, "."));
        sl_add(zu, b.data);
        sb_free(&b);
    }
}

static int vergleichen(int argc, char **argv)
{
    Liste l[LISTEN] = {{"NAME", {0}}, {"VERSION", {0}}, {"SOURCES", {0}}, {"LEGACY_SOURCES", {0}},
                       {"DEPENDS", {0}}, {"SYSTEM_LIBS", {0}}, {"TESTS", {0}}, {"EXAMPLES", {0}},
                       {"RAW_ALLOCATION_ALLOWED", {0}}};
    CheckOptions o = {.library_json = "libs/core/library.json", .root = "libs/core",
                      .categories_json = "../../schemas/categories.json", .expect_name = "core",
                      .api_macro = "CLIB_CORE_API", .tech_debt = "../../docs/TECH_DEBT.md"};
    static const int mit_dateien[] = {SOURCES, LEGACY_SOURCES, TESTS, EXAMPLES};
    Diag d = {0, 0};
    size_t i;
    size_t k;

    (void)argc;
    (void)argv;
    cmake_lesen(&d, l);
    if (d.errors > 0) return 1;
    if (l[VERSION].werte.count == 1) o.expect_version = l[VERSION].werte.items[0];
    o.expect_depends = l[DEPENDS].werte;
    alle_hinzu(&o.expect_sources, &l[SOURCES].werte);
    alle_hinzu(&o.expect_sources, &l[LEGACY_SOURCES].werte);
    o.expect_examples = l[EXAMPLES].werte;
    o.raw_alloc_allowed = l[RAW].werte;
    sl_add(&o.known_tests, "meta.core.check");
    sl_add(&o.known_tests, "meta.core.signatures");
    testnamen(&o.known_tests, "core.", &l[TESTS].werte);
    testnamen(&o.known_tests, "example.core.", &l[EXAMPLES].werte);
    for (i = 0; i < sizeof mit_dateien / sizeof mit_dateien[0]; i++)
    {
        const Liste *liste = &l[mit_dateien[i]];
        for (k = 0; k < liste->werte.count; k++)
        {
            char *pfad = path_normalize(liste->werte.items[k]);
            if (!vorhanden(pfad))
                diag_error(&d, cmake_name, 1, "CMAKE", "\"%s\" unter %s existiert nicht", pfad, liste->wort);
            free(pfad);
        }
    }
    for (i = 0; i < sizeof dateien / sizeof dateien[0]; i++)
    {
        const char *name = dateien[i].name;
        if (str_starts_with(name, "include/")) sl_add(&o.public_headers, name);
        if (str_starts_with(name, "src/") && !sl_contains(&o.expect_sources, name))
            diag_error(&d, cmake_name, 1, "CMAKE", "\"%s\" fehlt unter SOURCES, das Projekt baut die Datei nicht",
                       name);
        if (str_starts_with(name, "include/") || str_starts_with(name, "src/")) sl_add(&o.scan_files, name);
    }
    for (i = 0; programme[i] != NULL; i++)
    {
        char *name = im_projekt(programme[i]);
        bool test = name != NULL && str_starts_with(name, "tests/");
        /* Kein Fehler: Das Projekt baut auch so. Der Proxy zeigt die Zeile als Warnung. */
        if (name != NULL && !sl_contains(&l[test ? TESTS : EXAMPLES].werte, name))
            printf("NOT CHECKED: that the project runs libs/core/%s; it is missing under %s in %s\n", name,
                   test ? "TESTS" : "EXAMPLES", cmake_name);
        free(name);
    }
    return meta_check(&o) == 0 && d.errors == 0 ? 0 : 1;
}

extern void (*const programm_register)(void);
void (*const programm_register)(void) = (void (*)(void))vergleichen;
C
}

# Treiber: ruft jedes main aus programme.inc wie die C-Laufzeit mit argc und argv auf, auch wenn es als
# main(void) geschrieben ist. Reihenfolge: Selbsttests des Testrahmens, Tests, Beispiele, Vergleich mit
# library.json. selftest/test_failure.c muss scheitern (so will es clib, WILL_FAIL). Es läuft zuletzt:
# Scheitert vorher etwas, stehen seine erwarteten Meldungen nicht in der Ausgabe. Endet das Programm mit
# exit, bevor alles gelaufen ist, zählt das als Fehler. Bei nur einem Testprogramm (PROGRAMM_EINZELN)
# entfällt der Vergleich.
treiber() {
    cat <<'C'
/* Check plan: runs the test programs listed in programme.inc, stops at the first failure. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef void (*Start)(void);
typedef struct Programm
{
    const char *datei;
    Start start;
} Programm;

#define PROGRAMM(nr, name, datei) extern void main_##nr(void);
#include "programme.inc"
#undef PROGRAMM

/* The last entry is empty */
static const Programm programme[] = {
#define PROGRAMM(nr, name, datei) {datei, main_##nr},
#include "programme.inc"
#undef PROGRAMM
    {NULL, NULL}};

#ifndef PROGRAMM_EINZELN
extern const Start programm_register;
#endif

static const char muss_scheitern[] = "fw/selftest/test_failure.c";
static int fertig;

static void ende(void)
{
    if (!fertig)
    {
        printf("FAILED: a test called exit before all tests ran\n");
        _Exit(1);
    }
}

static int gescheitert(const char *was)
{
    printf("FAILED: %s\n", was);
    fertig = 1;
    return 1;
}

static int starten(Start start, int argc, char **argv)
{
    return ((int (*)(int, char **))start)(argc, argv);
}

/* Runs the programs whose file name starts with ordner. Returns their number, or -1 after a failure. */
static int alle_in(const char *ordner, int argc, char **argv)
{
    const Programm *p;
    int anzahl = 0;
    for (p = programme; p->datei != NULL; p++)
    {
        if (strncmp(p->datei, ordner, strlen(ordner)) != 0 || strcmp(p->datei, muss_scheitern) == 0)
        {
            continue;
        }
        if (starten(p->start, argc, argv) != 0)
        {
            gescheitert(p->datei);
            return -1;
        }
        anzahl++;
    }
    return anzahl;
}

int main(int argc, char **argv)
{
    const Programm *p;
    int tests;

    setvbuf(stdout, NULL, _IONBF, 0);
    atexit(ende);
    if (alle_in("fw/", argc, argv) < 0) return 1;
    tests = alle_in("unit/", argc, argv);
    if (tests < 0 || alle_in("ex/", argc, argv) < 0) return 1;
#ifndef PROGRAMM_EINZELN
    if (tests == 0) return gescheitert("there is no test program in unit/");
    if (starten(programm_register, argc, argv) != 0)
    {
        return gescheitert("libs/core breaks a project rule, see the lines with Fehler above");
    }
#endif
    for (p = programme; p->datei != NULL; p++)
    {
        if (strcmp(p->datei, muss_scheitern) != 0) continue;
        printf("The failures of the next two tests are expected.\n");
        if (starten(p->start, argc, argv) == 0)
        {
            return gescheitert("selftest/test_failure reports no failure, but it has to");
        }
    }
#ifdef PROGRAMM_EINZELN
    printf("this test program passed\n");
#else
    printf("all tests and examples passed\n");
#endif
    fertig = 1;
    return 0;
}
C
}

# Tests von clib_meta (B05). Einige lesen oder schreiben Dateien, das geht im Container nicht. Mit
# -Dfopen=pruefplan_fopen landet jeder Zugriff hier; er beendet nur den einen Test, der ihn versucht. Der
# zählt dann weder als bestanden noch als gescheitert, und die Ausgabe nennt ihn.
huelle_meta() {
    cat <<'C'
/* Check plan: one test program of clib_meta. Its tests run one by one, see alle.c. */
#include "clib_test.h"
extern int pruefplan_testen(const ClibTestCase *faelle, size_t anzahl);
#undef CLIB_TEST_MAIN
#define CLIB_TEST_MAIN(...)                                                            \
    int PROGRAMM_MAIN(PROGRAMM_NR)(void);                                              \
    int PROGRAMM_MAIN(PROGRAMM_NR)(void)                                               \
    {                                                                                  \
        static const ClibTestCase faelle_[] = {__VA_ARGS__};                           \
        return pruefplan_testen(faelle_, sizeof faelle_ / sizeof faelle_[0]);          \
    }
#define PROGRAMM_MAIN_(nr) main_##nr
#define PROGRAMM_MAIN(nr) PROGRAMM_MAIN_(nr)
#define META_TEST_FIXTURES "fixtures"
#define META_TEST_CORE_JSON "library.json"
#define META_TEST_OUT "out"
#include PROGRAMM_DATEI
C
}
haupt_meta() {
    cat <<'C'
/* Check plan: main.c of clib_meta is compiled with all warnings, but alle.c starts the program. */
int main(int argc, char **argv) __asm__("clib_meta_main");
#include "meta/main.c"
C
}
treiber_meta() {
    cat <<'C'
/* Check plan: runs the unit tests of clib_meta. The sandbox has no project files: a test that opens a
   file ends there and is listed as not run. */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>

#include "clib_test.h"

#define PROGRAMM(nr, name, datei) extern int main_##nr(void);
#include "programme.inc"
#undef PROGRAMM

int pruefplan_testen(const ClibTestCase *faelle, size_t anzahl);

static jmp_buf ruecksprung;
static int im_test;
static int fertig;
static size_t gelaufen;
static size_t ausgelassen;
static const char *namen[8]; /* die ersten ausgelassenen Tests */

/* -Dfopen=pruefplan_fopen: this is the fopen of all sources in this program */
FILE *fopen(const char *restrict name, const char *restrict modus)
{
    (void)name;
    (void)modus;
    if (im_test) longjmp(ruecksprung, 1);
    return NULL;
}

int pruefplan_testen(const ClibTestCase *faelle, size_t anzahl)
{
    static size_t i;
    static int rot;
    rot = 0;
    for (i = 0; i < anzahl; i++)
    {
        if (setjmp(ruecksprung) == 0)
        {
            im_test = 1;
            if (clib_test_run(&faelle[i], 1, 0, NULL) != 0) rot = 1;
            gelaufen++;
        }
        else
        {
            printf("[ NOT RUN ] %s: opens a file\n", faelle[i].name);
            if (ausgelassen < sizeof namen / sizeof namen[0]) namen[ausgelassen] = faelle[i].name;
            ausgelassen++;
        }
        im_test = 0;
    }
    return rot;
}

static void ende(void)
{
    if (!fertig)
    {
        printf("FAILED: a test called exit before all tests ran\n");
        _Exit(1);
    }
}

static int starten(int (*programm)(void), const char *datei)
{
    if (programm() == 0) return 0;
    printf("FAILED: %s\n", datei);
    fertig = 1;
    return 1;
}

int main(void)
{
    size_t i;
    setvbuf(stdout, NULL, _IONBF, 0);
    atexit(ende);
#define PROGRAMM(nr, name, datei) if (starten(main_##nr, datei) != 0) return 1;
#include "programme.inc"
#undef PROGRAMM
    fertig = 1;
    if (gelaufen == 0)
    {
        printf("FAILED: no test ran\n");
        return 1;
    }
    if (ausgelassen > 0)
    {
        printf("NOT CHECKED: %zu tests that open files, which the sandbox does not have:", ausgelassen);
        for (i = 0; i < ausgelassen && i < sizeof namen / sizeof namen[0]; i++) printf(" %s", namen[i]);
        printf("\n");
    }
    printf("%zu tests passed\n", gelaufen);
    return 0;
}
C
}

# Ein Name-Inhalt-Paar als JSON
beigabe() { jq -n --arg name "$1" --rawfile inhalt /dev/stdin '{name: $name, inhalt: $inhalt}'; }

beigaben=$({
    kopfdatei version | beigabe gen/clib/core_version.h
    kopfdatei export | beigabe gen/clib/core_export.h
    huelle | beigabe huelle.h
    register | beigabe h_register.c
    treiber | beigabe alle.c
} | jq -s .)
warnungen=$(warnschalter | jq -R . | jq -s .)

jq -n --argjson beigaben "$beigaben" --argjson warnungen "$warnungen" '{
  version: 5,
  projekt: "clib",
  arbeitsordner: "@ARBEITSORDNER@",
  rezepte: [{
    name: "core",
    sprache: "c",
    abbildung: [
      {von: "libs/core/include", nach: "inc"},
      {von: "libs/core/src", nach: "src"},
      {von: "libs/core/tests/unit", nach: "unit"},
      {von: "libs/core/examples", nach: "ex"},
      {von: "tests/framework", nach: "fw"},
      {von: "tools/clib_meta/src", nach: "meta"}
    ],
    einzeldateien: [
      {von: "libs/core/library.json", nach: "daten/library.inc"},
      {von: "libs/core/CMakeLists.txt", nach: "daten/cmake.inc"},
      {von: "schemas/categories.json", nach: "daten/categories.inc"},
      {von: "docs/TECH_DEBT.md", nach: "daten/tech_debt.inc"}
    ],
    beigaben: $beigaben,
    dateien: (["inc/clib/*.h", "inc/clib/core/*.h", "src/*.c", "src/*.h", "unit/*.c", "unit/*.h",
               "ex/*.c", "ex/*.h", "fw/*.c", "fw/*.h", "fw/selftest/*.c", "meta/*.c", "meta/*.h",
               "daten/library.inc", "daten/cmake.inc", "daten/categories.inc", "daten/tech_debt.inc"] + ($beigaben | map(.name))),
    quellen: (["src/*.c", "fw/*.c"] + ($beigaben | map(.name) | map(select(endswith(".c"))))),
    testprogramme: {
      muster: ["unit/test_*.c", "ex/*.c", "fw/selftest/test_*.c"],
      huelle: "huelle.h",
      einzeln: ["src/*.c", "fw/*.c", "alle.c"]
    },
    optionen: (["-std=c11"] + $warnungen + ["-O0", "-g", "-DCLIB_ALLOCATOR_TRACKING",
               "-Iinc", "-Igen", "-Ifw"]),
    link_optionen: ["-lm"],
    ziel: {programm: "tests.exe"},
    test: {argumente: [], wandzeit_s: 60}
  }],
  gueltigkeit_minuten: 1440
}' > "$aus/vorlage-core.json"

meta_beigaben=$({
    huelle_meta | beigabe huelle.h
    haupt_meta | beigabe h_main.c
    treiber_meta | beigabe alle.c
} | jq -s .)

jq -n --argjson beigaben "$meta_beigaben" --argjson warnungen "$warnungen" '{
  version: 5,
  projekt: "clib",
  arbeitsordner: "@ARBEITSORDNER@",
  rezepte: [{
    name: "meta",
    sprache: "c",
    abbildung: [
      {von: "tools/clib_meta/src", nach: "meta"},
      {von: "tools/clib_meta/tests/unit", nach: "unit"},
      {von: "tests/framework", nach: "fw"}
    ],
    beigaben: $beigaben,
    dateien: (["meta/*.c", "meta/*.h", "unit/*.c", "unit/*.h", "fw/*.c", "fw/*.h"]
              + ($beigaben | map(.name))),
    quellen: (["meta/check.c", "meta/cscan.c", "meta/generate.c", "meta/json.c", "meta/util.c",
               "fw/clib_test.c", "h_main.c", "alle.c"]),
    testprogramme: {
      muster: ["unit/test_*.c"],
      huelle: "huelle.h",
      einzeln: ["meta/check.c", "meta/cscan.c", "meta/generate.c", "meta/json.c", "meta/util.c",
                "fw/clib_test.c", "h_main.c", "alle.c"]
    },
    optionen: (["-std=c11"] + $warnungen + ["-O0", "-g", "-Dfopen=pruefplan_fopen", "-Imeta", "-Ifw"]),
    link_optionen: ["-lm"],
    ziel: {programm: "tests.exe"},
    test: {argumente: [], wandzeit_s: 60}
  }],
  gueltigkeit_minuten: 1440
}' > "$aus/vorlage-meta.json"
