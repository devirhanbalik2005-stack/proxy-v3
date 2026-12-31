#!/usr/bin/env bash
# Passen die Prüfplan-Vorlagen der Messung K2 zum Aufgabenpaket? (AP 4.K-a, K-V2; keine Messung)
#
#   vorlagen_pruefen.sh <lokaler-klon-von-clib>
#
# Baut für jede Aufgabe mit Prüfplan die Kette der Vorlage mit dem GCC des Systems nach: am
# Ausgangsstand sind genau die Aufgaben rot, deren Fehler ein sichtbarer Test zeigt (B01, B06),
# mit der Referenzlösung ist jede grün. Gegenproben zeigen, dass ein fehlender Eintrag in library.json
# und ein kaputter Testrahmen auffallen (AP 4.K-d, V4), ebenso eine Warnung, die nur das Projekt
# einschaltet, eine neue Testdatei, die scheitert oder nicht übersetzt (MA-03). Nur in einer
# Wegwerf-Umgebung (CI, Cloud): führt den gebauten Code ohne Sandbox aus und liest die Prüfsätze.
# Braucht git, gcc (oder den Compiler in K2_GCC) und jq.
#
# Der Prüfplan liest Dateien mit #embed; das kann GCC erst ab Version 15 (im Container läuft 15.2). Ein
# älteres GCC bekommt hier dieselben Bytes als Zahlen (AP 4.K-d, V4).
set -euo pipefail

cc=${K2_GCC:-gcc}
hier=$(cd "$(dirname "$0")" && pwd)
pruefung=$(cd "$hier/../aufgabenpaket/pruefung" && pwd)
klon=$(cd "$1" && pwd)
commit=db1a0e0cc3577a2a8b135818a9267038be735a89
aufgaben="A01 A02 A03 A04 A05 A06 A07 A08 B01 B02 B03 B04 B05 B06 E01 E03 F01"
arbeit=$(mktemp -d)
trap 'rm -rf "$arbeit"' EXIT

embed=nein
if printf '#ifndef __has_embed\n#error\n#endif\n' | "$cc" -std=c11 -fsyntax-only -xc - 2>/dev/null; then embed=ja; fi

# Zeilen #embed "datei" in $2 (Ordner $1) durch die Bytes der Datei ersetzen
einbetten() {
    local zeile datei
    while IFS= read -r zeile || [ -n "$zeile" ]; do
        case $zeile in
            '#embed "'*'"')
                datei=${zeile#*\"}
                if [ -f "$1/${datei%\"}" ]; then
                    od -An -v -tu1 "$1/${datei%\"}" | sed 's/  */,/g;s/^,//;s/$/,/'
                fi
                ;;
            *) printf '%s\n' "$zeile" ;;
        esac
    done < "$2" > "$2.neu"
    mv "$2.neu" "$2"
}

# Kette der Vorlage: abgebildete Ordner, einzelne Dateien und Beigaben
kette() {
    local quelle=$1 ziel=$2 vorlage=$3 von nach name
    mkdir -p "$ziel"
    while read -r von nach; do
        mkdir -p "$ziel/$nach"
        if [ -d "$quelle/$von" ]; then cp -r "$quelle/$von/." "$ziel/$nach/"; fi
    done < <(jq -r '.rezepte[0].abbildung[] | "\(.von) \(.nach)"' "$vorlage")
    while read -r von nach; do
        mkdir -p "$ziel/$(dirname "$nach")"
        cp "$quelle/$von" "$ziel/$nach"
    done < <(jq -r '.rezepte[0].einzeldateien // [] | .[] | "\(.von) \(.nach)"' "$vorlage")
    for name in $(jq -r '.rezepte[0].beigaben // [] | .[].name' "$vorlage"); do
        mkdir -p "$ziel/$(dirname "$name")"
        jq -j --arg n "$name" '.rezepte[0].beigaben[] | select(.name == $n).inhalt' "$vorlage" > "$ziel/$name"
    done
    if [ "$embed" = nein ]; then
        for name in $(jq -r '.rezepte[0].beigaben // [] | .[].name' "$vorlage"); do
            einbetten "$ziel" "$ziel/$name"
        done
    fi
    testprogramme "$ziel" "$vorlage" ""
}

# Was der Kern zu `testprogramme` erzeugt (crates/proxy-sandbox/src/pruefplan.rs, MA-03): je Datei eine
# Quelle, dazu die Liste. $3: nur dieses Testprogramm. Den Wortlaut hält tests/k2_vorlagen.rs fest.
testprogramme() (
    cd "$1"
    rm -f prog_*.c programme.inc
    jq -e '.rezepte[0].testprogramme' "$2" > /dev/null || exit 0
    huelle=$(jq -r '.rezepte[0].testprogramme.huelle' "$2")
    echo '/* test programs of this run */' > programme.inc
    if [ -n "$3" ]; then echo '#define PROGRAMM_EINZELN 1' >> programme.inc; fi
    n=0
    # shellcheck disable=SC2046
    for datei in $(ls -d $(jq -r '.rezepte[0].testprogramme.muster[]' "$2") 2>/dev/null | LC_ALL=C sort -u); do
        if [ -n "$3" ] && [ "$3" != "$datei" ]; then continue; fi
        n=$((n + 1))
        printf 'PROGRAMM(%s, "%s", "%s")\n' "$n" "$(basename "$datei" .c)" "$datei" >> programme.inc
        printf '#define PROGRAMM_NR %s\n#define PROGRAMM_DATEI "%s"\n#include "%s"\n' \
            "$n" "$datei" "$huelle" > "prog_$n.c"
    done
)

# gruen, bau-rot oder test-rot; ohne Testschritt genügt der Bau. $3: die Quellen aus `einzeln`
bauen() (
    cd "$1"
    # shellcheck disable=SC2046
    "$cc" $(jq -r '.rezepte[0].optionen[]' "$2") \
        $(jq -r ".rezepte[0]${3:-.quellen}[]" "$2") $(ls prog_*.c 2>/dev/null || true) \
        $(jq -r '.rezepte[0].link_optionen[]' "$2") -o t.exe > bau.txt 2>&1 || { echo bau-rot; exit 0; }
    if [ "$(jq -r '.rezepte[0].test' "$2")" = null ]; then echo gruen; exit 0; fi
    if ./t.exe > test.txt 2>&1; then echo gruen; else echo test-rot; fi
)

fehler=0
for id in $aufgaben; do
    vorlage="$hier/vorlage-core.json"
    if [ "$id" = B05 ]; then vorlage="$hier/vorlage-meta.json"; fi
    baum="$arbeit/$id/baum"
    mkdir -p "$baum"
    git -C "$klon" archive "$commit" | tar -x -C "$baum"
    git -C "$baum" init -q
    if [ -f "$pruefung/$id/vorbereitung.patch" ]; then
        git -C "$baum" apply --whitespace=nowarn "$pruefung/$id/vorbereitung.patch"
    fi
    kette "$baum" "$arbeit/$id/basis" "$vorlage"
    basis=$(bauen "$arbeit/$id/basis" "$vorlage")
    git -C "$baum" apply --whitespace=nowarn "$pruefung/$id/referenz.patch"
    kette "$baum" "$arbeit/$id/referenz" "$vorlage"
    referenz=$(bauen "$arbeit/$id/referenz" "$vorlage")
    soll=gruen
    case $id in B01 | B06) soll=test-rot ;; esac
    urteil=ok
    if [ "$basis" != "$soll" ] || [ "$referenz" != gruen ]; then
        urteil=FEHLER
        fehler=1
        tail -n 20 "$arbeit/$id"/*/bau.txt "$arbeit/$id"/*/test.txt 2>/dev/null || true
    fi
    echo "$id Ausgangsstand=$basis (erwartet $soll) Referenz=$referenz $urteil"
done

# Gegenproben: <name> <befehl, der den Baum der Referenzlösung von $aufgabe verändert>. $soll: Ergebnis,
# $muster: steht in der Ausgabe von Bau oder Test
soll=test-rot
aufgabe=A06
v=core
gegenprobe() {
    local name=$1 baum="$arbeit/gegen/$1/baum" ergebnis ausgabe urteil=ok
    shift
    mkdir -p "$(dirname "$baum")"
    cp -r "$arbeit/$aufgabe/baum" "$baum"
    (cd "$baum" && "$@")
    kette "$baum" "$arbeit/gegen/$name/kette" "$hier/vorlage-$v.json"
    ergebnis=$(bauen "$arbeit/gegen/$name/kette" "$hier/vorlage-$v.json")
    ausgabe=${soll%-rot}
    if [ "$soll" = gruen ]; then ausgabe="test"; fi
    if [ "$ergebnis" != "$soll" ] || ! grep -qs "$muster" "$arbeit/gegen/$name/kette/$ausgabe.txt"; then
        urteil=FEHLER
        fehler=1
    fi
    echo "Gegenprobe $name=$ergebnis (erwartet $soll) $urteil"
}
muster='META-MISSING-IN-JSON'
alte_library_json() { git -C "$klon" show "$commit:libs/core/library.json" > libs/core/library.json; }
gegenprobe eintrag-fehlt alte_library_json
muster='selftest/test_failure reports no failure'
rahmen_stumm() { sed -i 's/_INT(1, 2)/_INT(1, 1)/;s/_TRUE(0)/_TRUE(1)/;/exit(0)/d' tests/framework/selftest/test_failure.c; }
gegenprobe rahmen-stumm rahmen_stumm
# ADR-050: jede Regel von "clib_meta check", und was CMake im Projekt merkt. Der Code selbst ist richtig.
json() { jq "(.functions[] | select(.name == \"Clib_AlignUpSize\")) |= ($1)" libs/core/library.json > neu && mv neu libs/core/library.json; }
regel() { muster="$1"; gegenprobe "$2" "${@:3}"; }
regel 'META-CATEGORY' kategorie-unbekannt json '.category = "core.memory"'
regel 'META-REF' verweis-unbekannt json '.see_also = ["Clib_GibtEsNicht"]'
regel 'META-ERRCODE' statuscode-unbekannt json '.errors[0].code = "CLIB_ERR_OUT_OF_MEMORY"'
regel 'META-EXAMPLE' beispiel-fehlt json '.example = "examples/gibt_es_nicht.c"'
regel 'META-SCHEMA' leere-vorbedingung json '.preconditions = [""]'
doppelt() { jq '.functions += [.functions[-1]]' libs/core/library.json > neu && mv neu libs/core/library.json; }
regel 'META-DUP' eintrag-doppelt doppelt
regel 'META-ALLOC' malloc-direkt sh -c 'printf "\n#include <stdlib.h>\nvoid *hilf(void);\nvoid *hilf(void) { return malloc(1); }\n" >> libs/core/src/checked.c'
regel 'Fehler \[CMAKE\].*src/checked.c' quelle-nicht-eingetragen sed -i '/src\/checked.c/d' libs/core/CMakeLists.txt
regel 'Fehler \[CMAKE\].*test_weg.c' eingetragener-test-fehlt sed -i 's/test_status.c/test_status.c tests\/unit\/test_weg.c/' libs/core/CMakeLists.txt
# Nur ein Hinweis: Der Test besteht, aber das Projekt führt ihn nie aus
soll=gruen
regel 'NOT CHECKED: that the project runs libs/core/tests/unit/test_status2.c' test-nicht-eingetragen \
    cp libs/core/tests/unit/test_status.c libs/core/tests/unit/test_status2.c
# clib_meta: Tests ohne Dateien laufen, die anderen stehen da (B05)
aufgabe=B05
v=meta
regel 'NOT CHECKED: 4 tests that open files' meta-dateien-genannt true
soll=test-rot
regel 'FAILED: unit/test_cscan.c' meta-test-scheitert sed -i 's/CLIB_TEST(finds_includes)/CLIB_TEST(finds_includes_)/;s/^CLIB_TEST_MAIN(/CLIB_TEST(finds_includes) { (void)finds_includes_; CLIB_EXPECT_TRUE(0); }\n&/' tools/clib_meta/tests/unit/test_cscan.c
soll=bau-rot
regel 'check.h' meta-test-kaputt sh -c 'printf "#include \"check.h\"\n" > tools/clib_meta/tests/unit/test_neu.c'
aufgabe=A06
v=core
soll=test-rot
# MA-03: eine neue Testdatei, die scheitert, eine, die nicht übersetzt, und der Fehler aus K2b F01-1
# (fehlender Prototyp), den nur die Warnschalter des Projekts melden
neuer_test() {
    printf '#include "clib_test.h"\n%s\nCLIB_TEST_MAIN(CLIB_TEST_ENTRY(neu))\n' "$1" \
        > libs/core/tests/unit/test_neu.c
}
muster='FAILED: unit/test_neu.c'
gegenprobe neuer-test-scheitert neuer_test 'CLIB_TEST(neu) { CLIB_EXPECT_TRUE(0); }'
soll=bau-rot
muster='unit/test_neu.c:2'
gegenprobe neuer-test-kaputt neuer_test 'CLIB_TEST(neu) { gibt_es_nicht(); }'
muster='Werror=strict-prototypes'
gegenprobe fehlender-prototyp neuer_test 'static void hilf() { } CLIB_TEST(neu) { hilf(); }'

# Nur ein Testprogramm (Feld test am Werkzeug build): baut ohne die anderen und besteht
vorlage="$hier/vorlage-core.json"
kette "$arbeit/A06/baum" "$arbeit/einzeln" "$vorlage"
testprogramme "$arbeit/einzeln" "$vorlage" unit/test_status.c
einzeln=$(bauen "$arbeit/einzeln" "$vorlage" .testprogramme.einzeln)
if [ "$einzeln" != gruen ] || ! grep -q 'this test program passed' "$arbeit/einzeln/test.txt"; then
    fehler=1
    tail -n 20 "$arbeit/einzeln"/{bau,test}.txt || true
fi
echo "Einzelnes Testprogramm=$einzeln (erwartet gruen)"
[ "$fehler" = 0 ] && echo "K2-VORLAGEN ok"
exit "$fehler"
