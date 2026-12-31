#!/usr/bin/env bash
# Vorprüfung auf der GPU vor dem Messlauf 4.D-6 (Entscheidung D6-6). KEINE Messung:
#   1. GPUs, Treiber und VRAM sichtbar (nvidia-smi);
#   2. Ladetest: llama-server mit den Argumenten der Konfiguration im Netz-Namensraum nur mit
#      Loopback, VRAM je GPU nach dem Laden, eine Anfrage mit Werkzeug (Werkzeugaufruf erkannt?)
#      und eine kurze Anfrage (Token je Sekunde);
#   3. Funktionsprobe A01, D01, E01 mit k1_serie.sh unter der Konfiguration PROBE-GPU (abgeleitet,
#      sonst gleich); Sätze nur in protokolle/PROBE-GPU.jsonl, nie in den K1-Protokollen;
#   4. proxy bench auswerten über die Probesätze.
# In der Distribution k1-bench als root:
#   k1_vorpruefung.sh <paket> <klone> <ausgabe> <konfiguration.toml>
set -euo pipefail

fehler() { echo "k1_vorpruefung: $*" >&2; exit 1; }
[ $# -eq 4 ] || fehler "Aufruf: k1_vorpruefung.sh <paket> <klone> <ausgabe> <konfiguration.toml>"
[ "$(id -u)" = 0 ] || fehler "nur als root"
paket=$1; klone=$2; ausgabe=$3; kdatei=$4
hier=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=k1_server.sh
. "$hier/k1_server.sh"
wert() { sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" "$kdatei" | head -n1; }
modell=$(wert modell); server_bin=$(wert server_bin); kontext=$(wert kontext)
ld=$(wert server_ld_path); proxy=$(wert proxy_bin); programm=$(wert programm)
read -r -a sargs <<<"$(wert server_args)"
[ -n "$modell" ] && [ -n "$server_bin" ] && [ -n "$kontext" ] || fehler "Konfiguration unvollständig"
grund=$(k1_server_args_pruefen "${sargs[@]}") || fehler "server_args: $grund"
nvsmi=$(command -v nvidia-smi || true)
if [ -z "$nvsmi" ] && [ -x /usr/lib/wsl/lib/nvidia-smi ]; then nvsmi=/usr/lib/wsl/lib/nvidia-smi; fi
[ -n "$nvsmi" ] || fehler "nvidia-smi nicht gefunden"

v="$ausgabe/vorpruefung"; mkdir -p "$v"; chmod 700 "$ausgabe"
log="$v/vorpruefung.log"
notiz() { echo "$(date -u +%FT%TZ) $*" | tee -a "$log"; }

# 1. GPUs
"$nvsmi" -L | tee "$v/gpu.txt" | tee -a "$log"
"$nvsmi" --query-gpu=index,name,driver_version,memory.total,memory.used --format=csv \
    | tee -a "$v/gpu.txt" | tee -a "$log"

# 2. Ladetest
if ! runuser -u k1modell -- test -r "$modell"; then
    notiz "Ladetest abgebrochen: Modelldatei $modell fehlt oder ist für k1modell nicht lesbar"
    fehler "Modelldatei $modell fehlt oder ist für k1modell nicht lesbar"
fi
ns="k1-vp-$$"; ip netns add "$ns"; ip netns exec "$ns" ip link set lo up
weg() { pkill -KILL -u k1modell 2>/dev/null || true; ip netns del "$ns" 2>/dev/null || true; }
trap weg EXIT
"$nvsmi" --query-gpu=index,memory.used --format=csv,noheader,nounits >"$v/vram-grund.csv"
notiz "Ladetest: starte llama-server"
t0=$(date +%s)
ip netns exec "$ns" runuser -u k1modell -- env -i PATH=/usr/bin:/bin HOME=/tmp \
    LD_LIBRARY_PATH="$ld" "$server_bin" -m "$modell" --host 127.0.0.1 --port 8080 --alias k1 \
    --no-webui --ctx-size "$kontext" --parallel 1 --seed 1 "${sargs[@]}" \
    </dev/null >"$v/server.log" 2>&1 &
spid=$!
bereit=0
for ((i = 0; i < 900; i++)); do
    code=$(ip netns exec "$ns" curl -s -m 2 -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/health || true)
    if [ "$code" = 200 ]; then bereit=1; break; fi
    kill -0 "$spid" 2>/dev/null || break
    sleep 1
done
if [ "$bereit" != 1 ]; then
    if kill -0 "$spid" 2>/dev/null; then grund="nicht bereit nach $(( $(date +%s) - t0 )) s"
    else grund="Server beendet nach $(( $(date +%s) - t0 )) s"; fi
    notiz "Ladetest abgebrochen: $grund; letzte Zeilen von server.log:"
    tail -n 30 "$v/server.log" | sed 's/^/    /' | tee -a "$log" >&2
    fehler "Ladetest abgebrochen: $grund (siehe $v/server.log)"
fi
notiz "Ladetest: bereit nach $(( $(date +%s) - t0 )) s"
"$nvsmi" --query-gpu=index,memory.used,memory.total --format=csv,noheader,nounits >"$v/vram-geladen.csv"
notiz "VRAM nach dem Laden (Index, belegt MiB, gesamt MiB): $(tr '\n' ' ' <"$v/vram-geladen.csv")"
anfrage() { # <datei> <json>
    ip netns exec "$ns" curl -s -m 900 -H 'Content-Type: application/json' \
        -d "$2" http://127.0.0.1:8080/v1/chat/completions >"$1"
}
anfrage "$v/antwort-werkzeug.json" '{"model":"k1","messages":[{"role":"user","content":"Lies die Datei README.md mit dem Werkzeug."}],"tools":[{"type":"function","function":{"name":"datei_lesen","description":"Liest eine Datei","parameters":{"type":"object","properties":{"pfad":{"type":"string"}},"required":["pfad"]}}}]}'
if grep -q '"tool_calls"' "$v/antwort-werkzeug.json" && grep -q 'datei_lesen' "$v/antwort-werkzeug.json"; then
    notiz "Werkzeugaufruf: erkannt"
else
    notiz "Werkzeugaufruf: NICHT erkannt (siehe antwort-werkzeug.json)"
fi
anfrage "$v/antwort-kurz.json" '{"model":"k1","messages":[{"role":"user","content":"Zähle von 1 bis 50, durch Kommas getrennt."}]}'
# Claude Code spricht nicht /v1/chat/completions, sondern die Messages-API.
if [ "$programm" = claude ]; then
    ip netns exec "$ns" curl -s -m 900 -H 'Content-Type: application/json' \
        -d '{"model":"k1","max_tokens":512,"system":"Du nutzt Werkzeuge.","messages":[{"role":"user","content":"Lies die Datei README.md mit dem Werkzeug."},{"role":"system","content":"Arbeitsordner: /tmp"}],"tools":[{"name":"datei_lesen","description":"Liest eine Datei","input_schema":{"type":"object","properties":{"pfad":{"type":"string"}},"required":["pfad"]}}]}' \
        http://127.0.0.1:8080/v1/messages >"$v/antwort-messages.json"
    if grep -q '"tool_use"' "$v/antwort-messages.json" && grep -q 'datei_lesen' "$v/antwort-messages.json"; then
        notiz "Werkzeugaufruf über /v1/messages: erkannt"
    else
        notiz "Werkzeugaufruf über /v1/messages: NICHT erkannt (siehe antwort-messages.json)"
    fi
fi
notiz "Zeiten der kurzen Anfrage: $(grep -o '"timings":{[^}]*}' "$v/antwort-kurz.json" || echo fehlt)"
weg; trap - EXIT
"$nvsmi" --query-gpu=index,memory.used --format=csv,noheader,nounits >"$v/vram-danach.csv"

if [ "${K1_VP_NUR_LADETEST:-0}" = 1 ]; then notiz "nur Ladetest (Test des Skripts)"; exit 0; fi

# 3. Funktionsprobe unter PROBE-GPU
probe="$v/PROBE-GPU.toml"
sed 's/^konfiguration = ".*"$/konfiguration = "PROBE-GPU"/' "$kdatei" >"$probe"
grep -q '^konfiguration = "PROBE-GPU"$' "$probe" || fehler "abgeleitete Konfiguration fehlerhaft"
notiz "Funktionsprobe A01, D01, E01 (PROBE-GPU, keine Messung)"
K1_BEMERKUNG="Vorprüfung ${programm:-4.D-6}, keine Messung" "$hier/k1_serie.sh" "$paket" "$klone" "$ausgabe" \
    "$probe" 1 A01 D01 E01 || notiz "Funktionsprobe mit Fehler beendet"

# 4. Auswertung der Probesätze
mkdir -p "$v/protokolle"
cp "$ausgabe/protokolle/PROBE-GPU.jsonl" "$v/protokolle/" 2>/dev/null || true
"${proxy:-proxy}" bench auswerten --paket "$paket" --protokolle "$v/protokolle" >"$v/auswertung.json" \
    && notiz "bench auswerten: Exit 0" || notiz "bench auswerten: Fehler"
notiz "Vorprüfung beendet; Ergebnisse in $v und $ausgabe/PROBE-GPU"
