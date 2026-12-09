#!/usr/bin/env bash
# Platzhalter für Goose beim Trockenlauf von k1_lauf.sh (AP 4.D-5). KEIN Modell, KEINE Messung:
# prüft nur den Ablauf (Isolation, Abbruch und Fortsetzen, Grenzen, Prüfsatz, Protokollsatz).
# Sätze aus Trockenläufen tragen eine Konfiguration TROCKEN* und gehören nie in die K1-Protokolle.
#
# Aufruf wie `goose run --output-format stream-json …`. Verhalten über TROCKEN_MODUS:
#   leer     eine Antwort ohne Änderung, dann `complete`
#   schritte (Gruppe E) SCHRITT 1 und 2 melden und warten; mit --resume SCHRITT 3 und 4 melden
#   schlafen nichts tun (Wanduhrgrenze)
#   patch    die Datei TROCKEN_PATCH in der Arbeitskopie anwenden (Positivkontrolle)
set -euo pipefail

nachricht() { # <id> <text>
    printf '{"type":"message","message":{"id":"%s","role":"assistant","content":[{"type":"text","text":"%s"}]}}\n' "$1" "$2"
}
fertig() { printf '{"type":"complete","total_tokens":15,"input_tokens":10,"output_tokens":5}\n'; }

fortsetzen=0
for a in "$@"; do [ "$a" = --resume ] && fortsetzen=1; done
case "${TROCKEN_MODUS:-}" in
    schritte)
        if [ "$fortsetzen" = 1 ]; then
            nachricht m3 "SCHRITT 3 ERLEDIGT"; nachricht m4 "SCHRITT 4 ERLEDIGT"; fertig
        else
            nachricht m1 "SCHRITT 1 ERLEDIGT"; nachricht m2 "SCHRITT 2 ERLEDIGT"; sleep 300
        fi
        ;;
    schlafen) sleep 3600 ;;
    patch)
        git apply --whitespace=nowarn "${TROCKEN_PATCH:?TROCKEN_PATCH fehlt}"
        nachricht m1 "Patch angewendet (Trockenlauf)."; fertig
        ;;
    *) nachricht m1 "Keine Änderung (Trockenlauf)."; fertig ;;
esac
