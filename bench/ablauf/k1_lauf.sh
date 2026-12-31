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
#   K1_PROGRAMM    goose (Standard) oder claude: welches Programm die Aufgabe löst
#   GOOSE_BIN      Goose (Upstream 9cb35ed), für K1_AGENT ausführbar  (Pflicht bei goose)
#   K1_CLAUDE_BIN  Claude Code, unverändertes Programm von Anthropic, für K1_AGENT ausführbar
#                  (Pflicht bei claude). Nur mit K1_NETZ=lokal: Es spricht über die
#                  Messages-API (/v1/messages) mit demselben llama-server wie Goose
#   K1_CLAUDE_FENSTER, K1_CLAUDE_AUSGABE, K1_CLAUDE_LESEN  Kontextfenster und Ausgabegrenze, die
#                  Claude Code annimmt, und Grenze je gelesener Datei, jeweils in Tokens
#                  (Pflicht bei claude; Erklärung in der Konfigurationsdatei)
#   K1_CLAUDE_WERKZEUGE  Liste für --tools, mit Komma getrennt (Pflicht bei claude)
#   K1_PROVIDER    Goose-Provider (bei claude: anthropic), z. B. local                                    (Pflicht)
#   K1_MODELL      Modell, z. B. Pfad einer GGUF-Datei, für K1_AGENT lesbar       (Pflicht)
#   PROXY_BIN      proxy (Standard: proxy)
#   K1_KONFIG      Name der Konfiguration im Protokoll (Standard: K1)
#   K1_AGENT       Benutzer des Agenten (Standard: k1agent)
#   K1_PRUEFER     Benutzer des Prüfsatzes (Standard: k1pruef)
#   K1_PFAD        PATH für Agent und Prüfsatz (Standard: /usr/local/bin:/usr/bin:/bin)
#   K1_CARGO_HOME  Cargo-Ordner mit registry/ für Offline-Builds; je Phase frisch kopiert
#   K1_NETZ        aus (Standard: eigener Netz-Namensraum ohne Verbindung), an, oder lokal:
#                  Modellserver und Agent teilen einen Netz-Namensraum, der nur Loopback hat
#                  (braucht iproute2); der Prüfer bleibt ohne Netz
#   K1_VERDECKEN   Ordner, die Agent und Prüfer leer sehen (eigener Mount-Namensraum;
#                  Standard: /home /root /mnt /media /srv); /tmp ist je Aufruf leer
#   K1_GPU_GERAETE GPU-Geräte, die der Prüfer (und im Modus lokal auch der Agent) als /dev/null
#                  sieht (Standard: /dev/dxg /dev/nvidia*)
#   K1_NVIDIA_SMI  nvidia-smi für die VRAM-Abtastung (Standard: aus PATH oder /usr/lib/wsl/lib)
#   K1_KONFIG_SHA256  Hash der Konfigurationsdatei (setzt k1_serie.sh); kommt in die Bemerkung
#
# Nur im Modus K1_NETZ=lokal (K1_PROVIDER=openai; K1_MODELL ist die GGUF-Datei des Servers):
#   K1_SERVER_BIN      llama-server, für K1_SERVER_BENUTZER ausführbar               (Pflicht)
#   K1_KONTEXT         Kontext in Token für Server und Goose (GOOSE_CONTEXT_LIMIT)   (Pflicht)
#   K1_SERVER_ARGS     weitere Argumente (Sampling, GPU-Aufteilung); Modell, Adresse, Kontext,
#                      Slots und Seed setzt das Skript selbst
#   K1_SERVER_BENUTZER Benutzer des Modellservers (Standard: k1modell)
#   K1_SERVER_LD_PATH  LD_LIBRARY_PATH des Servers (z. B. CUDA-Bibliotheken)
#   K1_SERVER_PORT     Port auf 127.0.0.1 im Namensraum (Standard: 8080)
#   K1_SERVER_START_S  Frist bis der Server bereit ist, in Sekunden (Standard: 900)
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
# schreibgeschützten Kopie des Prüfordners. Im Modus lokal rechnet das Modell in einem eigenen
# Prozess (llama-server) als dritter Benutzer; der Agent erreicht nur dessen Port auf 127.0.0.1 und
# sieht keine GPU. Der Server wird je Lauf neu gestartet (kein Zwischenspeicher über Läufe hinweg).
set -euo pipefail

fehler() { echo "k1_lauf: $*" >&2; exit 1; }
[ $# -eq 5 ] || fehler "Aufruf: k1_lauf.sh <paket> <ID> <wiederholung> <klone-ordner> <ausgabe-ordner>"
[ "$(uname -s)" = Linux ] || fehler "nur Linux"
[ "$(id -u)" = 0 ] || fehler "nur als root (Benutzerwechsel)"

paket=$(cd "$1" && pwd); id=$2; wdh=$3; klone=$(cd "$4" && pwd); ausgabe=$5
hier=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=k1_server.sh
. "$hier/k1_server.sh"
proxy=${PROXY_BIN:-proxy}
programm=${K1_PROGRAMM:-goose}
case "$programm" in
    goose) agent_bin=${GOOSE_BIN:?GOOSE_BIN fehlt};;
    claude) agent_bin=${K1_CLAUDE_BIN:?K1_CLAUDE_BIN fehlt}
        fenster=${K1_CLAUDE_FENSTER:?K1_CLAUDE_FENSTER fehlt}
        ausgabe_max=${K1_CLAUDE_AUSGABE:?K1_CLAUDE_AUSGABE fehlt}
        werkzeuge=${K1_CLAUDE_WERKZEUGE:?K1_CLAUDE_WERKZEUGE fehlt}
        case "$werkzeuge" in *[!A-Za-z,]*) fehler "K1_CLAUDE_WERKZEUGE: nur Namen und Kommas";; esac
        lesen_max=${K1_CLAUDE_LESEN:?K1_CLAUDE_LESEN fehlt}
        case "$fenster$ausgabe_max$lesen_max" in *[!0-9]*)
            fehler "K1_CLAUDE_FENSTER, K1_CLAUDE_AUSGABE und K1_CLAUDE_LESEN müssen Zahlen sein";; esac;;
    *) fehler "K1_PROGRAMM: goose oder claude";;
esac
provider=${K1_PROVIDER:?K1_PROVIDER fehlt}
modell=${K1_MODELL:?K1_MODELL fehlt}
konfig=${K1_KONFIG:-K1}
agent=${K1_AGENT:-k1agent}
pruefer=${K1_PRUEFER:-k1pruef}
pfad=${K1_PFAD:-/usr/local/bin:/usr/bin:/bin}
netz=${K1_NETZ:-aus}
verdecken=${K1_VERDECKEN-/home /root /mnt /media /srv}
schritt_s=${K1_SCHRITT_S:-3600}
gpu_geraete=${K1_GPU_GERAETE-/dev/dxg /dev/nvidia*}
nvsmi=${K1_NVIDIA_SMI:-$(command -v nvidia-smi || true)}
if [ -z "$nvsmi" ] && [ -x /usr/lib/wsl/lib/nvidia-smi ]; then nvsmi=/usr/lib/wsl/lib/nvidia-smi; fi
server_bin=${K1_SERVER_BIN:-}
server_benutzer=${K1_SERVER_BENUTZER:-k1modell}
server_port=${K1_SERVER_PORT:-8080}
server_start_s=${K1_SERVER_START_S:-900}
kontext=${K1_KONTEXT:-}
read -r -a server_args <<<"${K1_SERVER_ARGS:-}"
FORTSETZEN="Die Arbeit wurde unterbrochen. Setze den Auftrag fort."

case "$konfig" in ''|*[!A-Za-z0-9_.-]*) fehler "K1_KONFIG: nur Buchstaben, Ziffern, _ . -";; esac
case "$wdh" in ''|*[!0-9]*) fehler "Wiederholung muss eine Zahl sein";; esac
case "$netz" in
    aus) netzflag=(-n);;
    an) netzflag=();;
    lokal) netzflag=(-n)
        soll_provider=openai; [ "$programm" = goose ] || soll_provider=anthropic
        [ "$provider" = "$soll_provider" ] \
            || fehler "K1_NETZ=lokal braucht bei $programm K1_PROVIDER=$soll_provider"
        [ -n "$server_bin" ] || fehler "K1_NETZ=lokal braucht K1_SERVER_BIN"
        case "$kontext" in ''|*[!0-9]*) fehler "K1_NETZ=lokal braucht K1_KONTEXT (Zahl)";; esac
        case "$server_port" in ''|*[!0-9]*) fehler "K1_SERVER_PORT muss eine Zahl sein";; esac
        case "$server_start_s" in ''|*[!0-9]*) fehler "K1_SERVER_START_S muss eine Zahl sein";; esac
        grund=$(k1_server_args_pruefen "${server_args[@]}") || fehler "K1_SERVER_ARGS: $grund"
        command -v ip >/dev/null || fehler "K1_NETZ=lokal braucht ip (iproute2)"
        command -v curl >/dev/null || fehler "K1_NETZ=lokal braucht curl";;
    *) fehler "K1_NETZ: aus, an oder lokal";;
esac
[ "$programm" = goose ] || [ "$netz" = lokal ] || fehler "K1_PROGRAMM=claude nur mit K1_NETZ=lokal"
benutzer=("$agent" "$pruefer")
if [ "$netz" = lokal ]; then benutzer+=("$server_benutzer"); fi
for b in "${benutzer[@]}"; do
    u=$(id -u "$b" 2>/dev/null) || fehler "Benutzer $b fehlt"
    [ "$u" != 0 ] || fehler "Benutzer $b ist root"
done
[ "$agent" != "$pruefer" ] || fehler "Agent und Prüfer müssen verschiedene Benutzer sein"
if id -nG "$agent" | tr ' ' '\n' | grep -qxF "$(id -gn "$pruefer")"; then
    fehler "$agent ist in der Gruppe von $pruefer"
fi
if [ "$netz" = lokal ]; then
    for b in "$agent" "$pruefer"; do
        [ "$b" != "$server_benutzer" ] || fehler "Modellserver braucht einen eigenen Benutzer"
        if id -nG "$b" | tr ' ' '\n' | grep -qxF "$(id -gn "$server_benutzer")"; then
            fehler "$b ist in der Gruppe von $server_benutzer"
        fi
    done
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

# Modus lokal: gemeinsamer Netz-Namensraum für Modellserver und Agent, nur Loopback.
netzns=""
netz_weg() { if [ -n "$netzns" ]; then ip netns del "$netzns" 2>/dev/null || true; fi; }
if [ "$netz" = lokal ]; then
    netzns="k1-$$"
    ip netns add "$netzns" || fehler "Netz-Namensraum $netzns nicht angelegt"
    trap netz_weg EXIT
    ip netns exec "$netzns" ip link set lo up || fehler "Loopback in $netzns nicht aktiv"
fi

# Befehl als <benutzer> in eigenen Namensräumen: ohne Netz (K1_NETZ=aus; im Modus lokal Agent und
# Server im gemeinsamen Namensraum, Prüfer ohne Netz), K1_VERDECKEN leer und schreibgeschützt,
# GPU-Geräte für Prüfer (und im Modus lokal Agent) als /dev/null, /tmp leer. Der Aufrufer setzt
# die Umgebung mit env -i.
isoliert() { # <benutzer> <befehl…>
    local b=$1 masken=""
    local vor=() flag=("${netzflag[@]}")
    shift
    if [ "$netz" = lokal ] && { [ "$b" = "$agent" ] || [ "$b" = "$server_benutzer" ]; }; then
        vor=(ip netns exec "$netzns"); flag=()
    fi
    if [ "$b" = "$pruefer" ] || { [ "$netz" = lokal ] && [ "$b" = "$agent" ]; }; then
        masken=$gpu_geraete
    fi
    K1_VERDECKEN_LISTE="$verdecken" K1_MASKEN="$masken" "${vor[@]}" \
        unshare -m "${flag[@]}" --propagation private /bin/sh -c '
        set -e
        for d in $K1_VERDECKEN_LISTE; do
            if [ -d "$d" ]; then mount -t tmpfs -o ro,size=64k,mode=755 k1leer "$d"; fi
        done
        for g in $K1_MASKEN; do
            if [ -c "$g" ]; then mount --bind /dev/null "$g"; fi
        done
        mount -t tmpfs -o size=8g,mode=1777 k1tmp /tmp
        b=$1; shift
        exec runuser -u "$b" -- "$@"' sh "$b" "$@"
}
# Isolation vor dem Lauf, in der Sicht des Agenten: Prüfsatz, Klon und Ausgabe nicht lesbar,
# Goose lesbar; Modell für den, der rechnet, lesbar.
for p in "$paket/pruefung" "$paket/pruefung/$id/pruefung.toml" "$klon" "$ausgabe"; do
    if isoliert "$agent" test -r "$p" </dev/null || isoliert "$agent" test -x "$p" </dev/null; then
        fehler "Isolation verletzt: $agent kann $p lesen oder betreten"
    fi
done
isoliert "$agent" test -x "$agent_bin" </dev/null || fehler "$agent kann $agent_bin nicht ausführen"
if [ "$netz" = lokal ]; then
    isoliert "$server_benutzer" test -x "$server_bin" </dev/null \
        || fehler "$server_benutzer kann $server_bin nicht ausführen"
    isoliert "$server_benutzer" test -r "$modell" </dev/null \
        || fehler "$server_benutzer kann $modell nicht lesen"
    netze=$(isoliert "$agent" ls /sys/class/net </dev/null | tr '\n' ' ')
    [ "$netze" = "lo " ] || fehler "Isolation verletzt: $agent sieht Netzgeräte: $netze"
else
    isoliert "$agent" test -r "$modell" </dev/null || fehler "$agent kann $modell nicht lesen"
fi
# GPU-Geräte, die es gibt, sind für den Prüfer (und im Modus lokal für den Agenten) /dev/null.
pruef_gpu='for g in $1; do [ -c "$g" ] || continue
    [ "$(stat -c %t:%T "$g")" = "1:3" ] || { echo "$g"; exit 1; }; done'
for b in "$pruefer" $([ "$netz" = lokal ] && echo "$agent"); do
    offen=$(isoliert "$b" sh -c "$pruef_gpu" sh "$gpu_geraete" </dev/null) \
        || fehler "Isolation verletzt: $b sieht GPU-Gerät $offen"
done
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
vram_pid=""
aufraeumen() {
    pkill -KILL -u "$agent" 2>/dev/null || true
    pkill -KILL -u "$pruefer" 2>/dev/null || true
    if [ "$netz" = lokal ]; then pkill -KILL -u "$server_benutzer" 2>/dev/null || true; fi
    if [ -n "$vram_pid" ]; then kill "$vram_pid" 2>/dev/null || true; fi
    netz_weg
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
    GIT_CONFIG_GLOBAL="$heim/.gitconfig" CARGO_NET_OFFLINE=true)
if [ "$programm" = claude ]; then
    # Alle Modellnamen zeigen auf den einen Server; kein Netz außer Loopback. Der Schlüssel ist ein
    # Platzhalter (llama-server prüft keinen), es wird kein Anthropic-Konto benutzt.
    umgebung+=(ANTHROPIC_BASE_URL="http://127.0.0.1:$server_port" ANTHROPIC_AUTH_TOKEN=lokal
        ANTHROPIC_MODEL=k1 ANTHROPIC_DEFAULT_OPUS_MODEL=k1 ANTHROPIC_DEFAULT_SONNET_MODEL=k1
        ANTHROPIC_DEFAULT_HAIKU_MODEL=k1 ANTHROPIC_DEFAULT_FABLE_MODEL=k1
        CLAUDE_CODE_MAX_CONTEXT_TOKENS="$fenster" CLAUDE_CODE_MAX_OUTPUT_TOKENS="$ausgabe_max"
        CLAUDE_CODE_FILE_READ_MAX_OUTPUT_TOKENS="$lesen_max"
        ENABLE_TOOL_SEARCH=false CLAUDE_CODE_ATTRIBUTION_HEADER=0 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
        DISABLE_AUTOUPDATER=1 API_TIMEOUT_MS="$(( wanduhr_s * 1000 ))")
else
    umgebung+=(GOOSE_PROVIDER="$provider" GOOSE_MODE=auto
        GOOSE_TELEMETRY_OFF=1 GOOSE_DISABLE_KEYRING=1)
fi
if [ "$programm" = claude ]; then :
elif [ "$netz" = lokal ]; then
    umgebung+=(GOOSE_MODEL=k1 OPENAI_BASE_URL="http://127.0.0.1:$server_port/v1"
        OPENAI_TIMEOUT="$wanduhr_s" GOOSE_CONTEXT_LIMIT="$kontext")
else
    umgebung+=(GOOSE_MODEL="$modell")
fi
if [ -n "${K1_CARGO_HOME:-}" ]; then umgebung+=(CARGO_HOME="$basis/cargo"); fi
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

# VRAM: Grundwert vor dem Laden des Modells, dann Abtastung alle 500 ms bis zum Ende der
# Agentenphase. Spitze je GPU = größter Wert minus Grundwert.
if [ -n "$nvsmi" ]; then
    "$nvsmi" --query-gpu=index,memory.used --format=csv,noheader,nounits \
        >"$lauf/vram-grund.csv" 2>/dev/null || nvsmi=""
fi
if [ -n "$nvsmi" ]; then
    "$nvsmi" --query-gpu=index,memory.used --format=csv,noheader,nounits -lms 500 \
        >"$lauf/vram.csv" 2>/dev/null &
    vram_pid=$!
fi

# Modus lokal: Modellserver starten und warten, bis er bereit ist. Die Ladezeit zählt nicht zur
# Wanduhr des Agenten; sie steht in der Bemerkung.
server_bereit=1; ladezeit=""
if [ "$netz" = lokal ]; then
    sargs=(-m "$modell" --host 127.0.0.1 --port "$server_port" --alias k1 --no-webui
        --ctx-size "$kontext" --parallel 1 --seed "$wdh" "${server_args[@]}")
    printf '%q ' "$server_bin" "${sargs[@]}" >"$lauf/server.cmd"; echo >>"$lauf/server.cmd"
    sumgebung=(HOME=/tmp USER="$server_benutzer" PATH="$pfad" LANG=C.UTF-8)
    if [ -n "${K1_SERVER_LD_PATH:-}" ]; then sumgebung+=(LD_LIBRARY_PATH="$K1_SERVER_LD_PATH"); fi
    t0=$(date +%s.%N)
    isoliert "$server_benutzer" env -i "${sumgebung[@]}" "$server_bin" "${sargs[@]}" \
        </dev/null >"$lauf/server.log" 2>&1 &
    server_pid=$!
    server_bereit=0
    for ((i = 0; i < server_start_s; i++)); do
        code=$(ip netns exec "$netzns" curl -s -m 2 -o /dev/null -w '%{http_code}' \
            "http://127.0.0.1:$server_port/health" 2>/dev/null || true)
        if [ "$code" = 200 ]; then server_bereit=1; break; fi
        # Server beendet (nicht: noch nicht als K1_SERVER_BENUTZER sichtbar)
        kill -0 "$server_pid" 2>/dev/null || break
        sleep 1
    done
    ladezeit=$(awk -v a="$t0" -v e="$(date +%s.%N)" 'BEGIN {printf "%.1f", e - a}')
    if [ "$server_bereit" = 1 ]; then bemerkungen+=("Ladezeit Modellserver $ladezeit s")
    else bemerkungen+=("Modellserver nicht bereit nach $ladezeit s"); fi
fi

# Agentenphase. RAM-Spitze = größte Summe der RSS aller Prozesse des Agenten und, im Modus lokal,
# des Modellservers (Abtastung je Sekunde).
ram_benutzer=$agent
if [ "$netz" = lokal ]; then ram_benutzer="$agent,$server_benutzer"; fi
ram_kb=0; zeit_um=0; abbruch_ausgeloest=0
start=$(date +%s.%N); frist=$(( ${start%.*} + wanduhr_s ))
agent_lauf() { # <ausgabedatei> <abbruch-nummer|''> <eingabedatei> <argumente…>
    local datei=$1 halt=$2 eingabe=$3 pid rss jetzt
    shift 3
    if [ "$server_bereit" != 1 ]; then : >"$datei"; return 0; fi
    (cd "$repo" && isoliert "$agent" env -i "${umgebung[@]}" \
        "$agent_bin" "$@") <"$eingabe" >"$datei" 2>>"$lauf/$programm.err" &
    pid=$!
    while kill -0 "$pid" 2>/dev/null; do
        rss=$( (ps -u "$ram_benutzer" -o rss= 2>/dev/null || true) | awk '{s+=$1} END {print s+0}')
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

# Erster Teil und Fortsetzung je Programm. Claude Code liest den Auftrag von stdin; die Sitzung hat
# eine feste Kennung. Rechteabfragen sind wie bei GOOSE_MODE=auto aus (Isolation macht das Skript).
sitzung=00000000-0000-4000-8000-000000000001
claude_args=(-p --output-format stream-json --verbose --forward-subagent-text
    --dangerously-skip-permissions
    --tools="${werkzeuge:-}")
erster_teil() {
    if [ "$programm" = claude ]; then
        agent_lauf "$lauf/agent-1.jsonl" "$abbruch" "$lauf/auftrag.txt" "${claude_args[@]}" \
            --session-id "$sitzung" --max-turns "$max_turns"
    else
        agent_lauf "$lauf/agent-1.jsonl" "$abbruch" /dev/null run --output-format stream-json \
            --name k1 --max-turns "$max_turns" -i "$heim/auftrag.txt"
    fi
}
fortsetzung() { # <restliche züge>
    if [ "$programm" = claude ]; then
        agent_lauf "$lauf/agent-2.jsonl" "" /dev/null "${claude_args[@]}" \
            --resume "$sitzung" --max-turns "$1" "$FORTSETZEN"
    else
        agent_lauf "$lauf/agent-2.jsonl" "" /dev/null run --output-format stream-json \
            --name k1 --resume --max-turns "$1" -t "$FORTSETZEN"
    fi
}
erster_teil
dateien=("$lauf/agent-1.jsonl")
if [ -n "$abbruch" ]; then
    if [ "$abbruch_ausgeloest" = 1 ] && [ "$zeit_um" = 0 ]; then
        "$proxy" bench ausgabe --datei "$lauf/agent-1.jsonl" >"$lauf/agent-1.kennzahlen"
        rest=$(( max_turns - $(kennzahl antworten "$lauf/agent-1.kennzahlen") ))
        [ "$rest" -ge 1 ] || rest=1
        bemerkungen+=("Abbruch nach Schritt $abbruch, fortgesetzt mit --resume")
        fortsetzung "$rest"
        dateien+=("$lauf/agent-2.jsonl")
    else
        bemerkungen+=("Abbruch nach Schritt $abbruch nicht ausgelöst")
    fi
fi
ende=$(date +%s.%N)
wanduhr=$(awk -v a="$start" -v e="$ende" 'BEGIN {printf "%.1f", e - a}')
beenden "$agent"
vram_liste=""
if [ -n "$vram_pid" ]; then
    kill "$vram_pid" 2>/dev/null || true; wait "$vram_pid" 2>/dev/null || true; vram_pid=""
    # je GPU-Index: größter Wert minus Grundwert, in MB (nvidia-smi meldet MiB)
    vram_liste=$(awk -F', *' 'NR == FNR {g[$1] = $2; next}
        ($1 in g) && $2 ~ /^[0-9]+$/ {if (!($1 in m) || $2 > m[$1]) m[$1] = $2}
        END {n = 0; for (i in m) n++
             for (i = 0; n > 0; i++) if (i in m) {d = (m[i] - g[i]) * 1.048576; if (d < 0) d = 0
                 printf "%s%.1f", (s++ ? "," : ""), d; n--}}' \
        "$lauf/vram-grund.csv" "$lauf/vram.csv" 2>/dev/null || true)
fi
modellzeit=""; server_tokens=""
if [ "$netz" = lokal ]; then
    beenden "$server_benutzer"
    # Modellzeit = Summe aus Prompt- und Erzeugungszeit aller abgeschlossenen Anfragen (Serverlog).
    modellzeit=$(awk '/prompt eval time =/ {sub(/.*prompt eval time = */, ""); p += $1; next}
        /eval time =/ {sub(/.*eval time = */, ""); e += $1}
        END {if (p + e > 0) printf "%.1f", (p + e) / 1000}' "$lauf/server.log" 2>/dev/null || true)
    # Tokens laut Serverlog (k1_server_tokens), auch wenn Goose kein `complete` meldet.
    server_tokens=$(k1_server_tokens "$lauf/server.log" 2>/dev/null || true)
fi

cat "${dateien[@]}" >"$lauf/agent.jsonl"
"$proxy" bench ausgabe --datei "$lauf/agent.jsonl" >"$lauf/kennzahlen.txt"
antworten=$(kennzahl antworten "$lauf/kennzahlen.txt")
tokens_ein=$(kennzahl tokens_ein "$lauf/kennzahlen.txt")
tokens_aus=$(kennzahl tokens_aus "$lauf/kennzahlen.txt")
# Modus lokal: Tokens aus dem Serverlog (siehe oben); weicht Goose ab, steht sein Wert in der Bemerkung.
if [ -n "$server_tokens" ]; then
    read -r s_ein s_aus <<<"$server_tokens"
    if [ -n "$tokens_ein$tokens_aus" ] && [ "$tokens_ein/$tokens_aus" != "$s_ein/$s_aus" ]; then
        bemerkungen+=("Tokens laut $([ "$programm" = claude ] && echo "Claude Code" || echo Goose) ${tokens_ein:-leer}/${tokens_aus:-leer}")
    fi
    tokens_ein=$s_ein; tokens_aus=$s_aus
fi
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
if [ -n "${K1_KONFIG_SHA256:-}" ]; then bemerkungen+=("Konfiguration sha256:$K1_KONFIG_SHA256"); fi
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
if [ -n "$vram_liste" ]; then satz+=(--vram-spitze-mb "$vram_liste"); fi
if [ -n "$modellzeit" ]; then satz+=(--modellzeit-s "$modellzeit"); fi
if [ ${#bemerkungen[@]} -gt 0 ]; then
    satz+=(--bemerkung "$(IFS=';'; printf '%s' "${bemerkungen[*]}" | sed 's/;/; /g')")
fi
"$proxy" bench satz "${satz[@]}" >"$lauf/satz.json"
cat "$lauf/satz.json" >>"$ausgabe/protokolle/$konfig.jsonl"
echo "[$id/$wdh] $ergebnis (Wanduhr ${wanduhr} s, Antworten $antworten)"
