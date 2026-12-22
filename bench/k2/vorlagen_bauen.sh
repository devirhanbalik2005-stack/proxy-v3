#!/usr/bin/env bash
# Prüfplan-Vorlagen der Messung K2 bauen (AP 4.K-a, K-V2, F-K8; ADR-028).
#
#   vorlagen_bauen.sh <lokaler-klon-von-clib> <ausgabe-ordner>
#
# Schreibt zwei Vorlagen (PlanVorlage, Prüfplan Version 3) für `proxy-goose plan vorlegen --vorlage`:
#   vorlage-core.json  Bibliothek libs/core, Testrahmen, sichtbare Tests und Beispiele als ein
#                      Programm, das im Container läuft (16 Aufgaben)
#   vorlage-meta.json  tools/clib_meta: nur bauen; seine Tests lesen Dateien und laufen daher
#                      nicht im Container (B05)
# `arbeitsordner` ist der Platzhalter @ARBEITSORDNER@; der Messablauf setzt ihn je Aufgabe ein.
#
# Die festen Dateien (Beigaben) stehen im Plan und gehören so zum freigegebenen Hash:
#   gen/clib/core_{version,export}.h  was CMake aus cmake/clib_*.h.in erzeugt
#   h_<name>.c                        Hülle je Test und Beispiel: benennt dessen main um; fehlt die
#                                     Datei, passiert nichts (test_buffer.c und buffer_basics.c
#                                     nennt der Auftrag von F01)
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

# Treiber: ein Eintrag je Test und Beispiel. Er ruft jedes main wie die C-Laufzeit mit argc und argv
# auf, auch wenn es als main(void) geschrieben ist.
treiber() {
    local n
    cat <<'C'
/* Check plan: runs all tests and examples, stops at the first failure. */
#include <stdio.h>

typedef void (*Programm)(void);
C
    for n in $tests $beispiele; do echo "extern const Programm programm_$n;"; done
    cat <<'C'

static int starten(const char *name, Programm programm, int argc, char **argv)
{
    if (programm == NULL || ((int (*)(int, char **))programm)(argc, argv) == 0)
    {
        return 0;
    }
    printf("FAILED: %s\n", name);
    return 1;
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
C
    for n in $tests; do printf '    if (starten("test_%s", programm_%s, argc, argv)) return 1;\n' "$n" "$n"; done
    for n in $beispiele; do printf '    if (starten("example %s", programm_%s, argc, argv)) return 1;\n' "$n" "$n"; done
    cat <<'C'
    printf("all tests and examples passed\n");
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
    treiber | beigabe alle.c
} | jq -s .)

jq -n --argjson beigaben "$beigaben" '{
  version: 3,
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
      {von: "tests/framework", nach: "fw"}
    ],
    beigaben: $beigaben,
    dateien: (["inc/clib/*.h", "inc/clib/core/*.h", "src/*.c", "src/*.h", "unit/*.c", "unit/*.h",
               "ex/*.c", "ex/*.h", "fw/*.c", "fw/*.h"] + ($beigaben | map(.name))),
    quellen: (["src/*.c", "fw/*.c"] + ($beigaben | map(.name) | map(select(endswith(".c"))))),
    optionen: ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O0", "-g",
               "-DCLIB_ALLOCATOR_TRACKING", "-Iinc", "-Igen", "-Ifw"],
    link_optionen: ["-lm"],
    ziel: {programm: "tests.exe"},
    test: {argumente: [], wandzeit_s: 60}
  }],
  max_laeufe: 8,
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
  max_laeufe: 8,
  gueltigkeit_minuten: 1440
}' > "$aus/vorlage-meta.json"
