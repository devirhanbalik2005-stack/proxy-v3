# Changelog

## [Unveröffentlicht] – AP 3, Paket 2

### Hinzugefügt
- `broker/src/sb_konfig.c`: Konfiguration (UTF-8, zehn Pflichtschlüssel,
  Bereichsprüfung, Pfadregeln, Ablehnung von Links und harten Links für die
  Datei) und `sb_auftrag_pruefen` gegen die Obergrenzen.
- `sb_lauf_starten`, `sb_lauf_warten`, `sb_lauf_abbrechen`, `sb_lauf_frei`:
  Warten über den Job-Completion-Port mit Gegenprüfung alle 250 ms,
  Endegrund (`sb_ende`) und Merker für die Grenzen; Wartemodi
  `SB_WARTEN_HAUPTPROZESS` (wie PoC) und `SB_WARTEN_JOB`.
- Tests: Rundlauf gegen CommandLineToArgvW und 5.000 Zufallslisten,
  über 50 Ablehnungsfälle der Konfiguration, AppContainer-Tests K4–K8.

### Geändert
- `sb_arg_an` kodiert nach den Regeln von CommandLineToArgvW; `"` und
  Backslash-Folgen werden kodiert statt abgelehnt. Neu `sb_programm_an`.

## [Unveröffentlicht] – AP 3, Paket 1

### Hinzugefügt
- `broker/`: AK2a-Sandbox-Kern aus dem PoC `sandbox_poc.c` V5 als Bibliothek
  `sb_kern` herausgelöst (Herkunft und Zuordnung in `broker/PROVENANCE.md`).
  Globaler Zustand durch `sb_kontext` ersetzt, Umgebungsblock je Aufruf auf
  dem Heap, `TotalKernelTime` wird gemeldet.
- Unit-Tests für Befehlszeile, Umgebungsblock, Kontext, Job-Grenzen und
  SID-Ableitung; Integrationstest mit Wegwerf-AppContainer-Profil nur in der CI.
- CI-Jobs `broker (windows-2025, MSVC)` und `broker (windows-2025, MSYS2 UCRT64 GCC)`.
- ADR-010 mit den Festlegungen E-1 bis E-8.

## [Unveröffentlicht] – AP 1

### Hinzugefügt
- Workspace mit vier Crates, Toolchain Rust 1.95.0 fest, `Cargo.lock`.
- `proxy-store`: SQLite-Event-Store (WAL, `synchronous=FULL`, append-only per
  Trigger, SHA-256-Hash-Kette `proxy-event-v1`, Komponenten-Migrationen,
  Prüfung von Kette und Integrität), Kill-Test mit mindestens 1.000 Schreibvorgängen.
- `proxy-tasks`: 15 Task-Zustände mit Übergangstabelle, Nachweispflicht für
  `COMPLETED`/`COMPLETED_WITH_WARNINGS`, Abhängigkeiten, Freigaben (nur durch
  Menschen, für jeden Übergang nach `READY`), Neuaufbau der Projektion.
- `proxy-policy`: deny-by-default, TOML-Regeln Version 1, Pfadprüfung für
  Windows und Posix, Symlink-/Junction-/Hardlink-Prüfung, strenge
  Netzwerkziele, Admin-Invariante für Agenten, Audit-Ereignisse,
  84 dokumentierte Angriffsfälle.
- `proxy-cli`: `proxy status`, `proxy policy check`.
- CI für Ubuntu, Windows und macOS (fmt, clippy, Build, nextest mit JUnit,
  Doc-Tests) und cargo-deny.
- Dokumentation: Architektur, ADRs, Task-Zustände, Policy, Angriffsfälle,
  Entwicklung (Laufwerk E:), Status, Drittkomponenten.
