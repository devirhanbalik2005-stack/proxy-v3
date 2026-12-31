# proxy-sandbox-broker (AP 3)

Der Sandbox-Broker ist ein eigener C-Prozess für Windows. Er ist der einzige
Weg, auf dem proxy-v3 Code ausführt. Als technische Grundlage nutzt er den
vorhandenen AK2a-Kern (AppContainer ohne Capabilities, Job Object). Rust
entscheidet über Policy und Freigabe. Der Broker setzt die Grenzen durch und
spricht mit Rust über eine versionierte Named Pipe.

## Stand

| Paket | Teil | Dateien |
|---|---|---|
| 1 | Herkunftsnachweis des Originals | `PROVENANCE.md` |
| 1 | Kern herausgelöst, globaler Zustand in `sb_kontext` | `include/sb_kern.h`, `src/sb_kern.c` |
| 2 | Konfiguration mit strenger Prüfung, Auftragsprüfung gegen Obergrenzen | `include/sb_konfig.h`, `src/sb_konfig.c` |
| 2 | Quoting nach CommandLineToArgvW-Regeln | `sb_arg_an`, `sb_programm_an` |
| 2 | Warten über den Job-Completion-Port, Abbruch | `sb_lauf_*` |
| 3 | Named-Pipe-Server, ein Slot, Journal, Allowlist | `protocol/`, `include/psb.h`, `src/psb_*.c`, `src/broker_main.c` |
| 3 | Rust-Seite: Client, Launcher, Harness-Anbindung | `crates/proxy-sandbox` |
| AP 3 F3 | S-1: Kindprozesse gesperrt, Start ohne Konsole (ADR-012) | `src/sb_kern.c` |
| AP 3 F4 | psb/2: Genesis nur mit Freigabe, `broker_id`, Anker, Abgleich, Integritätsmodus, gebundene Freigaben (ADR-013) | `protocol/`, `src/psb_broker.c`, `src/psb_win.c` |
| AP 3 F6 | SB-4/SB-7 Aufräumen ohne Linkverfolgung vor und nach jedem Lauf, SB-5 Plattengrenze, SB-6 User+Kernel-Zeit und CPU-Hard-Cap 50 % | `src/sb_kern.c`, `src/psb_win.c` |
| ADR-048 | Profil `shell` neben `nachweis` (psb/3, Broker 0.7.0): `cmd.exe` mit Skript und Kindprozessen in einer Arbeitskopie, eigene Grenzen; aus ohne Abschnitt `shell.*` und ohne Einrichtung von `NUL` | `protocol/` (8c), `src/sb_kern.c`, `src/sb_konfig.c`, `src/psb_win.c`, `src/broker_main.c` |
| später | Schrittsteuerung für gcc (ADR-012), Abnahme T0–T11 auf dem Zielrechner | – |

Parallele Läufe sind nicht vorgesehen: Der Broker hat genau einen Slot und
meldet sonst `BUSY`.

## Broker-Prozess (Paket 3)

Das Harness startet `proxy-sandbox-broker.exe --konfig <datei> --pipe <name> --eltern <pid>`
als Kindprozess in einem Job Object mit `KILL_ON_JOB_CLOSE` und schreibt dann ein
zufälliges Token (64 Hex-Zeichen) auf stdin. Der Broker:

1. lehnt einen erhöhten Start ab (Ausnahme nur `PSB_ERHOEHT_ERLAUBT=ci` in der CI);
2. prüft den Elternprozess (gleiche PID, älter als der Broker, gleicher Benutzer, kein
   AppContainer);
3. liest Konfiguration und Journal; ein beschädigtes Journal verhindert den Start;
4. prüft `zustand_basis` (keine AppContainer-ACE) und jedes Allowlist-Programm;
5. legt die Pipe an (eine Instanz, `REJECT_REMOTE_CLIENTS`, DACL nur eigener Benutzer und
   SYSTEM) und meldet `BEREIT` auf stdout;
6. nimmt nur Verbindungen des Elternprozesses an; die erste Nachricht muss `hello` mit dem
   Token sein, ein falsches Token beendet den Broker.

EOF auf stdin beendet den Broker geordnet: ein laufender Auftrag wird abgebrochen und ins
Journal geschrieben. Protokoll und Journal: `protocol/PROTOCOL.md` (psb/3).

Jeder Programmstart im Profil `nachweis` (ADR-012): AppContainer ohne Capabilities, Job Object, `CHILD_PROCESS_RESTRICTED`
(Kindprozesse scheitern mit 367), keine Konsole (`DETACHED_PROCESS`). Programme, die Kinder brauchen,
laufen deshalb nicht; das betrifft den gcc-Treiber (nur Einzelschritte möglich, Schrittsteuerung offen).

Vor jedem Start und nach jedem Lauf leert der Broker `<AC>\Temp` und `arbeit_basis` (SB-7, Weg A),
ohne je einem Reparse Point zu folgen (SB-4). Bleibt ein Rest, wird kein neuer Lauf gestartet
(`E_SETUP`).

Im Profil `shell` (ADR-048) startet der Broker nur `cmd.exe` aus dem Systemordner. Kindprozesse sind dort erlaubt und laufen
im selben Container und Job. Das Profil gibt es nur, wenn die Konfiguration alle Schlüssel `shell.*` enthält und eine Probe
beim Start zeigt, dass `NUL` im Container aufgeht. Der Broker setzt dafür keine Rechte.

## Konfiguration

Die Datei liegt lokal auf dem Zielrechner (Laufwerk E:) und nie im
Repository. Format und Bereiche stehen in `include/sb_konfig.h`. Alle Schlüssel sind
Pflicht, `programm.<name>` mindestens einmal; nur der Abschnitt `shell.*` darf ganz fehlen. Abgelehnt werden: unbekannte oder doppelte Schlüssel,
Werte außerhalb der Bereiche, relative Pfade, UNC- und Gerätepfade, `.` und
`..`, Gerätenamen, Datenströme, ungültiges UTF-8, Nullbytes, Dateien über
64 KB sowie Konfigurationsdateien, die ein Link, eine Junction oder ein harter
Link sind. Die Werte sind Obergrenzen. Ein Auftrag darf sie nur unterschreiten,
eine CPU-Grenze ist immer gesetzt, und Diagnosemodi der Umgebung sind über den
Broker nicht erlaubt.

## Quoting

Jedes Argument wird so kodiert, dass CommandLineToArgvW es unverändert
zurückliest. Das prüfen 26 feste Fälle und 5.000 Zufallslisten. **Grenze:**
`cmd.exe` wertet `& | < > ^ % !` selbst aus. Das Quoting schützt davor nicht.
Argumente für `cmd.exe` dürfen deshalb nie aus ungeprüften Eingaben stammen.

## Warten und Ende eines Laufs

Der Job meldet sich an einem Completion-Port. Windows garantiert diese
Meldungen nicht. Deshalb prüft der Kern alle 250 ms zusätzlich das
Prozess-Handle und die Job-Abrechnung. `sb_ergebnis.ende` nennt den Grund:
`NORMAL`, `WANDZEIT`, `CPUZEIT`, `ABBRUCH`, `FEHLER` oder `PLATTE`. Dazu kommen Merker
für CPU-, Prozess- und Speichergrenze. In jedem Fall werden am Ende alle
Prozesse des Jobs beendet.

`SB_WARTEN_HAUPTPROZESS` ist der Standard und entspricht dem PoC: Endet der
Hauptprozess, werden die restlichen Prozesse beendet. Mit `SB_WARTEN_JOB` wartet
der Kern, bis kein Prozess im Job mehr läuft, höchstens bis zur Wandzeit.

**SB-6:** Neben `JOB_TIME` (nur User-Zeit, verzögert) prüft der Kern je Takt (250 ms) User- plus
Kernel-Zeit gegen `cpu_ms` und beendet den Job (`SB_EXIT_CPUZEIT`). Zusätzlich gilt eine harte
CPU-Obergrenze von 50 % (`JobObjectCpuRateControlInformation`, E-6).

**SB-5:** Alle 250 ms misst der Kern die Belegung von `<AC>\Temp` und Arbeitsordner (Reparse Points
werden nicht verfolgt) und beendet den Job über `platte_mb` (`SB_EXIT_PLATTE`). Überschreiten um bis
zu einen Takt Schreibleistung ist möglich. Andere vom Container beschreibbare Orte im Profil zählen
nicht mit. Im Profil `shell` zählen Arbeitskopie, Laufordner und der ganze Paketordner des Containers; ihn leert der
Broker vor und nach jedem Lauf. Jede Arbeitskopie hat eine eigene Kennung, die der Lauf als einzige Fähigkeit trägt.

## Bauen

```sh
cmake -S broker -B build-broker
cmake --build build-broker --config Release
ctest --test-dir build-broker -C Release --output-on-failure
```

Unterstützt werden MSVC und MSYS2 UCRT64 GCC. Auf dem Zielrechner wird mit
gcc 15.2 ucrt64 gebaut. Warnungen gelten in beiden Fällen als Fehler.

## Tests

| Test | Wo | Was |
|---|---|---|
| `sb_kern_unit` | überall unter Windows | Quoting (feste Fälle, Rundlauf, Zufall), Umgebungsblock, Kontext, alle Job-Grenzen, SID-Ableitung |
| `sb_konfig_unit` | überall unter Windows | gültige Konfiguration, über 50 Ablehnungsfälle, Datei mit hartem Link oder Symlink, Auftragsprüfung |
| `sb_kern_appcontainer` | nur CI | Wegwerfprofil; K1 bis K3 aus Paket 1, K4 Abbruch, K5 CPU-Grenze, K6 Prozessgrenze, K7/K8 beide Wartemodi |
| `psb_protokoll` | überall (auch Linux) | Goldbeispiele beider Richtungen, Sitzung, Slot, Journal-Logik, 200.000 Mutationen |
| `psb_windows_unit` | überall unter Windows | SHA-256, DACL-Prüfung, Pipe-Name, Programmprüfung (Symlinks, 8.3-Name, Umbenennen), Journal-Datei (nur Anhängen, Hardlink), Elternprüfung; Teile melden NICHT AUSGEFÜHRT, wenn der Temp-Ordner AppContainer-Rechte hat |
| `sb_kern_appcontainer` K9 | nur CI | Kindprozess gesperrt (ADR-012) |
| `psb_windows_unit` W-07 | überall unter Windows | `sb_baum_leeren`/`sb_belegung`: Junction, Symlinks, harter Link, ADS, Schreibschutz, Tiefe; Ziel bleibt unberührt |
| `psb_windows_unit` W-10 | überall unter Windows | Profil `shell`: Ordnerprüfung, Arbeitskopie fehlt, ist ein Link oder hat falsche Rechte, Aufräumen im Paketordner, offene Kette, fremdes Programm, unbekanntes Profil |
| S-NUL bis S-ENDE (`crates/proxy-sandbox/tests/e2e_shell.rs`) | nur CI-Job `broker shell` | Profil `shell` am echten Broker: Werkzeuge (cmake, cargo), Angriffe aus `shellprobe/` mit Gegenprobe außerhalb, alle Grenzen, Verbindungsverlust |
| E2E-00 bis E2E-14, E2E-03K, E2E-SB1-7 (`crates/proxy-sandbox/tests/e2e.rs`) | nur CI-Job `broker e2e` | echter Broker im Wegwerf-AppContainer: psb/1-Migration, Quoting, Kindprozess, Netz (mit Gegenprobe außerhalb), Links, Aufräumen, Plattengrenze, Kernel-CPU, `BUSY`, Abbruch, Wandzeit, Ausgabekürzung, Verbindungsverlust, geordnetes Ende, Integritätsmodus, Harness-Lauf, Absturz und Recovery mit Freigabe, Kürzung, `E_AUTH`, Absturzserie |

`sb_kern_appcontainer` läuft nur mit `SB_CI_WEGWERFPROFIL=1`. Ohne diese
Variable meldet er NICHT AUSGEFÜHRT und CTest zählt ihn als übersprungen. Auf
einem Entwicklungsrechner legt der Test damit kein Profil an.

Die Abnahmetests T0–T11 und die neuen SB-Tests laufen erst in M7 auf dem
Zielrechner, und nur nach Freigabe. Bis dahin gelten sie als NICHT
AUSGEFÜHRT.
