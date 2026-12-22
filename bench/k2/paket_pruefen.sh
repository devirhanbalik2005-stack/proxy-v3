#!/usr/bin/env bash
# Enthält das Messpaket der Messung K2 etwas aus den Prüfsätzen? (AP 4.K-a, K-V4, KK-4.5)
#
#   paket_pruefen.sh <messpaket.zip>
#
# Vergleicht alle Dateien des Pakets, auch in den Arbeitskopien, mit bench/aufgabenpaket/pruefung:
#   1. keine Datei mit einem Namen oder Inhalt (SHA-256) aus den Prüfsätzen; Ausnahme: der
#      Ausgangsstand selbst (E03: eine Datei mit dem eingebauten Fehler liegt auch im Prüfordner)
#   2. Aufträge genau die sichtbaren; keine Zeile der versteckten Tests und Referenzlösungen
#      (ab 40 Zeichen) in Plänen, Regeln oder Ablauf
#   3. jede Arbeitskopie ist im Ausgangsstand: Die Referenzlösung passt darauf und fehlt noch
#   4. kein Teil des Antwortschlüssels (Gruppe D) im Auftrag
# Dazu MANIFEST.sha256 und die 30 Aufgaben. Exit 0 ohne Fund, sonst 1. Umgebung: PROXY_BIN.
set -euo pipefail
export LC_ALL=C.UTF-8

paket=$(cd "$(dirname "$0")/../aufgabenpaket" && pwd)
zip=$(realpath "$1")
proxy=${PROXY_BIN:-proxy}
arbeit=$(mktemp -d)
trap 'rm -rf "$arbeit"' EXIT
fehler=0
fund() { echo "FUND: $*"; fehler=1; }

unzip -q "$zip" -d "$arbeit"
inhalt="$arbeit/k2-messpaket"
[ "$(ls "$arbeit")" = k2-messpaket ] || fund "weitere Ordner im ZIP"
(cd "$inhalt" && sha256sum --quiet -c MANIFEST.sha256) || fund "MANIFEST.sha256 passt nicht"
[ "$(find "$inhalt" -type f ! -name MANIFEST.sha256 | wc -l)" = "$(wc -l <"$inhalt/MANIFEST.sha256")" ] \
    || fund "Dateien ohne Eintrag in MANIFEST.sha256"
mkdir "$arbeit/kopien"
for z in "$inhalt"/kopien/*.zip; do
    unzip -q "$z" -d "$arbeit/kopien/$(basename "$z" .zip)"
done
rm -r "$inhalt/kopien"
mkdir "$arbeit/vm"
tar -xf "$inhalt/server/k2-server.tar" -C "$arbeit/vm"
(cd "$arbeit/vm/k2" && sha256sum --quiet -c SHA256SUMS) || fund "SHA256SUMS in k2-server.tar passt nicht"
[ "$(cd "$arbeit/vm" && find . -type f | LC_ALL=C sort | tr '\n' ' ')" \
    = "./k2/SHA256SUMS ./k2/k2_relais.pl ./k2/k2_server.sh " ] || fund "andere Dateien in k2-server.tar"
[ "$(ls "$arbeit/kopien")" = "$(ls "$paket/aufgaben")" ] || fund "andere Aufgaben als im Aufgabenpaket"

# 1. Namen und Inhalte. In der Arbeitskopie heißt manches wie im Prüfordner (README.md), deshalb
#    nur Namen, die es allein in den Prüfsätzen gibt.
find "$paket/pruefung" -type f -size +0 -exec sha256sum {} + | cut -d' ' -f1 | sort -u >"$arbeit/hashes"
while read -r h datei; do
    case ${datei#"$arbeit/"} in kopien/E03/libs/core/src/allocator.c) continue;; esac
    if grep -qx "$h" "$arbeit/hashes"; then fund "Inhalt aus einem Prüfsatz: ${datei#"$arbeit/"}"; fi
done < <(find "$inhalt" "$arbeit/kopien" "$arbeit/vm" -type f -exec sha256sum {} +)
while IFS= read -r datei; do
    fund "Name aus einem Prüfsatz: ${datei#"$arbeit/"}"
done < <(find "$inhalt" "$arbeit/kopien" \( -name pruefung.toml -o -name 'referenz*.patch' \
    -o -name 'vorbereitung*.patch' -o -name 'mutation*.patch' -o -name '*versteckt*' -o -name .git \))

# 2. Zeilen der Prüfsätze in den Texten des Pakets. Kontextzeilen und entfernte Zeilen der Patches
#    zählen nicht, sie stehen auch im Ausgangsstand.
for ordner in "$paket"/aufgaben/*/; do
    id=$(basename "$ordner")
    "$proxy" bench auftrag --paket "$paket" --id "$id" | cmp -s - "$inhalt/auftraege/$id.txt" \
        || fund "Auftrag $id verändert"
done
zeilen() { sed 's/^[[:space:]]*//;s/[[:space:]]*$//' | awk 'length($0) >= 40' | sort -u; }
find "$paket/pruefung" -type f ! -name '*.patch' ! -name pruefung.toml -exec cat {} + | zeilen >"$arbeit/geheim"
neu() { sed -n 's/^+\([^+].*\)/\1/p' "$1" | zeilen; }
alt() { sed -n 's/^[ -]\([^-].*\)/\1/p' "$1" | zeilen; }
for p in "$paket"/pruefung/*/referenz.patch; do
    comm -23 <(neu "$p") <(alt "$p")
done | sort -u >>"$arbeit/geheim"
for datei in "$inhalt"/arbeitsplaene/* "$inhalt"/vorlagen/* \
    "$inhalt"/regeln.toml "$inhalt"/profile.toml "$inhalt"/k2_block.ps1 "$arbeit"/vm/k2/*; do
    # in den Vorlagen stehen Zeilenumbrüche der Beigaben als \n, Anführungszeichen als \"
    if sed 's/\\n/\n/g;s/\\"/"/g' "$datei" | grep -nFf "$arbeit/geheim" >"$arbeit/treffer"; then
        fund "Zeile aus einem Prüfsatz in ${datei#"$inhalt/"}: $(head -n 1 "$arbeit/treffer")"
    fi
done

# 3. Ausgangsstand ohne die Lösung
for ordner in "$paket"/aufgaben/*/; do
    id=$(basename "$ordner")
    p="$paket/pruefung/$id/referenz.patch"
    [ -f "$p" ] || continue
    git -C "$arbeit/kopien/$id" init -q
    git -C "$arbeit/kopien/$id" apply --check --whitespace=nowarn "$p" 2>/dev/null \
        || fund "$id: Die Arbeitskopie ist nicht der Ausgangsstand"
    if git -C "$arbeit/kopien/$id" apply --check -R --whitespace=nowarn "$p" 2>/dev/null; then
        fund "$id: Die Arbeitskopie enthält die Referenzlösung"
    fi
done

# 4. Antwortschlüssel
for ordner in "$paket"/aufgaben/*/; do
    id=$(basename "$ordner")
    while IFS= read -r zeile; do
        IFS=$'\x1f' read -r -a teile <<<"${zeile#antwort=}"
        for teil in "${teile[@]:1}"; do
            if grep -qF -e "$teil" "$inhalt/auftraege/$id.txt"; then fund "$id: Antwort im Auftrag: $teil"; fi
        done
    done < <("$proxy" bench ablauf --paket "$paket" --id "$id" | grep '^antwort=' || true)
done

if [ "$fehler" = 0 ]; then echo "K2-MESSPAKET ok: nichts aus den Prüfsätzen"; fi
exit "$fehler"
