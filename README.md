# proxy-v3

Kern eines lokalen, modularen KI-Agenten-Harness („Proxy“). Leitprinzip:
**Korrektheit vor Geschwindigkeit**.

**Windows First** (ADR-034): Entwickelt, geprüft und abgenommen wird für Windows. Der Kern bleibt
neutral, der vorhandene Code für Linux und macOS und seine Tests bleiben erhalten und laufen
auf Anforderung. Die Portierung beider Systeme folgt nach Version 1.0. Programme startet der Proxy
bisher nur unter Windows, weil es nur dort eine Sandbox gibt; sonst lehnt er jeden Start ab.

Das Repository enthält den Kern, den Sandbox-Broker und die Anbindung an
[Goose](https://github.com/aaif-goose/goose) als Agentenkern (AP 1, AP 3 und der größte Teil von AP 4).
Ein Modell ist nicht enthalten, der Proxy verbindet sich mit einem eigenen Modellserver. Es gibt
noch keine veröffentlichte Version. Was fertig, geprüft und offen ist, steht in
[docs/STATUS.md](docs/STATUS.md).

| Ordner | Inhalt |
|---|---|
| `crates/proxy-store` | SQLite-Event-Store: WAL, `synchronous=FULL`, Append-only per Trigger, SHA-256-Hash-Kette, Komponenten-Migrationen |
| `crates/proxy-tasks` | Task-Manager mit 15 Zuständen, Nachweispflicht für Abschlüsse, Freigaben nur durch Menschen |
| `crates/proxy-policy` | Policy Engine: deny-by-default, TOML-Regeln, Pfad-, Link- und Netzwerkprüfung, Audit-Ereignisse |
| `crates/proxy-sandbox` | Client des Sandbox-Brokers, Garantietabelle, Prüfpläne, Bauen und Testen mit GCC |
| `crates/proxy-plan` | Arbeitspläne: Format, Prüfung, nächster Schritt |
| `crates/proxy-context` | Context Engine: Schichten mit Budget je Modell |
| `crates/proxy-models` | Modellprofile, VRAM-Budget, Slots |
| `crates/proxy-index`, `crates/proxy-knowledge` | lesende Werkzeuge für das Modell, Wissen über `clib`, Format der Gedächtnis-Einträge |
| `crates/proxy-diagnostics` | Spur je Aufgabe aufnehmen und auswerten, nur beobachtend |
| `crates/proxy-bench` | Aufgabenpaket und Auswertung der Messungen |
| `crates/proxy-cli` | Kommandozeile `proxy` |
| `broker/` | Sandbox-Broker für Windows (C11, AppContainer) |
| `goose-bridge/` | eigener Workspace: Anbindung an Goose und Kommandozeile `proxy-goose` |
| `ressourcen/` | Messprogramm der Diagnose (C11) |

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
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) – Einrichtung, Befehle, Prüfstufen der CI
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
