# Umsetzungsstand

Stand: AP 1 (Kern-Grundlagen). Spätere Arbeitspakete beginnen erst nach
ausdrücklicher Freigabe.

## AP 1 – Abnahmekriterien

| Kriterium | Stand | Nachweis |
|---|---|---|
| Rust-Workspace, Toolchain fest | erfüllt | `rust-toolchain.toml`, `Cargo.lock` |
| Event Store mit WAL und Hash-Kette | erfüllt | `crates/proxy-store/tests/store.rs` |
| Kill-Test mit ≥ 1.000 Schreibvorgängen | erfüllt | `kill_during_writes_keeps_store_consistent` |
| 15 Zustände, alle 15×15 Paare getestet | erfüllt | `full_transition_matrix_15x15` |
| Freigaben nur durch Menschen | erfüllt | `agents_and_system_cannot_decide_approvals`, `every_way_into_ready_needs_an_approval` |
| Policy deny-by-default | erfüllt | Fälle D01–D03 und alle `deny by default`-Fälle |
| ≥ 40 Angriffsfälle, dokumentiert | erfüllt (84) | `docs/POLICY_ATTACK_CASES.md`, Test `doc_table_matches_cases` |
| Symlink/Junction/Hardlink gegen echtes Dateisystem | erfüllt | `crates/proxy-policy/tests/real_fs.rs` |
| CI Windows, Linux, macOS mit JUnit | erfüllt | CI-Lauf zu Commit 30b5bcb: ubuntu-24.04, windows-2025, macos-15 und cargo-deny grün; JUnit-Artefakte je Plattform |
| THIRD_PARTY_NOTICES, keine eigene Lizenz | erfüllt | `THIRD_PARTY_NOTICES.md` |

Die Testergebnisse je Plattform stehen im jeweiligen CI-Lauf (JUnit-Artefakte).
Auf einem Windows-Rechner des Projekts wurde im Rahmen von AP 1 **nichts**
ausgeführt; Windows ist ausschließlich über die CI geprüft.

## AP 3 – Sandbox-Broker

Freigegeben am 07.12.2026 mit den Festlegungen E-1 bis E-8 (ADR-010).

| Paket | Inhalt | Stand | Nachweis |
|---|---|---|---|
| 1 (M0, M1) | Herkunftsnachweis, AK2a-Kern in `broker/` herausgelöst, Kontext statt globaler Zustand, Heap statt statischem Puffer | umgesetzt, CI grün | `broker/PROVENANCE.md`, `broker/tests/` |
| 2 (M2, M3) | Konfiguration, Quoting nach CommandLineToArgvW, Warten über Job-Completion-Port | offen | – |
| 3 (M4) | Named-Pipe-Server, Protokoll v1, Slot-Sperre (`BUSY`) | offen | – |
| 4 (M5) | SB-1 bis SB-7 | offen | – |
| 5 (M6) | Rust-Client `proxy-sandbox` | offen | – |
| 6 (M7) | Abnahme T0–T11 und SB-Tests auf dem Zielrechner, nur nach Freigabe | NICHT AUSGEFÜHRT | – |

CI-Lauf 47930997874 zu Commit deb264d, alle Jobs grün:

| Job | Compiler | Ergebnis |
|---|---|---|
| broker (windows-2025, MSVC) | MSVC 14.52 (Visual Studio 18), `/W4 /WX /sdl` | 2/2 CTest: `sb_kern_unit` 54 Prüfungen, `sb_kern_appcontainer` 16 Prüfungen, 0 Fehler |
| broker (windows-2025, MSYS2 UCRT64 GCC) | gcc 16.2.0, `-Wall -Wextra -Wpedantic -Wconversion -Werror` | 2/2 CTest, dieselben Zahlen |
| test (windows-2025 / ubuntu-24.04 / macos-15) | Rust 1.95.0 | je 39 bestanden, 1 übersprungen |
| cargo-deny | – | bestanden |

Der AppContainer-Integrationstest lief auf dem CI-Runner mit Wegwerfprofil:
K1 Start und Ausgabe, K2 Schreibverbot außerhalb (Exit 1, keine Datei),
K3 Wandzeit (Exit `0xDEAD0001`). In K3 meldete der Job neben ca. 2,6 s
User-Zeit auch ca. 0,4 s Kernel-Zeit, die das vorhandene JOB_TIME-Limit nicht
zählt; das bestätigt SB-6. Der Zielrechner-Compiler gcc 15.2 ist in der CI
nicht verfügbar (dort 16.2); der Bau mit 15.2 gehört zur Abnahme (M7).

Die Abnahmetests T0–T11 sind bisher **nicht ausgeführt**. Für keinen dieser
Tests liegt ein belegtes Ergebnis vor.

## Offene Punkte

| Nr. | Punkt | Auswirkung |
|---|---|---|
| O-1 | Goose-Fork-Analyse ausstehend (Repository nicht verfügbar) | Keine Goose-Integration, bis Fork verfügbar und analysiert ist (ADR-008) |
| O-2 | Lizenz des Repositorys nicht festgelegt | Kein `LICENSE`; Entscheidung liegt beim Projektinhaber |
| O-3 | TOCTOU bei der Linkprüfung | Durchsetzung muss in Sandbox/Broker erfolgen |
| O-4 | DNS-Rebinding | Durchsetzende Schicht muss aufgelöste Adressen festhalten |
| O-5 | NTFS-Upcase-Tabelle und Ordner mit Groß-/Kleinschreibung | Siehe POLICY.md, „Grenzen“ |
| O-6 | Externer Anker für die Hash-Kette | Komplettes Neuschreiben der Datei wird noch nicht erkannt (ADR-002) |
| O-7 | Die Bezeichner S1a–S1h aus Skript 06 sind nur thematisch zugeordnet | Siehe POLICY_ATTACK_CASES.md |
