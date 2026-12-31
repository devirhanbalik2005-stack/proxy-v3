#!/usr/bin/env bash
# Serie von K1-Läufen mit fester Konfiguration (AP 4.D-6): eine Wiederholung über alle oder die
# genannten Aufgaben, in fester Reihenfolge. Nur in der Wegwerf-Umgebung (E-B1), als root.
#
#   k1_serie.sh <paket> <klone-ordner> <ausgabe-ordner> <konfiguration.toml> <wiederholung> [ID…]
#
# Die Konfigurationsdatei enthält nur Zeilen `schluessel = "wert"` (Kommentare mit #). Schlüssel:
#   konfiguration, provider, netz, modell, modell_sha256, goose_bin, proxy_bin, server_bin,
#   server_args, server_ld_path, kontext, cargo_home, pfad, verdecken
# und für Claude Code statt Goose (goose_bin entfällt):
#   programm = "claude", claude_bin, claude_sha256, claude_fenster, claude_ausgabe,
#   claude_lesen, claude_werkzeuge
# Sie wird beim ersten Lauf nach <ausgabe>/<konfiguration>/konfiguration.toml kopiert; jede
# weitere Serie in denselben Ordner muss byte-gleich sein. Ihr SHA-256 steht in jedem Satz.
#
# Ein fertiger Lauf (mit satz.json) wird übersprungen. Ein Lauf ohne satz.json (z. B. nach einem
# Stromausfall) wird nach <konfiguration>/unvollstaendig/ verschoben und neu ausgeführt; nichts
# wird überschrieben. Bricht k1_lauf.sh mit Fehler ab, endet die Serie.
set -euo pipefail

fehler() { echo "k1_serie: $*" >&2; exit 1; }
[ $# -ge 5 ] || fehler "Aufruf: k1_serie.sh <paket> <klone> <ausgabe> <konfiguration.toml> <wiederholung> [ID…]"
[ "$(id -u)" = 0 ] || fehler "nur als root"
paket=$(cd "$1" && pwd); klone=$2; ausgabe=$3; kdatei=$4; wdh=$5
shift 5
hier=$(cd "$(dirname "$0")" && pwd)
[ -f "$kdatei" ] || fehler "Konfigurationsdatei $kdatei fehlt"
case "$wdh" in ''|*[!0-9]*) fehler "Wiederholung muss eine Zahl sein";; esac

declare -A k=()
nr=0
while IFS= read -r zeile || [ -n "$zeile" ]; do
    nr=$((nr + 1))
    case "$zeile" in ''|'#'*) continue;; esac
    if [[ "$zeile" =~ ^([a-z_0-9]+)\ =\ \"([^\"]*)\"$ ]]; then
        s=${BASH_REMATCH[1]}
        case "$s" in
            konfiguration|provider|netz|modell|modell_sha256|goose_bin|proxy_bin|server_bin|\
            server_args|server_ld_path|kontext|cargo_home|pfad|verdecken|\
            programm|claude_bin|claude_sha256|claude_fenster|claude_ausgabe|claude_lesen|\
            claude_werkzeuge) ;;
            *) fehler "$kdatei:$nr: unbekannter Schlüssel $s";;
        esac
        [ -z "${k[$s]+x}" ] || fehler "$kdatei:$nr: $s doppelt"
        k[$s]=${BASH_REMATCH[2]}
    else
        fehler "$kdatei:$nr: erwartet schluessel = \"wert\""
    fi
done <"$kdatei"
programm=${k[programm]:-goose}
case "$programm" in
    goose) pflicht=(goose_bin);;
    claude) pflicht=(claude_bin claude_sha256 claude_fenster claude_ausgabe claude_lesen
        claude_werkzeuge);;
    *) fehler "$kdatei: programm muss goose oder claude sein";;
esac
for s in konfiguration provider modell "${pflicht[@]}"; do
    [ -n "${k[$s]:-}" ] || fehler "$kdatei: $s fehlt"
done
konfig=${k[konfiguration]}
hash=$(sha256sum "$kdatei" | cut -d' ' -f1)

mkdir -p "$ausgabe/$konfig"; chmod 700 "$ausgabe"
ablage="$ausgabe/$konfig/konfiguration.toml"
if [ -e "$ablage" ]; then
    cmp -s "$kdatei" "$ablage" || fehler "$ablage weicht ab: andere Konfiguration in denselben Ordner"
else
    cp "$kdatei" "$ablage"; echo "$hash  konfiguration.toml" >"$ablage.sha256"
fi
exec 9>"$ausgabe/$konfig/.serie.lock"
flock -n 9 || fehler "eine andere Serie läuft in $ausgabe/$konfig"
log="$ausgabe/$konfig/serie-$wdh.log"
notiz() { echo "$(date -u +%FT%TZ) $*" | tee -a "$log"; }

if [ -n "${k[modell_sha256]:-}" ]; then
    notiz "prüfe SHA-256 von ${k[modell]}"
    ist=$(sha256sum "${k[modell]}" | cut -d' ' -f1)
    [ "$ist" = "${k[modell_sha256]}" ] || fehler "Modell: SHA-256 $ist statt ${k[modell_sha256]}"
fi

if [ "$programm" = claude ]; then
    ist=$(sha256sum "${k[claude_bin]}" | cut -d' ' -f1)
    [ "$ist" = "${k[claude_sha256]}" ] || fehler "Claude Code: SHA-256 $ist statt ${k[claude_sha256]}"
    export K1_CLAUDE_BIN="${k[claude_bin]}" K1_CLAUDE_FENSTER="${k[claude_fenster]}"
    export K1_CLAUDE_AUSGABE="${k[claude_ausgabe]}" K1_CLAUDE_LESEN="${k[claude_lesen]}"
    export K1_CLAUDE_WERKZEUGE="${k[claude_werkzeuge]}"
fi
export K1_PROGRAMM="$programm" K1_KONFIG="$konfig" K1_PROVIDER="${k[provider]}" K1_MODELL="${k[modell]}"
export GOOSE_BIN="${k[goose_bin]:-}" K1_KONFIG_SHA256="$hash"
[ -z "${k[netz]:-}" ] || export K1_NETZ="${k[netz]}"
[ -z "${k[proxy_bin]:-}" ] || export PROXY_BIN="${k[proxy_bin]}"
[ -z "${k[server_bin]:-}" ] || export K1_SERVER_BIN="${k[server_bin]}"
[ -z "${k[server_args]:-}" ] || export K1_SERVER_ARGS="${k[server_args]}"
[ -z "${k[server_ld_path]:-}" ] || export K1_SERVER_LD_PATH="${k[server_ld_path]}"
[ -z "${k[kontext]:-}" ] || export K1_KONTEXT="${k[kontext]}"
[ -z "${k[cargo_home]:-}" ] || export K1_CARGO_HOME="${k[cargo_home]}"
[ -z "${k[pfad]:-}" ] || export K1_PFAD="${k[pfad]}"
[ -z "${k[verdecken]+x}" ] || export K1_VERDECKEN="${k[verdecken]}"

if [ $# -gt 0 ]; then ids=("$@")
else mapfile -t ids < <(find "$paket/aufgaben" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' | sort); fi
[ ${#ids[@]} -gt 0 ] || fehler "keine Aufgaben"

notiz "Serie $konfig, Wiederholung $wdh, ${#ids[@]} Aufgaben, Konfiguration sha256:$hash"
for id in "${ids[@]}"; do
    lauf="$ausgabe/$konfig/$id-$wdh"
    if [ -f "$lauf/satz.json" ]; then notiz "$id-$wdh fertig, übersprungen"; continue; fi
    if [ -e "$lauf" ]; then
        mkdir -p "$ausgabe/$konfig/unvollstaendig"
        ziel="$ausgabe/$konfig/unvollstaendig/$id-$wdh-$(date -u +%Y%m%dT%H%M%SZ)"
        mv "$lauf" "$ziel"
        notiz "$id-$wdh unvollständig, verschoben nach $ziel"
    fi
    notiz "$id-$wdh Start"
    if ! zeile=$("$hier/k1_lauf.sh" "$paket" "$id" "$wdh" "$klone" "$ausgabe" 2>>"$log"); then
        notiz "$id-$wdh Fehler im Ablauf, Serie beendet"
        exit 1
    fi
    notiz "$zeile"
done
notiz "Serie $konfig, Wiederholung $wdh beendet"
