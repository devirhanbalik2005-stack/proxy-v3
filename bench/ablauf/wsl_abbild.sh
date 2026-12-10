#!/usr/bin/env bash
# Baut das Wurzeldateisystem der WSL2-Distribution k1-bench für AP 4.D-6 (Entscheidung D6-2):
# Ubuntu 24.04 (debootstrap aus dem Ubuntu-Archiv), Werkzeuge für die Prüfsätze, Benutzer
# k1agent/k1pruef/k1modell, Härtung in /etc/wsl.conf, alles unter /opt/k1. Ohne Modelldatei.
# Läuft in der Cloud-Umgebung als root, nie auf dem Zielrechner.
#
#   wsl_abbild.sh <arbeitsordner> <abbild.tar.gz>
#
# Umgebung (Pflicht): GOOSE_BIN, PROXY_BIN, SERVER_BIN (llama-server), RUST_DIR (Toolchain mit
# bin/cargo), CARGO_DIR (CARGO_HOME mit registry/ für Offline-Builds), PAKET (eingefroren),
# KLONE (Ordner mit clib/ und proxy-v3/). Optional: SERVER_LIB (Ordner mit Bibliotheken für
# llama-server, z. B. CUDA-Laufzeit), UBUNTU_SPIEGEL.
set -euo pipefail

fehler() { echo "wsl_abbild: $*" >&2; exit 1; }
[ $# -eq 2 ] || fehler "Aufruf: wsl_abbild.sh <arbeitsordner> <abbild.tar.gz>"
[ "$(id -u)" = 0 ] || fehler "nur als root"
arbeit=$1; ziel=$2
for v in GOOSE_BIN PROXY_BIN SERVER_BIN RUST_DIR CARGO_DIR PAKET KLONE; do
    [ -n "${!v:-}" ] || fehler "$v fehlt"
done
[ -x "$RUST_DIR/bin/cargo" ] || fehler "RUST_DIR ohne bin/cargo"
[ -d "$CARGO_DIR/registry" ] || fehler "CARGO_DIR ohne registry/"
[ -f "$PAKET/MANIFEST.sha256" ] || fehler "Paket nicht eingefroren"
for r in clib proxy-v3; do [ -d "$KLONE/$r/.git" ] || fehler "Klon $r fehlt"; done
hier=$(cd "$(dirname "$0")" && pwd)
spiegel=${UBUNTU_SPIEGEL:-http://archive.ubuntu.com/ubuntu}

wurzel="$arbeit/rootfs"
[ ! -e "$wurzel" ] || fehler "$wurzel existiert schon"
mkdir -p "$arbeit"
debootstrap --variant=minbase --components=main,universe \
    --include=ca-certificates,curl,git,iproute2,procps,cmake,ninja-build,build-essential,util-linux,less,xz-utils,zstd \
    noble "$wurzel" "$spiegel" >"$arbeit/debootstrap.log" 2>&1 || fehler "debootstrap, siehe $arbeit/debootstrap.log"
# Stand mit noble-updates und noble-security (wie die Cloud-Umgebung, in der die Prüfsätze
# validiert wurden).
cat >"$wurzel/etc/apt/sources.list" <<EOF
deb $spiegel noble main universe
deb $spiegel noble-updates main universe
deb $spiegel noble-security main universe
EOF
mount -t proc k1proc "$wurzel/proc"
trap 'umount "$wurzel/proc" 2>/dev/null || true' EXIT
chroot "$wurzel" /bin/sh -e -c 'export DEBIAN_FRONTEND=noninteractive
    apt-get -q update && apt-get -q -y dist-upgrade' >>"$arbeit/debootstrap.log" 2>&1 \
    || fehler "Aktualisierung, siehe $arbeit/debootstrap.log"
umount "$wurzel/proc"; trap - EXIT

# Benutzer wie in der Cloud (feste UIDs), jeder in eigener Gruppe, ohne Anmeldung und ohne sudo.
chroot "$wurzel" /bin/sh -e -c '
    groupadd -g 30033 k1agent; useradd -u 30033 -g 30033 -M -s /usr/sbin/nologin k1agent
    groupadd -g 30034 k1pruef; useradd -u 30034 -g 30034 -M -s /usr/sbin/nologin k1pruef
    groupadd -g 30035 k1modell; useradd -u 30035 -g 30035 -M -s /usr/sbin/nologin k1modell'

# Härtung (Microsoft, WSL-Konfiguration): keine Windows-Laufwerke, keine Windows-Programme.
cat >"$wurzel/etc/wsl.conf" <<'EOF'
[automount]
enabled = false
mountFsTab = false

[interop]
enabled = false
appendWindowsPath = false

[user]
default = root
EOF

k="$wurzel/opt/k1"
mkdir -p "$k/bin" "$k/lib" "$k/modelle" "$k/ablauf/konfiguration" "$wurzel/var/k1/ausgabe"
install -m 755 "$GOOSE_BIN" "$k/bin/goose"
install -m 755 "$PROXY_BIN" "$k/bin/proxy"
install -m 755 "$SERVER_BIN" "$k/bin/llama-server"
if [ -n "${SERVER_LIB:-}" ]; then cp -a "$SERVER_LIB/." "$k/lib/"; fi
cp -a "$RUST_DIR" "$k/rust"
mkdir -p "$k/cargo"; cp -a "$CARGO_DIR/registry" "$k/cargo/"
install -m 755 "$hier/k1_lauf.sh" "$hier/k1_serie.sh" "$hier/k1_vorpruefung.sh" \
    "$hier/k1_server.sh" "$k/ablauf/"
cp -a "$hier/konfiguration/." "$k/ablauf/konfiguration/"
cp -a "$PAKET" "$k/paket"
mkdir -p "$k/klone"
for r in clib proxy-v3; do
    git -c advice.detachedHead=false clone -q --no-local "$KLONE/$r" "$k/klone/$r"
done
# Paket, Klone und Ausgabe nur für root (k1_lauf.sh prüft das vor jedem Lauf in der Sicht des Agenten).
chown -R root:root "$k" "$wurzel/var/k1"
chmod 700 "$k/paket" "$k/klone" "$wurzel/var/k1" "$wurzel/var/k1/ausgabe"
chmod 755 "$k/modelle"

cat >"$k/LIESMICH.txt" <<'EOF'
k1-bench: Messumgebung K1 für AP 4.D-6 (proxy-v3). Nur für die Läufe aus bench/ablauf/k1_serie.sh.
Modell: Datei nach /opt/k1/modelle/ kopieren (Name wie in der Konfigurationsdatei), lesbar für alle.
Ergebnisse: /var/k1/ausgabe (nur root).
EOF
date -u +%FT%TZ >"$k/ABBILD_ERSTELLT"
( cd "$k" && find bin lib ablauf -type f -exec sha256sum {} + | sort -k2 >"$k/ABBILD.sha256" )

# Aufräumen und packen (gzip: das Format, das `wsl --import` sicher liest).
rm -rf "$wurzel/var/cache/apt/archives/"*.deb "$wurzel/var/lib/apt/lists/"*
tar --numeric-owner --xattrs -C "$wurzel" -cf - . | gzip -6 >"$ziel"
sha256sum "$ziel"
