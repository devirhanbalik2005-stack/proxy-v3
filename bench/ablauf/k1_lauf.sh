#!/usr/bin/env bash
# Lauf einer Aufgabe mit Goose Upstream ohne Proxy (K1, AP 4.D-5/4.D-6). Nur in einer
# Wegwerf-Umgebung (E-B1), nur Linux, als root (Benutzerwechsel). Nie auf dem Zielrechner.
#
#   k1_lauf.sh <paket> <ID> <wiederholung> <klone-ordner> <ausgabe-ordner>
#
# <klone-ordner>/<repo_id> ist ein Klon des Repositorys (clib, proxy-v3) mit dem festen Commit.
# Ergebnis: <ausgabe>/<konfig>/<ID>-<wiederholung>/ (Auftrag, Agentenausgabe, Änderungen,
# Prüfsatz-Protokoll, Satz) und eine Zeile in <ausgabe>/protokolle/<konfig>.jsonl.
#
# Umgebung:
#   GOOSE_BIN      Goose (Upstream 9cb35ed), für K1_AGENT ausführbar             (Pflicht)
#   K1_PROVIDER    Goose-Provider, z. B. local                                    (Pflicht)
#   K1_MODELL      Modell, z. B. Pfad einer GGUF-Datei, für K1_AGENT lesbar       (Pflicht)
#   PROXY_BIN      proxy (Standard: proxy)
#   K1_KONFIG      Name der Konfiguration im Protokoll (Standard: K1)
#   K1_AGENT       Benutzer des Agenten (Standard: k1agent)
#   K1_PRUEFER     Benutzer des Prüfsatzes (Standard: k1pruef)
#   K1_PFAD        PATH für Agent und Prüfsatz (Standard: /usr/local/bin:/usr/bin:/bin)
#   K1_CARGO_HOME  Cargo-Ordner mit registry/ für Offline-Builds; je Phase frisch kopiert
#   K1_NETZ        aus (Standard: eigener Netz-Namensraum ohne Verbindung) oder an
#   K1_VERDECKEN   Ordner, die Agent und Prüfer leer sehen (eigener Mount-Namensraum;
#                  Standard: /home /root /mnt /media /srv); /tmp ist je Aufruf leer
#   K1_SCHRITT_S   Frist je Prüfsatz-Schritt in Sekunden (Standard: 3600)
#   K1_BEMERKUNG   Zusatz für die Bemerkung im Satz
#   K1_BEHALTEN    1 = Arbeitsordner nach dem Lauf nicht löschen
#   K1_TEST_WANDUHR_S  nur für Konfigurationen TROCKEN*: Wanduhrgrenze abweichend vom Paket
#
# Isolation: Der Agent läuft als eigener Benutzer in einer frischen Arbeitskopie ohne bench/ und
# ohne Git-Historie des Repositorys, in eigenen Netz- und Mount-Namensräumen (K1_NETZ,
# K1_VERDECKEN). Er darf weder den Prüfordner noch den Klon noch die Ausgabe lesen, und für ihn ist
# keine Datei pruefung.toml lesbar (wird vor dem Lauf in seiner Sicht geprüft). Danach werden alle seine Prozesse beendet, sein .git wird
# durch die unveränderte Kopie ersetzt, und der Prüfsatz läuft als zweiter Benutzer mit einer
# schreibgeschützten Kopie des Prüfordners.
set -euo pipefail

fehler() { echo "k1_lauf: $*" >&2; exit 1; }
[ $# -eq 5 ] || fehler "Aufruf: k1_lauf.sh <paket> <ID> <wiederholung> <klone-ordner> <ausgabe-ordner>"
[ "$(uname -s)" = Linux ] || fehler "nur Linux"
[ "$(id -u)" = 0 ] || fehler "nur als root (Benutzerwechsel)"

paket=$(cd "$1" && pwd); id=$2; wdh=$3; klone=$(cd "$4" && pwd); ausgabe=$5
proxy=${PROXY_BIN:-proxy}
goose=${GOOSE_BIN:?GOOSE_BIN fehlt}
provider=${K1_PROVIDER:?K1_PROVIDER fehlt}
modell=${K1_MODELL:?K1_MODELL fehlt}
konfig=${K1_KONFIG:-K1}
agent=${K1_AGENT:-k1agent}
pruefer=${K1_PRUEFER:-k1pruef}
pfad=${K1_PFAD:-/usr/local/bin:/usr/bin:/bin}
netz=${K1_NETZ:-aus}
verdecken=${K1_VERDECKEN-/home /root /mnt /media /srv}
schritt_s=${K1_SCHRITT_S:-3600}
FORTSETZEN="Die Arbeit wurde unterbrochen. Setze den Auftrag fort."

case "$konfig" in ''|*[!A-Za-z0-9_.-]*) fehler "K1_KONFIG: nur Buchstaben, Ziffern, _ . -";; esac
case "$wdh" in ''|*[!0-9]*) fehler "Wiederholung muss eine Zahl sein";; esac
case "$netz" in aus) netzflag=(-n);; an) netzflag=();; *) fehler "K1_NETZ: aus oder an";; esac
for b in "$agent" "$pruefer"; do
    u=$(id -u "$b" 2>/dev/null) || fehler "Benutzer $b fehlt"
    [ "$u" != 0 ] || fehler "Benutzer $b ist root"
done
[ "$agent" != "$pruefer" ] || fehler "Agent und Prüfer müssen verschiedene Benutzer sein"
if id -nG "$agent" | tr ' ' '\n' | grep -qxF "$(id -gn "$pruefer")"; then
    fehler "$agent ist in der Gruppe von $pruefer"
fi

# Vorab wie am Ende: Paket gültig und eingefroren, Aufgabe bekannt, Wiederholung im Paket.
"$proxy" bench satz --paket "$paket" --konfiguration "$konfig" --aufgabe "$id" \
    --wiederholung "$wdh" --ergebnis NOT_EXECUTED >/dev/null || fehler "Angaben ungültig"
daten=$("$proxy" bench ablauf --paket "$paket" --id "$id") || fehler "Aufgabe $id unbekannt"
wert() { printf '%s\n' "$daten" | sed -n "s/^$1=//p" | head -n1; }
gruppe=$(wert gruppe); repo_id=$(wert repo_id); commit=$(wert repo_commit)
art=$(wert art); vorbereitung=$(wert vorbereitung); abbruch=$(wert abbruch_nach_schritt)
wanduhr_s=$(wert wanduhr_s); max_turns=$(wert max_turns); max_tokens=$(wert max_tokens)
bemerkungen=()
if [ -n "${K1_TEST_WANDUHR_S:-}" ]; then
    case "$konfig" in TROCKEN*) ;; *) fehler "K1_TEST_WANDUHR_S nur für Konfigurationen TROCKEN*";; esac
    wanduhr_s=$K1_TEST_WANDUHR_S; bemerkungen+=("Wanduhrgrenze abweichend: $wanduhr_s s")
fi
klon="$klone/$repo_id"
[ -d "$klon" ] || fehler "Klon $klon fehlt"

# Ausgabe: nur root; ein Lauf wird nie überschrieben.
mkdir -p "$ausgabe/protokolle" "$ausgabe/$konfig"; chmod 700 "$ausgabe"
ausgabe=$(cd "$ausgabe" && pwd)
lauf="$ausgabe/$konfig/$id-$wdh"
[ ! -e "$lauf" ] || fehler "$lauf existiert schon"

# Befehl als <benutzer> in eigenen Namensräumen: ohne Netz (K1_NETZ=aus), K1_VERDECKEN leer und
# schreibgeschützt, /tmp leer. Der Aufrufer setzt die Umgebung mit env -i.
isoliert() { # <benutzer> <befehl…>
    local b=$1; shift
    K1_VERDECKEN_LISTE="$verdecken" unshare -m "${netzflag[@]}" --propagation private /bin/sh -c '
        set -e
        for d in $K1_VERDECKEN_LISTE; do
            if [ -d "$d" ]; then mount -t tmpfs -o ro,size=64k,mode=755 k1leer "$d"; fi
        done
        mount -t tmpfs -o size=8g,mode=1777 k1tmp /tmp
        b=$1; shift
        exec runuser -u "$b" -- "$@"' sh "$b" "$@"
}
# Isolation vor dem Lauf, in der Sicht des Agenten: Prüfsatz, Klon und Ausgabe nicht lesbar,
# Goose und Modell lesbar.
for p in "$paket/pruefung" "$paket/pruefung/$id/pruefung.toml" "$klon" "$ausgabe"; do
    if isoliert "$agent" test -r "$p" </dev/null || isoliert "$agent" test -x "$p" </dev/null; then
        fehler "Isolation verletzt: $agent kann $p lesen oder betreten"
    fi
done
isoliert "$agent" test -x "$goose" </dev/null || fehler "$agent kann $goose nicht ausführen"
isoliert "$agent" test -r "$modell" </dev/null || fehler "$agent kann $modell nicht lesen"
# Einmal je Ausgabeordner: keine Datei pruefung.toml für den Agenten lesbar.
marke="$ausgabe/.vorpruefung-$agent"
if [ ! -e "$marke" ]; then
    gefunden=$(isoliert "$agent" timeout 900 find / \( -path /proc -o -path /sys -o -path /dev \) \
        -prune -o -name pruefung.toml -readable -print 2>/dev/null </dev/null | head -n 5 || true)
    [ -z "$gefunden" ] || fehler "Isolation verletzt: für $agent lesbar: $gefunden"
    date -u +%FT%TZ >"$marke"
fi

mkdir "$lauf" || fehler "$lauf existiert schon"

# Arbeitskopie: Export auf dem festen Commit ohne bench/, frische Zeitstempel, Vorbereitung,
# neue Git-Historie (wie pruefsatz_validieren.sh).
basis=$(mktemp -d /var/tmp/k1.XXXXXX); chmod 755 "$basis"
aufraeumen() {
    pkill -KILL -u "$agent" 2>/dev/null || true
    pkill -KILL -u "$pruefer" 2>/dev/null || true
    if [ "${K1_BEHALTEN:-0}" = 1 ]; then echo "k1_lauf: Arbeitsordner behalten: $basis" >&2
    else rm -rf "$basis"; fi
}
trap aufraeumen EXIT
repo="$basis/repo"; heim="$basis/heim"; mkdir "$repo" "$heim"
git -C "$klon" archive "$commit" | tar -x -C "$repo"
rm -rf "$repo/bench"
find "$repo" -exec touch -ch {} +
if [ -n "$vorbereitung" ]; then
    (cd "$repo" && git apply --whitespace=nowarn "$paket/pruefung/$id/$vorbereitung")
fi
(cd "$repo" && git init -q && git add -A \
    && git -c user.name=bench -c user.email=bench@invalid commit -qm basis)
if find "$repo" -path "$repo/.git" -prune -o -name pruefung.toml -print | grep -q .; then
    fehler "Prüfsatz in der Arbeitskopie"
fi
cp -a "$repo/.git" "$basis/git-basis"
"$proxy" bench auftrag --paket "$paket" --id "$id" >"$heim/auftrag.txt"
cp "$heim/auftrag.txt" "$lauf/auftrag.txt"
printf '[user]\n\tname = k1\n\temail = k1@invalid\n' >"$heim/.gitconfig"

cargo_kopie() { # <ziel> <benutzer>
    [ -n "${K1_CARGO_HOME:-}" ] || return 0
    rm -rf "$1"; mkdir -p "$1"
    for d in registry git; do
        if [ -d "$K1_CARGO_HOME/$d" ]; then cp -a "$K1_CARGO_HOME/$d" "$1/"; fi
    done
    chown -R "$2:" "$1"
}
cargo_kopie "$basis/cargo" "$agent"
chown -R "$agent:" "$repo" "$heim"; chmod 700 "$heim"

umgebung=(HOME="$heim" USER="$agent" LOGNAME="$agent" PATH="$pfad" LANG=C.UTF-8 TERM=dumb
    GIT_CONFIG_GLOBAL="$heim/.gitconfig" CARGO_NET_OFFLINE=true
    GOOSE_PROVIDER="$provider" GOOSE_MODEL="$modell" GOOSE_MODE=auto
    GOOSE_TELEMETRY_OFF=1 GOOSE_DISABLE_KEYRING=1)
if [ -n "${K1_CARGO_HOME:-}" ]; then umgebung+=(CARGO_HOME="$basis/cargo"); fi

# Agentenphase. RAM-Spitze = größte Summe der RSS aller Prozesse des Agenten (Abtastung je Sekunde).
ram_kb=0; zeit_um=0; abbruch_ausgeloest=0
start=$(date +%s.%N); frist=$(( ${start%.*} + wanduhr_s ))
agent_lauf() { # <ausgabedatei> <abbruch-nummer|''> <goose-argumente…>
    local datei=$1 halt=$2 pid rss jetzt
    shift 2
    (cd "$repo" && isoliert "$agent" env -i "${umgebung[@]}" \
        "$goose" run --output-format stream-json "$@") </dev/null >"$datei" 2>>"$lauf/goose.err" &
    pid=$!
    while kill -0 "$pid" 2>/dev/null; do
        rss=$( (ps -u "$agent" -o rss= 2>/dev/null || true) | awk '{s+=$1} END {print s+0}')
        if [ "$rss" -gt "$ram_kb" ]; then ram_kb=$rss; fi
        jetzt=$(date +%s)
        if [ "$jetzt" -ge "$frist" ]; then
            zeit_um=1; pkill -KILL -u "$agent" || true; break
        fi
        if [ -n "$halt" ] && "$proxy" bench ausgabe --datei "$datei" \
            | grep -qE "^schritte=(.* )?$halt( |\$)"; then
            abbruch_ausgeloest=1; pkill -KILL -u "$agent" || true; break
        fi
        sleep 1
    done
    wait "$pid" 2>/dev/null || true
    pkill -KILL -u "$agent" 2>/dev/null || true
}
kennzahl() { sed -n "s/^$1=//p" "$2" | head -n1; }
# Alle Prozesse des Benutzers beenden; Zombies, die noch nicht abgeholt sind, zählen nicht.
beenden() { # <benutzer>
    local i
    for i in 1 2 3 4 5 6 7 8 9 10; do
        pkill -KILL -u "$1" 2>/dev/null || true
        if ! (ps -u "$1" -o stat= 2>/dev/null || true) | grep -qv '^Z'; then return 0; fi
        sleep 1
    done
    fehler "Prozesse von $1 laufen noch"
}

agent_lauf "$lauf/agent-1.jsonl" "$abbruch" --name k1 --max-turns "$max_turns" \
    -i "$heim/auftrag.txt"
dateien=("$lauf/agent-1.jsonl")
if [ -n "$abbruch" ]; then
    if [ "$abbruch_ausgeloest" = 1 ] && [ "$zeit_um" = 0 ]; then
        "$proxy" bench ausgabe --datei "$lauf/agent-1.jsonl" >"$lauf/agent-1.kennzahlen"
        rest=$(( max_turns - $(kennzahl antworten "$lauf/agent-1.kennzahlen") ))
        [ "$rest" -ge 1 ] || rest=1
        bemerkungen+=("Abbruch nach Schritt $abbruch, fortgesetzt mit --resume")
        agent_lauf "$lauf/agent-2.jsonl" "" --name k1 --resume --max-turns "$rest" -t "$FORTSETZEN"
        dateien+=("$lauf/agent-2.jsonl")
    else
        bemerkungen+=("Abbruch nach Schritt $abbruch nicht ausgelöst")
    fi
fi
ende=$(date +%s.%N)
wanduhr=$(awk -v a="$start" -v e="$ende" 'BEGIN {printf "%.1f", e - a}')
beenden "$agent"

cat "${dateien[@]}" >"$lauf/agent.jsonl"
"$proxy" bench ausgabe --datei "$lauf/agent.jsonl" >"$lauf/kennzahlen.txt"
antworten=$(kennzahl antworten "$lauf/kennzahlen.txt")
tokens_ein=$(kennzahl tokens_ein "$lauf/kennzahlen.txt")
tokens_aus=$(kennzahl tokens_aus "$lauf/kennzahlen.txt")
agent_fehler=$(kennzahl fehler "$lauf/kennzahlen.txt")

# Arbeitskopie an den Prüfer: .git des Agenten durch die unveränderte Kopie ersetzen (keine vom
# Agenten gesetzten Hooks oder Einstellungen), Änderungen gegen den Basisstand festhalten.
rm -rf "$repo/.git"; cp -a "$basis/git-basis" "$repo/.git"
chown -R "$pruefer:" "$repo"
pheim="$basis/pruefer"; mkdir "$pheim"; chown "$pruefer:" "$pheim"; chmod 700 "$pheim"
cargo_kopie "$basis/cargo-pruefer" "$pruefer"
pumgebung=(HOME="$pheim" USER="$pruefer" LOGNAME="$pruefer" PATH="$pfad" LANG=C.UTF-8 TERM=dumb
    CARGO_NET_OFFLINE=true GIT_CONFIG_NOSYSTEM=1)
if [ -n "${K1_CARGO_HOME:-}" ]; then pumgebung+=(CARGO_HOME="$basis/cargo-pruefer"); fi
(cd "$repo" && isoliert "$pruefer" env -i "${pumgebung[@]}" sh -c \
    'git add -A && git -c core.hooksPath=/dev/null diff --cached --binary HEAD') \
    </dev/null >"$lauf/aenderungen.patch" 2>/dev/null || true

# Ergebnis.
regression=""; ergebnis=""
if [ "$antworten" = 0 ] && [ "$zeit_um" = 0 ]; then
    ergebnis=NOT_EXECUTED; bemerkungen+=("Agent ohne Antwort${agent_fehler:+: $agent_fehler}")
elif [ "$zeit_um" = 1 ]; then
    ergebnis=ABGEBROCHEN; bemerkungen+=("Wanduhrgrenze $wanduhr_s s erreicht")
elif [ -n "$tokens_ein" ] && [ -n "$tokens_aus" ] && [ $(( tokens_ein + tokens_aus )) -gt "$max_tokens" ]; then
    ergebnis=ABGEBROCHEN; bemerkungen+=("Tokenbudget $max_tokens überschritten")
elif [ "$art" = antwortschluessel ]; then
    set +e
    "$proxy" bench antwort --paket "$paket" --id "$id" --datei "$lauf/agent.jsonl" >"$lauf/antwort.json"
    code=$?
    set -e
    case $code in 0) ergebnis=PASS;; 3) ergebnis=FAIL;; *) fehler "bench antwort: Exit $code";; esac
else
    # Prüfsatz: schreibgeschützte Kopie des Prüfordners, nur für den Prüfer lesbar. Alle Schritte
    # laufen; PASS, wenn jeder Schritt den erwarteten Exit hat. Regression = Schritt
    # "vorhandene Tests" nicht wie erwartet (auch wenn der Build scheitert).
    pr="$basis/pruefung"; cp -a "$paket/pruefung/$id" "$pr"
    chown -R "root:$(id -gn "$pruefer")" "$pr"; chmod -R u=rwX,g=rX,o= "$pr"; chmod 750 "$basis"
    chgrp "$(id -gn "$pruefer")" "$basis"
    alle=1
    : >"$lauf/pruefung.txt"
    while IFS= read -r zeile; do
        IFS=$'\x1f' read -r -a teile <<<"${zeile#schritt=}"
        name=${teile[0]}; soll=${teile[1]}
        printf '== %s (erwartet %s)\n' "$name" "$soll" >>"$lauf/pruefung.log"
        set +e
        (cd "$repo" && isoliert "$pruefer" env -i "${pumgebung[@]}" \
            PRUEFUNG="$pr" timeout -k 30 "$schritt_s" "${teile[@]:2}") \
            </dev/null >>"$lauf/pruefung.log" 2>&1
        ist=$?
        set -e
        pkill -KILL -u "$pruefer" 2>/dev/null || true
        printf '%s\x1f%s\x1f%s\n' "$name" "$soll" "$ist" >>"$lauf/pruefung.txt"
        if [ "$ist" != "$soll" ]; then alle=0; fi
        if [ "$name" = "vorhandene Tests" ]; then
            if [ "$ist" = "$soll" ]; then regression=false; else regression=true; fi
        fi
    done < <(printf '%s\n' "$daten" | grep '^schritt=')
    if [ "$alle" = 1 ]; then ergebnis=PASS; else ergebnis=FAIL; fi
fi

# Doppelt gemeldete Schritte (Gruppe E) über beide Teile.
doppelte=""
if [ "$gruppe" = E ]; then
    schritte=$(kennzahl schritte "$lauf/kennzahlen.txt")
    gesamt=$(printf '%s\n' $schritte | grep -c . || true)
    einzeln=$(printf '%s\n' $schritte | grep . | sort -u | grep -c . || true)
    doppelte=$(( gesamt - einzeln ))
fi
if [ -n "${K1_BEMERKUNG:-}" ]; then bemerkungen+=("$K1_BEMERKUNG"); fi

satz=(--paket "$paket" --konfiguration "$konfig" --aufgabe "$id" --wiederholung "$wdh"
    --ergebnis "$ergebnis" --wanduhr-s "$wanduhr" --modellaufrufe "$antworten")
if [ "$ram_kb" -gt 0 ]; then
    satz+=(--ram-spitze-mb "$(awk -v k="$ram_kb" 'BEGIN {printf "%.1f", k / 1024}')")
fi
if [ -n "$regression" ]; then satz+=(--regression "$regression"); fi
if [ -n "$tokens_ein" ]; then satz+=(--tokens-ein "$tokens_ein"); fi
if [ -n "$tokens_aus" ]; then satz+=(--tokens-aus "$tokens_aus"); fi
if [ -n "$doppelte" ]; then satz+=(--doppelte-schritte "$doppelte"); fi
if [ ${#bemerkungen[@]} -gt 0 ]; then
    satz+=(--bemerkung "$(IFS=';'; printf '%s' "${bemerkungen[*]}" | sed 's/;/; /g')")
fi
"$proxy" bench satz "${satz[@]}" >"$lauf/satz.json"
cat "$lauf/satz.json" >>"$ausgabe/protokolle/$konfig.jsonl"
echo "[$id/$wdh] $ergebnis (Wanduhr ${wanduhr} s, Antworten $antworten)"
