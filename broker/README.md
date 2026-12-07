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
| 3 | Protokoll psb/1, Named-Pipe-Server, ein Slot, Journal, Allowlist | `protocol/`, `include/psb.h`, `src/psb_*.c`, `src/broker_main.c` |
| 3 | Rust-Seite: Client, Launcher, Harness-Anbindung | `crates/proxy-sandbox` |
| später | SB-1 bis SB-7, Abnahme T0–T11 auf dem Zielrechner | – |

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
Journal geschrieben. Protokoll und Journal: `protocol/PROTOCOL.md`.

## Konfiguration

Die Datei liegt lokal auf dem Zielrechner (Laufwerk E:) und nie im
Repository. Format und Bereiche stehen in `include/sb_konfig.h`. Alle Schlüssel sind
Pflicht, `programm.<name>` mindestens einmal. Abgelehnt werden: unbekannte oder doppelte Schlüssel,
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
`NORMAL`, `WANDZEIT`, `CPUZEIT`, `ABBRUCH` oder `FEHLER`. Dazu kommen Merker
für CPU-, Prozess- und Speichergrenze. In jedem Fall werden am Ende alle
Prozesse des Jobs beendet.

`SB_WARTEN_HAUPTPROZESS` ist der Standard und entspricht dem PoC: Endet der
Hauptprozess, werden die restlichen Prozesse beendet. Mit `SB_WARTEN_JOB` wartet
der Kern, bis kein Prozess im Job mehr läuft, höchstens bis zur Wandzeit.

**SB-6 bleibt offen:** Die CPU-Grenze (`JOB_TIME`) zählt weiter nur
User-Zeit. Kernel-Zeit wird gemeldet, aber nicht begrenzt.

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
| E2E-01 bis E2E-11 (`crates/proxy-sandbox/tests/e2e.rs`) | nur CI-Job `broker e2e` | echter Broker im Wegwerf-AppContainer über den Rust-Client: Quoting, `BUSY`, Abbruch, Wandzeit, Ausgabekürzung, Verbindungsverlust, geordnetes Ende, Absturz und `recovery`, Harness-Lauf, `E_AUTH` |

`sb_kern_appcontainer` läuft nur mit `SB_CI_WEGWERFPROFIL=1`. Ohne diese
Variable meldet er NICHT AUSGEFÜHRT und CTest zählt ihn als übersprungen. Auf
einem Entwicklungsrechner legt der Test damit kein Profil an.

Die Abnahmetests T0–T11 und die neuen SB-Tests laufen erst in M7 auf dem
Zielrechner, und nur nach Freigabe. Bis dahin gelten sie als NICHT
AUSGEFÜHRT.
