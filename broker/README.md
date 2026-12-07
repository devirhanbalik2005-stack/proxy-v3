# proxy-sandbox-broker (AP 3)

Der Sandbox-Broker ist ein eigener C-Prozess für Windows. Er ist der einzige
Weg, auf dem proxy-v3 Code ausführt. Als technische Grundlage nutzt er den
vorhandenen AK2a-Kern (AppContainer ohne Capabilities, Job Object). Rust
entscheidet über Policy und Freigabe. Der Broker setzt die Grenzen durch und
spricht mit Rust über eine versionierte Named Pipe.

## Stand: Paket 1 (M0 und M1)

| Teil | Stand |
|---|---|
| Herkunftsnachweis des Originals | `PROVENANCE.md` |
| Kern herausgelöst, globaler Zustand in `sb_kontext` | `include/sb_kern.h`, `src/sb_kern.c` |
| Unit-Tests ohne AppContainer-Profil | `tests/test_kern.c` |
| Integrationstest mit Wegwerfprofil, nur CI | `tests/test_appcontainer.c` |
| IPC, Slot-Sperre, SB-1 bis SB-7 | folgen in den nächsten Paketen |

Noch nicht enthalten: der Broker-Prozess selbst, die Named Pipe, die
Konfigurationsdatei und der Rust-Client. Parallele Läufe sind nicht
vorgesehen. Der Broker wird genau einen Slot haben und sonst `BUSY` melden.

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
| `sb_kern_unit` | überall unter Windows | Befehlszeile, Umgebungsblock, Kontext, alle Job-Grenzen, SID-Ableitung |
| `sb_kern_appcontainer` | nur CI | legt ein Wegwerfprofil an, startet `cmd.exe` im AppContainer, prüft Ausgabe, Schreibverbot und Wandzeit, entfernt das Profil |

`sb_kern_appcontainer` läuft nur mit `SB_CI_WEGWERFPROFIL=1`. Ohne diese
Variable meldet er NICHT AUSGEFÜHRT und CTest zählt ihn als übersprungen. Auf
einem Entwicklungsrechner legt der Test damit kein Profil an.

Die Abnahmetests T0–T11 und die neuen SB-Tests laufen erst in M7 auf dem
Zielrechner, und nur nach Freigabe. Bis dahin gelten sie als NICHT
AUSGEFÜHRT.
