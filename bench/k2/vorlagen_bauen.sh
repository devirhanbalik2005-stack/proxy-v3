#!/usr/bin/env bash
# Prüfplan-Vorlagen der Messung K2 bauen (AP 4.K-a, K-V2, F-K8; ADR-028; AP 4.K-d, V4 und V5).
#
#   vorlagen_bauen.sh <lokaler-klon-von-clib> <ausgabe-ordner>
#
# Schreibt zwei Vorlagen (PlanVorlage, Prüfplan Version 4 und 3) für `proxy-goose plan vorlegen
# --vorlage`:
#   vorlage-core.json  Bibliothek libs/core, Testrahmen mit seinem Selbsttest, sichtbare Tests und
#                      Beispiele und der Vergleich der Header mit library.json als ein Programm, das
#                      im Container läuft (16 Aufgaben)
#   vorlage-meta.json  tools/clib_meta: nur bauen; seine Tests lesen Dateien und laufen daher
#                      nicht im Container (B05)
# `arbeitsordner` ist der Platzhalter @ARBEITSORDNER@; der Messablauf setzt ihn je Aufgabe ein. Ohne
# `max_laeufe` setzt `plan vorlegen` 8 Läufe je Schritt des Arbeitsplans ein (höchstens 32).
#
# Die festen Dateien (Beigaben) stehen im Plan und gehören so zum freigegebenen Hash:
#   gen/clib/core_{version,export}.h  was CMake aus cmake/clib_*.h.in erzeugt
#   h_<name>.c                        Hülle je Test und Beispiel: benennt dessen main um; fehlt die
#                                     Datei, passiert nichts (test_buffer.c und buffer_basics.c
#                                     nennt der Auftrag von F01)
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
tests="allocator checked status version buffer"
beispiele="allocator_basics status_and_checks buffer_basics"
selbsttests="allocator assertions failure"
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

# Hülle: <datei in der Kette> <name>
huelle() {
    cat <<C
/* Check plan: makes the main function of $1 callable, if the file exists. */
#if __has_include("$1")
#define main main_$2
#include "$1"
#undef main
#define PROGRAMM (void (*)(void))main_$2
#else
#define PROGRAMM 0
#endif

extern void (*const programm_$2)(void);
void (*const programm_$2)(void) = PROGRAMM;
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

# Treiber: ein Eintrag je Test und Beispiel. Er ruft jedes main wie die C-Laufzeit mit argc und argv
# auf, auch wenn es als main(void) geschrieben ist. selftest/test_failure.c muss scheitern (so will es
# clib, WILL_FAIL). Es läuft zuletzt: Scheitert vorher etwas, stehen seine erwarteten Meldungen nicht
# in der Ausgabe. Endet das Programm mit exit, bevor alles gelaufen ist, zählt das als Fehler.
treiber() {
    local n
    cat <<'C'
/* Check plan: runs all tests and examples, stops at the first failure. */
#include <stdio.h>
#include <stdlib.h>

typedef void (*Programm)(void);
C
    for n in $tests $beispiele register; do echo "extern const Programm programm_$n;"; done
    for n in $selbsttests; do echo "extern const Programm programm_selftest_$n;"; done
    cat <<'C'

static int fertig;

static void ende(void)
{
    if (!fertig)
    {
        printf("FAILED: a test called exit before all tests ran\n");
        _Exit(1);
    }
}

static int starten(const char *name, Programm programm, int argc, char **argv)
{
    if (programm == NULL || ((int (*)(int, char **))programm)(argc, argv) == 0)
    {
        return 0;
    }
    printf("FAILED: %s\n", name);
    fertig = 1;
    return 1;
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    atexit(ende);
C
    for n in allocator assertions; do printf '    if (starten("selftest/test_%s", programm_selftest_%s, argc, argv)) return 1;\n' "$n" "$n"; done
    for n in $tests; do printf '    if (starten("test_%s", programm_%s, argc, argv)) return 1;\n' "$n" "$n"; done
    for n in $beispiele; do printf '    if (starten("example %s", programm_%s, argc, argv)) return 1;\n' "$n" "$n"; done
    echo '    if (starten("library.json and the public headers differ", programm_register, argc, argv)) return 1;'
    cat <<'C'
    printf("The failures of the next two tests are expected.\n");
    if (programm_selftest_failure != NULL && ((int (*)(int, char **))programm_selftest_failure)(argc, argv) == 0)
    {
        printf("FAILED: selftest/test_failure reports no failure, but it has to\n");
        fertig = 1;
        return 1;
    }
    printf("all tests and examples passed\n");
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
    for t in $tests; do huelle "unit/test_$t.c" "$t" | beigabe "h_$t.c"; done
    for b in $beispiele; do huelle "ex/$b.c" "$b" | beigabe "h_$b.c"; done
    for t in $selbsttests; do
        huelle "fw/selftest/test_$t.c" "selftest_$t" | beigabe "h_selftest_$t.c"
    done
    register | beigabe h_register.c
    treiber | beigabe alle.c
} | jq -s .)

jq -n --argjson beigaben "$beigaben" '{
  version: 4,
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
    optionen: ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O0", "-g",
               "-DCLIB_ALLOCATOR_TRACKING", "-Iinc", "-Igen", "-Ifw"],
    link_optionen: ["-lm"],
    ziel: {programm: "tests.exe"},
    test: {argumente: [], wandzeit_s: 60}
  }],
  gueltigkeit_minuten: 1440
}' > "$aus/vorlage-core.json"

jq -n '{
  version: 3,
  projekt: "clib",
  arbeitsordner: "@ARBEITSORDNER@",
  rezepte: [{
    name: "meta",
    sprache: "c",
    abbildung: [{von: "tools/clib_meta/src", nach: "meta"}],
    dateien: ["meta/*.c", "meta/*.h"],
    quellen: ["meta/*.c"],
    optionen: ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O0", "-g", "-Imeta"],
    link_optionen: [],
    ziel: {programm: "clib_meta.exe"}
  }],
  gueltigkeit_minuten: 1440
}' > "$aus/vorlage-meta.json"
