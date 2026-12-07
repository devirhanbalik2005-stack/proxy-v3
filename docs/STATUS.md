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
