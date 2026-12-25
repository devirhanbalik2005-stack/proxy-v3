#!/usr/bin/env bash
# Welche Pruefungen braucht eine Aenderung? (Windows First, ADR-034)
#
#   stufe.sh <umfang> < geaenderte-dateien     Umfang: automatisch | messpaket | vollstaendig
#
# Liest je Zeile einen Pfad relativ zur Wurzel des Repositorys und schreibt Ausgaben fuer
# GITHUB_OUTPUT (name=wert). Unbekannte Pfade gelten als Code: Im Zweifel laeuft mehr, nie weniger.
# Eine leere Liste heisst "nichts geaendert". Ist die Aenderung unbekannt, ruft ci.yml mit
# "messpaket" auf.
set -euo pipefail

umfang=${1:?umfang fehlt}
code=false paket=false mess=false kern_linux=false bruecke_linux=false macos=false

case $umfang in
  automatisch)
    while IFS= read -r pfad || [ -n "$pfad" ]; do
      case $pfad in
        '') continue ;;
        # Nur Dokumente. Zwei Kerntests vergleichen docs/ mit dem Code, deshalb laufen die
        # Kerntests immer. Andere .md-Dateien sind Teil des Programms (vorlagen/) oder eines
        # Pakets (bench/, abnahme/) und stehen hier absichtlich nicht.
        docs/* | CHANGELOG.md | README.md | THIRD_PARTY_NOTICES.md) continue ;;
        goose-bridge/README.md | goose-bridge/THIRD_PARTY_NOTICES.md | ressourcen/README.md) continue ;;
        broker/README.md | broker/PROVENANCE.md | broker/protocol/PROTOCOL.md) continue ;;
      esac
      code=true
      case $pfad in
        # Die CI selbst oder der Compiler: alles, was unter Windows und Linux laeuft
        .github/* | rust-toolchain.toml) mess=true kern_linux=true bruecke_linux=true ;;
        bench/k2/server/* | bench/k2/test/*) mess=true kern_linux=true bruecke_linux=true ;;
        bench/*) mess=true kern_linux=true ;;
        abnahme/*) mess=true ;;
        # Sicherheitskern: zusaetzlich der Abnahmelauf mit den Paketdateien
        broker/* | crates/proxy-sandbox/* | crates/proxy-policy/* | crates/proxy-tasks/*) paket=true ;;
        # Pruefungen, die es nur unter Linux gibt: D01 bis D05, Ablaufskripte, Goose-Patches
        crates/proxy-index/* | crates/proxy-knowledge/* | crates/proxy-bench/*) kern_linux=true ;;
        goose-bridge/patches/* | goose-bridge/holen/*) bruecke_linux=true ;;
      esac
    done
    ;;
  messpaket) code=true mess=true kern_linux=true bruecke_linux=true ;;
  vollstaendig) code=true mess=true kern_linux=true bruecke_linux=true macos=true ;;
  *) echo "unbekannter Umfang: $umfang" >&2; exit 2 ;;
esac
if $mess; then paket=true; fi

systeme() { # <linux>
  local s='"windows-2025"'
  if $1; then s+=',"ubuntu-24.04"'; fi
  if $macos; then s+=',"macos-15"'; fi
  printf '[%s]' "$s"
}

stufe=dokumente
if $code; then stufe=normal; fi
if $mess; then stufe=messpaket; fi
if $macos; then stufe=vollstaendig; fi

echo "stufe=$stufe"
echo "code=$code"
echo "paket=$paket"
echo "mess=$mess"
echo "kern=$(systeme $kern_linux)"
echo "bruecke=$(systeme $bruecke_linux)"
echo "ressourcen=$(systeme $macos)"
