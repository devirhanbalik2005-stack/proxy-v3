#!/usr/bin/env bash
# Passen die Prüfplan-Vorlagen der Messung K2 zum Aufgabenpaket? (AP 4.K-a, K-V2; keine Messung)
#
#   vorlagen_pruefen.sh <lokaler-klon-von-clib>
#
# Baut für jede Aufgabe mit Prüfplan die Kette der Vorlage mit dem GCC des Systems nach: am
# Ausgangsstand sind genau die Aufgaben rot, deren Fehler ein sichtbarer Test zeigt (B01, B06),
# mit der Referenzlösung ist jede grün. Nur in einer Wegwerf-Umgebung (CI, Cloud): führt den
# gebauten Code ohne Sandbox aus und liest die Prüfsätze. Braucht git, gcc und jq.
set -euo pipefail

hier=$(cd "$(dirname "$0")" && pwd)
pruefung=$(cd "$hier/../aufgabenpaket/pruefung" && pwd)
klon=$(cd "$1" && pwd)
commit=db1a0e0cc3577a2a8b135818a9267038be735a89
aufgaben="A01 A02 A03 A04 A05 A06 A07 A08 B01 B02 B03 B04 B05 B06 E01 E03 F01"
arbeit=$(mktemp -d)
trap 'rm -rf "$arbeit"' EXIT

# Kette der Vorlage: abgebildete Ordner (nur ihre eigenen Dateien) und Beigaben
kette() {
    local quelle=$1 ziel=$2 vorlage=$3 von nach name
    mkdir -p "$ziel"
    while read -r von nach; do
        mkdir -p "$ziel/$nach"
        if [ -d "$quelle/$von" ]; then cp -r "$quelle/$von/." "$ziel/$nach/"; fi
    done < <(jq -r '.rezepte[0].abbildung[] | "\(.von) \(.nach)"' "$vorlage")
    rm -rf "$ziel/fw/selftest"
    for name in $(jq -r '.rezepte[0].beigaben // [] | .[].name' "$vorlage"); do
        mkdir -p "$ziel/$(dirname "$name")"
        jq -j --arg n "$name" '.rezepte[0].beigaben[] | select(.name == $n).inhalt' "$vorlage" > "$ziel/$name"
    done
}

# gruen, bau-rot oder test-rot; ohne Testschritt genügt der Bau
bauen() (
    cd "$1"
    # shellcheck disable=SC2046
    gcc $(jq -r '.rezepte[0].optionen[]' "$2") $(jq -r '.rezepte[0].quellen[]' "$2") \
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
[ "$fehler" = 0 ] && echo "K2-VORLAGEN ok"
exit "$fehler"
