#!/usr/bin/env bash
# Auswertung der Messung K2 (AP 4.K-a, K-V4, ADR-028). Nur in einer Wegwerf-Umgebung (E-B1: Cloud,
# CI), nur Linux, als root (Benutzerwechsel). Nie auf dem Messrechner.
#
#   k2_auswerten.sh <klone-ordner> <block>-ergebnis.zip <ausgabe-ordner>
#   k2_auswerten.sh --kontrolle <klone-ordner> <k1-laufordner> <ausgabe-ordner>
#
# Je Lauf: Basisstand wie bei K1 bauen, die zurückgegebene Arbeitskopie darauf übernehmen, die
# Änderungen als Patch festhalten, dann Prüfsatz oder Antwortschlüssel und ein Satz mit
# `proxy bench satz`. Regeln für das Ergebnis und Isolation des Prüfsatzes wie in
# bench/ablauf/k1_lauf.sh: eigener Benutzer, kein Netz, K2_VERDECKEN leer, /tmp leer,
# schreibgeschützte Kopie des Prüfordners.
#
# --kontrolle: Änderungen eines K1-Laufs (aenderungen.patch) durch denselben Weg. Ergebnis und
# Regression müssen gleich dem Satz von K1 sein, sonst Exit 1.
#
# <klone-ordner>/<repo_id> ist ein Klon des Repositorys (clib, proxy-v3) mit dem festen Commit.
# Ergebnis: <ausgabe>/<konfig>/<ID>-<w>/ und eine Zeile in <ausgabe>/protokolle/<konfig>.jsonl.
#
# Umgebung (Standard wie bei K1):
#   PROXY_BIN      proxy
#   K2_PRUEFER     Benutzer des Prüfsatzes (k1pruef)
#   K2_PFAD        PATH des Prüfsatzes (/usr/local/bin:/usr/bin:/bin)
#   K2_CARGO_HOME  Cargo-Ordner mit registry/ für Offline-Builds; je Lauf frisch kopiert
#   K2_VERDECKEN   Ordner, die der Prüfer leer sieht (/home /root /mnt /media /srv)
#   K2_SCHRITT_S   Frist je Schritt des Prüfsatzes in Sekunden (3600)
# Braucht git, jq, unzip und util-linux. Je Prüfer läuft höchstens eine Auswertung.
set -euo pipefail
export LC_ALL=C.UTF-8

fehler() { echo "k2_auswerten: $*" >&2; exit 1; }
kontrolle=0
if [ "${1:-}" = --kontrolle ]; then kontrolle=1; shift; fi
[ $# -eq 3 ] || fehler "Aufruf: k2_auswerten.sh [--kontrolle] <klone-ordner> <quelle> <ausgabe-ordner>"
[ "$(uname -s)" = Linux ] || fehler "nur Linux"
[ "$(id -u)" = 0 ] || fehler "nur als root (Benutzerwechsel)"
hier=$(cd "$(dirname "$0")" && pwd)
paket=$(cd "$hier/../aufgabenpaket" && pwd)
klone=$(cd "$1" && pwd)
quelle=$(realpath "$2")
proxy=${PROXY_BIN:-proxy}
pruefer=${K2_PRUEFER:-k1pruef}
pfad=${K2_PFAD:-/usr/local/bin:/usr/bin:/bin}
verdecken=${K2_VERDECKEN-/home /root /mnt /media /srv}
schritt_s=${K2_SCHRITT_S:-3600}
u=$(id -u "$pruefer" 2>/dev/null) || fehler "Benutzer $pruefer fehlt"
[ "$u" != 0 ] || fehler "Benutzer $pruefer ist root"
# Nach jedem Schritt enden alle Prozesse des Prüfers: nie zwei Auswertungen gleichzeitig
exec 9>"/run/lock/k2-$pruefer"
flock -n 9 || fehler "eine andere Auswertung mit $pruefer läuft"

mkdir -p "$3/protokolle"; chmod 700 "$3"
ausgabe=$(cd "$3" && pwd)
arbeit=$(mktemp -d /var/tmp/k2.XXXXXX); chmod 755 "$arbeit"
aufraeumen() {
    pkill -KILL -u "$pruefer" 2>/dev/null || true
    rm -rf "$arbeit"
}
trap aufraeumen EXIT

# Befehl als Prüfer in eigenen Namensräumen (wie k1_lauf.sh)
isoliert() { # <befehl…>
    K2_VERDECKEN_LISTE="$verdecken" unshare -m -n --propagation private /bin/sh -c '
        set -e
        for d in $K2_VERDECKEN_LISTE; do
            if [ -d "$d" ]; then mount -t tmpfs -o ro,size=64k,mode=755 k2leer "$d"; fi
        done
        mount -t tmpfs -o size=8g,mode=1777 k2tmp /tmp
        b=$1; shift
        exec runuser -u "$b" -- "$@"' sh "$pruefer" "$@"
}
for p in "$paket/pruefung" "$ausgabe"; do
    if isoliert test -x "$p" </dev/null; then fehler "Isolation verletzt: $pruefer kann $p betreten"; fi
done

# Basisstand mit neuer Git-Historie: Export auf dem festen Commit ohne bench/, Vorbereitung
basis_bauen() { # <repo-ordner>; nutzt $daten, $id
    local vorbereitung
    git -C "$klone/$(wert repo_id)" archive "$(wert repo_commit)" | tar -x -C "$1"
    rm -rf "$1/bench"
    find "$1" -exec touch -ch {} +
    vorbereitung=$(wert vorbereitung)
    (cd "$1" && git init -q
        if [ -n "$vorbereitung" ]; then
            git apply --whitespace=nowarn "$paket/pruefung/$id/$vorbereitung"
        fi
        git add -A
        git -c user.name=bench -c user.email=bench@invalid commit -qm basis)
}

# Zurückgegebene Arbeitskopie auf den Basisstand übernehmen: nur veränderte, neue und gelöschte
# Dateien, Bytes unverändert. Ein .git aus der Kopie zählt nicht (keine Hooks, keine Einstellungen).
# Meldet Dateien, in denen Wagenrückläufe dazugekommen sind.
uebernehmen() { # <kopie> <repo>
    local rel vorher nachher git_teile=0 cr=()
    if find "$1" ! -type f ! -type d | grep -q .; then fehler "$id: Link in der Kopie"; fi
    while IFS= read -r -d '' rel; do
        case "/${rel,,}/" in */.git/*) git_teile=$((git_teile + 1)); continue;; esac
        vorher=0
        if [ -f "$2/$rel" ]; then
            if cmp -s "$1/$rel" "$2/$rel"; then continue; fi
            vorher=$(tr -cd '\r' <"$2/$rel" | wc -c)
        fi
        mkdir -p "$2/$(dirname "$rel")"
        cat "$1/$rel" >"$2/$rel"
        nachher=$(tr -cd '\r' <"$2/$rel" | wc -c)
        if [ "$nachher" -gt "$vorher" ]; then cr+=("$rel"); fi
    done < <(cd "$1" && find . -type f -printf '%P\0' | sort -z)
    while IFS= read -r -d '' rel; do
        if [ ! -f "$1/$rel" ]; then rm "$2/$rel"; fi
    done < <(git -C "$2" ls-files -z)
    if [ ${#cr[@]} -gt 0 ]; then
        bemerkungen+=("Zeilenenden: Wagenrücklauf dazugekommen in ${#cr[@]} Dateien (${cr[*]})")
    fi
    if [ "$git_teile" -gt 0 ]; then bemerkungen+=("$git_teile Dateien unter .git nicht übernommen"); fi
}

cargo_kopie() { # <ziel>; nur für Rust-Projekte
    [ -n "${K2_CARGO_HOME:-}" ] && [ -f "$arbeit/repo/Cargo.toml" ] || return 0
    mkdir -p "$1"
    for d in registry git; do
        if [ -d "$K2_CARGO_HOME/$d" ]; then cp -a "$K2_CARGO_HOME/$d" "$1/"; fi
    done
    chown -R "$pruefer:" "$1"
}

# Prüfsatz oder Antwortschlüssel; setzt $ergebnis und $regression
pruefen() { # <repo> <lauf-ausgabe> <agentenausgabe>
    local repo=$1 ziel=$2 code pr alle zeile name soll ist
    local -a teile umgebung
    regression=""
    if [ "$(wert art)" = antwortschluessel ]; then
        set +e
        "$proxy" bench antwort --paket "$paket" --id "$id" --datei "$3" >"$ziel/antwort.json"
        code=$?
        set -e
        case $code in 0) ergebnis=PASS;; 3) ergebnis=FAIL;; *) fehler "bench antwort: Exit $code";; esac
        return 0
    fi
    pr="$arbeit/pruefung"; rm -rf "$pr"; cp -a "$paket/pruefung/$id" "$pr"
    chown -R "root:$(id -gn "$pruefer")" "$pr"; chmod -R u=rwX,g=rX,o= "$pr"
    umgebung=(HOME="$arbeit/heim" USER="$pruefer" LOGNAME="$pruefer" PATH="$pfad" LANG=C.UTF-8
        TERM=dumb CARGO_NET_OFFLINE=true GIT_CONFIG_NOSYSTEM=1 PRUEFUNG="$pr")
    cargo_kopie "$arbeit/cargo"
    if [ -d "$arbeit/cargo" ]; then umgebung+=(CARGO_HOME="$arbeit/cargo"); fi
    alle=1
    while IFS= read -r zeile; do
        IFS=$'\x1f' read -r -a teile <<<"${zeile#schritt=}"
        name=${teile[0]}; soll=${teile[1]}
        printf '== %s (erwartet %s)\n' "$name" "$soll" >>"$ziel/pruefung.log"
        set +e
        (cd "$repo" && isoliert env -i "${umgebung[@]}" timeout -k 30 "$schritt_s" "${teile[@]:2}") \
            </dev/null >>"$ziel/pruefung.log" 2>&1
        ist=$?
        set -e
        pkill -KILL -u "$pruefer" 2>/dev/null || true
        printf '%s\x1f%s\x1f%s\n' "$name" "$soll" "$ist" >>"$ziel/pruefung.txt"
        if [ "$ist" != "$soll" ]; then alle=0; fi
        if [ "$name" = "vorhandene Tests" ]; then
            if [ "$ist" = "$soll" ]; then regression=false; else regression=true; fi
        fi
    done < <(printf '%s\n' "$daten" | grep '^schritt=')
    if [ "$alle" = 1 ]; then ergebnis=PASS; else ergebnis=FAIL; fi
}

aufgabe_lesen() { # setzt $daten für $id
    [[ $id =~ ^[A-F][0-9]{2}$ && $wdh =~ ^[1-9]$ ]] || fehler "Aufgabe $id, Wiederholung $wdh"
    daten=$("$proxy" bench ablauf --paket "$paket" --id "$id") || fehler "Aufgabe $id unbekannt"
}
wert() { printf '%s\n' "$daten" | sed -n "s/^$1=//p" | head -n1; }

# Arbeitskopie -> Patch im Ergebnisordner und Repository für den Prüfer unter $arbeit/repo
vorbereiten() { # <kopie> <ziel>
    rm -rf "$arbeit/repo" "$arbeit/heim" "$arbeit/cargo"
    mkdir "$arbeit/repo" "$arbeit/heim"
    basis_bauen "$arbeit/repo"
    uebernehmen "$1" "$arbeit/repo"
    chown -R "$pruefer:" "$arbeit/repo" "$arbeit/heim"
    chmod 700 "$arbeit/heim"
    (cd "$arbeit/repo" && isoliert env -i HOME="$arbeit/heim" PATH="$pfad" GIT_CONFIG_NOSYSTEM=1 \
        sh -c 'git add -A && git -c core.hooksPath=/dev/null diff --cached --binary HEAD') \
        </dev/null >"$2/aenderungen.patch"
}

bemerkungen=()
if [ "$kontrolle" = 1 ]; then
    satz="$quelle/satz.json"
    id=$(jq -r .aufgabe "$satz"); wdh=$(jq -r .wiederholung "$satz")
    aufgabe_lesen
    ziel="$ausgabe/KONTROLLE/$id-$wdh"; mkdir -p "$ausgabe/KONTROLLE"; mkdir "$ziel"
    kopie="$arbeit/kopie"; mkdir "$kopie"
    basis_bauen "$kopie"
    if [ -s "$quelle/aenderungen.patch" ]; then
        (cd "$kopie" && git apply --binary --whitespace=nowarn "$quelle/aenderungen.patch")
    fi
    rm -rf "$kopie/.git"
    vorbereiten "$kopie" "$ziel"
    pruefen "$arbeit/repo" "$ziel" "$quelle/agent.jsonl"
    soll=$(jq -r '"\(.ergebnis) \(.regression)"' "$satz")
    ist="$ergebnis ${regression:-null}"
    if [ "$soll" != "$ist" ]; then
        echo "[KONTROLLE $id/$wdh] ABWEICHUNG: K1 $soll, hier $ist"; exit 1
    fi
    if ! cmp -s "$quelle/aenderungen.patch" "$ziel/aenderungen.patch"; then
        echo "[KONTROLLE $id/$wdh] ABWEICHUNG: anderer Patch"; exit 1
    fi
    echo "[KONTROLLE $id/$wdh] ok: $ist wie K1, gleicher Patch"
    exit 0
fi

# Ergebnis-ZIP: nur Namen innerhalb des Ordners
if unzip -Z1 "$quelle" | grep -qE '(^/|\\|(^|/)\.\.(/|$))'; then fehler "Pfad im ZIP"; fi
block="$arbeit/block"; mkdir "$block"; chmod 700 "$block"
unzip -q "$quelle" -d "$block"
paket_hash=$(sha256sum "$paket/MANIFEST.sha256" | cut -d' ' -f1)
[ "$(jq -r .aufgabenpaket_sha256 "$block/block.json")" = "$paket_hash" ] || fehler "anderes Aufgabenpaket"

for lauf in "$block"/laeufe/*/; do
    [ -f "$lauf/lauf.json" ] || { echo "$(basename "$lauf"): nicht gelaufen"; continue; }
    l() { jq -r "$1 // empty" "$lauf/lauf.json"; }
    k() { jq -r "$1 // empty" "$lauf/kennzahlen.json"; }
    id=$(l .aufgabe); wdh=$(l .wiederholung); konfig=$(l .konfiguration)
    aufgabe_lesen
    [[ $konfig =~ ^(K2|TROCKEN[A-Za-z0-9_.-]*)$ ]] || fehler "Konfiguration $konfig"
    [ "$(basename "$lauf")" = "$id-$wdh" ] || fehler "$(basename "$lauf"): Angaben passen nicht"
    ziel="$ausgabe/$konfig/$id-$wdh"
    mkdir -p "$ausgabe/$konfig"
    mkdir "$ziel" || fehler "$ziel existiert schon"
    cp -a "$lauf/." "$ziel/"
    bemerkungen=()
    vorbereiten "$block/kopien/$id-$wdh" "$ziel"
    cat "$lauf"/mitschrift-*.jsonl >"$ziel/agent.jsonl" 2>/dev/null || true
    "$proxy" bench ausgabe --datei "$ziel/agent.jsonl" >"$ziel/kennzahlen.txt"

    aufrufe=$(k .modellaufrufe.gesamt); aufrufe=${aufrufe:-0}
    ein=$(k .modellaufrufe.eingabe_tokens); aus=$(k .modellaufrufe.ausgabe_tokens)
    ohne=$(jq '.modellaufrufe | .ohne_eingabe_tokens + .ohne_ausgabe_tokens' "$lauf/kennzahlen.json")
    if [ "$ohne" != 0 ]; then bemerkungen+=("$ohne Tokenangaben fehlen"); fi
    regression=""
    if [ "$(l .zeit_um)" = true ]; then
        ergebnis=ABGEBROCHEN; bemerkungen+=("Wanduhrgrenze $(l .wanduhr_grenze_s) s erreicht")
    elif [ "$aufrufe" = 0 ]; then
        ergebnis=NOT_EXECUTED; bemerkungen+=("Agent ohne Antwort")
    elif [ $(( ${ein:-0} + ${aus:-0} )) -gt "$(wert max_tokens)" ]; then
        ergebnis=ABGEBROCHEN; bemerkungen+=("Tokenbudget $(wert max_tokens) überschritten")
    else
        pruefen "$arbeit/repo" "$ziel" "$ziel/agent.jsonl"
    fi
    for f in grund mensch; do
        t=$(l ".$f" | tr '\n' ' ' | cut -c1-200 | sed 's/ *$//')
        if [ -n "$t" ]; then bemerkungen+=("$t"); fi
    done
    case "$(jq -r .unterbrochen "$lauf/lauf.json")" in
        true) bemerkungen+=("Abbruch nach Schritt $(wert abbruch_nach_schritt), fortgesetzt");;
        false) bemerkungen+=("Abbruch nach Schritt $(wert abbruch_nach_schritt) nicht ausgelöst");;
    esac
    if [ "$(k .prueflaeufe.gezogen)" != "" ]; then bemerkungen+=("Prüfläufe $(k .prueflaeufe.gezogen)"); fi

    satz=(--paket "$paket" --konfiguration "$konfig" --aufgabe "$id" --wiederholung "$wdh"
        --ergebnis "$ergebnis" --wanduhr-s "$(l .wanduhr_s)" --modellaufrufe "$aufrufe")
    if [ -n "$regression" ]; then satz+=(--regression "$regression"); fi
    if [ -n "$ein" ]; then satz+=(--tokens-ein "$ein"); fi
    if [ -n "$aus" ]; then satz+=(--tokens-aus "$aus"); fi
    zeit=$(k .modellaufrufe.modellzeit_ms)
    if [ -n "$zeit" ]; then
        satz+=(--modellzeit-s "$(awk -v z="$zeit" 'BEGIN {printf "%.1f", z / 1000}')")
    fi
    if [ "$(wert gruppe)" = E ]; then
        # Doppelt gemeldete Schritte über beide Teile (wie K1)
        nummern=$(sed -n 's/^schritte=//p' "$ziel/kennzahlen.txt" | tr ' ' '\n' | grep . || true)
        gesamt=$(printf '%s\n' "$nummern" | grep -c . || true)
        einzeln=$(printf '%s\n' "$nummern" | grep . | sort -u | grep -c . || true)
        satz+=(--doppelte-schritte "$((gesamt - einzeln))")
    fi
    if [ ${#bemerkungen[@]} -gt 0 ]; then
        satz+=(--bemerkung "$(IFS=';'; printf '%s' "${bemerkungen[*]}" | sed 's/;/; /g')")
    fi
    "$proxy" bench satz "${satz[@]}" >"$ziel/satz.json"
    cat "$ziel/satz.json" >>"$ausgabe/protokolle/$konfig.jsonl"
    echo "[$id/$wdh] $ergebnis (Wanduhr $(l .wanduhr_s) s, Modellaufrufe $aufrufe)"
done
