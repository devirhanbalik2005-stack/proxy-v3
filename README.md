# proxy-v3

Kern eines lokalen, modularen KI-Agenten-Harness („Proxy“). Leitprinzip:
**Korrektheit vor Geschwindigkeit**. Windows zuerst, Linux und macOS werden
in der CI mitgeprüft.

Dieses Repository enthält Arbeitspaket 1 (AP 1): die Grundlagen, auf denen
alle späteren Teile aufbauen. Es enthält **noch keine** Agentenlogik, kein
LLM und **keine Goose-Integration** (siehe [docs/STATUS.md](docs/STATUS.md)).

| Crate | Inhalt |
|---|---|
| `proxy-store` | SQLite-Event-Store: WAL, `synchronous=FULL`, Append-only per Trigger, SHA-256-Hash-Kette, Komponenten-Migrationen |
| `proxy-tasks` | Task-Manager mit 15 Zuständen, Nachweispflicht für Abschlüsse, Freigaben nur durch Menschen |
| `proxy-policy` | Policy Engine: deny-by-default, TOML-Regeln, Pfad-, Link- und Netzwerkprüfung, Audit-Ereignisse |
| `proxy-cli` | Kommandozeile `proxy` (`status`, `policy check`) |

## Schnellstart

```sh
cargo build --workspace --locked
cargo test --workspace --locked
cargo run -p proxy-cli -- --help
```

Die Toolchain ist in `rust-toolchain.toml` auf Rust 1.95.0 festgelegt; rustup
installiert sie beim ersten Aufruf. Einrichtung, Pfade (Entwicklung auf
Laufwerk E:) und Ausnahmen stehen in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Dokumentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) – Aufbau und Datenfluss
- [docs/DECISIONS.md](docs/DECISIONS.md) – Architekturentscheidungen (ADR)
- [docs/TASK_STATES.md](docs/TASK_STATES.md) – Zustände, Übergänge, Wächter
- [docs/POLICY.md](docs/POLICY.md) – Regelformat, Semantik, Grenzen
- [docs/POLICY_ATTACK_CASES.md](docs/POLICY_ATTACK_CASES.md) – Angriffsfälle
- [docs/STATUS.md](docs/STATUS.md) – Umsetzungsstand, bekannte Grenzen und offene Punkte
- [broker/README.md](broker/README.md), [broker/protocol/PROTOCOL.md](broker/protocol/PROTOCOL.md) – Sandbox-Broker und Protokoll psb/2
- [goose-bridge/README.md](goose-bridge/README.md) – Goose-Bridge und Befehlszeile `proxy-goose` (Züge, PLAN-Zug, Aufgaben und Arbeitspläne für den Menschen, schrittweise Ausführung, Planänderung, Abbruch und Fortsetzen, parallele Stränge mit Arbeitskopien)
- [docs/JOURNAL_MIGRATION.md](docs/JOURNAL_MIGRATION.md) – Migration eines psb/1-Journals (nur mit Freigabe)
- [docs/ABNAHME_T0_T11.md](docs/ABNAHME_T0_T11.md) – vorbereitete Abnahme auf dem Zielrechner (nicht ausgeführt)
- [CHANGELOG.md](CHANGELOG.md), [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)

## Lizenz

Für dieses Repository ist noch **keine Lizenz** festgelegt (offene
Entscheidung). Bis dahin gelten die gesetzlichen Standardregeln; die Lizenzen
der verwendeten Bibliotheken stehen in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
