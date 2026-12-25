#!/usr/bin/env bash
# Prueft die Auswahl der Pruefstufen (stufe.sh, aenderungen.sh, waehlen.sh) ohne Netz.
# Laeuft als erster Schritt jeder CI und von Hand: bash .github/ci/stufe_pruefen.sh
set -euo pipefail

hier=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
fehler=0 zahl=0
gleich() { # <name> <erwartet> <erhalten>
  zahl=$((zahl + 1))
  if [ "$2" != "$3" ]; then echo "FEHLER $1: erwartet [$2], erhalten [$3]"; fehler=$((fehler + 1)); fi
}

W='"windows-2025"' L='"ubuntu-24.04"' M='"macos-15"'
# Kurzform: stufe code paket mess kern bruecke ressourcen (w, wl, wlm)
kurz() {
  sed -e 's/^[a-z]*=//' -e "s/^\[$W,$L,$M\]$/wlm/" -e "s/^\[$W,$L\]$/wl/" \
    -e "s/^\[$W\]$/w/" | paste -sd' '
}
wahl() { # <name> <erwartet> <umfang> [pfad...]
  local name=$1 soll=$2 umfang=$3; shift 3
  gleich "$name" "$soll" "$({ [ $# -eq 0 ] || printf '%s\n' "$@"; } | bash "$hier/stufe.sh" "$umfang" | kurz)"
}

DOKU='dokumente false false false w w w'
NORMAL='normal true false false w w w'
PAKET='normal true true false w w w'
MESS='messpaket true true true wl wl w'
ALLES='vollstaendig true true true wlm wlm wlm'

# --- stufe.sh ---
wahl 'nichts geaendert' "$DOKU" automatisch
wahl 'nur Dokumente' "$DOKU" automatisch docs/STATUS.md CHANGELOG.md README.md broker/protocol/PROTOCOL.md
wahl 'Dokument und Code' "$NORMAL" automatisch docs/STATUS.md crates/proxy-store/src/lib.rs
wahl 'Code vor Dokument' "$NORMAL" automatisch crates/proxy-store/src/lib.rs docs/STATUS.md
wahl 'Textvorlage im Programm' "$NORMAL" automatisch goose-bridge/crates/proxy-goose-bridge/vorlagen/a.md
wahl 'Anleitung im Messpaket' "$MESS" automatisch bench/k2/LIESMICH.md bench/k2/server/x.sh
wahl 'unbekannter Pfad' "$NORMAL" automatisch irgendwas/neu.xyz
wahl 'Abhaengigkeiten' "$NORMAL" automatisch Cargo.lock
wahl 'Name mit Leerzeichen' "$NORMAL" automatisch 'docs /x.md'
wahl 'aehnlicher Name' "$NORMAL" automatisch unter/docs/x.md
wahl 'Broker' "$PAKET" automatisch broker/src/main.c
wahl 'Richtlinie' "$PAKET" automatisch crates/proxy-policy/src/lib.rs
wahl 'Index auch unter Linux' 'normal true false false wl w w' automatisch crates/proxy-index/src/lib.rs
wahl 'Goose-Patches auch unter Linux' 'normal true false false w wl w' automatisch goose-bridge/patches/a.patch
wahl 'Messung' 'messpaket true true true wl w w' automatisch bench/k2/regeln.toml
wahl 'Abnahmepaket' 'messpaket true true true w w w' automatisch abnahme/lauf.ps1
wahl 'die CI selbst' "$MESS" automatisch .github/workflows/ci.yml
wahl 'diese Skripte' "$MESS" automatisch .github/ci/stufe.sh
wahl 'Compiler' "$MESS" automatisch rust-toolchain.toml
wahl 'von Hand messpaket' "$MESS" messpaket
wahl 'von Hand vollstaendig' "$ALLES" vollstaendig
gleich 'ohne Zeilenende' "$NORMAL" "$(printf 'src/x.rs' | bash "$hier/stufe.sh" automatisch | kurz)"
if bash "$hier/stufe.sh" quatsch < /dev/null > /dev/null 2>&1; then gleich 'unbekannter Umfang' Fehler ok; fi

# --- aenderungen.sh in einem Wegwerf-Repository ---
repo=$tmp/repo
git init -q -b haupt "$repo"
g() { git -C "$repo" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false "$@"; }
commit() { g add -A; g commit -q --allow-empty -m "$1"; g rev-parse HEAD; }
mkdir "$repo/docs" "$repo/src"
echo a > "$repo/src/a.rs"; c1=$(commit eins)
echo b > "$repo/src/b.rs"; c2=$(commit 'zwei, roter Lauf')
echo d > "$repo/docs/d.md"; c3=$(commit 'drei, nur Dokument')
g checkout -q -b neben "$c1"; echo n > "$repo/src/n.rs"; n1=$(commit nebenzweig)
g checkout -q haupt
liste() { # <stand> <gruene commits...>
  local stand=$1; shift
  printf '%s\n' "$@" > "$tmp/gruen"
  (cd "$repo" && bash "$hier/aenderungen.sh" "$tmp/gruen" "$stand" 2> /dev/null | paste -sd' ') || echo "keine Basis"
}
gleich 'naechster gruener Vorfahre' docs/d.md "$(liste "$c3" "$c1" "$c2")"
gleich 'roter Lauf versteckt nichts' 'docs/d.md src/b.rs' "$(liste "$c3" "$c1")"
gleich 'anderer Zweig zaehlt nicht' 'docs/d.md src/b.rs' "$(liste "$c3" "$n1" "$c1")"
gleich 'nur anderer Zweig' 'keine Basis' "$(liste "$c3" "$n1" | tail -n 1)"
gleich 'unbekannter Commit' 'keine Basis' "$(liste "$c3" 0123456789012345678901234567890123456789 | tail -n 1)"
gleich 'Unsinn in der Liste' 'keine Basis' "$(liste "$c3" '--output=x' HEAD '' | tail -n 1)"
gleich 'derselbe Stand' '' "$(liste "$c3" "$c3")"
g mv src/a.rs docs/a.md; c4=$(commit umbenannt)
gleich 'Umbenennen zeigt beide Pfade' 'docs/a.md src/a.rs' "$(liste "$c4" "$c3")"
echo u > "$repo/docs/ü.md"; c5=$(commit umlaut)
gleich 'Umlaut im Namen' 'docs/ü.md' "$(liste "$c5" "$c4")"

# --- waehlen.sh mit einem nachgestellten gh ---
mkdir "$tmp/bin"
cat > "$tmp/bin/gh" <<'GH'
#!/usr/bin/env bash
[ "${GH_KAPUTT:-}" = 1 ] && exit 1
[ "$1" = api ] && [ "$3" = --jq ] || exit 9
jq -r "$4" < "$GH_ANTWORT"
GH
chmod +x "$tmp/bin/gh"
lauf() { # <id> <ereignis> <repository> <commit>
  printf '{"id":%s,"event":"%s","head_repository":{"full_name":"%s"},"head_sha":"%s"}' "$@"
}
waehlen() { # <ereignis> <umfang> <pr-basis> <laeufe>
  printf '{"workflow_runs":[%s]}' "$4" > "$tmp/antwort"; : > "$tmp/aus"; : > "$tmp/zusammenfassung"
  (cd "$repo" && PATH="$tmp/bin:$PATH" GH_ANTWORT="$tmp/antwort" EREIGNIS=$1 UMFANG=$2 PR_BASIS=$3 \
    LAUF=99 GITHUB_REPOSITORY=ich/r GITHUB_OUTPUT="$tmp/aus" GITHUB_STEP_SUMMARY="$tmp/zusammenfassung" \
    bash "$hier/waehlen.sh" "$tmp" > /dev/null 2>&1) || echo "Abbruch"
  kurz < "$tmp/aus"
}
gleich 'Push, nur Dokument seit Gruen' "$DOKU" "$(waehlen push '' '' "$(lauf 1 push ich/r "$c4")")"
gleich 'Push, Code seit Gruen' "$NORMAL" "$(waehlen push '' '' "$(lauf 1 push ich/r "$c1")")"
gleich 'Lauf aus einem Fork zaehlt nicht' "$MESS" "$(waehlen push '' '' "$(lauf 1 push fremd/r "$c4")")"
gleich 'Lauf eines Pull Request zaehlt nicht' "$MESS" "$(waehlen push '' '' "$(lauf 1 pull_request ich/r "$c4")")"
gleich 'eigener Lauf zaehlt nicht' "$MESS" "$(waehlen push '' '' "$(lauf 99 push ich/r "$c5")")"
gleich 'Lauf von Hand zaehlt' "$DOKU" "$(waehlen push '' '' "$(lauf 1 workflow_dispatch ich/r "$c4")")"
gleich 'noch kein Lauf' "$MESS" "$(waehlen push '' '' '')"
gleich 'GitHub antwortet nicht' "$MESS" "$(GH_KAPUTT=1 waehlen push '' '' '')"
gleich 'Pull Request gegen seine Basis' "$NORMAL" "$(waehlen pull_request '' "$c1" '')"
gleich 'Pull Request ohne bekannte Basis' "$MESS" "$(waehlen pull_request '' '' '')"
gleich 'von Hand ohne Angabe' "$ALLES" "$(waehlen workflow_dispatch '' '' '')"
gleich 'von Hand messpaket ueber waehlen' "$MESS" "$(waehlen workflow_dispatch messpaket '' '')"
gleich 'von Hand automatisch' "$DOKU" "$(waehlen workflow_dispatch automatisch '' "$(lauf 1 push ich/r "$c4")")"

echo "STUFEN-ENDE $zahl geprueft, $fehler Fehler"
[ "$fehler" -eq 0 ]
