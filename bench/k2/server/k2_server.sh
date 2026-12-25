#!/usr/bin/env bash
# Modellserver der Messung K2 in der VM k1-bench (AP 4.K-b, K-V6a, D-K5 Variante B, ADR-029).
# Startet ein Mensch als root in einem eigenen Fenster; Ende mit Strg+C oder durch Schließen:
#
#   k2_server.sh <konfiguration.toml> <wiederholung> <ausgabe-ordner>
#
# <konfiguration.toml> ist die festgeschriebene Datei von K1 (Hash unten). Daraus kommen Modell,
# Kontext und Serverparameter; Seed = Wiederholung, ein Slot. Unterschied zu K1: ein Start je Block
# statt je Lauf (D-KB2).
#
# Isolation wie bei K1 (k1_lauf.sh): eigener Benutzer, Netz-Namensraum nur mit Loopback, Ordner mit
# fremden Daten leer, /tmp leer. Der Server lauscht dort auf einer Socket-Datei. Davor steht
# k2_relais.pl als anderer Benutzer im Netz der VM und nimmt nur auf 127.0.0.1 an; WSL reicht das an
# localhost unter Windows weiter. Der Schlüssel ist bei jedem Start neu und steht nur in diesem
# Fenster, nie in einer Datei oder Befehlszeile.
#
# Umgebung, nur für Tests: K2_SERVER_BENUTZER (Standard: k1modell), K2_SERVER_PORT (Standard: 8080),
# K2_SERVER_START_S (Frist bis zur Bereitschaft, Standard: 900).
set -euo pipefail
umask 077

fehler() { echo "k2_server: $*" >&2; exit 1; }
[ $# -eq 3 ] || fehler "Aufruf: k2_server.sh <konfiguration.toml> <wiederholung> <ausgabe-ordner>"
[ "$(id -u)" = 0 ] || fehler "nur als root"
kdatei=$1; wdh=$2; ausgabe=$3
hier=$(cd "$(dirname "$0")" && pwd)
benutzer=${K2_SERVER_BENUTZER:-k1modell}
port=${K2_SERVER_PORT:-8080}
start_s=${K2_SERVER_START_S:-900}
verdecken="/home /root /mnt /media /srv"
K1_SHA256=d774f90be512dc0d729ab5f7e0c0cbacdb41ae3d6e9d9057f75fe6bc87d4be80

# Prüfung der Serverargumente: dieselbe wie bei K1 (in der VM /opt/k1/ablauf, sonst bench/ablauf)
ablauf="$hier/../ablauf"
[ -f "$ablauf/k1_server.sh" ] || ablauf="$hier/../../ablauf"
# shellcheck source=../../ablauf/k1_server.sh
. "$ablauf/k1_server.sh"

[[ "$wdh" =~ ^[1-9]$ ]] || fehler "Wiederholung: 1 bis 9"
[[ "$port$start_s" =~ ^[0-9]+$ ]] || fehler "Port und Frist müssen Zahlen sein"
[ -f "$kdatei" ] || fehler "$kdatei fehlt"
wert() { sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" "$kdatei" | head -n1; }
konfig=$(wert konfiguration); modell=$(wert modell); server_bin=$(wert server_bin)
kontext=$(wert kontext); ld=$(wert server_ld_path)
read -r -a server_args <<<"$(wert server_args)"
khash=$(sha256sum "$kdatei" | cut -d' ' -f1)
case "$konfig" in
    K1) [ "$khash" = "$K1_SHA256" ] || fehler "$kdatei ist nicht die festgeschriebene Konfiguration K1";;
    TROCKEN*) ;;
    *) fehler "Konfiguration $konfig: nur K1 oder TROCKEN*";;
esac
if [ -z "$modell" ] || [ -z "$server_bin" ] || [ -z "$kontext" ]; then fehler "Konfiguration unvollständig"; fi
grund=$(k1_server_args_pruefen "${server_args[@]}") || fehler "server_args: $grund"
uid=$(id -u "$benutzer" 2>/dev/null) || fehler "Benutzer $benutzer fehlt"
gid=$(id -g "$benutzer")
if [ "$uid" = 0 ] || [ "$uid" = "$(id -u nobody)" ]; then fehler "$benutzer: eigener Benutzer nötig"; fi

# Nur ein Modellserver gleichzeitig, auch neben K1
exec 9>/run/k2-server.lock
flock -n 9 || fehler "ein Modellserver läuft schon"
# Zombies, die noch niemand abgeholt hat, zählen nicht
laufende() { (ps -u "$benutzer" -o stat= 2>/dev/null || true) | grep -qv '^Z'; }
if laufende; then fehler "Prozesse von $benutzer laufen schon"; fi
lauscher() { ss -H -ltn "sport = :$port" | awk '{print $4}'; }
[ -z "$(lauscher)" ] || fehler "Port $port ist belegt: $(lauscher | tr '\n' ' ')"

echo "Prüfe das Modell (SHA-256) ..."
[ "$(sha256sum "$modell" | cut -d' ' -f1)" = "$(wert modell_sha256)" ] || fehler "$modell: anderer SHA-256"

mkdir -p "$ausgabe"
lauf="$ausgabe/$(date -u +%Y%m%dT%H%M%SZ)-w$wdh"
mkdir "$lauf" || fehler "$lauf existiert schon"
netzns="k2-$$"
ordner=$(mktemp -d /run/k2-server.XXXXXX)
socket="$ordner/modell.sock"
aufraeumen() {
    trap '' INT TERM HUP
    exec 2>/dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        pkill -KILL -f -- "k2_relais.pl $port $socket" || true
        pkill -KILL -u "$benutzer" || true
        laufende || break
        sleep 0.5
    done
    wait || true
    ip netns del "$netzns" || true
    rm -rf -- "$ordner"
}
trap aufraeumen EXIT
trap 'echo "Modellserver beendet."; exit 130' INT TERM HUP
chown "$uid:$gid" "$ordner"; chmod 750 "$ordner"
ip netns add "$netzns"
ip netns exec "$netzns" ip link set lo up

# Server: Der Schlüssel kommt über die Standardeingabe in seine Umgebung
sargs=(-m "$modell" --host "$socket" --port "$port" --alias k1 --no-webui
    --ctx-size "$kontext" --parallel 1 --seed "$wdh" "${server_args[@]}")
{ printf '%q ' "$server_bin" "${sargs[@]}"; echo; } >"$lauf/server.cmd"
# Zeitstempel in server.log für die Diagnose (AP 4.L); an den Startoptionen ändert das nichts
umgebung=(HOME=/tmp USER="$benutzer" PATH=/usr/local/bin:/usr/bin:/bin LANG=C.UTF-8
    LLAMA_LOG_PREFIX=1 LLAMA_LOG_TIMESTAMPS=1)
if [ -n "$ld" ]; then umgebung+=(LD_LIBRARY_PATH="$ld"); fi
schluessel=$(od -An -tx1 -N24 /dev/urandom | tr -d ' \n')
t0=$(date +%s)
printf '%s\n' "$schluessel" | K2_VERDECKEN="$verdecken" ip netns exec "$netzns" \
    unshare -m --propagation private /bin/sh -c '
        set -e
        for d in $K2_VERDECKEN; do
            if [ -d "$d" ]; then mount -t tmpfs -o ro,size=64k,mode=755 k2leer "$d"; fi
        done
        mount -t tmpfs -o size=8g,mode=1777 k2tmp /tmp
        b=$1; shift
        exec runuser -u "$b" -- "$@"' sh "$benutzer" env -i "${umgebung[@]}" /bin/sh -c '
        IFS= read -r LLAMA_API_KEY; export LLAMA_API_KEY; umask 007
        exec "$@" </dev/null' sh "$server_bin" "${sargs[@]}" >"$lauf/server.log" 2>&1 &
server_pid=$!

holen() { # <curl-argumente…>: mit Schlüssel, nie auf der Befehlszeile
    printf 'header = "Authorization: Bearer %s"\n' "$schluessel" | curl --noproxy '*' -s -m 5 -K - "$@"
}
status() { curl --noproxy '*' -s -m 5 -o /dev/null -w '%{http_code}' "$@" || true; }
echo "Starte den Modellserver (Seed $wdh) ..."
bereit=0
for ((i = 0; i < start_s; i++)); do
    if [ "$(status --unix-socket "$socket" http://localhost/health)" = 200 ]; then bereit=1; break; fi
    kill -0 "$server_pid" 2>/dev/null || break
    sleep 1
done
[ "$bereit" = 1 ] || fehler "Modellserver nicht bereit nach $(($(date +%s) - t0)) s, siehe $lauf/server.log"
ladezeit=$(($(date +%s) - t0))

# Der Server ist der erwartete, eingesperrt und ohne Schlüssel verschlossen
props=$(holen --unix-socket "$socket" http://localhost/props)
for soll in "\"seed\":$wdh," "\"n_ctx\":$kontext}" '"total_slots":1,' '"model_alias":"k1"' "\"model_path\":\"$modell\""; do
    grep -qF -- "$soll" <<<"$props" || fehler "Modellserver meldet nicht $soll"
done
netze=$(ip netns exec "$netzns" ls /sys/class/net | tr '\n' ' ')
[ "$netze" = "lo " ] || fehler "Isolation verletzt: Netzgeräte $netze"
soll=$(stat -Lc %i "/run/netns/$netzns"); geprueft=0
for p in $(pgrep -u "$benutzer"); do
    ist=$(stat -Lc %i "/proc/$p/ns/net" 2>/dev/null) || continue # inzwischen beendet
    [ "$ist" = "$soll" ] || fehler "Isolation verletzt: Prozess $p in einem anderen Netz"
    geprueft=1
done
[ "$geprueft" = 1 ] || fehler "kein Prozess von $benutzer gefunden"
[ "$(status --unix-socket "$socket" http://localhost/props)" = 401 ] || fehler "Server antwortet ohne Schlüssel"

# Weiterleiter: Benutzer nobody mit der Gruppe des Servers, nur für dessen Socket-Datei. Ein anderer
# Benutzer als der Server, damit dieser ihn nicht übernehmen kann.
setpriv --reuid=nobody --regid="$gid" --clear-groups --no-new-privs env -i PATH=/usr/bin:/bin \
    perl "$hier/k2_relais.pl" "$port" "$socket" </dev/null >"$lauf/relais.log" 2>&1 &
relais_pid=$!
for ((i = 0; i < 50; i++)); do
    [ -z "$(lauscher)" ] || break
    sleep 0.1
done
[ "$(lauscher)" = "127.0.0.1:$port" ] || fehler "Weiterleiter lauscht auf: $(lauscher | tr '\n' ' ')"
[ "$(status "http://127.0.0.1:$port/props")" = 401 ] || fehler "Weg ohne Schlüssel nicht verschlossen"
[ "$(holen -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/props")" = 200 ] || fehler "Weg mit Schlüssel nicht offen"

{
    echo "konfiguration=$konfig"; echo "konfiguration_sha256=$khash"
    echo "server_sha256=$(sha256sum "$server_bin" | cut -d' ' -f1)"
    echo "seed=$wdh"; echo "ladezeit_s=$ladezeit"; echo "bereit=$(date -u +%FT%TZ)"
} >"$lauf/angaben.txt"
echo
echo "Modellserver bereit: http://127.0.0.1:$port, Seed $wdh, Kontext $kontext, geladen in $ladezeit s"
echo "Schlüssel (nur hier, gilt bis zum Ende dieses Fensters):"
echo "$schluessel"
echo "Fenster offen lassen. Ende mit Strg+C."
wait -n "$server_pid" "$relais_pid" || true
if kill -0 "$server_pid" 2>/dev/null; then fehler "Weiterleiter beendet, siehe $lauf/relais.log"; fi
fehler "Modellserver beendet, siehe $lauf/server.log"
