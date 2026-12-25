# proxy-ressourcen

Misst CPU, Arbeitsspeicher und Grafikkarten eines Rechners in festen Abständen und schreibt je
Messung eine JSON-Zeile in eine neue Datei. Die Auswertung der Diagnose
(`proxy diagnose auswerten --ressourcen <datei>`) legt die Werte unter die Schritte einer Aufgabe.

Das Programm liest nur. Es startet nichts, braucht keine erhöhten Rechte, öffnet keine
Netzverbindung und gehört nicht zum Proxy selbst: Wer messen will, startet es daneben.

## Bauen und testen

```sh
cmake -S ressourcen -B build-ressourcen
cmake --build build-ressourcen --config Release
ctest --test-dir build-ressourcen -C Release --output-on-failure
```

Nötig ist nur ein C11-Compiler und CMake ab 3.20. Die NVIDIA-Bibliothek wird erst beim Start
gesucht; ohne sie läuft alles andere weiter.

## Aufruf

```sh
proxy-ressourcen --aus messung.jsonl --dauer-s 60
proxy-ressourcen --aus messung.jsonl --ende-mit-eingabe --prozess proxy --prozess llama-server
```

`--abstand-ms` geht von 100 bis 60000, Standard ist 500. Ohne `--dauer-s` endet die Messung mit
Strg+C oder, mit `--ende-mit-eingabe`, sobald die Standardeingabe geschlossen wird. Eine vorhandene
Datei wird nie überschrieben; bei 256 MB ist Schluss, und das steht in der letzten Zeile.

## Was gemessen wird

| Wert | Windows | Linux | macOS |
|---|---|---|---|
| CPU gesamt und je Kern | Leistungszähler `Processor Information` | `/proc/stat` | `host_processor_info` |
| RAM gesamt, belegt, frei | `GlobalMemoryStatusEx` | `/proc/meminfo` | `host_statistics64` |
| RAM und CPU je Prozess | `GetProcessMemoryInfo`, `GetProcessTimes` | `/proc/<pid>` | `proc_pidinfo` |
| GPU: Last, Speicher, Temperatur, Leistung | NVML (NVIDIA) | NVML (NVIDIA) | nicht verfügbar |
| CPU-Temperatur und CPU-Leistung | nicht verfügbar | nicht verfügbar | nicht verfügbar |

Ein Wert, den der Rechner nicht liefert, steht als `null` in der Messung und mit seinem Grund im
Feld `nv` der ersten Zeile. Er wird nie geschätzt und nie als 0 ausgegeben.

- **CPU** ist der Anteil an der Zeit seit der vorigen Messung. Der Task-Manager von Windows zeigt
  stattdessen die taktabhängige Auslastung und kann davon abweichen.
- **CPU je Prozess** bezieht sich auf einen Kern: 250 heißt zweieinhalb Kerne.
- **RAM frei** ist unter Linux `MemAvailable`, also einschließlich der wiederverwendbaren Puffer.
- **Prozesse** erscheinen nur nach Namen: die mit `--prozess` genannten, sonst `proxy-goose`,
  `proxy-sandbox-broker`, `llama-server`, `vmmemWSL` und das Messprogramm selbst. Pfade, Aufrufe und
  andere Prozesse werden nicht gespeichert. Linux kennt nur die ersten 15 Zeichen eines Namens.

## Aufbau

| Datei | Inhalt |
|---|---|
| `src/rm.h` | alle Schnittstellen |
| `src/rm_lauf.c`, `src/rm_main.c` | Aufruf, Zeitplan, Ablauf |
| `src/rm_ausgabe.c` | JSON-Zeilen und Umrechnung |
| `src/rm_nvml.c` | NVIDIA-Karten; weitere Hersteller kämen als eigene Datei dazu |
| `src/rm_windows.c`, `src/rm_posix.c`, `src/rm_linux.c`, `src/rm_macos.c` | je Plattform |
| `tests/nvml_ersatz.c` | Ersatzbibliothek mit zwei Karten und festen Werten |
| `tests/test_ressourcen.c` | alle Tests, dazu zwei echte Messläufe |
