# Changelog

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
