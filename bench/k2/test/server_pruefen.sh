#!/usr/bin/env bash
# Prüft k2_server.sh und k2_relais.pl mit einem Skript-Server statt eines Modells (AP 4.K-b, K-V6a).
# Nur in einer Wegwerf-Umgebung, nur Linux, als root. Legt den Benutzer k2pruefmodell an.
#
#   server_pruefen.sh
#
# Umgebung: PROXY_GOOSE_BIN (optional): zusätzlich `proxy-goose profil pruefen` über den Weiterleiter.
# Braucht perl, curl, iproute2, util-linux, procps.
set -euo pipefail

[ "$(id -u)" = 0 ] || { echo "nur als root" >&2; exit 1; }
hier=$(cd "$(dirname "$0")" && pwd)
arbeit=$(mktemp -d /var/tmp/k2-server-test.XXXXXX); chmod 755 "$arbeit"
export K2_SERVER_BENUTZER=k2pruefmodell K2_SERVER_PORT=18473 K2_SERVER_START_S=20
id "$K2_SERVER_BENUTZER" >/dev/null 2>&1 \
    || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$K2_SERVER_BENUTZER"
url="http://127.0.0.1:$K2_SERVER_PORT"
pid=""
ende() { if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi; rm -rf "$arbeit"; }
trap ende EXIT
rot() { echo "FEHLER $*" >&2; cat "$arbeit"/aus.txt "$arbeit"/err.txt >&2 2>/dev/null || true; exit 1; }
ok() { echo "$* ok"; }

# Aufbau wie in der VM: k2/ neben ablauf/, für andere Benutzer lesbar
mkdir -p "$arbeit/k2" "$arbeit/ablauf"
cp "$hier/../server/k2_server.sh" "$hier/../server/k2_relais.pl" "$hier/skript_server.pl" "$arbeit/k2/"
cp "$hier/../../ablauf/k1_server.sh" "$arbeit/ablauf/"
chmod -R go+rX "$arbeit"; chmod 755 "$arbeit"/k2/*
echo "kein Modell" >"$arbeit/modell.gguf"; chmod 644 "$arbeit/modell.gguf"
konfig() { # <datei> <konfiguration> <modell> [server_args]
    cat >"$1" <<TOML
konfiguration = "$2"
modell = "$3"
modell_sha256 = "$(sha256sum "$arbeit/modell.gguf" | cut -d' ' -f1)"
server_bin = "$arbeit/k2/skript_server.pl"
server_ld_path = "/opt/k1/lib"
server_args = "${4:---temp 0.7}"
kontext = "32768"
TOML
}
konfig "$arbeit/gut.toml" TROCKEN-SERVER "$arbeit/modell.gguf"
server="$arbeit/k2/k2_server.sh"
status() { curl --noproxy '*' -s -m 5 -o /dev/null -w '%{http_code}' "$@" || true; }
mit() { printf 'header = "Authorization: Bearer %s"\n' "$schluessel" | curl --noproxy '*' -s -m 20 -K - "$@"; }
starten() { # <konfiguration> <wiederholung>; danach steht $schluessel
    "$server" "$1" "$2" "$arbeit/ausgabe" >"$arbeit/aus.txt" 2>"$arbeit/err.txt" &
    pid=$!
    for ((i = 0; i < 200; i++)); do
        if grep -q "Ende mit Strg+C" "$arbeit/aus.txt"; then break; fi
        kill -0 "$pid" 2>/dev/null || rot "Start: beendet"
        sleep 0.1
    done
    schluessel=$(grep -xE '[0-9a-f]{48}' "$arbeit/aus.txt") || rot "kein Schlüssel angezeigt"
}
beendet() { # <was>: wartet höchstens 20 s auf das Ende von k2_server.sh, danach steht der Exit in $code
    for ((i = 0; i < 200; i++)); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$pid" 2>/dev/null; then pkill -KILL -P "$pid" || true; kill -KILL "$pid"; rot "$1: läuft nach 20 s noch"; fi
    code=0; wait "$pid" || code=$?
    pid=""
}
# Nach jedem Ende: keine Prozesse, kein Netz-Namensraum, kein Port, keine Socket-Datei
sauber() {
    ! (ps -u "$K2_SERVER_BENUTZER" -o stat= || true) | grep -qv '^Z' || rot "$1: Serverprozesse laufen noch"
    ! pgrep -f "k2_relais.pl $K2_SERVER_PORT" >/dev/null || rot "$1: Weiterleiter läuft noch"
    ! ip netns list | grep -q '^k2-' || rot "$1: Netz-Namensraum noch da"
    [ -z "$(ss -H -ltn "sport = :$K2_SERVER_PORT")" ] || rot "$1: Port noch offen"
    [ -z "$(find /run -maxdepth 1 -name 'k2-server.??????')" ] || rot "$1: Ordner in /run noch da"
}
ablehnen() { # <text> <argumente…>: lehnt ab, bevor etwas läuft
    local text=$1; shift
    if timeout 60 "$server" "$@" >"$arbeit/aus.txt" 2>"$arbeit/err.txt"; then rot "nicht abgelehnt: $text"; fi
    grep -qF -- "$text" "$arbeit/err.txt" || rot "andere Meldung als: $text"
    ! grep -qxE '[0-9a-f]{48}' "$arbeit/aus.txt" || rot "Schlüssel trotz Ablehnung: $text"
}

# KS-1: Angaben, die abgelehnt werden
sed 's/^konfiguration = .*/konfiguration = "K1"/' "$arbeit/gut.toml" >"$arbeit/k1.toml"
ablehnen "nicht die festgeschriebene Konfiguration K1" "$arbeit/k1.toml" 1 "$arbeit/ausgabe"
konfig "$arbeit/name.toml" PROBE "$arbeit/modell.gguf"
ablehnen "nur K1 oder TROCKEN" "$arbeit/name.toml" 1 "$arbeit/ausgabe"
konfig "$arbeit/args.toml" TROCKEN-SERVER "$arbeit/modell.gguf" "--tools all"
ablehnen "nicht erlaubt" "$arbeit/args.toml" 1 "$arbeit/ausgabe"
konfig "$arbeit/host.toml" TROCKEN-SERVER "$arbeit/modell.gguf" "--host=0.0.0.0"
ablehnen "setzt das Skript selbst" "$arbeit/host.toml" 1 "$arbeit/ausgabe"
for w in 0 10 x ""; do ablehnen "Wiederholung: 1 bis 9" "$arbeit/gut.toml" "$w" "$arbeit/ausgabe"; done
echo "anderes Modell" >"$arbeit/fremd.gguf"
konfig "$arbeit/hash.toml" TROCKEN-SERVER "$arbeit/fremd.gguf"
ablehnen "anderer SHA-256" "$arbeit/hash.toml" 1 "$arbeit/ausgabe"
K2_SERVER_BENUTZER=root ablehnen "eigener Benutzer" "$arbeit/gut.toml" 1 "$arbeit/ausgabe"
K2_SERVER_BENUTZER=nobody ablehnen "eigener Benutzer" "$arbeit/gut.toml" 1 "$arbeit/ausgabe"
perl -MIO::Socket::INET -e 'my $l = IO::Socket::INET->new(LocalAddr => "127.0.0.1", LocalPort => $ARGV[0],
    Listen => 1, ReuseAddr => 1) or die; sleep 60' "$K2_SERVER_PORT" & belegt=$!
sleep 0.5
ablehnen "ist belegt" "$arbeit/gut.toml" 1 "$arbeit/ausgabe"
kill "$belegt"; wait "$belegt" 2>/dev/null || true
sauber KS-1
[ ! -e "$arbeit/ausgabe" ] || rot "KS-1: Ausgabe trotz Ablehnung"
ok "KS-1: falsche Angaben, fremdes Modell und belegter Port abgelehnt"

# KS-2: Start, Schlüssel
starten "$arbeit/gut.toml" 2
[ "$(status "$url/health")" = 200 ] || rot "health"
[ "$(status "$url/props")" = 401 ] || rot "props ohne Schlüssel"
[ "$(status -H 'Authorization: Bearer falsch' "$url/props")" = 401 ] || rot "props mit falschem Schlüssel"
mit "$url/props" | grep -qF '"seed":2,' || rot "Seed"
! grep -rqF "$schluessel" "$arbeit/ausgabe" /run/k2-server.* 2>/dev/null || rot "Schlüssel in einer Datei"
for p in /proc/[0-9]*; do
    if { tr '\0' '\n' <"$p/cmdline"; } 2>/dev/null | grep -qF "$schluessel"; then rot "Schlüssel auf einer Befehlszeile"; fi
done
lauf=$(echo "$arbeit"/ausgabe/*-w2)
grep -qx "seed=2" "$lauf/angaben.txt" || rot "angaben.txt"
grep -qF -- "--ctx-size 32768 --parallel 1 --seed 2 --temp 0.7" "$lauf/server.cmd" || rot "server.cmd"
ok "KS-2: neuer Schlüssel, nur angezeigt; ohne ihn kein Zugang"

# KS-3: eingesperrt wie bei K1, Weg nur auf 127.0.0.1, zwei verschiedene Benutzer
wer=$(curl --noproxy '*' -s -m 5 "$url/wer")
[ "$wer" = "uid=$(id -u "$K2_SERVER_BENUTZER") netze=lo vm=zu leer=/home,/root,/tmp" ] || rot "Server: $wer"
[ "$(ss -H -ltn "sport = :$K2_SERVER_PORT" | awk '{print $4}')" = "127.0.0.1:$K2_SERVER_PORT" ] || rot "Adresse"
for ip in $(hostname -I); do
    case $ip in *:*) continue;; esac
    [ "$(status "http://$ip:$K2_SERVER_PORT/health")" = 000 ] || rot "über $ip erreichbar"
done
rpid=$(pgrep -o -f "k2_relais.pl $K2_SERVER_PORT")
[ "$(ps -o user= -p "$rpid" | tr -d ' ')" = nobody ] || rot "Benutzer des Weiterleiters"
grep -q '^NoNewPrivs:[[:space:]]*1' "/proc/$rpid/status" || rot "NoNewPrivs"
socket=$(echo /run/k2-server.*/modell.sock)
! runuser -u nobody -- curl -s -m 2 --unix-socket "$socket" http://localhost/health >/dev/null || rot "Socket für andere offen"
ok "KS-3: Server ohne Netz, Weiterleiter nur auf 127.0.0.1 unter eigenem Benutzer"

# KS-4: Weiterleiter unverändert, im Strom, mehrere Verbindungen zugleich
head -c 3000000 /dev/urandom >"$arbeit/daten"
pids=()
for n in 1 2 3 4; do mit --data-binary "@$arbeit/daten" -o "$arbeit/echo-$n" "$url/echo" & pids+=("$!"); done
for p in "${pids[@]}"; do wait "$p" || rot "echo"; done
for n in 1 2 3 4; do cmp "$arbeit/daten" "$arbeit/echo-$n" || rot "Inhalt verändert"; done
strom=$(curl --noproxy '*' -s -N -m 10 "$url/langsam" | perl -MTime::HiRes=time -ne \
    'BEGIN { $| = 1 } push @t, time; END { printf "%d %d\n", scalar @t, ($t[-1] - $t[0]) * 1000 }')
read -r teile ms <<<"$strom"
if [ "$teile" != 5 ] || [ "$ms" -lt 900 ]; then rot "Strom gestaut: $strom"; fi
curl --noproxy '*' -s -N -m 10 "$url/langsam" >/dev/null & langsam=$!
sleep 0.3
[ "$(curl --noproxy '*' -s -m 0.8 -o /dev/null -w '%{http_code}' "$url/health" || true)" = 200 ] \
    || rot "zweite Verbindung wartet auf die erste"
wait "$langsam" || rot "erste Verbindung abgebrochen"
ok "KS-4: 3 MB viermal zugleich gleich, Antwort im Strom, zweite Verbindung daneben"

if [ -n "${PROXY_GOOSE_BIN:-}" ]; then
    sed -e "s|^url = .*|url = \"$url\"|" -e "s|^modell_datei = .*|modell_datei = \"$arbeit/modell.gguf\"|" \
        "$hier/../../../crates/proxy-models/beispiel/profile.toml" >"$arbeit/profile.toml"
    pruefen() { PROXY_MODELL_SCHLUESSEL=$1 "$PROXY_GOOSE_BIN" profil pruefen --profile "$arbeit/profile.toml" --profil tief; }
    pruefen "$schluessel" >"$arbeit/aus.txt" 2>"$arbeit/err.txt" || rot "profil pruefen"
    grep -q '"seed": 2' "$arbeit/aus.txt" || rot "profil pruefen: Seed"
    if pruefen falsch >"$arbeit/aus.txt" 2>"$arbeit/err.txt"; then rot "profil pruefen mit falschem Schlüssel"; fi
    grep -q "API key rejected" "$arbeit/aus.txt" || rot "profil pruefen: Meldung"
    ok "KS-5: proxy-goose profil pruefen über den Weiterleiter"
fi

# KS-6: ein zweiter Start, dann jedes Ende räumt auf
ablehnen "läuft schon" "$arbeit/gut.toml" 1 "$arbeit/ausgabe"
[ "$(status "$url/health")" = 200 ] || rot "erster Server nach dem zweiten Start weg"
erster=$schluessel
for signal in TERM HUP; do
    kill "-$signal" "$pid"; beendet "$signal"
    [ "$code" = 130 ] || rot "$signal: Exit $code"
    sauber "$signal"
    starten "$arbeit/gut.toml" 1
    [ "$schluessel" != "$erster" ] || rot "gleicher Schlüssel nach neuem Start"
done
mit "$url/ende" >/dev/null || true
beendet "Ende des Servers"; [ "$code" = 1 ] || rot "Ende des Servers: Exit $code"
grep -q "Modellserver beendet, siehe" "$arbeit/err.txt" || rot "Meldung nach dem Ende des Servers"
sauber "Ende des Servers"
starten "$arbeit/gut.toml" 1
pkill -KILL -f "k2_relais.pl $K2_SERVER_PORT"
beendet "Ende des Weiterleiters"; [ "$code" = 1 ] || rot "Ende des Weiterleiters: Exit $code"
grep -q "Weiterleiter beendet, siehe" "$arbeit/err.txt" || rot "Meldung nach dem Ende des Weiterleiters"
sauber "Ende des Weiterleiters"
ok "KS-6: nur ein Server; nach jedem Ende bleibt nichts übrig"

# KS-7: Ein Server, der etwas anderes meldet oder keinen Schlüssel verlangt, wird nicht angeboten
for fall in anderer-seed ohne-schluessel; do
    cp "$arbeit/modell.gguf" "$arbeit/$fall.gguf"; chmod 644 "$arbeit/$fall.gguf"
    konfig "$arbeit/$fall.toml" TROCKEN-SERVER "$arbeit/$fall.gguf"
done
ablehnen 'meldet nicht "seed":1,' "$arbeit/anderer-seed.toml" 1 "$arbeit/ausgabe"
ablehnen "antwortet ohne Schlüssel" "$arbeit/ohne-schluessel.toml" 1 "$arbeit/ausgabe"
sauber KS-7
ok "KS-7: anderer Seed oder Server ohne Schlüssel, kein Weg nach außen"
echo "KS-ENDE ok"
