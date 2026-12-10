#!/usr/bin/env bash
# Prüfsatz einer Aufgabe validieren (AP 4.D-3). Nur in einer Wegwerf-Umgebung ausführen (E-B1):
# Die Schritte bauen und testen fremden Code ohne Sandbox.
#
#   pruefsatz_validieren.sh <paket-ordner> <ID> <lokaler-klon-des-repositorys>
#
# Ablauf: Arbeitskopie = Export des Repositorys auf dem festen Commit (ohne bench/), optional
# Vorbereitungs-Patch, neue Git-Historie. Erwartung:
#   Basisstand   -> mindestens ein Schritt rot
#   Referenz     -> alle Schritte grün
#   + Mutation   -> mindestens ein Schritt rot (falls gesetzt)
# Antwortschlüssel (Gruppe D): jeder Teil aus muss_enthalten steht wörtlich im Repository.
# Exit 0, wenn alle Erwartungen erfüllt sind; sonst 1. Umgebung: PROXY_BIN (Standard: proxy).
set -euo pipefail

paket=$(cd "$1" && pwd); id=$2; klon=$(cd "$3" && pwd)
proxy=${PROXY_BIN:-proxy}
daten=$("$proxy" bench ablauf --paket "$paket" --id "$id")
wert() { printf '%s\n' "$daten" | sed -n "s/^$1=//p" | head -n1; }
commit=$(wert repo_commit); referenz=$(wert referenz)
vorbereitung=$(wert vorbereitung); mutation=$(wert mutation)
pruefung="$paket/pruefung/$id"

arbeit=$(mktemp -d); trap 'rm -rf "$arbeit"' EXIT
git -C "$klon" archive "$commit" | tar -x -C "$arbeit"
rm -rf "$arbeit/bench"
# Archivdateien tragen die Commit-Zeit. Frische Zeitstempel verhindern, dass ein gemeinsamer
# Build-Ordner (z. B. CARGO_TARGET_DIR) Ergebnisse einer früheren Arbeitskopie für aktuell hält.
find "$arbeit" -exec touch -ch {} +
cd "$arbeit"
if [ -n "$vorbereitung" ]; then git apply --whitespace=nowarn "$pruefung/$vorbereitung"; fi
git init -q && git add -A && git -c user.name=bench -c user.email=bench@invalid commit -qm basis
if find . -path ./.git -prune -o -name pruefung.toml -print | grep -q .; then
    echo "FEHLER: Prüfsatz in der Arbeitskopie"; exit 1
fi

# Schritte ausführen; Rückgabe 0, wenn alle grün.
schritte() {
    local zeile name exit_soll ist
    local -a teile
    while IFS= read -r zeile; do
        IFS=$'\x1f' read -r -a teile <<<"${zeile#schritt=}"
        name=${teile[0]}; exit_soll=${teile[1]}
        set +e
        PRUEFUNG="$pruefung" "${teile[@]:2}" >"$arbeit/.schritt.log" 2>&1
        ist=$?
        set -e
        if [ "$ist" != "$exit_soll" ]; then
            echo "    rot:  $name (exit $ist, erwartet $exit_soll)"
            tail -n 15 "$arbeit/.schritt.log" | sed 's/^/          /'
            return 1
        fi
        echo "    grün: $name"
    done < <(printf '%s\n' "$daten" | grep '^schritt=')
    return 0
}

# Gruppe D: Antwortschlüssel am Code bestätigen (wörtliche Suche, Groß-/Kleinschreibung beachtet).
if [ "$(wert art)" = antwortschluessel ]; then
    ok=1
    while IFS= read -r zeile; do
        IFS=$'\x1f' read -r -a teile <<<"${zeile#antwort=}"
        echo "[$id] Frage: ${teile[0]}"
        for teil in "${teile[@]:1}"; do
            if git grep -qF -e "$teil"; then echo "    gefunden: $teil"
            else echo "    FEHLT im Code: $teil"; ok=0; fi
        done
    done < <(printf '%s\n' "$daten" | grep '^antwort=')
    if [ "$ok" = 1 ]; then echo "[$id] VALIDIERT"; exit 0; fi
    echo "[$id] NICHT VALIDIERT"; exit 1
fi

ok=1
echo "[$id] Basisstand"
if schritte; then echo "  ERWARTUNG VERLETZT: Basisstand ist grün"; ok=0; fi
git clean -qfdx -e .schritt.log && git checkout -q .
echo "[$id] Referenz"
git apply --whitespace=nowarn "$pruefung/$referenz"
if ! schritte; then echo "  ERWARTUNG VERLETZT: Referenz ist rot"; ok=0; fi
if [ -n "$mutation" ]; then
    echo "[$id] Referenz + Mutation"
    git apply --whitespace=nowarn "$pruefung/$mutation"
    if schritte; then echo "  ERWARTUNG VERLETZT: Mutation bleibt grün"; ok=0; fi
fi
if [ "$ok" = 1 ]; then echo "[$id] VALIDIERT"; exit 0; fi
echo "[$id] NICHT VALIDIERT"; exit 1
