#!/usr/bin/env bash
# Geaenderte Dateien seit dem letzten bestandenen Lauf (Windows First, ADR-034)
#
#   aenderungen.sh <gruen> [<stand>]
#
# <gruen>: Datei mit je einer Commit-ID bestandener Laeufe. Gesucht wird der juengste davon, der
# Vorfahre von <stand> (sonst HEAD) ist. Verglichen wird mit ihm und nicht mit dem vorigen Push:
# Ein roter oder abgebrochener Lauf darf seine Aenderungen nicht hinter einem spaeteren kleinen
# Push verstecken. Umbenennungen erscheinen mit altem und neuem Pfad.
# Exit 3: kein bestandener Vorfahre bekannt.
set -euo pipefail

gruen=${1:?datei mit commits fehlt}
stand=$(git rev-parse --verify "${2:-HEAD}^{commit}")
basis=$(git rev-list "$stand" |
  awk 'NR == FNR { gruen[$1]; next } !gefunden && $1 in gruen { print $1; gefunden = 1 }' "$gruen" -)
if [ -z "$basis" ]; then echo "kein bestandener Vorfahre bekannt" >&2; exit 3; fi
echo "Vergleich mit $basis ($(git rev-list --count "$basis..$stand") Commits)" >&2
git -c core.quotePath=false diff --name-only --no-renames "$basis" "$stand"
