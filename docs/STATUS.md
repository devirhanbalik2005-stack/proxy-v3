# Umsetzungsstand

Stand 22.12.2026, 22:24 (Zeile 4.K-b, K-V6b läuft), 17:55 (Zeile 4.K-b, K-V6a umgesetzt), 16:33 (Zeile 4.K-a, 4.K-a abgenommen 16:33), 11:10 (Zeile 4.J-b, 4.J-b abgenommen 11:10), 02:13 (Zeile 4.J-b, J-V7 bis J-V9 umgesetzt), 01:24 (Zeile 4.J, 4.J-a abgenommen 01:24; E-6 zu Recover per Befehl), 21.12.2026, 17:56 (Zeile 4.I-b, 4.I-b abgenommen 17:56), 16:38 (Zeile 4.I-b, I-V13 umgesetzt, Abnahme wird vorgelegt), 16:16 (Zeile 4.I-b, I-V12 umgesetzt; CI zu I-V11 auf drei Plattformen), 16.12.2026, 18:01 (Zeile 4.I-b, I-V11 umgesetzt), 17:12 (Zeile 4.I-b, I-V10 umgesetzt), 12:59 (Zeile 4.I, 4.I-a abgenommen 12:58; Korrektur: in e35c146 stand „13:00“, der Eintrag entstand um 12:59), 15.12.2026, 22:16 (Zeile 4.H, 4.H abgenommen 22:16), 20:38 (Zeile 4.H, H-V10, Umsetzung abgeschlossen), 20:36 (Zeile 4.H, H-V9), 20:28 (Zeile 4.H, H-V8), 17:12 (Zeile 4.H, H-V7), 16:43 (Zeile 4.H, H-V6), 16:20 (Zeile 4.H, H-V5), 16:11 (Zeile 4.H, H-V4), 15:30 (Zeile 4.H, H-V3), 15:21 (Zeile 4.H, H-V2), 15:09 (Zeile 4.H, H-V1), 14:30 (Zeile AP 4.G, 4.G-a abgenommen 14:30), 13:42 (Zeile AP 4.G, CI zur Skill-Sperre 12/12, Abnahme wird vorgelegt), 12:53 (Zeile AP 4.G, Skill-Sperre umgesetzt, Abnahme weiter ausgesetzt), 11:29 (Zeile AP 4.G, Abnahmeprüfung, Abnahme ausgesetzt), 02:52 (Zeile AP 4.G, 4.G-a G-V1 bis G-V6 umgesetzt), 14.12.2026, 22:53 (Zeile AP 4.F abgenommen 22:17; Korrektur: in 5971427 stand „22:55“, der Eintrag entstand um 22:53), 22:15 (Zeile AP 4.F, F-V1 bis F-V6 umgesetzt), 18:25 (Zeile AP 4.E-b abgenommen 18:18), 17:30 (Zeile AP 4.E-b, B-V1 bis B-V5 umgesetzt), 11.12.2026, 17:40 (Zeile AP 4.E, 4.E-a abgenommen 17:31), 15:10 (Zeile AP 4.E, 4.E-a V-2 bis V-6), 02:00 (Zeile AP 4.C abgenommen 01:50), 01:40 (Zeile AP 4.C, Goose-Anbindung G-1 bis G-6), 10.12.2026, 23:45 (Zeile AP 4.C, B-2 und R-2; R-2 abgenommen 23:43), 22:50 (Zeile AP 4.C-1), 22:20 (Zeile AP 4.D); Korrektur: die Angabe „23:15“ für die Zeile 4.C-1 (3d78bee) meinte 22:49, „23:55“ in 5d15c10 meinte 23:02; AP-3-Angaben Stand 09.12.2026, 23:30. AP 3: `claude/gcc-einzelschritte` per Fast-Forward nach
`claude/project-thread-copkba` gemergt am 09.12.2026, 22:56 (Freigabe 22:55; e32301c). Maßgeblicher
AP-3-Code- und Paketstand: 9a18fea; danach nur Doku-Commits (3bc7f4f, b9d8e4f, e32301c). Die
frühere Angabe „Stand 23:00“ in e32301c meinte 22:56.

**AP 3 ABGENOMMEN** am 09.12.2026, 22:20, mit den dokumentierten Abweichungen D-1 bis D-5
(Projektdatei `ap3/AP3_ABSCHLUSSBERICHT_TECHNISCHE_ABNAHME.md`, Abschnitt 5.1). B-2 (`capabilities`,
Integrationskriterium 4) am 09.12.2026 formal nach AP 4 verschoben. Abnahme auf dem Zielrechner am
09.12.2026, 04:05: PASS=34 FAIL=0 NOT_EXECUTED=4 (T0-b, T0-d laut Paket nur in der CI, dort PASS; T11 im
Lauf NOT_EXECUTED, als eigener Schritt PASS am 09.12.2026, 22:08).

**CI vollständig bestanden:** CI-Lauf 48207973953 zu 9a18fea (Code- und Paketstand) 9/9 Jobs PASS;
CI-Lauf 48409262091 zu b9d8e4f (Doku-Stand) 9/9 Jobs PASS, keine fehlgeschlagenen Jobs (Einzelheiten
unten, „Abschluss-CI“).

In AP 4: B-2, R-2, P-4 und W-04 unter MinGW. AP 4 am 09.12.2026, 22:55 freigegeben; Reihenfolge
4.B → 4.D → 4.C → 4.E → 4.F → 4.G → 4.H → 4.I → 4.J → 4.K, 4.C erst nach dem AP-3-Merge.

## AP 4 – Proxy-Harness auf Goose (begonnen 09.12.2026)

| Paket | Stand | Nachweis |
|---|---|---|
| 4.B Entscheidungen | abgeschlossen 09.12.2026, 23:03: E-4 Goose Upstream 9cb35ed + Patches P-A/P-B (Fork nicht erreichbar), E-1 eigene Sitzung je Strang, E-2 Proxy-Launcher, E-3 Freigabe je Workflow, E-5 freigegebener Startweg für Modellserver, E-B1 Wegwerf-Umgebung, E-B3 Gruppenplan, B-2 erster Punkt von 4.C; E-B2 vor 4.K | Projektdatei `ap4/AP4_4B_ENTSCHEIDUNGEN.md` |
| 4.D Messbasis K1 | **abgenommen am 10.12.2026, 22:19**. 4.D-2: Crate `proxy-bench` und `proxy bench pruefen/einfrieren/auswerten` (`docs/MESSBASIS.md`); lokal (Linux) `cargo test --workspace` 114 bestanden, 0 fehlgeschlagen, 1 ignoriert; Clippy Linux und `x86_64-pc-windows-gnu` sowie `cargo deny` PASS. 4.D-3: Aufgabenpaket `bench/aufgabenpaket` mit 30 Aufgaben (A 8, B 6, C 6, D 5, E 3, F 2) und Prüfsätzen; jeder Prüfsatz mit `bench/ablauf/pruefsatz_validieren.sh` validiert (Basisstand rot, Referenz grün, C02 mit Mutation rot; D am Code bestätigt). 4.D-4: nach Freigabe eingefroren, Paket-Hash `7145e7d05a565533425a17b7f60e48927b2f1ca2d8d1fa6eb201d9820700b5c6`. 4.D-5 in Arbeit: `proxy bench auftrag/ausgabe/antwort/satz` und Ablauf `bench/ablauf/k1_lauf.sh` (Agent und Prüfer als eigene Benutzer, ohne Netz, verdeckte Ordner); lokal `cargo test --workspace` 121 bestanden, 0 fehlgeschlagen, 1 ignoriert, Clippy Linux und `x86_64-pc-windows-gnu` PASS; Trockenlauf mit Platzhalter-Agent (keine Messung) durchgelaufen. Funktionsprobe mit dem vorhandenen Modell qwen3:4b (Q4_K_M, nur CPU, keine Messung): D01 und A01 `ABGEBROCHEN` an der Wanduhrgrenze 1800 s, echte Werkzeugaufrufe im isolierten Agenten, Protokolle mit `bench auswerten` auswertbar (Exit 0); E01 durch Neustart der Umgebung unterbrochen, Abbruch und Fortsetzen nur im Trockenlauf geprüft. 4.D-5 abgenommen am 10.12.2026, 12:42, mit diesen Einschränkungen; Abbruch und Fortsetzen sowie die Prüfphase werden in der Vorprüfung von 4.D-6 mit GPU nachgeholt. 4.D-6: Modus `lokal`, Serie, Vorprüfung und WSL-Abbild (`31713a6`, `b163c1b`); Vorprüfung auf der GPU am 10.12.2026 (keine Messung): Ladetest PASS, VRAM-Spitze 12.754 / 10.636 MiB, Proben A01 PASS, D01 FAIL, E01 FAIL. Danach K1 festgeschrieben (Kontext 32.768, `--tensor-split 1,1`), Tokens im Modus `lokal` aus dem Serverlog, Sperrliste der Serverargumente erweitert (`bench/ablauf/k1_server.sh`), Abbruchgrund in `vorpruefung.log`; lokal `cargo test --workspace` 125 bestanden, 0 fehlgeschlagen, 1 ignoriert. Messlauf K1 am 10.12.2026 (3 Wiederholungen, 90/90 Läufe, Paket-Hash `7145e7d0…b5c6`): Erfolg 0,411 ± 0,107; PASS 37, FAIL 13, ABGEBROCHEN 40 (Tokenbudget). Erratum: D01 in Wiederholung 3 als ABGEBROCHEN protokolliert, richtig FAIL (vom Server abgelehnte Anfragen mitgezählt; Zählung korrigiert in `21c20c2`). Bericht und Rohdaten: Projektdateien `ap4/AP4_4D_MESSBASIS.md` Abschnitte 13 bis 15, `ap4/messlauf-4d6/` | Projektdatei `ap4/AP4_4D_MESSBASIS.md`, `docs/MESSBASIS.md` |
| 4.C-1 Analyse und Priorisierung | **abgenommen am 10.12.2026, 22:50** (D-1 bis D-5 wie empfohlen): Claude Code (öffentliche Doku vom 10.12.2026, beobachtetes Verhalten) und Goose `9cb35ed` je Thema, Vergleichsmatrix M-01 bis M-38, Priorisierung P1 bis P9, Integrationskonzepte IK-1 bis IK-10, Zuordnung zu 4.C bis 4.J. Grundlage zusätzlich: neue Auswertung der 90 K1-Läufe (Werkzeugaufrufe, Werkzeugfehler, Selbstprüfung). Kein Code geändert | Projektdatei `ap4/AP4_4C1_ANALYSE.md`, `ap4/4c1/` |
| 4.C Anbindung | **abgenommen am 11.12.2026, 01:50** (Karte „Abnehmen, 2 Werkzeuge fest sperren“: `manage_extensions` und `manage_schedule` zusätzlich als Invarianten, Tests GB-27, GB-28). Begonnen 10.12.2026, 22:50. **B-2 Garantietabelle (Integrationskriterium 4)** umgesetzt nach Spezifikation (Variante B, F-1 bis F-4), ADR-016: Tabelle `crates/proxy-sandbox/garantien/tabellen.json` (Windows-AppContainer, psb/2, Broker 0.5.0, `tabelle_version` 1; 19 `ENFORCED` mit CI-Belegen, 7 `NOT_SUPPORTED` mit Grund), Gate in `lauf_vorpruefen` (Mindestgarantien, GCC-Ketten zusätzlich G-22; fail closed), additives Feld `garantien` in `sandbox.angefordert`. Abweichung: Version aus dem `hello` der Gegenstelle statt aus der `BrokerInfo` des Aufrufers. Lokal (Linux) `cargo test --workspace` 137 bestanden, 0 fehlgeschlagen, 1 ignoriert (12 neu: T-1 bis T-4); `cargo fmt`, Clippy Linux und `x86_64-pc-windows-gnu` PASS. [CI] Lauf 48658047534 zu 5d15c10: 9/9 Jobs PASS; T-5 im selben Lauf: 18 E2E-Belege (`broker e2e`), 3 GCC-Belege (`gcc einzelschritte`), 11 C-Belege (`broker (MSVC)`, CTest bestanden, kein Fall NICHT AUSGEFUEHRT), Gegenprobe ohne `E2E-T7 ok` erkannt. **Integrationskriterium 4 nach Spezifikation erfüllt.** **R-2** (Spezifikation `ap4/R2_SPEZIFIKATION.md`) begonnen: Modul `proxy-sandbox::ablage` (Sperre `harness.lock`, Prüfung von Ordner und Dateien unter Linux und macOS, Regel für Besitzer und DACL als Modell), Test zweier Verbindungen auf einen Event Store; F-1 bis F-4 am 10.12.2026, 23:35 freigegeben: Windows-DACL-Prüfung (`win::sicherheit`, nur lesende Aufrufe, Nachtrag ADR-006), Regel nach ADR-017, R2-5 mit `icacls` nur im Job `broker e2e`. [CI] Lauf 48664117487 zu 82b244d: 9/9 Jobs PASS; unter Windows echte DACL des Temp-Ordners gelesen und erfüllt, Sperre und zweiter Prozess (R2-6) PASS; R2-5: Schreibrecht für S-1-5-11 am Ordner und S-1-1-0 an der Datei abgelehnt. **R-2 abgenommen am 10.12.2026, 23:43.** Lokal (Linux) 143 bestanden, 0 fehlgeschlagen, 2 ignoriert. **Goose-Anbindung** (D-G1 Option A „eigener Workspace, Upstream holen“, 11.12.2026, 00:14; ADR-018): Workspace `goose-bridge/` mit `goose-holen` (Goose `9cb35ed` + P-A/P-B, Commit und Baum geprüft), eigener `Cargo.lock`, `deny.toml` und Hinweisdatei (G-1); `PolicyInspector` als erster Goose-Inspector, `shell`, Code-Modus und `read_image` mit URL immer gesperrt, Plugin-Hooks aus, jede Entscheidung als `policy.decision` im Event Store (G-2); Verknüpfung Sitzung ↔ Task (G-3); Architekturtest deckt `goose-bridge/crates/*/src` ab (G-4); `proxy-goose` (starten, sitzungen, abmelden, pruefen, umgebung), IK-1a (`GOOSE_MAX_TOOL_RESPONSE_SIZE` = Kontext × 3/8, eigener Goose-Ordner), IK-5 (`read_image` nur Bilder, `analyze` nicht C/C++, Hinweis an das Modell über P-B) (G-5). Lokal (Linux) Bridge 35 bestanden, 0 fehlgeschlagen; Goose-Tests der Patches 5/5; Kern 145 bestanden, 0 fehlgeschlagen, 2 ignoriert. [CI] Läufe 48673583019 (d29f4e1), 48675326730 (815e934), 48675830279 (fd0c30a), 48675940030 (3f341c4): je 12/12 Jobs PASS; Lauf 48678495436 (a8fbf0c): `goose-bridge (windows-2025)` FAIL (ungenutztes `mut` nur unter Windows), behoben in 507905d; Lauf 48679710255 (507905d): 12/12 Jobs PASS, Bridge-Tests 35/35 unter Linux, Windows und macOS. Grenzen: noch kein Zug mit Modell (4.G), ohne `shell` kein Lesewerkzeug für Text in Goose (4.F) | `docs/DECISIONS.md` ADR-016, ADR-018, `goose-bridge/README.md`, Projektdateien `ap3/B2_GARANTIETABELLE_SPEZIFIKATION.md`, `ap4/AP4_4C_GOOSE_ANBINDUNG.md` |
| 4.E Verifikation, Teil 4.E-a | **4.E-a abgenommen am 11.12.2026, 17:31** (Karte „Abnehmen, Punkte mit 4.G klären“: Broker-Start aus `proxy-goose` und Freigabe eines Plans per Befehl werden vor 4.G geklärt). 4.E-b siehe nächste Zeile. Begonnen 11.12.2026, 01:50 nach der Abnahme von 4.C. Plan (D-E1 bis D-E6) und Spezifikation 4.E-1 (F-E1 bis F-E4) am 11.12.2026, 02:08 wie empfohlen freigegeben; Befund kanonisches JSON am 11.12.2026, 13:48 mit Option A entschieden. Umgesetzt: V-2 Prüfplan und Diagnosen (`proxy-sandbox::pruefplan`, `diagnose`), V-3 Freigabe je Prüfplan (ADR-019: Kontingent höchstens 8 Läufe und 24 Stunden, Wächter W-1 bis W-8, Abschluss nur mit bestandenem Prüflauf je Rezept, F-E4), Befund kanonisches JSON (`proxy_store::canonical_json`, Event Store, Broker-Freigaben und Prüfplan mit sortierten Schlüsseln, im Kern Byte für Byte wie zuvor), V-4 Werkzeug `build` (eingebaute Goose-Erweiterung `proxy_verify`, D-E1), V-5 Stop-Gate als P-B-Operation (IK-4; IK-2 mit Lagemeldung und `NOT_VERIFIED`; Tests mit aufgezeichneten K1-Folgen), V-6 E2E mit echtem Broker 0.5.0 und GCC 15.2.0 im AppContainer (nur Windows, D-E4). Lokal (Linux): Kern `cargo test --workspace` 207 bestanden, 0 fehlgeschlagen, 2 ignoriert; Bridge 60 bestanden, 0 fehlgeschlagen; `cargo fmt`, Clippy (`-D warnings`) Linux und `x86_64-pc-windows-gnu` in beiden Workspaces PASS; keine neuen Abhängigkeiten. [CI] Läufe 48689392224 (71b0e2b), 48708890104 (125ab72), 48787527053 (ccd663f): je 12/12 Jobs PASS; 48790833174 (8f1a612): `test (windows-2025)` FAIL (Gültigkeit von 50 ms eines Plans im Test abgelaufen), behoben in eb5e258 mit gestellter Uhr; 48791355199 (eb5e258): 10 Jobs PASS, beide macOS-Jobs nach 15 Minuten ohne Runner abgebrochen (0 Schritte, nicht der Code); 48795444996 (0f5a534): 12/12 Jobs PASS; 48796493419 (9570138): E2E `proxy_verify` im Job `gcc einzelschritte` PASS (VERIFY-00 bis VERIFY-05, `VERIFY-ENDE ok`: FAIL mit echter GCC-Diagnose, Stop-Gate ohne Ziehung, PASS mit Nachweis und Abschluss, Lagemeldung nach 3 Läufen und `NOT_VERIFIED`, Hash-Kette mit 217 Ereignissen intakt). Grenzen: Stop-Gate im E2E als Goose-Operation direkt aufgerufen, noch ohne Modell (4.G); unter Linux und macOS kein echter Lauf (fail closed). [offen, Klärung vor 4.G] Start und Abgleich des Brokers aus `proxy-goose` unter Windows sowie Vorlegen und Freigeben eines Plans über die Befehlszeile; Ort, an dem Goose und Broker für die Messung zusammen laufen (D-E6). 4.E-b (Einzelläufe, Ausführen gebauter Programme) mit eigener Spezifikation | `docs/DECISIONS.md` ADR-019, `docs/TASK_STATES.md`, `goose-bridge/README.md`, Projektdateien `ap4/AP4_4E_VERIFICATION_PLAN.md`, `ap4/AP4_4E1_SPEZIFIKATION_ENTWURF.md` |
| 4.E Verifikation, Teil 4.E-b | **4.E-b abgenommen am 14.12.2026, 18:18** (Karte „Abnehmen, sobald macOS grün“; Bedingung erfüllt: `goose-bridge (macos-15)` im Lauf 49331234712 zu b5b99b8 im dritten Versuch um 18:10 PASS, damit 12/12 Jobs). Damit ist 4.E abgeschlossen. Spezifikation am 11.12.2026, 17:42 wie empfohlen freigegeben (F-B1 A: fester Allowlist-Eintrag `programm.pruefling`, der Harness legt die Datei ab, Hash-Bindung, keine Änderung am Broker; F-B2: die Freigabe des Plans (Version 2) deckt Bauen und Testen, ein Testlauf je Ziehung, kein eigenes Kontingent; F-B3: PASS nur mit Ende `normal` und Exit 0; F-B4: erst Code und CI, Zielrechner gesondert). Umgesetzt: B-V1 Prüfplan Version 2 mit Testschritt (B-11, B-12; Hash von Version-1-Plänen unverändert), B-V2 Testziehung `draw_test_run` mit WT-1 bis WT-6 an Plan, Ziehung, Rezept und SHA-256 der Ablage gebunden, Ablage des Prüflings (`proxy-sandbox::pruefling`), WT-5 und WT-7 vor dem Start, Abschluss nur mit bestandenem Testlauf (B-14), B-V3 `build` und Stop-Gate mit Testergebnis (Testausgabe als Daten markiert, B-13; IK-2 mit Fingerabdruck der Testausgabe), B-V4 E2E im Job `gcc einzelschritte` (VERIFY-06 bis VERIFY-12), B-V5 Doku und Meldung `Check aborted` nach einer Ziehung. Verschärfung über die Spezifikation hinaus: ein Einzellauf startet `pruefling` nie. [Annahme] Unveränderte Dateien nach einem Test mit Ende `normal` und Exit ≠ 0 baut das Stop-Gate nicht neu. Lokal (Linux): Kern `cargo test --workspace` 233 bestanden, 0 fehlgeschlagen, 2 ignoriert; Bridge 70 bestanden, 0 fehlgeschlagen; `cargo fmt`, Clippy (`-D warnings`) Linux und `x86_64-pc-windows-gnu` in beiden Workspaces PASS; rustdoc ohne Warnung; keine neuen Abhängigkeiten. Mutationsprüfung B-V2: 28 Mutationen, 26 erkannt, 2 gleichwertig; B-V3: 17 Mutationen, alle erkannt. [CI] Läufe 49318178302 (fb9cfe4), 49322701251 (a258ae7): je 12/12 Jobs PASS; 49325083104 (3ab6236): Windows und Linux PASS; 49326383516 (1a1fe6d): E2E FAIL (Broker startet ohne Datei `pruefling.exe` nicht), behoben in 3648968; 49331234712 (b5b99b8): 12/12 Jobs PASS (beide macOS-Jobs erst im zweiten bzw. dritten Versuch mit Runner, vorher ohne Runner abgebrochen); 49326931269 (3648968): E2E PASS (VERIFY-06 Test rot über `build`, VERIFY-07 Gate hält ohne Ziehung, VERIFY-08 Test grün mit Abschluss und Hash der abgelegten Datei, VERIFY-09 B-7 kein Kindprozess, kein Schreiben außerhalb, 3 GiB Speicher verweigert, Wandzeit, VERIFY-10 B-9 kein Rest, VERIFY-11 B-6 beschreibbarer Ordner und Junction abgelehnt, danach PASS, VERIFY-12 Hash-Kette mit 969 Ereignissen). Zielrechner: Anleitung beschrieben, nicht ausgeführt (gesonderte Freigabe). [offen, Klärung vor 4.G] wie bei 4.E-a. | `docs/DECISIONS.md` ADR-019 (Nachtrag 4.E-b), `docs/TASK_STATES.md`, `docs/PRUEFLING_ZIELRECHNER.md`, `goose-bridge/README.md`, Projektdatei `ap4/AP4_4E_B_SPEZIFIKATION_ENTWURF.md` |
| 4.F Project Intelligence, Library Knowledge | **abgenommen am 14.12.2026, 22:17** (Karte „Abnehmen, sobald CI grün“; Bedingung erfüllt: CI-Lauf 49394725965 zu e19d785 mit 12/12 Jobs PASS, beide macOS-Jobs im zweiten Versuch um 22:45 nach Abbruch ohne Runner). Begonnen 14.12.2026, 18:25 nach der Abnahme von 4.E. Plan `ap4/AP4_4F_PLAN.md` mit D-F1 bis D-F8 am 14.12.2026, 21:17 wie empfohlen freigegeben (ADR-021). Befund während I-6: unter macOS konnte eine andere Groß-/Kleinschreibung Verbotsregeln umgehen (Goose-Werkzeuge mit Pfad seit 4.C); Entscheidung 14.12.2026, 21:16 „Genaue Schreibweise erzwingen“, umgesetzt als ADR-020 in `proxy-policy` (7ee1c3f). Umgesetzt: F-V1 Crate `proxy-index` mit `read` und `search` (13265b5, e243923); F-V3 Crate `proxy-knowledge` mit `find_function`, `describe`, `contract`, Sperrliste und Hinweistext (9dbdae8); F-V4 eingebaute Goose-Erweiterungen `proxy_index` und `proxy_knowledge` mit Richtlinie (Inspector `read` auf den aufgelösten Pfad, Werkzeug prüft jeden Eintrag), IK-5-Hinweise (2054647, 54540e8); F-V2 tree-sitter für C/C++: `symbols`, `includes`, `callers`, Index im Speicher mit Nachführen, `search` nach Endung, `check_usage` gegen Registry und Sperrliste (bd7c5d1); F-V5 Auswertung D01 bis D05 ohne Modell und Windows-E2E mit echten Pfaden (48ea57f, aa4fdfe). Neue Abhängigkeiten nur wie D-F2 (cargo-deny PASS). Lokal (Linux): Kern `cargo test --workspace` 276 bestanden, 0 fehlgeschlagen, 3 ignoriert; Bridge 87 bestanden, 0 fehlgeschlagen; `cargo fmt`, Clippy (`-D warnings`) Linux und `x86_64-pc-windows-gnu` in beiden Workspaces PASS; rustdoc ohne Warnung. Mutationsprüfung F-V1 18 (16 erkannt, 2 gleichwertig), F-V3 13 (12, 1 gleichwertig), F-V4 14 (13, 1 nur mit Fehlerinjektion), ADR-020 5 (3 unter Linux, 2 nur unter Windows und macOS erkennbar; die Tests verlangen dort jetzt ein Dateisystem ohne Unterscheidung), F-V2 13 (alle). [CI] Läufe 49350232251 (e243923), 49353868945 (2054647, zweiter Versuch), 49383902339 (7ee1c3f), 49388866285 (bd7c5d1): je 12/12 Jobs PASS; 49390258934 (48ea57f): Auswertung D01 bis D05 im Job `test (ubuntu-24.04)` PASS, **25 von 25 Antwortschlüsseln** in höchstens 3 Aufrufen je Frage; `goose-bridge (windows-2025)` FAIL im neuen Schritt „Lesewerkzeuge E2E“ an einer zu strengen Testerwartung (gesuchter Name steht in der Antwort; Verhalten richtig), korrigiert in aa4fdfe; 49392434510 (aa4fdfe): Windows-E2E PASS mit INDEX-E2E-01 (Junction nicht gelesen, nicht betreten, als Link genannt), INDEX-E2E-02 (8.3-Kurzname `GEHEIM~1` abgelehnt, nichts gelesen), INDEX-E2E-03 (andere Schreibweise von Richtlinie und Werkzeug abgelehnt), INDEX-E2E-04 (Laufwerk, UNC, `\\?\` abgelehnt), `INDEX-E2E-ENDE ok`, 11 Jobs PASS, `test (macos-15)` ohne Runner abgebrochen (NOT_EXECUTED, im Folgelauf PASS); die Tests der Schreibweise liefen unter Windows und macOS im Zweig für Dateisysteme ohne Unterscheidung (Lauf 49390258934). Grenzen: noch kein Zug mit Modell (4.G); der Registry-Pfad wird mit dem Zug durchgereicht (4.G); die Messung „Gruppe D besser als K1“ folgt nach 4.G mit eigener Freigabe (D-F8); `clib` `db1a0e0` hat keine Sperrliste. | `docs/DECISIONS.md` ADR-020, ADR-021, `docs/POLICY.md`, `goose-bridge/README.md`, Projektdatei `ap4/AP4_4F_PLAN.md` |
| 4.G Resource Manager, Teil 4.G-a | **4.G-a abgenommen am 15.12.2026, 14:30** (Karte „4.G-a abnehmen“; Grundlage: CI-Lauf 49535990581 zu 65f975d 12/12 PASS, Skill-Sperre auf allen drei Wegen geprüft). 4.G-b und die Messungen bleiben mit eigener Freigabe offen. Verlauf: Abnahme zunächst ausgesetzt (Abnahmeprüfung 15.12.2026: Kriterien des Plans erfüllt, CI-Lauf 49442033364 zu a7a74c6 12/12 PASS; Befunde S-1 Skills aus Repository und Home-Ordner ohne Richtlinie im Systemprompt, S-2 Slash-Befehl `/<skill>` lädt Skill-Inhalt ohne Richtlinie, ADR-022. Entscheidung 15.12.2026, 11:47 (ersetzt 11:23, `load_skill` ohne feste Sperre): **Skill-System von Goose vollständig gesperrt**; Plan `ap4/AP4_4G_SKILLSPERRE.md` am 15.12.2026, 12:11 freigegeben; umgesetzt mit Patch P-C (`StateMachineServicesConfig::skills`, die Bridge setzt immer `false`: keine Skill-Liste im Systemprompt, keine Skill-Befehle, kein `load_skill`) und der Invariante `load_skill`; Negativtests im ganzen Zug, Goose-Tests `embedder_skills::*`, Gegenproben M-1 bis M-8 erkannt; lokal Bridge 121, Kern 298 bestanden, 0 fehlgeschlagen; CI-Lauf 49535990581 zu 65f975d 12/12 PASS im ersten Versuch, Skill-Negativtests auf Linux, macOS und Windows). Begonnen 14.12.2026, 23:01 nach der Abnahme von 4.F. Plan `ap4/AP4_4G_PLAN.md` mit D-G1 bis D-G8 am 14.12.2026, 23:14 wie empfohlen freigegeben (ADR-022): 4.G-a Code und CI, Abnahme ohne Messung; 4.G-b (Modellserver-Start durch den Proxy, E-5) und alle Messungen mit eigener Freigabe. Umgesetzt: G-V1 Crate `proxy-models` (Profildatei, Loopback, Hashes, Kontext, Slots, `server_args`-Allowlist, VRAM-Budget 90 %, Routing-Tabelle; `ablage::geschuetzt_lesen`, RM-1, RM-3, RM-4; 40800c0); G-V2 Routing (Regel, Entscheider, Standardstufe) und Warteschlange je Profil mit Frist, Warten ändert den Task-Zustand nicht (RM-5, RM-9; c829b19); G-V3 `ProfilProvider` (OpenAI-kompatibel, nur `/v1/chat/completions`, jeder Aufruf belegt einen Slot und steht als `goose.modell_aufruf` im Event Store), Identität über `/props` (RM-2, RM-10), `LokalerEntscheider` auf S1 (`goose.routing`), Schlüssel nur aus der Umgebung (RM-8; 41835d9); G-V4 `proxy-goose plan vorlegen`, `plan freigeben`, `plan ablehnen` (RM-6; f83c40b); G-V5 `proxy-goose zug` (RM-7 vor allem anderen, Broker nur im Programm unter Windows über den Launcher und nur abgeglichen, Goose-Zug mit Bridge und allen Erweiterungen, Abschluss nach Gate-PASS), `profil pruefen`, `profil befehl`, Kontext und Ausgabegrenze aus dem Profil (IK-1a), Architekturtest (06960c8); G-V6 Doku. Abweichung vom Plan: Ereignisse `goose.modell_aufruf` und `goose.routing` statt `modell.aufruf` (Schreibweg `record_goose`, `proxy-tasks` unverändert). Befund vor der Skill-Sperre: Goose bot dem Modell `load_skill` an; der Aufruf ging durch die Richtlinie und wurde ohne Regel abgelehnt. Ein Auftrag mit `!` (direkter `shell`-Aufruf in Goose) wird abgelehnt; im ganzen Zug getestet. Lokal (Linux): Kern `cargo test --workspace` 298 bestanden, 0 fehlgeschlagen, 3 ignoriert; Bridge 116 bestanden, 0 fehlgeschlagen; `cargo fmt`, Clippy (`-D warnings`) Linux und `x86_64-pc-windows-gnu` in beiden Workspaces PASS; rustdoc ohne Warnung; `cargo deny` Bridge PASS; keine neuen externen Abhängigkeiten. Gegenproben: G-V1 12, G-V2 10, G-V3 19, G-V4 10, G-V5 17, alle erkannt. [CI] 49405643672 (40800c0): 11 Jobs PASS, `test (macos-15)` ohne Runner abgebrochen (NOT_EXECUTED); 49407100313 (c829b19): 12/12 PASS; 49435834722 (41835d9): `test (windows-2025)` FAIL im vorhandenen Kerntest `proxy-store` `two_connections_append_concurrently_and_keep_one_chain` („database is locked“ nach 21 s; kein Bezug zu 4.G, im nächsten Lauf mit demselben Code PASS, Test unverändert), `test (macos-15)` ohne Runner abgebrochen, übrige PASS; 49437017821 (f83c40b): 12/12 PASS; 49440404985 (06960c8): 12/12 PASS im ersten Versuch, darin Windows-E2E `e2e_zug` (ZUG-00 Journal mit Freigabe, ZUG-01 Zug mit echtem Broker 0.5.0 und GCC im AppContainer, Stop-Gate PASS, Task COMPLETED, 2 Modellaufrufe; ZUG-02 fremder Event Store abgelehnt; ZUG-03 relativer Pfad abgelehnt; `ZUG-ENDE ok`) und `tests/zug.rs` auf drei Plattformen. Grenzen: Modell im Test ist ein Skript-Server (kein Modell, keine Leistungsaussage); die Roadmap-Kriterien „VRAM bleibt unter der Grenze“ und „Modellaufrufe je Aufgabe sinken“ bleiben bis zur Messung mit eigener Freigabe offen (D-G1, D-G8), ebenso Auswahl für `standard`, Messort (D-E6) und D-F8. | `docs/DECISIONS.md` ADR-022, `docs/TASK_STATES.md`, `goose-bridge/README.md`, Projektdatei `ap4/AP4_4G_PLAN.md` |
| 4.H Context Engine | **4.H abgenommen am 15.12.2026, 22:16** (Karte „4.H abnehmen“; Grundlage: CI-Lauf 49630027033 zu 9d79378 12/12 PASS auf Linux, Windows und macOS; Abnahmevorlage `ap4/AP4_4H_ABNAHME.md`). Kriterium „Tokens je Aufgabe sinken bei gleicher Erfolgsquote“ bleibt bis zur Messung offen (D-H1, eigene Freigabe). Verlauf: H-V1 bis H-V10 am 15.12.2026. Plan `ap4/AP4_4H_PLAN.md` mit D-H1 bis D-H11 am 15.12.2026, 14:58 freigegeben (Karte „Wie empfohlen freigeben“); Abnahme ohne Messung (D-H1). H-V1 (IK-1b, D-H4, D-H5): Modul `proxy-goose-bridge::verdichtung`, Verdichtungswerte je Zug aus dem Profil, drei kürzere Vorlagen im Goose-Ordner, Zug nur mit eigenem Goose-Ordner und ohne fremde Vorlage; lokal (Linux) Bridge 131 bestanden, 0 fehlgeschlagen; Clippy Linux und `x86_64-pc-windows-gnu` PASS; Gegenproben M-1 bis M-7 erkannt. H-V2 (D-H9): Operation `proxy_kontext`, Ereignis `goose.verdichtung` je Verdichtung mit geänderten Dateien (SHA-256, Leseprüfung der Richtlinie); lokal Bridge 134 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-8 bis M-14 erkannt. H-V3 (D-H2): Kern-Crate `proxy-context` (Schichten mit hartem Budget, Inhalte als Daten, SHA-256 je Schicht, ohne Datei-, Netz- und Store-Zugriff); lokal Kern 311 bestanden, 0 fehlgeschlagen; Gegenproben M-15 bis M-24 erkannt. H-V4 (IK-1c): nach jeder Verdichtung genau eine Schicht mit Auftrag, Dateien und letzter Diagnose (R-H1 vorher per Test belegt), Ereignis `goose.kontext`, Feld `diagnosen` in `goose.stop_gate`; lokal Bridge 141 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-25 bis M-32 erkannt. H-V5 (IK-1d): drei Verdichtungen in Folge ohne neuen Nachweis beenden den Task mit `NOT_VERIFIED` (`kontext_erschoepft`); lokal Bridge 147 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-33 bis M-36 erkannt. H-V6 (D-H7): Artefaktablage im Ordner des Event Store, Verweis `artifact:<sha256>` bei gekürzten Antworten von `read`, `search`, `callers` und `build`, neues Werkzeug `proxy_index__artifact` (nur mit Regel, nur eigene Artefakte, Ereignis `goose.artefakt`); lokal Bridge 162 bestanden, 0 fehlgeschlagen, Kern 314 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-37 bis M-52 erkannt. H-V7 (D-H3): Ausschnitte (Orte der letzten Diagnose, Symbole der geänderten Dateien) und Verträge der gerufenen clib-Funktionen (gesperrte zuerst mit `DO NOT USE`, ohne Registry keine) in der Schicht; Schicht auch zu Zugbeginn (ohne Auftrag, frühere bleiben stehen); gemeinsame Leseprüfung `Bridge::lesen_pruefen`; lokal Bridge 172 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-53 bis M-64 erkannt. H-V8 (D-H8): Zusammenfassungs-Cache für große geänderte Dateien (Schlüssel aus SHA-256 des Inhalts, Modell-Hash, Vorlagenversion; Text als Artefakt, Treffer nur mit stimmendem SHA-256), sonst einmal von S1 geschrieben (Slot und `goose.modell_aufruf`), ohne S1 im Profil weder Aufruf noch Cache; nur erlaubte Dateien gehen an S1, die Antwort steht als ungeprüft gekennzeichnet nur als Daten in der Schicht; Ereignis `goose.zusammenfassung` ohne Text; lokal Bridge 182 bestanden, 0 fehlgeschlagen, Kern 315 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-65 bis M-76 erkannt; Qualität der Zusammenfassungen nicht abgenommen (Messung separat). H-V9: Test des stabilen Prompt-Anfangs (Systemprompt, Werkzeuge und Felder je Anfrage eines Zuges gleich, Verlauf wächst nur am Ende, Schichten am Ende; Kontrollfall `AGENTS.md` im Unterordner als bekannt erkannt; Datum nicht im Systemprompt); lokal Bridge 185 bestanden, 0 fehlgeschlagen; Clippy beide Ziele PASS; Gegenproben M-77 und M-78 erkannt; Trefferquote offen (Messung). H-V10: Doku abgeschlossen (ADR-023, `docs/ARCHITECTURE.md`, `docs/POLICY.md` Abschnitt „Lesen der Context Engine“, README-Überblick). Zwischen `ff4a763` und `fdd1f74` bekamen acht macOS-Jobs keinen Runner (NOT_EXECUTED, kein Testfehler); `9d79378` auf allen drei Plattformen grün. | `docs/DECISIONS.md` ADR-023, `goose-bridge/README.md`, Projektdatei `ap4/AP4_4H_PLAN.md` |
| 4.I Planung und Koordination, Teil 4.I-a | **4.I-a abgenommen am 16.12.2026, 12:58** (Karte „Abnehmen, zuerst 4.I-b“; Grundlage: CI-Lauf 49729619172 zu 41cab0f 12/12 PASS auf Linux, Windows und macOS; Abnahmevorlage `ap4/AP4_4I_ABNAHME.md`). Gruppe-E-Nachweis mit echtem Modell bleibt bis zur Messung offen (D-I11, eigene Freigabe). 4.J beginnt erst nach 4.I-b. Verlauf: **Plan freigegeben am 15.12.2026, 23:20** (Karte „Wie empfohlen freigeben“, D-I1 bis D-I13; Plan `ap4/AP4_4I_PLAN.md`). I-V2 umgesetzt: Kern-Crate `proxy-plan` (Format 1, Prüfung, Hash, Fortschreiben, Auswahl des nächsten Schritts, Unterschied, Plan-Schicht). Spezifikation I-V1 freigegeben am 15.12.2026, 23:46 (F-I1 bis F-I6); I-V3 umgesetzt: Freigabe je Arbeitsplan in `proxy-tasks` (Vorlegen, Start- und Schritt-Ziehung, Abschlusswächter, Planänderung). I-V4 umgesetzt: PLAN-Zug `proxy-goose planen` (nur lesend, Einreichung `proxy_plan__submit_plan`, Phasen-Invariante). I-V5 umgesetzt: Befehle `proxy-goose aufgabe anlegen|zeigen` und `arbeitsplan zeigen|vorlegen|freigeben|ablehnen|zurueckziehen`. I-V6 umgesetzt: Schritt-Ausführung nacheinander mit `proxy-goose schritt` (Schritt-Tasks mit eigener Sitzung, Prüfplan des Workflow, Abschluss nur nach PASS, Plan-Schicht). I-V7 umgesetzt: Planänderung mit neuer Freigabe (`arbeitsplan neu`, `proxy_plan__request_replan` im Schritt-Zug). I-V8 umgesetzt: keine doppelte Ausführung (Abbruch und Fortsetzen ohne zweite Ziehung oder zweiten Abschluss, Abgleich der Projektion vor jedem Schritt-Zug). I-V9 umgesetzt: End-to-End-Test mit echtem Broker und GCC in der Windows-CI (`tests/e2e_arbeitsplan.rs`), Dokumentation, Abnahmevorlage `ap4/AP4_4I_ABNAHME.md` (Projektdatei). Windows-CI zu I-V8: Stapelüberlauf des Programms `proxy-goose` im Hauptthread, behoben mit 41cab0f (Arbeitsthread mit 8 MiB). 4.I-b (Koordinator, Workspace Manager) mit eigener Spezifikation, als Nächstes; IK-7 bis zur Messung zurückgestellt. | ADR-024 |
| 4.I Planung und Koordination, Teil 4.I-b | **4.I-b abgenommen am 21.12.2026, 17:56** (Karte „Abnehmen wie vorgelegt“, einschließlich Stufe der Rolle ohne Entscheider in Runden; Grundlage: CI-Lauf 50837392643 zu eb5449a 12/12 PASS auf Linux, Windows und macOS, Windows-E2E `STRANG-ENDE ok`; Abnahmevorlage `ap4/AP4_4I_B_ABNAHME.md`). Laufzeitgewinn und Gruppe E mit Modell offen bis zur Messung mit eigener Freigabe. Als Nächstes 4.J. Verlauf: **Spezifikation freigegeben am 16.12.2026, 16:49** (Karte „Wie empfohlen freigeben“, F-P1 bis F-P10 mit S-A, S-B, S-C; `ap4/AP4_4I_B_SPEZIFIKATION.md`). Reihenfolge I-V10 Nebenläufigkeit, I-V11 Workspace Manager, I-V12 Koordinator, I-V13 Nachweis. I-V10 umgesetzt: mehrere Züge in einem Prozess (Dienste je Sitzung, ein Broker für mehrere Züge, kein Lauf nach Abbruch beim Warten, Vorlagen der Verdichtung je Prozess belegt; Tests `tests/nebenlaeufig.rs`, Bericht `ap4/AP4_4I_B_NEBENLAEUFIGKEIT.md`). Kein Goose-Patch nötig. CI zu `cfb09a5`: Linux und Windows PASS, macOS ohne Runner NOT_EXECUTED. I-V11 umgesetzt: Workspace Manager mit einem Strang (`proxy_goose_bridge::strang`: Arbeitskopie im Ordner des Event Store mit Leseentscheidung je Datei, Richtlinie über den logischen Pfad, Übernahme nach eigenem PASS als schneller Vorlauf mit Vorhersage des Dateistands, Auffrischen höchstens 3-mal, sonst Konflikt mit `BLOCKED`, Fortsetzen nach Abbruch; bis I-V12 nur über `ablauf::Schrittoptionen`, `proxy-goose` unverändert; Tests `tests/strang.rs`). CI zu `07f1d6b` (Lauf 49853618512): 12/12 PASS auf Linux, Windows und macOS; damit sind I-V10 und I-V11 auch unter macOS nachgewiesen. I-V12 umgesetzt: Koordinator mit bis zu K Strängen (Planfeld `parallel` 1 bis 4, Z-8' in `proxy-tasks`, Runde in `proxy-goose schritt` mit Stufe der Rolle, Slots und Kontextgröße, ausdrückliche Frist für `build`, gescheiterter Strang hält den Workflow nach der Runde an, Planänderung bricht die anderen Züge ab, `--straenge` senkt K; Befunde: Übernahme nach verbrauchtem Prüfplan, `pruefung::plan_der_nachweise`, und keine andere Übernahme und kein Zug, solange eine begonnene Übernahme nicht beendet ist; Tests `tests/koordinator.rs`, Gegenproben M-248 bis M-258 11 von 11 erkannt, Bericht `ap4/AP4_4I_B_KOORDINATOR.md`). I-V13 umgesetzt: Nachweis „parallele Stränge ohne Kollision“ (KI-13.1 bis KI-13.3 mit Skript-Server in `tests/koordinator.rs`; Windows-E2E KI-13.4 `tests/e2e_straenge.rs` mit echtem Broker und GCC im Job `gcc einzelschritte`), Doku (ADR-025, Nachträge ADR-019 und ADR-024, TASK_STATES, POLICY, Angriffsfälle AK-1 bis AK-16, ARCHITECTURE, READMEs), Abnahmevorlage `ap4/AP4_4I_B_ABNAHME.md`. Laufzeitgewinn und Gruppe E mit Modell offen bis zur Messung mit eigener Freigabe. | ADR-025 |
| 4.J Recovery und Memory, Teil 4.J-a | **4.J-a abgenommen am 22.12.2026, 01:24** (Karte „Abnehmen wie vorgelegt“; Grundlage: CI-Lauf 50930670672 zu 92e4408 12/12 PASS auf Linux, Windows und macOS, Windows-E2E `WA-ENDE ok`; Abnahmevorlage `ap4/AP4_4J_ABNAHME.md`). Plan freigegeben am 21.12.2026, 23:22 (D-J1 bis D-J10). J-V1 Ende eines Zuges im Event Store (`goose.zug`), J-V2 Wiederaufnahme-Befund (`goose.wiederaufnahme`), J-V3 Hinweis an das Modell, J-V4 `proxy-goose broker zeigen` und `broker recover` (ein Befehl mit Bestätigung, freigegeben 22.12.2026, 00:45), J-V5 Nachweis Gruppe E ohne Modell (KJ-5.1 bis KJ-5.6, doppelte Schritte 0). Lokal Bridge 302, Kern 362 bestanden, 0 fehlgeschlagen; Gegenproben 39 von 41 erkannt (M-298 und M-300 ohne Wirkung auf die Ziehung). Offen: Ausgang `fehler` eines Zuges und eigener Angriffstest zu AJ-7 nicht getestet; `broker recover` auf dem Zielrechner nicht ausgeführt; Gruppe E mit Modell nicht gemessen (4.K, eigene Freigabe) | `docs/DECISIONS.md` ADR-026, `docs/TASK_STATES.md`, `docs/POLICY_ATTACK_CASES.md` (AJ-1 bis AJ-8), Projektdateien `ap4/AP4_4J_PLAN.md`, `ap4/AP4_4J_A_RECOVERY.md`, `ap4/AP4_4J_ABNAHME.md` |
| 4.J Recovery und Memory, Teil 4.J-b | **4.J-b abgenommen am 22.12.2026, 11:10** (Karte „Abnehmen wie vorgelegt“; Grundlage: CI-Lauf 50942598752 zu 995706b 12/12 PASS auf Linux, Windows und macOS, nach Wiederholung eines macOS-Jobs ohne Runner; Abnahmevorlage `ap4/AP4_4J_B_ABNAHME.md`). 4.J ist damit abgeschlossen. Als Nächstes Plan für 4.K, Messungen nur mit eigener Freigabe. Spezifikation (J-V6) freigegeben am 22.12.2026, 01:34 (Karte „Wie empfohlen freigeben“, F-M1 bis F-M10 einschließlich fester Sperre von Goose `memory` und `chatrecall`). J-V7 Einträge mit Nachweis (`goose.wissen`, `proxy-goose wissen anlegen`, `zeigen`, `zurueckziehen`, genau ein Systemeintrag je abgeschlossenem Workflow), J-V8 Abruf (Schicht `wissen`, Werkzeug `proxy_knowledge__memory`, nur mit erlaubender Regel), J-V9 Nachweis (KJ-7.1 bis KJ-9.6, AJ-9 bis AJ-17). Lokal (Linux) Bridge 329, Kern 373 bestanden, 0 fehlgeschlagen; Gegenproben 37 von 37 erkannt. CI: J-V7 (`5f4e610`, Lauf 50939216196), J-V8 (`eda914e`, Lauf 50941197464) und J-V9 je 12/12 PASS. Nutzen mit Modell nicht gemessen (4.K, eigene Freigabe) | ADR-027, Nachtrag ADR-023, `docs/POLICY.md`, `docs/POLICY_ATTACK_CASES.md` (AJ-9 bis AJ-17), `goose-bridge/README.md`; Projektdateien `ap4/AP4_4J_B_SPEZIFIKATION_MEMORY.md`, `ap4/AP4_4J_B_MEMORY.md` |
| 4.K Leistungsnachweis, Teil 4.K-a | **4.K-a abgenommen am 22.12.2026, 16:33** (Karte „Abnehmen wie vorgelegt“; Grundlage: CI-Lauf 51067307090 zu 575eca1 15/15 PASS auf Linux, Windows und macOS, nach Wiederholung eines macOS-Jobs ohne Runner; Abnahmevorlage `ap4/AP4_4K_A_ABNAHME.md`). Als Nächstes Vorlage für 4.K-b. Plan freigegeben am 22.12.2026, 11:36 (D-K1 bis D-K9), Spezifikation am 22.12.2026, 11:53 (F-K1 bis F-K9; `ap4/AP4_4K_A_SPEZIFIKATION_MESSFAEHIGKEIT.md`). K-V2 umgesetzt: Prüfplan Version 3 mit Abbildung und Beigaben, Vorlagen für `clib` in `bench/k2/` (ein voller Prüflauf von `clib` dauert mit echtem Broker in der Windows-CI 2,3 bis 2,8 s). K-V3 umgesetzt: Aufgabe ohne Prüfplan (endet `NOT_VERIFIED`), `store anlegen`, `broker einrichten`, `plan vorlegen --vorlage`, `kennzahlen`. K-V4 umgesetzt: Messablauf `bench/k2/k2_block.ps1` mit einer Freigabeliste je Block, Messpaket ohne Prüfsätze, Auswertung in der Cloud, `--frist-s` und `--mitschrift`; Trockenlauf mit Skript-Server statt Modell. K-V5 umgesetzt: Programmpaket aus der CI und Anleitung in zwölf Einzelschritten. **Keine Messung**, nichts auf dem Zielrechner ausgeführt; 4.K-b (K2), der Weg zum Modellserver und K3 brauchen je eine eigene Freigabe. | ADR-028; `tests/pruefplan_v3.rs`, `VERIFY-13` bis `VERIFY-15`, CI-Job `k2-paket`; `tests/unchecked.rs`, `tests/ohne_pruefplan.rs`, `tests/messbefehle.rs`, `MB-01` bis `MB-06`; `tests/steuerung.rs`, `K2-01` bis `K2-13`, `K2-20`, CI-Jobs `k2-auswertung`, `k2-programme` |
| 4.K Leistungsnachweis, Teil 4.K-b | **K-V6a umgesetzt.** CI-Lauf 51105100193 zu 64b2bae: 14 von 15 PASS, `test (macos-15)` dort NOT_EXECUTED (dreimal kein Runner), PASS im Lauf 51119965631 zu 3196441 (nur Doku geändert). K-V6b (Einrichtung und Probelauf) freigegeben am 22.12.2026, 18:43, läuft: Der Messordner im Benutzerordner ließ sich nicht anlegen; Korrektur ohne Rechteänderung (`E:\ProxySandbox\proxy-k2`) freigegeben um 22:19 (`ap4/AP4_4K_B_KORREKTURPLAN_ORDNER.md`). Plan freigegeben am 22.12.2026, 16:44 (Karte „Wie empfohlen freigeben“: D-K5 Variante B, D-KB1 bis D-KB5; `ap4/AP4_4K_B_PLAN.md`). K-V6a (Vorarbeit in Cloud und CI): Startskript für den Modellserver in `k1-bench` ohne Netz mit Weiterleiter nur auf `127.0.0.1`, neuer Schlüssel je Start, Seed-Prüfung vor jedem Lauf, Anleitung um Modellserver und Messung ergänzt, vier Probeaufgaben. Einrichtung und Probelauf auf dem Messrechner (K-V6b) und die Messung (K-V7) brauchen je eine eigene Freigabe. **Keine Messung**, nichts auf dem Zielrechner ausgeführt; die Weitergabe von Windows nach `k1-bench` ist NOT_EXECUTED. | ADR-029; `KS-1` bis `KS-7` (`bench/k2/test/server_pruefen.sh`), `K2-06`, `K2-07`, `K2-20`, `K2-21`; CI-Jobs `goose-bridge`, `k2-auswertung`, `k2-programme` |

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
| 3 (M4) | Named-Pipe-Server, Protokoll psb/1, Slot-Sperre (`BUSY`), Journal, Allowlist; Rust-Client, Launcher und Harness-Anbindung (PE-1 bis PE-6) | umgesetzt, CI grün, E2E nur in der CI | `broker/protocol/`, `broker/src/psb_*.c`, `crates/proxy-sandbox` |
| 4 (M5) | SB-1 bis SB-7 | umgesetzt bzw. geprüft (AP-3-Abschluss), CI grün; Grenzen siehe unten | `broker/src/sb_kern.c`, `psb_win.c`, E2E-SB1-7 |
| 5 (M6) | Rust-Client `proxy-sandbox` | Grundfunktion in Paket 3 enthalten (PE-1); Rest offen | – |
| 6 (M7) | Abnahme T0–T11 und SB-Tests auf dem Zielrechner, nur nach Freigabe | ausgeführt 09.12.2026: PASS=34 FAIL=0 NOT_EXECUTED=4 (T0-b/T0-d nur CI, T11 eigener Schritt) | `docs/ABNAHME_T0_T11.md` |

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

### Paket 3

Freigegeben am 07.12.2026 mit PE-1 bis PE-6 (ADR-011, ADR-006). CI-Lauf 47948303006 zu
Commit 0f39c66: alle Jobs grün.

| Job / Test | Ergebnis |
|---|---|
| broker (windows-2025, MSVC 19.52) | 5/5 CTest: `sb_kern_unit` 88, `sb_konfig_unit` 154, `sb_kern_appcontainer` 37, `psb_protokoll` 20.897, `psb_windows_unit` 72 Prüfungen, 0 Fehler |
| broker (windows-2025, MSYS2 UCRT64 gcc 16.2.0) | 5/5 CTest, dieselben Zahlen; `psb_windows_unit` 71 Prüfungen, Teilfall W-04 „8.3-Name“ **NICHT AUSGEFÜHRT** (keine Kurznamen auf dem Laufwerk) |
| broker e2e (windows-2025, MSVC + Rust) | E2E-01 bis E2E-11 bestanden (echter Broker, Wegwerf-AppContainer, Journal mit 29 Zeilen im Log) |
| test (windows-2025 / ubuntu-24.04 / macos-15), Rust 1.95.0 | je 63 bestanden; übersprungen: 2 (Windows, davon `broker_e2e`) bzw. 1 |
| cargo-deny | bestanden |

E2E-Fälle: 01 `hello` und Allowlist; 02 Echo und Quoting (leere Argumente, Leerzeichen, `"`,
Backslashes, `& | ^ % !`, Umlaute); 03 Exit-Code; 04 `BUSY`, Abbruch, `E_DUPLICATE`, `E_PATH`,
`E_LIMIT`; 05 Wandzeit; 06 Ausgabe über 64 KiB gekürzt, SHA-256 geprüft; 07 Verbindungsverlust
bricht ab (PE-2); 08 geordnetes Ende über stdin; 09 Broker während eines Auftrags hart beendet:
Neustart im Modus `recovery`, kein Start möglich (`E_RECOVERY`), nach `recover` bleibt die
`job_id` gesperrt; 10 Lauf über den Task-Manager bis `VALIDATING`; 11 falsches Token: `E_AUTH`,
Broker endet.

Der Bau mit gcc 15.2 (Zielrechner) ist **nicht ausgeführt**; die CI hat gcc 16.2. Jansson
erzeugt mit MSVC die Warnung C4267 und mit gcc `-Wstringop-overflow` in `load.c`; Jansson wird
unverändert und ohne `-Werror` gebaut.

Sicherheitsprüfung der Schnittstellen (Paket 3):

| Nr. | Befund | Bewertung |
|---|---|---|
| S-1 | Ein erlaubtes Programm kann abhängig von seinen Argumenten weitere Programme starten (z. B. `gcc -wrapper`, Plugins). Der Broker startet selbst nie eine Shell und nur Allowlist-Pfade; Kinder laufen im selben AppContainer und Job (Prozessgrenze). Argumente je Programm sind nicht eingeschränkt. | entschieden (ADR-012): Kindprozesse gesperrt, CI-Nachweis K9/E2E-03K |
| S-2 | Die Verbotsliste (Shells, Skript-Hosts, Interpreter) arbeitet über den Dateinamen und ist nicht vollständig. Maßgeblich ist die Allowlist. | bekannt |
| S-3 | Das Journal ist nur gesperrt, solange der Broker läuft. Die Hash-Kette erkennt Änderungen in der Mitte, nicht aber das Abschneiden ganzer Zeilen am Ende oder ein Neuschreiben (wie O-6). Abhilfe denkbar: letzten Journal-Hash im Event Store festhalten. Das Harness wiederholt einen Lauf trotzdem nie selbst (`RECOVERY_REQUIRED` braucht eine neue Freigabe). | behoben mit psb/2 (ADR-013): Anker im Event Store; Kürzung und Neuschreiben in E2E-09/E2E-12 erkannt |
| S-4 | Prozesse desselben Benutzers (Debuggen, Umbenennen von Elternordnern, Ändern des Journals bei gestopptem Broker) liegen außerhalb des Schutzziels. | bekannt |
| S-5 | Der Broker wird vor der Zuordnung zum Job Object gestartet. Stirbt das Harness genau dazwischen, endet der Broker trotzdem: er wartet auf das Token, und stdin schließt sich. | geprüft, kein Handlungsbedarf |
| S-6 | Ein Abbruch durch das Harness wirkt mit bis zu 5 s Verzögerung (Wartezyklus); `wait` blockiert höchstens 30 s. | bekannt |
| S-7 | `.gitattributes` wurde beim Einspielen von Jansson zunächst überschrieben; vor dem Push wiederhergestellt und nur ergänzt (Commit f5f8cad). | behoben |

Bekannte Einschränkungen nach Paket 3: SB-6 ist **nicht gelöst**; SB-1 bis SB-7 bleiben offen.
T0–T11 sind weiterhin **nicht ausgeführt**.

### AP 3 – Abschluss (F1 bis F7, 08.12.2026)

Freigegeben am 08.12.2026 (AP-3-Gesamtfreigabe). Letzter vollständig grüner CI-Lauf: 48082899158 zu
Commit f76070b (alle 7 Jobs grün).

| Job / Test | Ergebnis [CI] |
|---|---|
| broker (windows-2025, MSVC) | 5/5 CTest: `sb_kern_unit` 88, `sb_konfig_unit` 156, `sb_kern_appcontainer` 40 (K1–K9), `psb_protokoll` 19.199, `psb_windows_unit` 128 Prüfungen, 0 Fehler |
| broker (windows-2025, MSYS2 UCRT64 GCC) | 5/5 CTest, dieselben Zahlen; `psb_windows_unit` 127, Teilfall W-04 „8.3-Name“ **NICHT AUSGEFÜHRT** |
| broker e2e (windows-2025, MSVC + Rust) | E2E-00 bis E2E-14, E2E-03K, E2E-SB1-3, SB4, SB5, SB6, SB7 bestanden |
| test (windows-2025 / ubuntu-24.04 / macos-15) | je 84 bestanden; übersprungen 2 (Windows, davon `broker_e2e`) bzw. 1 |
| cargo-deny | bestanden |

Ergebnisse der SB-Tests (E2E, Wegwerf-AppContainer):

| SB | Messung | Ergebnis |
|---|---|---|
| SB-1/2 Loopback | TCP 127.0.0.1 und [::1], UDP 127.0.0.1 zu Zuhörern des Tests | im Container gescheitert (10060), nichts angekommen; Gegenprobe außerhalb angekommen |
| SB-1 extern | TCP 1.1.1.1:443 | im Container 10013; Gegenprobe außerhalb ok |
| SB-1 IPv6 extern | TCP/UDP 2606:4700:4700::1111 | im Container 10051; Gegenprobe außerhalb ebenfalls 10051: **nicht aussagekräftig** (Runner ohne IPv6) |
| SB-2 | DNS-Anfrage per UDP an 1.1.1.1:53 | im Container keine Antwort; außerhalb Antwort (61 Bytes) |
| SB-3 | `getaddrinfo`, `DnsQuery_W` example.com | im Container 11001 bzw. 87; außerhalb aufgelöst |
| SB-4 | Junction, Symlink, harter Link, ADS auf einen fremden Ordner/eine fremde Datei; direktes Schreiben/Lesen | alle im Container verweigert (5 bzw. 1314); Ziel unverändert; W-07: Aufräumen betritt keinen Reparse Point |
| SB-5 | 400 MiB schreiben bei `platte_mb = 64`, im Arbeitsordner und in `%TEMP%` | Ende `platte` nach 1,3 s, Rest entfernt. Die tatsächliche Überschreitung (Grenze + x) wird nicht gemeldet und ist **nicht gemessen** |
| SB-6 | Kernel-Last (CreateFile/CloseHandle), `cpu_ms = 2000` | Ende `cpuzeit` nach 2,3 s Wandzeit (Kernel 2.125 ms, User 109 ms) |
| SB-7 | Marke in Arbeitsordner und `%TEMP%`, danach neuer Lauf | nichts sichtbar; Umgebung gleich wie vor dem ersten Lauf |
| S-1 | Kindprozess aus dem Container | 367 (`ERROR_CHILD_PROCESS_BLOCKED`), `prozesse_gesamt` 1 |

Entscheidungen: ADR-012 (S-1), ADR-013 (S3-1, psb/2), ADR-014 (Teststrategie).
Abschlussbericht mit Commit-Liste, Restrisiken und Voraussetzungen für AP 4:
`AP3_ABSCHLUSSBERICHT.md` im Projektordner (nicht im Repository).

Bekannte Einschränkungen nach AP 3:

| Nr. | Punkt |
|---|---|
| E-1 | gcc läuft über den Broker nicht mehr als Treiber (ADR-012). Seit Broker 0.5.0 und dem GCC-Controller (Branch `claude/gcc-einzelschritte`, ADR-015) als Kette von Einzelschritten; T1/T2 in der CI PASS (`abnahme.rs`, Lauf 48160497024) und auf dem Zielrechner PASS (09.12.2026: T1 6 Einzelschritte, `t2.exe` 138.860 Bytes; T2 Ende normal, Exit 0). |
| E-2 | W^X über geschützte DACL wirkt nicht (M7b-WX): Gebautes ist im Container startbar. Ausführen verhindern nur Kind-Richtlinie und Allowlist. |
| E-3 | SB-5 misst nur `<AC>\Temp` und den Arbeitsordner; andere beschreibbare Orte im Profil zählen nicht. Überschreitung bis zu einem Takt (250 ms) Schreibleistung. |
| E-4 | SB-7 ist Weg A (ein Slot, Aufräumen). Benannte Objekte im Container-Namensraum werden nicht geprüft. |
| E-5 | IPv6 nach außen ist in der CI nicht aussagekräftig geprüft (Runner ohne IPv6). |
| E-6 | Kein Bedienweg (CLI) für Befund, Freigabe, Genesis und Recover; nur Bibliothek und Tests. **AP 4.J-a (22.12.2026):** Befund und Recover per Befehl (`proxy-goose broker zeigen`, `proxy-goose broker recover` mit Bestätigung eines Menschen, ADR-026). **AP 4.K-a (22.12.2026):** Genesis per `proxy-goose broker einrichten`, nur für das erste Journal (ADR-028). Aufheben der Integrität weiter offen. |
| E-7 | Keine DACL-Prüfung des Event Store, keine Instanzsperre des Harness (R-2). Muss vor dem produktiven Betrieb und spätestens vor parallelen Agentensträngen in AP 4 umgesetzt sein. **AP 4.C (10.12.2026):** umgesetzt in `proxy-sandbox::ablage` (ADR-017, Zeile 4.C oben). |
| E-8 | T0–T11 auf dem Zielrechner am 09.12.2026 ausgeführt: 34 PASS, 0 FAIL; T0-b/T0-d nur in der CI (PASS); T11 im Lauf NOT_EXECUTED, als eigener Schritt PASS (archivierter Abgleich, 09.12.2026, 22:08). T4-a/T5-a mit `USERPROFILE` = Downloads statt Profilstamm (`docs/ABNAHME_T0_T11.md`). |
| E-9 | `capabilities` (Integrationskriterium 4, B-2) fehlt. Vorgesehen: Garantietabelle im Harness, gebunden an die Broker-Version, ohne Protokolländerung. Am 09.12.2026 formal nach AP 4 verschoben. **AP 4.C (10.12.2026):** als Garantietabelle umgesetzt (ADR-016, Zeile 4.C oben). |
| E-10 | P-4: Die Antwort auf `datei_schreiben` enthält keinen SHA-256; den Hash der Eingaben kennt nur der Harness. |
| E-11 | Harness-Absturz innerhalb einer GCC-Kette nur im Modell belegt, nicht am echten Broker. |

## Broker 0.5.0 und GCC-Einzelschritte (Branch `claude/gcc-einzelschritte`)

Zuordnung (Festlegung vom 08.12.2026): Die Broker-Erweiterung **Kette** (kontrollierte
Dateioperationen `kette_oeffnen`, `datei_schreiben`, `datei_lesen`, `kette_schliessen`, Prüfung des
Kettenordners) gehört zur Sicherheitsgrundlage von **AP 3**. Der GCC-Controller
(`proxy-sandbox::gcc`, Build-Orchestrierung) gehört zu **AP 4**.

Spezifikation: `docs/GCC_EINZELSCHRITTE.md`; Entscheidung ADR-015 mit Nachtrag P-1/P-2.

### Stand f0001d5 (P-3, P-5, P-8/G-08, B-3, B-4, Toolchain wie Zielrechner)

Commits: 3c1474f (P-3, P-5, G-08, E2E-T5/T7, Testmodi `lesen`/`speicher`, CI-Toolchain gepinnt),
2c48b62 (Journalerwartung G-08 berichtigt), c2d755c (Abnahmelauf `abnahme.rs`), f0001d5
(Arbeitsordner des Abnahmelaufs). Broker-C-Code, Journalformat, Protokoll psb/2 und
Sicherheitsrichtlinien sind unverändert; geändert ist nur das Testprogramm `psb_testprog.c`.

CI-Lauf 48160497024 zu f0001d5, alle 8 Jobs grün (`test (macos-15)` erst im zweiten Versuch, weil im
ersten kein Runner zugewiesen war; derselbe Commit):

| Job / Test | Ergebnis [CI] |
|---|---|
| gcc einzelschritte (windows-2025) | Toolchain gepinnt und geprüft: gcc 15.2.0-8 (`gcc.exe (Rev8) 15.2.0`), binutils 2.45.1-1, 17 Pakete. G-00 bis G-08 PASS. **G-08**: `zlib1.dll` direkt im Kettenordner, `cc1`-Start scheitert mit `E_SETUP` „Kettenordner: unzulaessige Datei im Kettenordner: zlib1.dll“, Journal genau `start`, `ende startfehler`, `release` |
| Abnahmelauf B-3 (im Job gcc einzelschritte) | **T1 PASS**: 6 Einzelschritte über `gcc_kette_ausfuehren`, `t2.exe` 138.860 Bytes, SHA-256 `82df5ddd…8262`. **T2 PASS**: `t2.exe` über die Allowlist im AppContainer, Ende normal, Exit 0, Ausgabe `T2 lauf ok appcontainer=1 summe=42`. T0, T3–T11 dort NOT_EXECUTED |
| broker e2e (windows-2025, MSVC + Rust) | E2E-00..14, SB1-7 unverändert PASS. **E2E-T5 PASS**: Datei im Benutzerprofil außen `lesen:ok`, im Container `lesen:fehler 5`, System32 im Container lesbar. **E2E-T7 PASS**: Konfigurationsgrenze 256 MiB greift bei 253 MiB, Auftragsgrenze 64 MiB bei 62 MiB, `speicher_grenze = true` |
| broker (MSVC / MSYS2 UCRT64 GCC) | 5/5 CTest; `psb_windows_unit` 190 bzw. 189; W-04 „8.3-Name“ unter MinGW **NICHT AUSGEFÜHRT** (Temp-Laufwerk ohne Kurznamen), unter MSVC PASS |
| test (windows-2025 / ubuntu-24.04 / macos-15) | PASS, darin die neuen Modelltests `gekuerzte_ausgabe_nur_bei_der_sonde_fatal` (P-3) und `gesamtfrist_beendet_die_kette` (P-5) |
| cargo-deny | PASS |

Verlauf: Lauf 48155458365 (3c1474f) G-08 FAIL, Ursache falsche Testerwartung (der Broker schreibt nach
„zuerst das Journal“ die Zeile `start` vor der Ordnerprüfung), behoben in 2c48b62 (Lauf 48158949904
8/8). Lauf 48159315067 (c2d755c) Abnahmelauf FAIL, Ursache: das Aufräumen von `<AC>\Temp` durch den
vorherigen Broker löschte den Arbeitsordner, behoben in f0001d5.

Lokal (Linux): `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` (Linux und
`x86_64-pc-windows-gnu`) PASS; `cargo test --workspace` 103 bestanden, 0 fehlgeschlagen.

### Abschluss-CI nach der Abnahme (b9d8e4f, 09.12.2026)

CI-Lauf 48409262091 zu b9d8e4f, alle 9 Jobs grün, keine fehlgeschlagenen Jobs. `git diff --name-only
9a18fea b9d8e4f` nennt nur `docs/ABNAHME_T0_T11.md` und `docs/STATUS.md`; der geprüfte Code ist also
derselbe wie bei der Abnahme. Branch `claude/gcc-einzelschritte` stand auf b9d8e4f, Arbeitsverzeichnis sauber.

| Job | Ergebnis [CI] |
|---|---|
| abnahme-paket (windows-2025) | PASS; Abnahmelauf im Wegwerf-AppContainer PASS=33 FAIL=0 NOT_EXECUTED=5 (wie in Lauf 48207973953) |
| gcc einzelschritte (windows-2025, GCC 15.2.0 im AppContainer) | PASS |
| broker e2e (windows-2025, MSVC + Rust) | PASS |
| broker (windows-2025, MSVC) | PASS |
| broker (windows-2025, MSYS2 UCRT64 GCC) | PASS |
| test (windows-2025) | PASS |
| test (ubuntu-24.04) | PASS |
| test (macos-15) | PASS: Format, Clippy, Build, nextest (103 Tests bestanden, 1 übersprungen) und Doc-Tests; einzige Annotation ist der GitHub-Hinweis zu Wartezeiten bei macOS-Runnern |
| cargo-deny | PASS |

Hinweis: Im Vorlauf 48406706970 (3bc7f4f) wurde `test (macos-15)` abgebrochen, bevor ein Runner
zugewiesen war; die übrigen 8 Jobs waren grün. Durch Lauf 48409262091 ersetzt.

### Vorheriger Stand 07bfdac

CI-Lauf 48105399294 zu Commit 07bfdac, alle 8 Jobs grün:

| Job / Test | Ergebnis [CI] |
|---|---|
| gcc einzelschritte (windows-2025, GCC 15.2.0-14 im AppContainer) | G-00 bis G-07 bestanden (C 10 Aufträge, C++ 8 Aufträge, Ausgabe = Referenzbau; Fehlerkette, verbotene Optionen, DLL als Eingabe abgelehnt, Gegenprobe Treiber) |
| broker (MSVC / MSYS2 UCRT64 GCC) | 5/5 CTest; `psb_protokoll` 18.945 Prüfungen (P-10), `psb_windows_unit` 190 bzw. 189 (W-08), W-04 „8.3-Name“ unter MinGW **NICHT AUSGEFÜHRT** |
| broker e2e | E2E-00 bis E2E-14, E2E-03K, SB1-7 unverändert bestanden |
| test (windows-2025 / ubuntu-24.04 / macos-15) | je 101 bestanden; übersprungen 3 (Windows) bzw. 1 |
| cargo-deny | bestanden |

Behoben nach der Abschlussprüfung: P-1 (`cc1` lud DLLs aus dem Kettenordner; CI-Beleg 48099625761),
P-2 (Abbruch vor jedem Schritt). Nicht ausgeführt: Abnahme auf dem Zielrechner, Restricted Token
zusätzlich (Kandidat aus ADR-012).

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
