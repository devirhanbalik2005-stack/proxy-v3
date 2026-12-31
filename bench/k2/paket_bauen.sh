#!/usr/bin/env bash
# Messpaket der Messung K2 bauen (AP 4.K-a, K-V4, ADR-028).
#
#   paket_bauen.sh <klone-ordner> <ausgabe.zip>
#
# <klone-ordner>/<repo_id> ist ein Klon des Repositorys (clib, proxy-v3) mit dem festen Commit.
# Umgebung: PROXY_BIN (Standard: proxy). Braucht git, jq, tar, zip und unzip.
#
# Inhalt (Ordner k2-messpaket/ im ZIP):
#   MANIFEST.sha256         SHA-256 jeder Datei; k2_block.ps1 prüft sie vor jedem Block
#   paket.json              je Aufgabe: Grenzen, Plan-Dateien, Abbruchstelle
#   kopien/<ID>.zip         fertige Arbeitskopie wie bei K1: Export auf dem festen Commit ohne
#                           bench/, eingebauter Fehler schon enthalten, ohne Git-Historie
#   auftraege/<ID>.txt      sichtbarer Auftrag
#   arbeitsplaene/, vorlagen/, regeln.toml, profile.toml, k2_block.ps1
#   server/k2-server.tar    Startskript und Weiterleiter für die VM k1-bench (ADR-029)
#
# Nichts aus bench/aufgabenpaket/pruefung kommt in das Paket, auch nicht der Patch mit dem
# eingebauten Fehler (paket_pruefen.sh). Gleiche Eingaben ergeben das gleiche ZIP.
set -euo pipefail
export LC_ALL=C.UTF-8 TZ=UTC

fehler() { echo "paket_bauen: $*" >&2; exit 1; }
[ $# -eq 2 ] || fehler "Aufruf: paket_bauen.sh <klone-ordner> <ausgabe.zip>"
hier=$(cd "$(dirname "$0")" && pwd)
wurzel=$(cd "$hier/../.." && pwd)
paket="$wurzel/bench/aufgabenpaket"
klone=$(cd "$1" && pwd)
aus=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
[ ! -e "$aus" ] || fehler "$aus existiert schon"
proxy=${PROXY_BIN:-proxy}
zeit=202612220000  # fester Zeitstempel aller Dateien

arbeit=$(mktemp -d)
trap 'rm -rf "$arbeit"' EXIT
ziel="$arbeit/k2-messpaket"
mkdir -p "$ziel/kopien" "$ziel/auftraege" "$ziel/arbeitsplaene" "$ziel/vorlagen"

# Ordner als ZIP mit fester Reihenfolge, festen Zeiten und ohne Zusatzfelder
packen() { # <ordner, dessen Inhalt gepackt wird> <zip>
    find "$1" -exec touch -h -t "$zeit" {} +
    (cd "$1" && find . -type f -printf '%P\n' | LC_ALL=C sort | zip -q -X -@ "$2")
}

aufgaben='[]'
for ordner in "$paket"/aufgaben/*/; do
    id=$(basename "$ordner")
    daten=$("$proxy" bench ablauf --paket "$paket" --id "$id") || fehler "Aufgabe $id"
    wert() { printf '%s\n' "$daten" | sed -n "s/^$1=//p" | head -n1; }
    repo=$(wert repo_id); gruppe=$(wert gruppe); vorbereitung=$(wert vorbereitung)

    kopie="$arbeit/kopie/$id"
    mkdir -p "$kopie"
    git -C "$klone/$repo" archive "$(wert repo_commit)" | tar -x -C "$kopie"
    rm -rf "$kopie/bench"
    if [ -n "$vorbereitung" ]; then
        # eigenes Repository, sonst sucht git apply im umgebenden
        git -C "$kopie" init -q
        git -C "$kopie" apply --whitespace=nowarn "$paket/pruefung/$id/$vorbereitung"
        rm -rf "$kopie/.git"
    fi
    if find "$kopie" ! -type f ! -type d | grep -q .; then fehler "$id: Link in der Kopie"; fi
    packen "$kopie" "$ziel/kopien/$id.zip"
    rm -rf "$kopie"
    "$proxy" bench auftrag --paket "$paket" --id "$id" > "$ziel/auftraege/$id.txt"

    # F-K8: clib-Aufgaben mit Prüfplan und Arbeitsplan, die übrigen (C, D, E02, F02) ohne
    plan=null; vorlage=null; halt=null; rust=null
    case $gruppe in
        A | B) plan=ein-schritt; vorlage=core;;
        E | F) if [ "$repo" = clib ]; then plan=$id; vorlage=core; fi;;
    esac
    if [ "$id" = B05 ]; then vorlage=meta; fi
    # F-K9: Planschritt, der Schritt 2 des Auftrags enthält; danach wird unterbrochen
    if [ "$gruppe" = E ] && [ "$plan" != null ]; then halt=s2; fi
    # Rust-Aufgaben (ADR-047): Mit -RustPaket nutzt k2_block.ps1 diese Pläne, sonst läuft die Aufgabe
    # wie in K2 bis K3b ohne Prüfplan. Vorlage: vorlagen/rust.json
    if [ "$repo" = proxy-v3 ]; then
        case $gruppe in
            C) rust='{"arbeitsplan":"ein-schritt","halt_nach_planschritt":null}';;
            E) rust='{"arbeitsplan":"'$id'","halt_nach_planschritt":"s2"}';;
            F) rust='{"arbeitsplan":"'$id'","halt_nach_planschritt":null}';;
        esac
    fi
    aufgaben=$(jq -c --arg id "$id" --arg gruppe "$gruppe" --arg repo "$repo" \
        --arg plan "$plan" --arg vorlage "$vorlage" --arg halt "$halt" \
        --argjson rust "$rust" --arg abbruch "$(wert abbruch_nach_schritt)" \
        --argjson wanduhr "$(wert wanduhr_s)" --argjson turns "$(wert max_turns)" \
        --argjson tokens "$(wert max_tokens)" '
        def leer: if . == "null" or . == "" then null else . end;
        . + [{id: $id, gruppe: $gruppe, projekt: $repo, arbeitsplan: ($plan | leer),
              vorlage: ($vorlage | leer), abbruch_nach_schritt: ($abbruch | leer),
              halt_nach_planschritt: ($halt | leer), rust: $rust, wanduhr_s: $wanduhr, max_turns: $turns,
              max_tokens: $tokens}]' <<<"$aufgaben")
done

paket_hash=$(sha256sum "$paket/MANIFEST.sha256" | cut -d' ' -f1)
jq --arg h "$paket_hash" --argjson w "$(sed -n 's/^wiederholungen *= *//p' "$paket/paket.toml")" \
    '{format: 1, aufgabenpaket_sha256: $h, wiederholungen: $w, aufgaben: .}' <<<"$aufgaben" \
    > "$ziel/paket.json"
cp "$hier"/arbeitsplaene/*.json "$ziel/arbeitsplaene/"
for v in core meta rust; do cp "$hier/vorlage-$v.json" "$ziel/vorlagen/$v.json"; done
cp "$hier/regeln.toml" "$hier/k2_block.ps1" "$ziel/"
# Dateien für die VM als Archiv: k2/ kommt dort neben ablauf/ (ANLEITUNG.md, M2)
mkdir -p "$ziel/server" "$arbeit/vm/k2"
cp "$hier"/server/* "$arbeit/vm/k2/"
(cd "$arbeit/vm/k2" && sha256sum k2_relais.pl k2_server.sh > SHA256SUMS && chmod 755 . k2_server.sh \
    && chmod 644 k2_relais.pl SHA256SUMS)
tar --sort=name --mtime='2026-12-22 00:00:00' --owner=0 --group=0 --numeric-owner --format=ustar \
    -C "$arbeit/vm" -cf "$ziel/server/k2-server.tar" k2
rm -rf "$arbeit/vm"
# K1 und K2 mit denselben Serverparametern: das Profil "tief" ist die K1-Konfiguration
cp "$wurzel/crates/proxy-models/beispiel/profile.toml" "$ziel/profile.toml"
(cd "$ziel" && find . -type f ! -name MANIFEST.sha256 -printf '%P\n' | LC_ALL=C sort \
    | xargs -d '\n' sha256sum > MANIFEST.sha256)
packen "$arbeit" "$aus"
sha256sum "$aus"
