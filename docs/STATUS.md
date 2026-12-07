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
| 2 (M2, M3) | Konfiguration, Quoting nach CommandLineToArgvW, Warten über Job-Completion-Port | umgesetzt, CI grün | `broker/src/sb_konfig.c`, `broker/tests/` |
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

### Paket 2

CI-Lauf 47935820123 zu Commit b59a1dd, alle Jobs grün:

| Test | MSVC | MSYS2 UCRT64 GCC |
|---|---|---|
| `sb_kern_unit` (Quoting: 26 feste Fälle, Rundlauf, 5.000 Zufallslisten; Umgebung; Job-Grenzen; SID) | 88 Prüfungen, 0 Fehler | 88 Prüfungen, 0 Fehler |
| `sb_konfig_unit` (gültige Dateien, über 50 Ablehnungsfälle, harter Link, Symlink, Auftragsprüfung) | 107 Prüfungen, 0 Fehler | 107 Prüfungen, 0 Fehler |
| `sb_kern_appcontainer` K1–K8 (Wegwerfprofil, nur CI) | 37 Prüfungen, 0 Fehler | 37 Prüfungen, 0 Fehler |
| Rust (windows-2025, ubuntu-24.04, macos-15) | je 39 bestanden, 1 übersprungen | |

Beobachtungen aus den CI-Läufen:

- **K4 Abbruch:** Der Lauf endete 1.000 ms nach dem Abbruch aus einem anderen Thread, mit `SB_EXIT_ABBRUCH`.
- **K6 Prozessgrenze:** Mit Grenze 8 lief das Kind, mit Grenze 1 meldete cmd „Not enough quota“ (1816). Der erste Testentwurf war ungültig: Ohne Gegenprobe hätte ein „Access is denied“ wie eine bestandene Grenze ausgesehen.
- **K5 CPU-Grenze:** Bei einer Grenze von 1.500 ms beendete Windows den Job erst nach 3,0 bis 8,3 s Wandzeit (2,6 bis 7,2 s User-Zeit). `JOB_TIME` greift also verzögert. Das gehört zu SB-6 und ist **nicht behoben**; die Wandzeit bleibt die verlässliche Grenze.
- `cmd.exe` startet im Container einen zweiten Prozess (`TotalProcesses = 2` schon bei `echo`). Das zählt gegen die Prozessgrenze.

Bekannte Einschränkungen nach Paket 2:

| Nr. | Punkt |
|---|---|
| SB-6 | `JOB_TIME` zählt nur User-Zeit und greift verzögert (siehe K5). Kernel-Zeit wird gemeldet, nicht begrenzt. |
| Q-1 | Das Quoting schützt nicht vor der eigenen Auswertung von `cmd.exe` (`& | < > ^ % !`). Argumente für `cmd.exe` dürfen nie aus ungeprüften Eingaben stammen. |
| W-1 | Die Merker für Prozess-, Speicher- und CPU-Grenze beruhen auf Windows-Meldungen, die nicht garantiert sind (CPU hat eine Gegenprüfung über die Abrechnung). Sicherheitsrelevant ist die Durchsetzung durch den Job, nicht der Merker. |
| W-2 | Im Modus `SB_WARTEN_HAUPTPROZESS` kann `restprozesse_beendet` auch gesetzt sein, wenn nur noch der Konsolenhost lief. |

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
