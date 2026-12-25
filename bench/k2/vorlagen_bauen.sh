#!/usr/bin/env bash
# Prüfplan-Vorlagen der Messung K2 bauen (AP 4.K-a, K-V2, F-K8; ADR-028; AP 4.K-d, V4 und V5;
# Paket 1, MA-03; ADR-033).
#
#   vorlagen_bauen.sh <lokaler-klon-von-clib> <ausgabe-ordner>
#
# Schreibt zwei Vorlagen (PlanVorlage, Prüfplan Version 5 und 3) für `proxy-goose plan vorlegen
# --vorlage`:
#   vorlage-core.json  Bibliothek libs/core, Testrahmen mit seinem Selbsttest, sichtbare Tests und
#                      Beispiele und der Vergleich der Header mit library.json als ein Programm, das
#                      im Container läuft (16 Aufgaben)
#   vorlage-meta.json  tools/clib_meta: nur bauen; seine Tests lesen Dateien und laufen daher
#                      nicht im Container (B05)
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
#   h_register.c                      vergleicht die Funktionen der öffentlichen Header mit
#                                     library.json, mit dem Code von clib selbst (clib_meta check);
#                                     liest die Dateien beim Übersetzen mit #embed (GCC 15)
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

# Vergleich der Header mit library.json: compare_with_headers aus tools/clib_meta/src/check.c, wie bei
# "clib_meta check". Die Dateien stehen als Bytes im Programm, darum liest read_file hier aus ihnen.
register() {
    local n
    cat <<'C'
/* Check plan: compares the functions of the public headers with library.json, using the code of
   tools/clib_meta. The files are read while compiling. */
#include "meta/util.c"
#include "meta/json.c"
#include "meta/cscan.c"

/* #embed is newer than C11; only the lines that read the files are exempt from -Wpedantic */
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wpedantic"
typedef struct Datei
{
    const char *name;
    const unsigned char *inhalt;
    size_t laenge;
} Datei;

static const unsigned char library_json[] = {
#embed "daten/library.inc"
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
#define KOPF_$n {"clib/core/$n.h", kopf_$n, sizeof kopf_$n},
#else
#define KOPF_$n
#endif
C
    done
    echo '#pragma GCC diagnostic pop'
    echo 'static const Datei dateien[] = {'
    echo '    {"clib/core.h", kopf, sizeof kopf},'
    for n in $kopfdateien; do echo "    KOPF_$n"; done
    cat <<'C'
};

static char *lesen(const char *pfad, size_t *laenge)
{
    size_t i;
    for (i = 0; i < sizeof dateien / sizeof dateien[0]; i++)
    {
        if (str_ends_with(pfad, dateien[i].name))
        {
            *laenge = dateien[i].laenge;
            return xstrndup((const char *)dateien[i].inhalt, dateien[i].laenge);
        }
    }
    return NULL;
}

/* Meldet wie diag_error, aber mit dem Pfad ab dem Arbeitsordner. */
static void melden(Diag *d, const char *datei, int zeile, const char *code, const char *text, ...)
{
    va_list args;
    d->errors++;
    printf("%s%s:%d: Fehler [%s]: ", str_starts_with(datei, "include/") ? "libs/core/" : "", datei,
           zeile, code);
    va_start(args, text);
    vprintf(text, args);
    va_end(args);
    printf("\n");
}

#define read_file lesen
#define diag_error melden
#include "meta/check.c"

static int vergleichen(int argc, char **argv)
{
    char fehler[256];
    CheckOptions optionen = {.root = "libs/core", .api_macro = "CLIB_CORE_API"};
    Ctx c = {.opt = &optionen, .file = "libs/core/library.json"};
    StrList header;
    size_t i;

    (void)argc;
    (void)argv;
    c.lib = json_parse((const char *)library_json, sizeof library_json, fehler, sizeof fehler);
    if (c.lib == NULL)
    {
        printf("libs/core/library.json: %s\n", fehler);
        return 1;
    }
    sl_init(&header);
    for (i = 0; i < sizeof dateien / sizeof dateien[0]; i++)
    {
        sl_add(&header, dateien[i].name);
    }
    compare_with_headers(&c, &header);
    return c.diag.errors == 0 ? 0 : 1;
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
        return gescheitert("library.json and the public headers differ");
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
    einzeldateien: [{von: "libs/core/library.json", nach: "daten/library.inc"}],
    beigaben: $beigaben,
    dateien: (["inc/clib/*.h", "inc/clib/core/*.h", "src/*.c", "src/*.h", "unit/*.c", "unit/*.h",
               "ex/*.c", "ex/*.h", "fw/*.c", "fw/*.h", "fw/selftest/*.c", "meta/*.c", "meta/*.h",
               "daten/library.inc"] + ($beigaben | map(.name))),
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

jq -n --argjson warnungen "$warnungen" '{
  version: 3,
  projekt: "clib",
  arbeitsordner: "@ARBEITSORDNER@",
  rezepte: [{
    name: "meta",
    sprache: "c",
    abbildung: [{von: "tools/clib_meta/src", nach: "meta"}],
    dateien: ["meta/*.c", "meta/*.h"],
    quellen: ["meta/*.c"],
    optionen: (["-std=c11"] + $warnungen + ["-O0", "-g", "-Imeta"]),
    link_optionen: [],
    ziel: {programm: "clib_meta.exe"}
  }],
  gueltigkeit_minuten: 1440
}' > "$aus/vorlage-meta.json"
