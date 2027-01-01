# Changelog

## [Unveröffentlicht] – AP 4, GCC-Einzelschritt-Controller

### Hinzugefügt
- ADR-052: Der Prüflauf für Rust meldet, wenn `Cargo.lock` nicht zu `Cargo.toml` passt und wenn Code `unwrap()` oder `expect()`
  aufruft, obwohl `[lints.clippy]` es verbietet (Modul `proxy-sandbox::rustregeln`).
- AP 4.C, B-2 (Integrationskriterium 4, ADR-016): Garantietabelle `crates/proxy-sandbox/garantien/tabellen.json`
  und Modul `proxy-sandbox::garantien` (G-01 bis G-26 für Windows-AppContainer, psb/2, Broker 0.5.0,
  `tabelle_version` 1). Gate in `lauf_vorpruefen` vor jedem Zustandswechsel (Mindestgarantien, bei
  GCC-Ketten zusätzlich G-22; unbekannte Version, kein Backend oder keine Verbindung: abgelehnt).
  `SandboxDienst::garantien`, `Client::gegenstelle` (Version aus `hello`). Additives Feld `garantien`
  in `sandbox.angefordert`. Tests T-1 bis T-4 (12 neue Modelltests) und CI-Prüfung T-5
  (`garantien/Belege-Pruefen.ps1` in den Jobs `broker (MSVC)`, `broker e2e`, `gcc einzelschritte`).
- AP 4.C, R-2 (Teil ohne `unsafe`, Spezifikation `ap4/R2_SPEZIFIKATION.md`): Modul
  `proxy-sandbox::ablage` mit `oeffnen` (Event Store für ein Harness, das Läufe steuert): Sperre
  `harness.lock` im Ordner des Event Store (Windows exklusiv ohne Freigabe und gelöscht beim
  Schließen wie `broker.lock`, sonst `flock`), Prüfung von Ordner, Datei, `-wal`, `-shm` unter Linux
  und macOS (keine Links, kein Schreibrecht für Gruppe und Andere, ein Besitzer; neue Datei 0600),
  Regel für Besitzer und DACL als Modell. Tests R2-1 bis R2-4 und R2-6.
- AP 4.C, R-2 (F-1, ADR-017, Nachtrag ADR-006): DACL-Prüfung unter Windows. `win::sicherheit` liest
  Besitzer und DACL (nur lesende Aufrufe, Feature `Win32_Security_Authorization`); `ablage` wendet
  die Regel an (nur eigener Benutzer, SYSTEM, Administratoren mit Schreibrecht und als Besitzer).
  Windows-Test mit echter DACL; R2-5 (`tests/r2_ablage.rs`, `--ignored`) im Job `broker e2e`.
- AP 4.C, Goose G-1 (D-G1 Option A, D-G2, D-G3): eigener Workspace `goose-bridge/` mit eigener
  `Cargo.lock`, `deny.toml` (Lizenzliste nur dort um BSD-2/3-Clause, ISC, BSL-1.0, MIT-0, MPL-2.0
  erweitert; Wildcard-Meldung nur für das Crate `goose` zugelassen) und `THIRD_PARTY_NOTICES.md`.
  Werkzeug `goose-holen` (nur `git`): holt Goose `9cb35ed` flach und nur `crates/`, wendet
  `patches/P-A.patch` (zusätzliche `ToolInspector` vor den Goose-eigenen) und `patches/P-B.patch`
  (zusätzliche Operationen vor Stop-Hook, Abbruch und Zuggrenze) an und prüft Commit und Baum;
  löscht nie. Crate `proxy-goose-bridge` (noch ohne Inspector). CI-Job `goose-bridge` auf drei
  Plattformen, Goose-Tests der Patches und `cargo deny` unter Linux.
- AP 4.C, Goose G-2: `proxy-goose-bridge` mit `Bridge` und `PolicyInspector` (`proxy-policy` als
  erster Goose-Inspector über P-A, deny-by-default, nie ein Fehler an Goose, `require_approval` wird
  `Deny`, nur festgehaltene Entscheidungen erlauben). `shell` und `execute_javascript` immer
  gesperrt, `read_image` mit URL gesperrt; Datei-Werkzeuge von `developer` zusätzlich als `read`/`write`
  mit dem Pfad, den Goose auflöst. Plugin-Hooks aus (leerer `HookManager`). Jede Entscheidung als
  `policy.decision` im Event Store über `ablage::oeffnen` (neu: `TaskManager::record_policy`, nur
  System; `proxy_policy::decision_payload`). Kern-`Cargo.toml`: `exclude = ["goose-bridge"]`.
  Tests: 4 Einheitentests, 8 Modelltests mit 25 bzw. 21 Angriffs- und Regelfällen (GB-01 bis GB-20,
  Windows GB-W1 bis GB-W5, Unix GB-U1).
- AP 4.C, Goose G-3: Verknüpfung Goose-Sitzung ↔ Task (`proxy-goose-bridge::verknuepfung`):
  Ereignisse `goose.sitzung_angemeldet`/`goose.sitzung_abgemeldet` in der Hash-Kette und dünne
  Projektion `goose_sitzungen` (Komponente `proxy-goose-bridge`, gleiche Transaktion), keine zweite
  Sitzungsdatenbank. Eine Sitzung gehört genau einem Task, ein Task kann mehrere Sitzungen haben,
  abgemeldete `session_id` werden nicht wieder vergeben; `Bridge::new` lädt die aktiven Sitzungen
  nach einem Neustart; `pruefen` baut die Tabelle aus den Ereignissen nach. Neu in `proxy-tasks`:
  `record_goose` (nur `goose.*`, nur System). 4 Tests.
- AP 4.C, Goose G-4: Architekturtest (`proxy-sandbox/tests/architektur.rs`) prüft auch
  `goose-bridge/crates/*/src`: kein `unsafe`, kein Prozessstart; Bridge-Workspace mit
  `unsafe_code = "forbid"`. Ausgenommen nur das Entwicklungswerkzeug `goose-bridge/holen` (`git`).
- AP 4.C, Goose G-5: Befehlszeile `proxy-goose` (`starten`, `sitzungen`, `abmelden`, `pruefen`,
  `umgebung`). `starten` öffnet den Event Store über `ablage::oeffnen`, legt eine Goose-Sitzung
  (`GooseMode::Auto`, entschieden wird nur über die Proxy-Richtlinie) im Goose-Ordner neben dem Event
  Store an und verknüpft sie mit dem Task; lesende Befehle legen nichts an. Modul `umgebung`
  (IK-1a): `GOOSE_MAX_TOOL_RESPONSE_SIZE` = Kontext × 3/8 Zeichen (32.768 Token → 12.288),
  `GOOSE_PATH_ROOT` auf den eigenen Goose-Ordner (Unix 0700), `GOOSE_DISABLE_KEYRING`; andere
  `GOOSE_*` entfernt der Launcher. IK-5: Werkzeugregeln `read_image` nur für Bilddateien,
  `analyze` nicht auf C/C++ (`analyze` zusätzlich als `read` mit Pfad); `HinweisOperation` (P-B)
  spielt zu diesen Sperren und zu `shell`, Code-Modus und URL nach der Ablehnung einen Hinweis nur
  für das Modell ein (Goose selbst meldet nur den festen Ablehnungstext). `Bridge::zugeinstellungen`,
  `Bridge::operationen`; `dienste` ergänzt feste Zugeinstellungen. 19 neue Tests (GB-21 bis GB-26).
- AP 4.C, Abnahme (11.12.2026, 01:50): `manage_extensions` (Erweiterungsverwaltung, kann Stdio-Server
  mit eigenem Prozess aktivieren) und `manage_schedule` (Zeitplaner) sind in Proxy-Sitzungen
  unabhängig von Regeln gesperrt, mit Hinweis an das Modell. Tests GB-27, GB-28.
- AP 4.E-a, V-2 (Spezifikation 4.E-1, freigegeben 11.12.2026, 02:08): Modul `proxy-sandbox::pruefplan`
  (Prüfplan und Vorlage je Projekt: strenges Lesen, Prüfung ohne Dateisystem, Muster mit höchstens
  einem `*` im letzten Segment, Quellen durch Dateimuster gedeckt, Optionen aus der Allowlist von
  `gcc`, 1 bis 8 Läufe, höchstens 24 Stunden, Standard 8 Läufe und 4 Stunden; kanonische Form mit
  SHA-256 und Gegenstand `pruefplan:<sha256>`; Broker-Bindung W-8; Auswahl der Dateien eines Rezepts
  als `GccAuftrag`; Dateistand für A-11) und Modul `proxy-sandbox::diagnose` (Diagnosen von `cc1`,
  `as`, `ld` für das Modell, begrenzt und bereinigt; Fingerabdruck ohne Zeilen für IK-2).
  24 neue Tests (A-12, W-8 als Planprüfung). Noch ohne Anbindung an Freigaben und Bridge.
- AP 4.E-a, V-3 (ADR-019): Freigabe je Prüfplan. `proxy-tasks::check_plan`: `present_check_plan`
  (Ereignis `pruefplan.vorgelegt`, Freigabe `pruefplan:<sha256>`, nur System, 1 bis 8 Läufe,
  höchstens 24 Stunden), `draw_check_run` (Ziehung für einen Prüf-Task, Wächter W-1 bis W-7,
  Ereignis `approval.drawn`, Zähler und Freigabezustand aus den Ereignissen, letzte Ziehung
  verbraucht), `check_plan`, `ready_draw`; Abschluss eines Task mit Prüfplan nur mit bestandenem
  Prüflauf je Rezept zum angegebenen Dateistand (F-E4). Prüfplan-Freigaben führen nie den eigenen
  Task nach `READY` und sind über `request_approval` und `consume_approval` gesperrt.
  `gcc_kette_ausfuehren` prüft bei einer Ziehung Plan, Hash, Broker und Garantietabelle (W-8) und
  das Rezept vor dem ersten Schritt und hält `pruefplan` in `sandbox.kette_begonnen` fest;
  `im_sandbox_ausfuehren` lehnt Ziehungen ab. `docs/TASK_STATES.md`, ADR-019. 21 neue Tests
  (A-1 bis A-11, A-13, A-14, W-7).
- Befund kanonisches JSON (Entscheidung Option A, 11.12.2026): `proxy_store::canonical_json`
  sortiert Schlüssel ausdrücklich, unabhängig von `serde_json/preserve_order` (im Bridge-Build
  durch Goose-Abhängigkeiten aktiv). `append` und `verify_chain` nutzen sie, ebenso
  `FreigabeInhalt::json` und `Pruefplan::kanonisch`. Kern-Build: Ausgabe Byte für Byte
  unverändert, bestehende Event Stores, Hashes und Freigaben bleiben gültig. Vorher meldete
  `proxy status` Ereignisse von `proxy-goose` als „hash chain broken“. `present_check_plan` rechnet
  den Plan-Hash nach (`proxy_tasks::check_plan_sha256`, neue Abhängigkeit `sha2` aus dem
  Workspace). Tests in `proxy-store` und im Bridge-Build (`tests/kanonisch.rs`).
- AP 4.E-a, V-4 (D-E1, ADR-019): Werkzeug `build` der eingebauten Goose-Erweiterung
  `proxy_verify` (`proxy-goose-bridge::pruefung`, MCP-Server im Prozess über
  `goose::builtin_extension`, kein Prozess, kein Port, kein Patch). Sitzung aus `_meta`
  (`agent-session-id`), nur verknüpfte Sitzungen; Dateien des Rezepts aus dem Arbeitsordner des
  Plans (gleich dem der Sitzung), jede Datei als Aktion `read` gegen die Richtlinie mit Entscheidung
  im Event Store, keine Links (auch Ordner), Grenzen von psb/2; Broker über `BrokerZugang`
  (`KeinBroker` unter Linux und macOS, D-E4); Antwort PASS mit Dateistand oder FAIL mit Diagnosen,
  Abbruch des Aufrufs zwischen den Schritten. Inspector: `proxy_verify__build` zusätzlich als `read`
  auf den Arbeitsordner. Neues Modul `proxy-sandbox::prueflauf` (gemeinsamer Kern für `build` und
  das Stop-Gate): Rezept, Auftrag und Broker vor der Ziehung prüfen (ein ungültiger Auftrag kostet
  keinen Lauf), Prüf-Task `<task>.pruef-<n>` anlegen und ziehen (gescheiterte Ziehung: `CANCELLED`),
  Kette, PASS mit Nachweisen `build`, `dateistand`, `rezept`. `Store::now_ms`. Testmodell des Brokers
  für andere Crates über das Feature `testbroker` von `proxy-sandbox` (nur `[dev-dependencies]`,
  geprüft in `tests/architektur.rs`); GCC-Modell und Journalzeilen dorthin verschoben.
  17 neue Tests (9 Prüflauf, 7 Bridge über MCP, 1 Abbildung) und 1 Architekturtest.
- AP 4.E-a, V-5 (IK-4, IK-2, ADR-019): Stop-Gate als P-B-Operation `proxy_stop_gate`
  (`proxy-goose-bridge::stopgate`, in `Bridge::operationen` nach den Hinweisen). Am Zugende eines
  Task mit Prüfplan: bestandener Lauf je Rezept zum aktuellen Dateistand oder eigener Prüflauf;
  FAIL mit Diagnosen nur an das Modell, Rundengrenze ist das Kontingent (höchstens 8); IK-2:
  Lagemeldung nach 3 Läufen mit denselben Fehlern oder vor dem letzten Lauf, danach
  `NOT_VERIFIED` mit Nachweis; höchstens 2-mal in Folge ohne Ziehung angehalten (Dateien
  unverändert seit einem gescheiterten Lauf werden nicht neu gebaut); fail closed ohne Freigabe,
  ohne Broker (Linux, macOS) oder ohne Prüfdienst. Das Werkzeug `build` gibt die Lagemeldung auch
  und zieht nach erschöpftem Stillstand nicht mehr. Ereignisse `goose.stop_gate` und
  `goose.lagemeldung`. `proxy-sandbox::prueflauf`: `pruef_tasks`, `kettenlaeufe`,
  `bestandener_lauf`, `fehlerfolge` (je Plan), `letzte_ausgabe` öffentlich;
  `TaskManager::check_run_passed` (Regel von F-E4 ohne Übergang). Testdaten: aufgezeichnete
  GCC-Ausgaben aus K1 (`tests/daten/k1_folgen.json`, Läufe E01-3, B03-3, A03-3; Pfade ohne
  Arbeitsordner). Gemeinsamer Testaufbau `tests/gemeinsam/pruefaufbau.rs`. 14 neue Tests
  (2 Prüflauf, 12 Stop-Gate); der Test der Bridge-Operationen erwartet jetzt beide.
- AP 4.E-a, V-6 (D-E4, ADR-019): E2E `goose-bridge/crates/proxy-goose-bridge/tests/e2e_verify.rs`
  (nur Windows, `--ignored`) mit echtem Broker 0.5.0 über den Launcher, eigenem Journal mit
  Genesis-Freigabe eines Menschen und GCC 15.2.0 im AppContainer: `build` über MCP mit FAIL und
  echter Diagnose, Stop-Gate ohne Ziehung bei unveränderten Dateien, Stop-Gate-PASS mit Nachweis und
  Abschluss, Stillstand mit Lagemeldung und `NOT_VERIFIED`, Hash-Kette (VERIFY-00 bis VERIFY-05,
  Kennung `VERIFY-ENDE ok`). CI-Job `gcc einzelschritte`: eigene Broker-Konfiguration
  (`PSB_VERIFY_KONFIG`, `PSB_VERIFY_ARBEIT`), Goose `9cb35ed` mit P-A/P-B holen, E2E ausführen,
  Journal anzeigen; Zeitgrenze 60 statt 45 Minuten. Testaufbau generisch über `FsCheck`
  (`RealFs` im E2E), Stop-Gate-Hilfen in `tests/gemeinsam/torlauf.rs`.
- AP 4.E-a, Stop-Gate: Dateien, die seit einem gescheiterten Prüflauf unverändert sind, baut das
  Gate nur dann nicht neu, wenn die Ausgabe des Laufs Compiler-Diagnosen hat; nach einem Absturz
  oder einer Ausgabe ohne Diagnosen baut es neu (eine Ziehung). 1 neuer Test
  (`ohne_diagnose_gescheitert_wird_neu_gebaut`).
- AP 4.E-a, Abnahme (11.12.2026, 17:31) mit CI-Lauf 48798293320 zu a6e39e3 (12/12 Jobs grün).
  Start des Brokers aus `proxy-goose` und Freigabe eines Plans per Befehl werden vor 4.G geklärt.
- AP 4.E-b, B-V1 (Spezifikation 4.E-b, freigegeben 11.12.2026, 17:42): Prüfplan Version 2 in
  `proxy-sandbox::pruefplan`. Ein Rezept mit Ziel `programm` darf einen Testschritt `test`
  (`argumente`, `wandzeit_s`) tragen; Version 2 genau dann, wenn ein Testschritt da ist. Pläne der
  Version 1 behalten Form und Hash (Feld `test` fehlt in der kanonischen Form). Regeln: höchstens 8
  Argumente aus `[A-Za-z0-9_.=:-]`, je höchstens 64 Zeichen, kein `..`, kein Laufwerk (B-11);
  `wandzeit_s` 1 bis 300; ein Plan mit Testschritt braucht `pruefling` in der Allowlist des Brokers
  (`Pruefplan::programme_pruefen`, `PlanVorlage::plan` nimmt dafür die Programme aus dem `hello`,
  B-12). `Pruefplan::zusammenfassung` nennt für den Freigebenden ausdrücklich, dass das gebaute
  Programm im Container läuft. `proxy-tasks`: `present_check_plan` verlangt für Testschritte
  Version 2 und nennt die Rezepte im Ereignis `pruefplan.vorgelegt` unter `fuehrt_programme_aus`.
  5 neue Tests in `pruefplan`, ein erweiterter Test in `proxy-tasks`.
- AP 4.E-b, B-V2 (F-B1 A, F-B2, F-B3): Testlauf aus derselben Ziehung. `proxy-tasks`:
  `draw_test_run` setzt einen frischen Test-Task `<prüf-task>.test` über die Ziehung seines
  Prüf-Task auf `READY` (Ereignis `approval.test_drawn`, kein Kontingent) mit den Wächtern WT-1
  (nur System), WT-2 (Prüf-Task gezogen und `VALIDATING`), WT-3 (Plan unverändert, Rezept mit
  Testschritt), WT-3/WT-5 (Ereignis `sandbox.pruefling_abgelegt` dieses Rezepts aus dieser Ziehung
  mit SHA-256, Konstante `PROGRAM_STORED_EVENT`; der Hash steht in der Testziehung), WT-4 (ein
  Testlauf je Ziehung) und WT-6 (Freigabe gültig, nicht zurückgezogen, Plan nicht abgelaufen,
  Haupt-Task `RUNNING` oder `VALIDATING`); `ready_test_draw`; Abschlussregel F-E4 verlangt bei
  Rezepten mit Testschritt den Nachweis `test` mit einem bestandenen Testlauf derselben Ziehung und
  desselben Rezepts (B-14). `proxy-sandbox`: Modul `pruefling` (`PrueflingAblage`, `DateiAblage`
  schreibt über eine Nebendatei und Umbenennen, folgt keinem Link, liest zurück und hasht;
  `PRUEFLING_GARANTIEN` = Mindestgarantien plus G-19 und G-08, WT-7); `prueflauf::ausfuehren`
  nimmt eine Ablage, prüft vor der Ziehung Ablage und Allowlist (B-12), legt nach bestandener Kette
  das gelinkte Programm ab, prüft den Hash (B-5), zieht den Testlauf, prüft unmittelbar vor dem
  Start Testziehung und Datei noch einmal (WT-5, B-1) und startet `pruefling` mit den Argumenten und
  der Wandzeit des Plans; bestanden nur bei Ende `normal` und Exit 0 (F-B3, B-8), sonst FAIL mit
  Auszug der Ausgabe (`sandbox.test_ausgabe`, höchstens 4 KiB). Harness: `pruefling_starten` nur
  über eine Testziehung und nur für `pruefling`; ein normaler Einzellauf startet `pruefling` nie
  (B-1) und läuft nicht über eine Testziehung. Prüf-Tasks werden nur über `<haupt>.pruef-<n>`
  gezählt (Test-Tasks zählen nicht mit). Bridge ruft `ausfuehren` vorerst ohne Ablage (B-V3).
  18 neue Tests (5 `proxy-tasks`, 5 `pruefling`, 7 `prueflauf`, 1 Harness; davon 1 in
  `proxy-tasks` und 2 in `prueflauf` aus der Mutationsprüfung).
- AP 4.E-b, B-V3 (Spezifikation 4.E-b, Abschnitt 7): `build` und Stop-Gate mit Testergebnis.
  `proxy-sandbox::diagnose`: `test_ende`, `test_bericht` (letzte höchstens 40 Zeilen, bereinigt,
  jede mit `| ` als Daten des geprüften Programms markiert, B-13) und `test_fingerabdruck`
  (Zeilen `datei:zeile: text` ohne Zeilennummer, sonst Ende, Exit-Code und die ersten 3 Zeilen
  ohne Ziffern; getrennt vom Fingerabdruck der Compiler-Diagnosen). `prueflauf`:
  `letzter_testlauf`, `fehler_fingerabdruck`; `fehlerfolge` (IK-2) zählt gleiche Testfehler.
  Bridge: `Verbindung::ablage` (Ablage des Prüflings, ohne Ablage wird ein Rezept mit Testschritt
  ohne Ziehung abgelehnt); Antwort von `build` bei PASS „built and its tests passed“, bei FAIL Kopf
  `FAIL: tests of recipe '<name>' failed (exit <n>, <ende>)` mit Testausgabe; Beschreibung des
  Werkzeugs nennt den Testlauf. Stop-Gate: Kopf und Hinweis nennen gescheiterte Tests; unveränderte
  Dateien nach einem Test, der von selbst mit Exit ≠ 0 endete, werden nicht neu gebaut, nach
  Zeitgrenze, Abbruch oder Fehler des Laufs schon. 12 neue Tests (2 `diagnose`, 1 `prueflauf`,
  9 Bridge in `tests/testlauf.rs`).
- AP 4.E-b, B-V4: E2E `goose-bridge/.../tests/e2e_verify.rs` (nur Windows) mit
  `programm.pruefling` und `DateiAblage` (Pfad aus `PSB_VERIFY_PRUEFLING`): VERIFY-06 Test rot über
  `build` (Kopf mit `exit 1, normal`), VERIFY-07 Stop-Gate hält unveränderte Dateien ohne Ziehung,
  VERIFY-08 Test grün über das Gate mit Abschluss, SHA-256 der abgelegten Datei gleich dem der
  Testziehung, VERIFY-09 B-7 (Kindprozess, Schreiben außerhalb, 3 GiB Speicher, Endlosschleife
  bis zur Wandzeit), VERIFY-10 B-9 (kein Rest eines Testlaufs im nächsten), VERIFY-11 B-6
  (Ordner des Prüflings für AppContainer beschreibbar, Junction statt Ordner: Lauf verbraucht,
  Fehler gemeldet, danach wieder PASS; nur mit `PSB_VERIFY_ACL=ci` im Wegwerf-Runner), VERIFY-12
  Hash-Kette.
- AP 4.E-b, B-V5: `docs/TASK_STATES.md` (Ablauf des Testlaufs, Wächter WT-1 bis WT-7, Ereignisse
  `approval.test_drawn`, `sandbox.pruefling_abgelegt`, `sandbox.test_ausgabe`), ADR-019 Nachtrag
  4.E-b, Anleitung `docs/PRUEFLING_ZIELRECHNER.md` für die Einrichtung auf dem Zielrechner (nicht
  ausgeführt, F-B4), `goose-bridge/README.md`. Meldung von `build`, wenn ein Lauf nach der Ziehung
  abbricht (die Kette kann schon gebaut haben, etwa bei einem Fehler im Testlauf): `Check aborted:
  <grund>. Check run <k> of <m> was used and did not complete.` statt `Build not run: …` (gefunden
  in der Ausgabe von VERIFY-11); ohne Ziehung unverändert. 1 neuer Test
  (`fehler_nach_dem_bau_verbraucht_den_lauf`).
- AP 4.E-b, Abnahme (14.12.2026, 18:18, „Abnehmen, sobald macOS grün“) mit CI-Lauf 49331234712 zu
  b5b99b8 (12/12 Jobs grün; macOS-Jobs erst im zweiten bzw. dritten Versuch mit Runner).
- AP 4.F, F-V1 (Plan `ap4/AP4_4F_PLAN.md`, Freigabe ausstehend; Teil aller Optionen außer
  „Plan überarbeiten“): neues Crate `proxy-index` mit `Arbeitsordner` (Pfadangaben des Modells
  relativ, `/` und `\` als Trenner, `/libs/…` relativ mit Hinweis, `..` und Pfade außerhalb
  abgelehnt, Windows-Regeln je Komponente über `proxy_policy::path`), Durchlauf `dateien` (sortiert,
  ohne Links und Reparse Points, ohne versteckte Einträge, `target`, `build`; Grenzen 20.000
  Dateien, 2 MiB je Datei, 64 MiB gesamt), `lesen` (`read`: höchstens 200 Zeilen je Aufruf mit
  Zeilennummern und Zeichenbudget, Binärdateien abgelehnt, ungültiges UTF-8 mit Ersatzzeichen) und
  `suchen` (`search`: fester Text, optional ohne Groß-/Kleinschreibung, höchstens 50 Treffer, Auszug
  um die Fundstelle, Auslassungen genannt). Inhalte sind als Daten gekennzeichnet; Steuerzeichen,
  Bidi-Steuerung und Unicode-Tags erscheinen als `<U+XXXX>`. `proxy-policy::fs`: `is_link`
  öffentlich, neu `open_regular_file` (öffnet ohne Link am letzten Bestandteil, nur normale Dateien
  mit einem Hardlink, Prüfung am geöffneten Handle; Windows: Linkzahl über den Handle, gleiche
  `unsafe`-Stelle). 16 neue Tests (I-1, I-2, I-4, I-5, I-6; Mutationsprüfung 18 Mutationen, 16
  erkannt, 2 gleichwertig).
- AP 4.F, F-V3 (Teil ohne `check_usage`, das die Aufrufe aus F-V2 braucht): neues Crate
  `proxy-knowledge`. `Registry::laden` liest `clib_registry.json` (absoluter Pfad, kein Link in
  keinem Bestandteil, eine normale Datei mit einem Hardlink, höchstens 16 MiB) und nimmt nur
  `kind: clib-registry` mit `schema_version` 2 an, sonst `NOT_SUPPORTED`; geprüft werden Namen,
  Verweise auf Bibliotheken, doppelte Funktionen, Schwere der `known_issues` und Plattformwerte
  (K-1, K-2). Abfragen `finden` (`find_function`: Wörter mit Umlaut-Faltung und Trennung von
  CamelCase, Punkte nach Feld, höchstens 8 Kandidaten mit Begründung), `beschreiben`
  (`describe`) und `vertrag` (`contract`); Sperrliste = `known_issues` mit `severity: high`, nie
  als geeignet, immer mit „DO NOT USE“ und Ersatz (K-3). `hinweise` erzeugt den knappen Text für
  den Systemprompt deterministisch, höchstens 200 Zeilen (K-5, IK-8). Registry-Texte sind Daten
  (I-5). Testdaten: echte Ausgabe von `clib_meta registry` für `clib` `db1a0e0` und eine
  v3-Registry mit gesperrten Funktionen. 6 neue Tests; Mutationsprüfung 13 Mutationen, 12
  erkannt, 1 gleichwertig (Zeilengrenze greift wegen der Obergrenzen je Abschnitt nie).
- AP 4.F, F-V4: eingebaute Goose-Erweiterungen `proxy_index` (`read`, `search`) und
  `proxy_knowledge` (`find_function`, `describe`, `contract`) im Prozess der Bridge
  (`proxy-goose-bridge`, Modul `lesewerkzeuge`, `Bridge::lesewerkzeuge`, `erweiterung_index`,
  `erweiterung_wissen`), wie `proxy_verify` über die Sitzung im `_meta` des Aufrufs. Inspector:
  `proxy_index__read` und `proxy_index__search` bekommen neben `mcp` die Aktion `read` mit dem
  Pfad, wie das Werkzeug ihn auflöst (nicht auflösbar: Arbeitsordner, das Werkzeug lehnt dann
  selbst ab). Das Werkzeug prüft selbst noch einmal und hält fest: `read` die Datei, `search` den
  Suchbereich und jede Ablehnung darunter; `proxy-index` fragt dafür vor jedem Ordner (vor dem
  Auflisten) und jeder Datei (`dateien_mit`, `suchen_mit`), ein verbotener Ordner wird weder
  aufgelistet noch betreten (I-6). Mehr als 50 Ablehnungen in einer Suche: Abbruch ohne Treffer.
  Antworten bleiben unter der Ausgabegrenze von Goose (IK-1a). Die Hinweise der Registry gehen
  als Anweisung von `proxy_knowledge` an Goose (D-F7), ohne Registry antwortet es
  `NOT_SUPPORTED` (K-4); eine Registry, die sich nicht laden lässt, ist ein Fehler bei der
  Anmeldung. IK-5-Hinweise zu `shell`, `read_image` und `analyze` nennen jetzt
  `proxy_index__read` und `proxy_index__search` („if these tools are in your tool list“).
  Gemeinsam genutzt statt verdoppelt: Dienstliste je Erweiterung (`Dienste`), Lese-Entscheidung
  und ihr Festhalten (`Bridge::lesen_entscheiden`, `entscheidung_festhalten`, auch von `build`).
  Bridge 84 Tests (14 neu), Kern 256; Mutationsprüfung 14 Mutationen, 13 erkannt, 1 nicht ohne
  Fehlerinjektion prüfbar (Fehler beim Festhalten einer Ablehnung bricht die Suche ab).
- AP 4.F, I-6 Schreibweise: `read` und `search` lesen nur, wenn jeder Bestandteil des Pfades
  genau so im Ordner darüber steht (`Arbeitsordner::wie_auf_platte`, nach Richtlinie und
  Linkprüfung), sonst Fehler mit dem Namen auf der Platte. Grund: macOS (APFS) und Windows (NTFS)
  finden `GEHEIM/x` auch für `geheim/x`, die Richtlinie vergleicht unter Posix aber genau; unter
  macOS hätte eine andere Schreibweise eine Verbotsregel umgehen können. `datei_text` ist nicht
  mehr öffentlich (nur für Pfade aus dem Durchlauf). Kern 257 Tests; Mutationen 4, 2 unter Linux
  erkannt, 2 nur auf Dateisystemen ohne Unterscheidung der Schreibweise erkennbar (Windows- und
  macOS-Jobs).
- AP 4.F, ADR-020 (Entscheidung 14.12.2026, 21:16): Die Dateisystemprüfung der Richtlinie
  (`RealFs`) verlangt für jeden vorhandenen Bestandteil eines Pfades genau die Schreibweise auf
  der Platte, sonst `deny` („spelled differently on disk“), auf allen Systemen. Schließt die
  Lücke, dass unter macOS (APFS) `.GIT/config` oder `GEHEIM/x` eine Verbotsregel umgehen konnte
  (Goose-Werkzeuge mit Pfad seit 4.C). Unter Windows wird `SRC\a.c` für `src\a.c` jetzt
  abgelehnt. `FsInfo::misspelled_component`, `FakeFs::misspelled`; `Registry::laden` lehnt eine
  abweichende Schreibweise ab. Angriffsfälle X09, X10, W33; `docs/POLICY.md`,
  `docs/POLICY_ATTACK_CASES.md`. Kern 259 Tests; Mutationen 5: 3 unter Linux erkannt, 2 nur
  unter Windows und macOS erkennbar (`spelling_as_on_disk`).
- AP 4.F, F-V2: C und C++ mit tree-sitter (D-F2: `tree-sitter` 0.27, `tree-sitter-c` 0.24,
  `tree-sitter-cpp` 0.23, ohne Standard-Features; neu im Kern-`Cargo.lock` dazu
  `tree-sitter-language`, `streaming-iterator`, `regex`, `regex-automata`, `regex-syntax`,
  `aho-corasick`; `cargo deny` Lizenzen, Quellen, Verbote ok). `proxy-index::quelle` findet je
  Datei Definitionen und Deklarationen (Funktionen, Makros, `typedef`, `struct`, `union`, `enum`,
  Klassen) mit Zeilen, Includes und Aufrufe mit umgebender Funktion; Fehlerknoten (etwa
  Windows-Makros) werden genannt. `proxy-index::index`: Index im Speicher je Bridge, bei jeder
  Abfrage nach Größe und Änderungszeit nachgeführt (D-F4), gelesen wie `read` und `search`
  (Filter der Richtlinie, keine Links, Schreibweise wie auf der Platte); Antworten `symbols`
  (Datei, Ordner oder Name: definiert, nur deklariert, ähnliche Namen), `includes` (eingebunden,
  aufgelöst im Arbeitsordner, und einbindende Dateien), `callers` (höchstens 50 Aufrufstellen
  mit Funktion und Zeile). `search` filtert optional nach Endung (`extension`: `c`, `.h`,
  `*.cpp`, mehrere mit Komma; `Suchauftrag`), der Filter wirkt nach der Richtlinie.
  `proxy-knowledge::nutzung` (`check_usage`, K-4): Aufrufe einer Datei gegen Registry und
  Sperrliste: gesperrt (`DO NOT USE` mit `id` und Ersatz), alter Name, veraltet, bekannte Fehler
  geringerer Schwere, Namen mit Präfix einer Bibliothek, die nicht in der Registry stehen. Bridge:
  `proxy_index__symbols`, `proxy_index__includes`, `proxy_index__callers` und
  `proxy_knowledge__check_usage`; Inspector mit Aktion `read` auf den aufgelösten Pfad (ohne Pfad
  der Arbeitsordner; `includes` und `check_usage` brauchen `path`); das Werkzeug prüft Datei oder
  Bereich und jeden Eintrag darunter (`includes` zusätzlich den Arbeitsordner) und hält jede
  Ablehnung fest, mehr als 50 brechen ab. IK-5-Hinweise zu `shell` und `analyze` nennen auch
  `proxy_index__symbols` (D-F6). Kern 276 Tests (17 neu, darunter Broker-Quellen als Fixture),
  Bridge 87 (3 neu); Mutationsprüfung 13 Mutationen, alle erkannt.
- AP 4.F, F-V5 (D-F8): Auswertung der Fragen D01 bis D05 des Aufgabenpakets ohne Modell
  (`crates/proxy-index/tests/aufgaben_d.rs`, `--ignored`, Baum `proxy-v3` `e32301c` in
  `PROXY_D_BAUM`; CI-Schritt im Job `test (ubuntu-24.04)` holt den Stand mit `git fetch` und
  `git archive`). Je Frage höchstens 3 feste Aufrufe nach dem Wortlaut der Frage; Ergebnis 25
  von 25 Antwortschlüsseln in den Antworten, für D01 die umgebende Funktion jedes Treffers aus
  den Zeilen von `symbols`. Windows-E2E der lesenden Werkzeuge mit echten Pfaden
  (`goose-bridge/.../tests/lesewerkzeuge_windows.rs`, eigener Schritt im Job
  `goose-bridge (windows-2025)`): Junction, 8.3-Kurzname, andere Schreibweise, Laufwerk, UNC,
  `\\?\`. Die Tests der Schreibweise (`spelling_as_on_disk`, `i6_schreibweise_wie_auf_der_platte`)
  verlangen unter Windows und macOS ein Dateisystem ohne Unterscheidung, damit der Zweig dort
  sicher läuft. Regel `geheim-deny` der Bridge-Tests zusätzlich für `geheimnisse`.
- AP 4.F, F-V6: ADR-021 (lesende Werkzeuge und clib-Wissen), `docs/STATUS.md` Zeile 4.F,
  `goose-bridge/README.md` Abschnitt `proxy_index` und `proxy_knowledge`.
- AP 4.F, Abnahme (14.12.2026, 22:17, „Abnehmen, sobald CI grün“) mit CI-Lauf 49394725965 zu
  e19d785 (12/12 Jobs grün, beide macOS-Jobs im zweiten Versuch).
- AP 4.G, G-V1 (Plan `ap4/AP4_4G_PLAN.md`, Freigabe ausstehend; Teil aller Optionen außer
  „Erst besprechen“): neues Crate `proxy-models` (ohne Dateizugriff, Netz und Prozesse) mit der
  Profildatei des Resource Manager: GPUs, Profile mit Modellservern, Routing Rolle → Stufe → Profil.
  `Profile::aus_toml` prüft Format 1 (sonst `NOT_SUPPORTED`), nur Loopback-Adressen (RM-1),
  absolute lokale Pfade, SHA-256, Kontext je Slot, Slots, `server_args` nur aus einer Allowlist
  (keine Download-, Werkzeug- oder Web-Optionen; Modell, Adresse, Kontext, Slots und Schlüssel
  setzt das Profil), API-Schlüssel nur als Name einer Umgebungsvariablen, VRAM-Budget je Profil
  und GPU (Standard 90 %, RM-3) und die Routing-Tabelle; nennt alle Fehler. `Server::argumente`
  (`--ctx-size` = Kontext × Slots, `--no-webui`) und `Server::identitaet_pruefen` gegen
  `/props` von `llama-server` (RM-2). Beispielprofil `tief` = K1-Konfiguration aus 4.D-6; ein
  Test hält es mit `bench/ablauf/konfiguration/K1-qwen3-coder-30b.toml` gleich (K1/K2-Regel).
  `proxy_sandbox::ablage::geschuetzt_lesen` liest Konfigurationsdateien mit den Prüfungen des
  Event Store (RM-4, Windows-Test im Job `broker e2e`).
- AP 4.G, G-V2 (Plan freigegeben 14.12.2026, 23:14, D-G7): Routing und Slots in `proxy-models`.
  `Profile::waehlen`: Regel (Rolle → Stufe) zuerst, ohne Regel die Antwort des Entscheiders, sonst
  die Standardstufe mit Grund; eine Antwort gilt nur, wenn sie genau eine geroutete Stufe nennt,
  im Grund steht höchstens ein Auszug von 64 Zeichen (RM-5). `Profile::entscheider` ist der
  S1-Server. `Warteschlange` je Profil: nie mehr Belegungen als Slots, Zuteilung nach Stufe
  (S1 vor S2 vor S3) und Reihenfolge der Anfragen, Frist je Anfrage (abgelaufen geht vor
  zugeteilt, RM-9), höchstens 64 wartende Anfragen; reine Zustandsverwaltung mit eingespeister
  Uhr, Warten ändert den Task-Zustand nicht. `Profile` entsteht nur über `aus_toml` (Felder
  privat, Zugriff über `gpus`, `profile`, `routing`, `vram_anteil_prozent`).
- AP 4.G, G-V3 (D-G4, D-G7, D-G8): Modul `proxy-goose-bridge::modell`. `server_pruefen` liest
  `/props` des selbst gestarteten Servers (nur Loopback-`http`, ohne Proxy des Systems, höchstens
  1 MiB, Frist je Lesepause) und vergleicht Alias, Modellpfad, Kontext je Slot und Slots mit dem
  Profil (RM-2, RM-10). `ProfilProvider` (Goose-`Provider` mit dem Namen `proxy`, nicht in der
  Registry): innen der `OpenAiProvider` von Goose auf `/v1/chat/completions` (nie die
  Responses-API, auch nicht bei einem Alias wie `o3`), jeder Aufruf belegt einen Slot
  (`Zuteilung` über `Warteschlange::wartet`, neue Methode) und steht danach als
  `goose.modell_aufruf` im Event Store (Profil, Server, Stufe, Tokens, Dauer, Wartezeit, Ergebnis
  `ok`/`fehler`/`abgebrochen`/`kein_slot`). `LokalerEntscheider` (Goose-`DecisionProvider`, nur
  `Choice`, höchstens 16 Ausgabe-Tokens) auf dem S1-Server, `stufe_erfragen`, `routing_festhalten`
  (`goose.routing`). API-Schlüssel aus der Umgebungsvariablen des Profils (`Umgebung`), nie im
  Event Store, in Meldungen oder `Debug` (RM-8). `Bridge::protokoll` schreibt `goose.*`-Ereignisse
  zum Task. Abhängigkeiten nur aus dem vorhandenen Lock (`oi-kit-providers`, `futures`;
  tokio-Features `time`, für Tests `net`). Tests mit Skript-Server (kein Modell): 10 Modelltests,
  1 Einheitentest.
- AP 4.G, G-V4 (D-G6): `proxy-goose plan vorlegen --db --task --plan` legt einen Prüfplan
  (AP 4.E-1) vor und zeigt ihn kanonisch mit SHA-256, Läufen, Gültigkeit und Zusammenfassung.
  `plan freigeben`/`plan ablehnen --sha256 <hash> [--von <name>]` tragen die Entscheidung eines
  Menschen ein (`Principal::User`; ohne `--von` aus `USERNAME`/`USER`): nur für den zuletzt
  vorgelegten Plan mit genau seinem Hash, nur einmal, freigeben nur vor Ablauf (RM-6).
  `proxy_sandbox::prueflauf::vorgelegter_plan` (aus `freigegebener_plan` herausgelöst, gleiche
  Suche nach der Freigabe). 6 Tests.
- AP 4.G, G-V5 (D-G4, D-G5, D-G7, D-G8, RM-7): `proxy-goose zug` (Modul
  `proxy-goose-bridge::zug`) führt einen Zug von Goose für eine verknüpfte Sitzung aus: Regeln und
  Profile geschützt gelesen (`geschuetzt_lesen`), Erweiterungen `developer`, `proxy_verify`,
  `proxy_index`, `proxy_knowledge`, Provider der gewählten Stufe (Regel, sonst lokaler Entscheider,
  sonst Standardstufe; `goose.routing`), Identität des Servers vor dem Zug (RM-2), Goose fragt keine
  eigenen Entscheider. Vor allem anderen RM-7 (`sitzung_pruefen`: Sitzung mit genau diesem Task,
  Task `RUNNING`, Arbeitsordner wie Verknüpfung, Goose-Sitzung und Prüfplan); erst danach startet
  der Broker. Endet der Zug mit `PASS` des Stop-Gate, schließt der Task mit den Nachweisen
  `pruefplan` ab (`VALIDATING` → `COMPLETED`). Den Broker startet nur das Programm `proxy-goose`
  unter Windows (`src/broker_start.rs`, über `proxy_sandbox::launcher`, nur abgeglichen mit
  `Lage::Bereit`); die Bibliothek bekommt ihn als `BrokerQuelle` (`cli::run_mit`). `profil pruefen`
  (Profildatei, mit `--profil` die laufenden Server, Exit 4 bei Abweichung) und `profil befehl`
  (Befehlszeile für `llama-server`, startet nichts, kein Schlüssel). Kontext und Ausgabegrenze für
  `zug` aus der Profildatei (IK-1a). Architekturtest: Launcher in der Bridge nur in
  `broker_start.rs`, nur `main.rs` bindet es ein, `erhoeht_erlaubt_ci` im Produktionscode nie
  gesetzt. Skript-Server (kein Modell) mit Werkzeugaufrufen und Antwortfolge. Tests: 12 im Prozess
  (ganzer Zug mit Testbroker, ohne Broker fail closed, RM-7, RM-2, Entscheider, `load_skill` und
  `shell` auch über `!` im Auftrag von der Richtlinie abgelehnt, Werkzeugbestand, Eingaben, Links,
  Profilbefehle, Umgebung) und Windows-E2E `e2e_zug` mit echtem Broker und GCC im Job
  `gcc einzelschritte` (ZUG-00 bis ZUG-03).
- AP 4.G, G-V6: ADR-022 (Resource Manager und Zug mit Modell, Abweichung bei den Ereignisnamen,
  Befunde `load_skill`, `!`-Auftrag, Weiterleitungen), `docs/TASK_STATES.md` (`goose.routing`,
  `goose.modell_aufruf`), `goose-bridge/README.md` (Befehle `zug`, `profil`, `plan`; Ablauf eines
  Zuges; Windows-E2E), `docs/STATUS.md` (Zeile 4.G; Korrektur der Uhrzeit des Eintrags 4.F).
- AP 4.G-a, Abnahmeprüfung: ADR-022 und `docs/STATUS.md` mit der Entscheidung zu `load_skill`
  (keine feste Sperre, vier Bedingungen) und den Befunden S-1 bis S-3 (Skill-System von Goose
  außerhalb des PolicyInspectors); Abnahme bis zur Entscheidung darüber ausgesetzt.
- AP 4.G-a, Skill-Sperre (Entscheidung 15.12.2026, 11:47; Plan `ap4/AP4_4G_SKILLSPERRE.md`, V5):
  Goose-Patch P-C `StateMachineServicesConfig::skills` (Standard `true`, Goose unverändert; `false`
  lässt die Skill-Operation aus Operationen und Slash-Befehlen weg), Goose-Tests
  `embedder_skills::*`, `goose-holen` mit P-C und neuem Baum. `Bridge::dienste` setzt immer
  `skills = false`: keine Skill-Liste im Systemprompt (S-1), `/skills` und `/<skill>` sind keine
  Befehle (S-2), `load_skill` wird nicht angeboten. Neue Invariante `load_skill` (auch mit Präfix,
  vor jeder Regel) mit Hinweis an das Modell. Neue Tests: `s1_skills_im_projekt_erreichen_das_modell_nicht`,
  `s2_skill_befehle_laden_keinen_skill`, `load_skill_bleibt_mit_erlaubender_regel_gesperrt`,
  `load_skill_ist_trotz_regel_gesperrt`, `dienste_schalten_das_skill_system_ab`, GB-29 bis GB-31;
  verschärft: feste Werkzeugliste ohne `load_skill`, `goose_eigene_wege_gehen_durch_die_richtlinie`.
  CI: Goose-Tests der Patches mit den Skill-Tests von Goose als Gegenprobe. ADR-018, ADR-022,
  README, `THIRD_PARTY_NOTICES.md`.
- AP 4.G-a abgenommen am 15.12.2026, 14:30 (CI-Lauf 49535990581 zu `65f975d` 12/12 PASS);
  `docs/STATUS.md` und ADR-022 nachgetragen.
- AP 4.H, H-V1 (Plan `ap4/AP4_4H_PLAN.md`, freigegeben 15.12.2026, 14:58; IK-1b, D-H4, D-H5):
  Modul `proxy-goose-bridge::verdichtung`. `einstellungen` setzt je Zug Schwelle 0,8, Grenze =
  Kontext des Servers, Verdichtung im Gespräch, keine Tool-Paar-Zusammenfassung.
  `vorlagen_ablegen` legt `vorlagen/compaction.md`, `compaction_summary.md`,
  `compaction_request.md` (gekürzte Goose-Vorlagen, Zielgröße 5 % des Kontexts) in
  `<Goose-Ordner>/config/prompts/` ab und prüft den SHA-256; `vorlagenordner_pruefen` lässt
  `zug` vor jedem Modellaufruf nur zu, wenn Goose aus dem Goose-Ordner des Event Store liest
  (`GOOSE_PATH_ROOT`), keine Links und keine fremde Vorlage (etwa `system.md`) da sind. Tests
  `tests/verdichtung.rs` (KF-1.1 bis KF-1.7, Skript-Server); Zugaufbau der Tests nach
  `tests/gemeinsam/zugaufbau.rs` verschoben (setzt `GOOSE_PATH_ROOT` wie das Programm). ADR-023,
  README, `goose-bridge/THIRD_PARTY_NOTICES.md`.
- AP 4.H, H-V2 (D-H9): Modul `proxy-goose-bridge::kontext`, Operation `proxy_kontext` (P-B,
  zwischen Hinweisen und Stop-Gate). Nach jeder Verdichtung genau ein Ereignis `goose.verdichtung`
  (Nummer je Task, SHA-256 und Länge der Zusammenfassung, Eingabe-Tokens, geänderte Dateien mit
  SHA-256, `dateistand`, letzte Stop-Gate-Entscheidung); geänderte Dateien nur aus ganz erlaubten
  Schreibaufrufen, vor dem Lesen von der Richtlinie geprüft (`read`, Werkzeug `proxy_kontext`);
  schon festgehaltene Zusammenfassungen erkennt die Bridge am Event Store; fail closed. Tests
  `tests/verdichtung.rs` KF-2.1 bis KF-2.4; erweitert: `bridge_traegt_die_operationen_einmal_ein`
  erwartet drei Operationen. `docs/TASK_STATES.md`, ADR-023, README.
- AP 4.H, Korrektur zu H-V1: Der Windows-Test `tests/e2e_zug.rs` (CI-Job `gcc-einzelschritte`)
  setzte `GOOSE_PATH_ROOT` nicht und scheiterte an der neuen Prüfung des Goose-Ordners (CI-Lauf
  49559459105 zu `50cd997`); er setzt ihn jetzt vor jedem Zug wie das Programm
  (`gemeinsam::zugaufbau::goose_ordner_setzen`).
- AP 4.H, H-V3 (D-H2): neues Kern-Crate `proxy-context` (Workspace-Eintrag; Abhängigkeiten nur
  `proxy-index`, `sha2`, `thiserror`). `zusammenstellen` baut die Schichten `auftrag`, `plan`,
  `dateien`, `ausschnitte`, `vertraege`, `diagnosen` in fester Reihenfolge mit hartem Budget je
  Schicht (`Budget::fuer_kontext`: 10 % des Kontexts, höchstens 48.000 Zeichen; unter 7.170 Token
  ein Fehler); leere Schichten entfallen, zu große werden mit Vermerk gekürzt; Inhaltszeilen mit
  `| ` als Daten gekennzeichnet, Steuerzeichen sichtbar, SHA-256 je Schicht. Tests
  `crates/proxy-context/tests/schichten.rs` (KF-3.1 bis KF-3.6); Architekturtest
  `context_engine_ohne_datei_netz_und_store`. ADR-023, `docs/ARCHITECTURE.md`.
- AP 4.H, H-V4 (IK-1c, D-H3, D-H9): `Bridge::kontext_zug` (Auftrag und Budget je Zug, `zug`
  meldet an; zu kleiner Kontext: kein Zug). `proxy_kontext` hängt nach jeder Verdichtung genau
  eine Schicht für das Modell an (Auftrag, geänderte Dateien mit SHA-256 ohne verbotene, letzte
  Stop-Gate-Diagnose bei `FAIL`), Ereignis `goose.kontext`, blendet neu gestellte frühere Schichten
  aus; additives Feld `diagnosen` in `goose.stop_gate` bei `FAIL` (`pruefung::diagnose_zeilen`,
  Text an das Modell unverändert); Vorlage `compaction_request.md` nennt das Neueinspielen.
  Tests `tests/kontext.rs`; gemeinsame Testhilfen `schreibaufruf`, `ZUSAMMENFASSUNG`, `UEBER`,
  `Zugaufbau::schreiben_erlauben`. ADR-023, `docs/TASK_STATES.md`, README.
- AP 4.H, H-V5 (IK-1d, D-H6): drei Verdichtungen eines Task in Folge ohne neuen Nachweis
  (Dateistand, Stop-Gate-Entscheidung) beenden ihn mit `NOT_VERIFIED`, Grund `kontext_erschoepft`,
  Nachweis `kontext` mit den Folgenummern; der Zug endet. Gemeinsame Funktion
  `pruefung::nicht_verifiziert` (das Ende des Stop-Gate nutzt sie auch, Verhalten unverändert);
  `stopgate::notiz` für den Hinweis. Tests `tests/schutz.rs` (KF-5.1 bis KF-5.6). ADR-023,
  `docs/TASK_STATES.md`, README.
- AP 4.H, H-V6 (D-H7): Artefaktablage `<Ordner des Event Store>/artefakte/<sha256>` (Modul
  `proxy-goose-bridge::artefakte`, einmal schreiben, SHA-256 beim Lesen geprüft, 4 MiB je Artefakt,
  64 MiB je Task). `proxy_index__read` (Zeile über 400 Zeichen), `__search`, `__callers`
  (ausgelassene Treffer) und `proxy_verify__build` (`FAIL` mit mehr als 40 nicht leeren
  Ausgabezeilen) legen das volle Ergebnis ab und nennen `artifact:<sha256>`, nur wenn eine Regel
  das neue Werkzeug `proxy_index__artifact` erlaubt (seitenweise lesen, nur eigene Artefakte,
  Ereignis `goose.artefakt` als Besitznachweis, ohne Inhalt). `proxy-index` additiv:
  `lesen_mit_text`, `Seite::gekuerzt`, `Suchauftrag::mit_volltext`, `Suchergebnis::volltext`,
  `index::aufrufer_mit`; `anfuegen` linear. Tests `tests/artefakte.rs` (KF-6.1 bis KF-6.9) und
  drei `proxy-index`-Tests; `Bridge::werkzeug_erlaubt`; Testhilfe `aufbau_mit_regeln`. ADR-023,
  `docs/POLICY.md`, `docs/POLICY_ATTACK_CASES.md` (A01 bis A12), `docs/TASK_STATES.md`, README.
- AP 4.H, H-V7 (D-H3): Die Schicht der Context Engine enthält Ausschnitte (Orte der letzten
  fehlgeschlagenen Prüfung im umgebenden Symbol, Symbole der geänderten C/C++-Dateien) und die
  Verträge der dort gerufenen clib-Funktionen (gesperrte zuerst mit `DO NOT USE`; ohne Registry
  keine). Sie kommt nach jeder Verdichtung und einmal zu Beginn jedes Zuges vor der ersten Inferenz
  (ohne den Auftrag, nur wenn es etwas gibt; `goose.kontext` mit Anlass `zugbeginn`); frühere
  Schichten bleiben stehen. Gemeinsame Leseprüfung `Bridge::lesen_pruefen` für Lesewerkzeuge und
  Context Engine; `Lesewerkzeuge::registry`, `Bridge::kontext_zug_mit` (`zug` gibt die Registry
  weiter). Tests `tests/schichten.rs` (KF-7.1 bis KF-7.6), `h_v7_zugbeginn_direkt_einmal_je_zug`,
  `kontext::tests`; `kf_4_1_bis_4_3` erwartet zusätzlich die Ausschnitte, `kf_4_5_bis_4_7` die
  Leseprüfungen beider Schichten; Testhilfen `texte`, `schichten`. ADR-023,
  `docs/POLICY_ATTACK_CASES.md` (A13 bis A15), `docs/TASK_STATES.md`, README.
- AP 4.H, H-V8 (D-H8): Zusammenfassungs-Cache. Bräuchte eine geänderte Datei mit ihren Symbolen
  mehr Platz als die Schicht der Ausschnitte, steht dort ihre Zusammenfassung (höchstens drei je
  Schicht): aus dem Cache (Schlüssel aus SHA-256 des Inhalts, Modell-Hash, Vorlagenversion,
  Wortgrenze; Text als Artefakt, Treffer nur mit stimmendem SHA-256) oder einmal von S1 geschrieben
  (`Modellzugang::zusammenfasser`, Slot und `goose.modell_aufruf` je Aufruf). Ohne S1 im Profil kein
  Aufruf und kein Cache. Nur erlaubte Dateien gehen an S1, jede Zeile als Daten; zu große Inhalte
  nicht. Die Antwort steht als `summary, unverified, written by model S1` eingerückt als Daten in
  der Schicht (`proxy_context::Zusammenfassung`, additiv in `Eingabe`). Scheitert S1, bleiben die
  Symbole und der Zug läuft. Neues Modul `zusammenfassung`, Ereignis `goose.zusammenfassung` ohne
  Text; `Zugquellen` für `Bridge::kontext_zug_mit`. Tests `tests/zusammenfassung.rs` (KF-8.1 bis
  KF-8.6 und zwei Sicherheitstests), `zusammenfassung::tests`, `proxy-context`
  `h_v8_zusammenfassung_ungeprueft_gekennzeichnet`; `kf_7_3` mit Profil ohne S1; Testhilfe
  `schichten` erkennt Rahmen nur als ganze Zeilen, neue Hilfen `schichthilfe`,
  `profiltext_ohne_s1`, `profiltext_s1_eigen`. ADR-023, `docs/POLICY_ATTACK_CASES.md` (A16 bis
  A18), `docs/TASK_STATES.md`, README.
- AP 4.H, H-V9: Test des stabilen Prompt-Anfangs `tests/praefix.rs` (ohne Codeänderung):
  Systemprompt, Werkzeugliste und übrige Felder je Anfrage eines Zuges gleich, Verlauf wächst nur am
  Ende (auch über zwei Züge, außer bei einer Verdichtung), neue Schichten am Ende (KF-9.1);
  Gegenproben (KF-9.2); Kontrollfall `AGENTS.md` im Unterordner als bekannt erkannt, Goose
  unverändert (KF-9.3). Befund: Goose `9cb35ed` rendert kein Datum in den Systemprompt. ADR-023,
  README.
- AP 4.H, H-V10: Dokumentation abgeschlossen: ADR-023 (Status, offene Punkte), `docs/ARCHITECTURE.md`
  (Einbindung der Context Engine in die Bridge, Zusammenfassungen), `docs/POLICY.md` (Lesen der
  Context Engine über die Richtlinie), Überblick in `goose-bridge/README.md`, `docs/STATUS.md`;
  Abnahmevorlage mit CI-Belegen als Projektdatei `ap4/AP4_4H_ABNAHME.md`.
- AP 4.H abgenommen am 15.12.2026, 22:16 (CI-Lauf 49630027033 zu `9d79378` 12/12 PASS);
  `docs/STATUS.md` und ADR-023 nachgetragen. Kriterium „Tokens je Aufgabe“ bleibt bis zur Messung
  offen.
- AP 4.I, I-V2 (D-I4, D-I6, Plan `ap4/AP4_4I_PLAN.md`): neues Kern-Crate `proxy-plan`
  (Workspace-Eintrag; Abhängigkeiten nur `proxy-store`, `serde_json`, `sha2`, `thiserror`).
  Arbeitsplan Format 1: `pruefen` (alle Fehler mit Ort, Grenzen, unbekannte Felder abgelehnt,
  Abhängigkeiten nur auf frühere Schritte, Texte ohne Steuer- und Bidi-Zeichen, Pfade lexikalisch,
  Rolle aus dem Profil), `lesen`, `Plan::sha256` (kanonische Form), `fortschreiben` (erledigte
  Schritte unverändert, verbrauchte Ids gesperrt), `naechster`, `fortschritt`, `unterschied`,
  `schicht`. Tests `crates/proxy-plan/tests/plan.rs` (KI-2.1 bis KI-2.14 und weitere),
  Architekturtest `planformat_ohne_datei_netz_und_store` (Hilfsfunktion `abhaengigkeiten` auch für
  den Test der Context Engine). ADR-024, `docs/ARCHITECTURE.md`.
- AP 4.I, I-V3 (Spezifikation I-V1, freigegeben am 15.12.2026, 23:46): Freigabe je Arbeitsplan in
  `proxy-tasks` (Modul `work_plan`): `present_work_plan` (Ereignis `arbeitsplan.vorgelegt`,
  Gegenstand `arbeitsplan:<sha256>`, Wächter V-1 bis V-6), `draw_workflow_start` (S-1 bis S-4),
  `draw_step` (Ereignis `approval.plan_drawn`, Z-1 bis Z-9, ein Schritt zugleich), Abschlusswächter
  AB-1 (Nachweis `schritt`) und AB-2 (Nachweis `arbeitsplan`, verbraucht die Freigabe); gewöhnliche
  Freigaben für Workflow mit Plan und Schritt-Tasks sowie `consume_approval`/`request_approval`
  für Arbeitsplan-Freigaben gesperrt. Gemeinsame Wächterteile aus `check_plan.rs` wiederverwendet.
  Tests `crates/proxy-tasks/tests/work_plan.rs`; ADR-024, `docs/TASK_STATES.md`,
  `docs/POLICY_ATTACK_CASES.md`.
- AP 4.I, I-V4 (D-I5, D-I12): PLAN-Zug in der Goose-Bridge. Befehl `proxy-goose planen`
  (`src/planung.rs`): Zug am Workflow-Task in `PLANNING` mit `developer` nur `tree`,
  `proxy_index`, `proxy_knowledge` und der eingebauten Erweiterung `proxy_plan`
  (`submit_plan`: Prüfung mit `proxy-plan`, Fortschreiben einer Vorversion, Vorlage als System,
  Ereignis `goose.plan_einreichung`, höchstens 3 ungültige Einreichungen, dann `NEEDS_REVIEW`).
  Phasen-Invariante vor jeder Regel (`abbildung::phasenregel`): in `PLANNING` nur die Werkzeuge
  des PLAN-Zuges, in `AWAITING_APPROVAL` und `NEEDS_REVIEW` keines, `proxy_plan__submit_plan` nur
  in `PLANNING`. `zug` lehnt einen Workflow-Task mit Arbeitsplan ab. Gemeinsamer Teil von `zug`
  und `planen` in `zug::goose_zug` (Zugarten `Ausfuehrung`, `Plan`). Tests `tests/planung.rs`
  (KI-4.1 bis KI-4.9, neue Version nach Ablehnung); `docs/POLICY.md`, `goose-bridge/README.md`,
  `docs/TASK_STATES.md`, `docs/POLICY_ATTACK_CASES.md` (AW-1 bis AW-5), ADR-024.
- AP 4.I, I-V5 (D-I8): Befehle für den Menschen in `proxy-goose` (`src/arbeitsplan.rs`,
  `src/cli/aufgaben.rs`): `aufgabe anlegen` (Workflow-Task und Auftrag aus einer geschützt
  gelesenen Datei, Ereignis `goose.auftrag` in derselben Transaktion), `aufgabe zeigen`
  (Zustand, Planversion, „step k of n“, nächster Schritt, Schritte mit Zustand, verbrauchte
  Prüfläufe), `arbeitsplan zeigen` (Plan vollständig und kanonisch, Freigabe, Unterschied zur
  Vorversion), `arbeitsplan vorlegen` (Plan eines Menschen als Datei), `arbeitsplan freigeben`
  (nur mit `--von` und Hash des zuletzt vorgelegten Plans, nur `PENDING`, nur einmal),
  `arbeitsplan ablehnen` und `zurueckziehen` (Rückführung nach `PLANNING`, Grund als Ereignis
  `goose.arbeitsplan_ruecknahme`, im nächsten PLAN-Zug als Daten; Rückführung nach Abbruch
  nachholbar). `planen` nimmt den Auftrag aus dem Event Store (`--auftrag` optional, nie beide).
  `proxy_plan::text_fehler` öffentlich (Regeln für Plantexte auch für Auftrag und Grund). Tests
  `tests/cli_arbeitsplan.rs` (KI-5.1 bis KI-5.6 und weitere); `goose-bridge/README.md`,
  `README.md`, `docs/TASK_STATES.md`, `docs/POLICY_ATTACK_CASES.md` (AM-1 bis AM-9), ADR-024.
- AP 4.I, I-V6 (D-I3, D-I6, D-I7): Schritt-Ausführung nacheinander, Befehl `proxy-goose schritt`
  (`src/ablauf.rs`), höchstens ein Zug je Aufruf: Start-Ziehung des Workflow, nächster Schritt
  nach `proxy_plan::naechster`, Schritt-Task `<workflow>.schritt-<id>` mit Abhängigkeiten, Ziehung
  aus der Arbeitsplan-Freigabe, eigene Goose-Sitzung je Schritt (Rolle aus dem Plan), Fortsetzen
  in derselben Sitzung ohne neue Ziehung. Schritt-Tasks bauen mit dem Prüfplan des Workflow
  (`pruefung::inhaber`, nur Läufe nach Beginn des Schritts); Abschluss nur durch den Proxy nach
  `PASS` des Stop-Gate (Nachweise `schritt`, `pruefplan`), nach dem letzten Schritt Workflow
  `COMPLETED` (Nachweis `arbeitsplan`); Abweichung von den `dateien` als Warnung und Ereignis
  `goose.schritt_abweichung`; gescheiterter Schritt hält den Workflow an (`BLOCKED`). Plan-Schicht
  der Context Engine im Schritt-Zug („step k of n“, erledigte Schritte mit Nachweis-Kurzform,
  `proxy_plan::schicht_mit`), auch nach Verdichtung. `zug` lehnt Schritt-Tasks ab. Tests
  `tests/ablauf.rs` (KI-6.1 bis KI-6.10); `goose-bridge/README.md`, `docs/ARCHITECTURE.md`,
  `docs/TASK_STATES.md`, `docs/POLICY_ATTACK_CASES.md` (AS-1 bis AS-9), ADR-024, Nachtrag ADR-019.
  Gegenproben M-169 bis M-195: 23 von 27 erkannt.
- AP 4.I, I-V7 (D-I8, F-I5, F-I6): Planänderung mit neuer Freigabe (`src/planaenderung.rs`).
  `proxy-goose arbeitsplan neu --von --grund` (Mensch) und Werkzeug `proxy_plan__request_replan`
  (Modell, nur im Schritt-Zug, Phasen-Invariante: nur `RUNNING`): Freigabe zurückgezogen, offene
  Schritt-Tasks `CANCELLED`, Workflow nach `PLANNING`, Ereignis `goose.planaenderung`; nach Abbruch
  nachholbar, auch nach `zurueckziehen` an einem laufenden Workflow und aus `NEEDS_REVIEW`. Der
  PLAN-Zug zeigt den Grund und die vorige Version mit dem Stand ihrer Schritte als Daten;
  `aufgabe zeigen` nennt den Grund. Neue Version nur mit neuer Freigabe, danach neue
  Start-Ziehung. Tests `tests/planaenderung.rs` (KI-7.1 bis KI-7.6), Hilfen der Schritt-Tests in
  `tests/gemeinsam/ablaufhilfe.rs`; `goose-bridge/README.md`, `docs/POLICY.md`,
  `docs/TASK_STATES.md`, `docs/POLICY_ATTACK_CASES.md` (AN-1 bis AN-9), ADR-024. Gegenproben
  M-196 bis M-221: 21 von 26 erkannt.
- AP 4.I, I-V8 (D-I9): keine doppelte Ausführung. `schritt` prüft vor jeder Entscheidung, dass die
  Projektion der Tasks und Freigaben den Ereignissen entspricht (sonst kein Zug, keine Änderung).
  Tests `tests/ablauf_abbruch.rs`: externer Killer am eigenen Prozess `proxy-goose` (im ersten
  Modellaufruf und mitten im Zug), nachgebildete Absturzfenster (angelegt nicht gezogen, Gate
  bestanden nicht abgeschlossen, Schritte erledigt Workflow offen), wiederholte Aufrufe nach dem
  Abschluss, manipulierte Projektion (KI-8.1 bis KI-8.3); `docs/TASK_STATES.md`,
  `docs/POLICY_ATTACK_CASES.md` (AD-1 bis AD-6), ADR-024. Gegenproben M-222 bis M-228: 7 von 7
  erkannt.
- AP 4.I, I-V8 (Behebung): Das Programm `proxy-goose` führt seine Befehle in einem Arbeitsthread
  mit 8 MiB Stapel aus; unter Windows lief der Hauptthread (1 MiB) im ersten Goose-Zug über
  (Befund der Windows-CI, ADR-024).
- AP 4.I-a abgenommen am 16.12.2026, 12:58 (CI-Lauf 49729619172 zu `41cab0f` 12/12 PASS);
  `docs/STATUS.md` und ADR-024 nachgetragen. Gruppe-E-Nachweis mit Modell bleibt bis zur Messung
  offen; 4.J beginnt erst nach 4.I-b.
- AP 4.I, I-V9: End-to-End-Test des Arbeitsplans mit echtem Broker und GCC (`tests/e2e_arbeitsplan.rs`,
  Windows-CI, Job `gcc einzelschritte`): PLAN-Zug mit abgewiesenem Schreibversuch, Freigabe durch
  einen Menschen, Schritt 1 mit Bau-FAIL und Korrektur, Planänderung ohne Freigabe ohne Zug,
  Schritt 2, Workflow `COMPLETED`, Hash-Kette und Projektion. Angriffsszenarien des Plans (AW-1
  bis AW-18) mit ihren Tests in `docs/POLICY_ATTACK_CASES.md`; ADR-024, `docs/STATUS.md`.
- AP 4.I-b, I-V10 (Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md`, freigegeben am 16.12.2026, 16:49):
  mehrere Züge in einem Prozess. Prüf- und Lesedienst eines Zuges nur für die eigene Sitzung
  (`Bridge::pruefung_fuer`, `Bridge::lesewerkzeuge_fuer`), ein Broker für mehrere Züge
  (`zug::zug_gemeinsam`), `build` zieht nach einem Abbruch beim Warten keinen Lauf
  (`ABGEBROCHEN_VOR_DEM_LAUF`), Vorlagen der Verdichtung je Prozess belegt (verschiedene
  Kontextgrößen nacheinander, `VORLAGEN_BELEGT`). Tests `tests/nebenlaeufig.rs` (KI-10.1 bis
  KI-10.6, Skript-Server, kein Modell); `goose-bridge/README.md`, ADR-025, `docs/STATUS.md`.
  Gegenproben M-229 bis M-235: 7 von 7 erkannt.
- AP 4.I-b, I-V11: Workspace Manager mit einem Strang (`proxy_goose_bridge::strang`). Kopie im
  Ordner des Event Store (`straenge/<schritt-task>`) mit Leseentscheidung je Datei, ohne Links,
  harte Verweise und Versionsverwaltung, Grenzen 20.000 Dateien, 256 MiB, 4 Kopien; Basis als
  Artefakt, Ereignis `goose.strang`. Richtlinie über den logischen Pfad (S-A, `goose.strang_pfad`),
  Pfade aus der Kopie hinaus ohne Regelprüfung abgelehnt. Übernahme nach eigenem PASS (S-B):
  schneller Vorlauf mit Vorhersage des Dateistands, Schreibentscheidung je Datei, Hilfsdatei und
  Umbenennen, `goose.uebernahme` `beginn`/`ende`, Fortsetzen nach Abbruch; sonst Auffrischen
  (höchstens 3) oder Konflikt (Schritt und Workflow `BLOCKED`). Bis I-V12 nur über
  `ablauf::Schrittoptionen` und `cli::run_mit_schrittoptionen`; `proxy-goose` unverändert. Tests
  `tests/strang.rs` (KI-11.1 bis KI-11.10 und Zusatzfälle, Skript-Server, kein Modell);
  `goose-bridge/README.md`, ADR-025, `docs/STATUS.md`.
- AP 4.I-b, I-V12: Koordinator mit bis zu K Strängen. Planfeld `parallel` (1 bis 4,
  `proxy_plan::MAX_PARALLEL`, im Hash nur wenn angegeben, Anzeige und Unterschied),
  `proxy_plan::bereite`, Z-8' in `proxy-tasks` (höchstens K aktive Schritt-Tasks, Meldung bei K = 1
  unverändert). `proxy-goose schritt` führt mit K > 1 eine Runde aus (`ablauf::runde`): laufende
  Stränge weiter, freie Plätze nach Abhängigkeiten, Slots und Kontextgröße gefüllt, Stufe der Rolle
  ohne Entscheider, gleichzeitige Züge mit einem Brokerzugang, ausdrückliche Frist für `build`
  (`ablauf::build_frist`), Übernahme nach der Runde; gescheiterter Strang: keine Ziehung mehr,
  Workflow danach `BLOCKED`; Planänderung bricht die anderen Züge ab (Abbruch an Goose, Kopien
  bleiben); `--straenge <n>` senkt K. Befunde: Übernahme nach verbrauchtem Prüfplan
  (`pruefung::plan_der_nachweise`); solange eine begonnene Übernahme nicht beendet ist, keine
  andere Übernahme und kein Zug. Tests `tests/koordinator.rs` (KI-12.4 bis KI-12.10, KI-12.8b),
  KI-12.1, KI-12.3 (`proxy-plan`), KI-12.2 (`proxy-tasks`), Skript-Server, kein Modell;
  `goose-bridge/README.md`, ADR-025, `docs/STATUS.md`. Gegenproben M-248 bis M-258: 11 von 11
  erkannt.
- AP 4.I-b, I-V13: Nachweis „parallele Stränge ohne Kollision“. KI-13.1 bis KI-13.3 in
  `tests/koordinator.rs` (Skript-Server, kein Modell), Windows-E2E KI-13.4 `tests/e2e_straenge.rs`
  mit echtem Broker und GCC (Job `gcc einzelschritte`, neuer Testaufruf, eigene
  Broker-Konfiguration `PSB_STRANG_KONFIG`). Gemeinsame Hilfen der Windows-E2E nach
  `tests/gemeinsam/e2ehilfe.rs`, der Strang-Tests nach `tests/gemeinsam/strangdateien.rs`
  verschoben (unverändert). Doku: ADR-025 (I-V13), Nachträge ADR-019 und ADR-024,
  `docs/TASK_STATES.md` (Z-8', Runde, `goose.strang`, `goose.uebernahme`), `docs/POLICY.md`
  (Arbeitskopien: Abbildung, Übernahme), `docs/POLICY_ATTACK_CASES.md` (AK-1 bis AK-16),
  `docs/ARCHITECTURE.md`, READMEs, `docs/STATUS.md`. Gegenproben M-259 bis M-261: 3 von 3 erkannt.
- AP 4.I-b abgenommen am 21.12.2026, 17:56 (CI-Lauf 50837392643 zu `eb5449a` 12/12 PASS); `docs/STATUS.md`
  und ADR-025 nachgetragen. Messung mit Modell bleibt offen; als Nächstes 4.J.
- AP 4.D Messbasis: Crate `proxy-bench` (Aufgabenpaket prüfen, mit SHA-256-Manifest einfrieren,
  Läufe aus JSON Lines auswerten, Nachweisregel) und Befehle `proxy bench pruefen`, `einfrieren`,
  `auswerten` (Exit 5 bei ungültigem Paket oder Protokoll); `docs/MESSBASIS.md`.
- AP 4.D-3: Aufgabenpaket `bench/aufgabenpaket` (30 Aufgaben gegen `clib` db1a0e0 und `proxy-v3` e32301c)
  mit Prüfsätzen, Referenzlösungen und Vorbereitungs-Patches; `proxy bench ablauf` und
  `bench/ablauf/pruefsatz_validieren.sh` (Basisstand rot, Referenz grün, Mutation rot,
  Antwortschlüssel am Code bestätigt). Nach Freigabe eingefroren: `MANIFEST.sha256`, Paket-Hash
  `7145e7d05a565533425a17b7f60e48927b2f1ca2d8d1fa6eb201d9820700b5c6`.
- AP 4.D-5 (Vorbereitung): Modul `proxy_bench::lauf` und Befehle `proxy bench auftrag`, `ausgabe`
  (Kennzahlen aus Goose `json`/`stream-json`, Teilstücke einer Nachricht zusammengeführt, Meldungen
  von Goose nicht als Modellantwort gezählt), `antwort` (Antwortschlüssel, Exit 3 bei falscher
  Antwort) und `satz` (Protokollsatz, an den Paket-Hash gebunden). Ablauf
  `bench/ablauf/k1_lauf.sh` für K1 in der Wegwerf-Umgebung: Agent und Prüfer als eigene Benutzer,
  eigene Netz- und Mount-Namensräume, Isolationsprüfung vor dem Lauf, Abbruch und Fortsetzen für
  Gruppe E, Grenzen, Prüfsatz und Protokollsatz; Platzhalter `bench/ablauf/trockenlauf_agent.sh`
  nur für Trockenläufe.
- Broker 0.5.0 (psb/2, additiv): Operationen `kette_oeffnen`, `datei_schreiben`, `datei_lesen`,
  `kette_schliessen`; `start` mit optionaler `kette_id`; `argv` bis 128 Einträge,
  Befehlszeile bis 32.767 Zeichen (`broker/protocol/PROTOCOL.md` Abschnitt 8a).
- `proxy-sandbox::gcc`: GCC als Kette von Einzelschritten (Sonde `gcc -###` je Phase, jeder
  `cc1`/`cc1plus`/`as`/`ld`-Aufruf ein eigener Broker-Auftrag, Allowlist für Optionen).
- Ereignisse `sandbox.kette_begonnen`, `kette_bereitgestellt`, `kette_beendet`, `kette_ausgabe`,
  `kette_abgebrochen`, `kette_schliessen_fehler`.
- Tests: `test_psb` P-10, `test_psb_win` W-08, 13 Modelltests in `gcc.rs`, E2E `e2e_gcc.rs`
  (G-00 bis G-06) und CI-Job `gcc-einzelschritte` mit GCC 15.2.0.
- `docs/GCC_EINZELSCHRITTE.md`, ADR-015.
- P-5: `GccAuftrag.max_dauer_kette` (Gesamtfrist der Kette). Nach Ablauf startet kein Schritt mehr
  (`FAILED`), jeder Schritt bekommt höchstens die Restzeit als Wandzeit (3c1474f).
- G-08 (P-8) in `e2e_gcc.rs`: Ordnerprüfung der Kette am echten Broker. Eine `zlib1.dll`, die direkt
  in `kette_<id>` liegt, verhindert den nächsten Start mit `E_SETUP`; Journal für den Auftrag genau
  `start`, `ende startfehler`, `release` (3c1474f, Erwartung berichtigt in 2c48b62).
- B-4: `psb_testprog` mit den Modi `lesen <pfad>` (T5) und `speicher <mb>` (T7); E2E-T5 (Datei im
  Benutzerprofil im Container nicht lesbar, Gegenprobe außerhalb und System32 lesbar) und E2E-T7
  (Speichergrenze der Konfiguration und des Auftrags, `speicher_grenze`) in `e2e.rs` (3c1474f).
- B-3: Abnahmelauf `crates/proxy-sandbox/tests/abnahme.rs` (`#[ignore]`): T1 (GCC-Kette im Container)
  und T2 (gebautes Programm über die Allowlist im AppContainer) über den Harness, ohne
  Journal-Manipulation und ohne `PSB_ERHOEHT_ERLAUBT`; Genesis nur mit `PSB_ABN_FREIGABE=ja`;
  Ergebnis je Test als JSON-Zeile (PASS / FAIL / NOT_EXECUTED) (c2d755c).

- AP 4.J-a, J-V1 (Plan `ap4/AP4_4J_PLAN.md`, D-J2, ADR-026): Ende eines Zuges im Event Store.
  Jeder Zug von Goose (Ausführung, PLAN, Schritt, auch je Strang einer Runde) schreibt am Task das
  Ereignis `goose.zug` mit `phase` `beginn` (Sitzung, Zugart, Stufe; unmittelbar bevor das Modell
  handeln kann) und, wenn er regulär endet, `ende` mit `ausgang` (`gate_pass`, `gate_fail`,
  `ohne_gate`, `grenze`, `fehler`, `planaenderung`, `abgebrochen`) und `tor` (letzte Entscheidung
  des Stop-Gate im Zug). `zug::letzter_zug` liest daraus den letzten Zug einer Sitzung; ein Beginn
  ohne Ende heißt unterbrochen. Keine Inhalte, kein Zustandswechsel, keine Änderung an Richtlinie
  oder Freigaben. Tests KJ-1.1 bis KJ-1.4 (`tests/wiederaufnahme.rs`, KJ-1.3 mit externem Killer)
  und KJ-1.5 (zusätzliche Prüfungen in KI-12.7); KF-5.1 erwartet nach dem Ende des Task jetzt auch
  das Ende des Zuges. Ausgang `fehler` lässt sich mit dem Skript-Server nicht auslösen (Goose
  schreibt Fehlerantworten des Servers ins Gespräch), nur aus dem Code gefolgert. Die Hilfen des
  externen Killers stehen jetzt in `tests/gemeinsam/abbruchhilfe.rs` (aus `ablauf_abbruch.rs`
  verschoben, unverändert). Gegenproben M-262 bis M-268: 7 von 7 erkannt.
- AP 4.J-a, J-V2 (D-J3, D-J10, ADR-026): Wiederaufnahme-Befund (Modul `wiederaufnahme`). Setzt
  `proxy-goose schritt` oder ein Strang einer Runde eine bestehende Sitzung fort, stellt die Bridge
  vor dem Zug fest, was der letzte Zug hinterlassen hat: unterbrochen oder Ausgang, offene
  Werkzeugaufrufe aus der Goose-Sitzung (Werkzeug, Pfad aus der Entscheidung der Richtlinie, nie
  Argumente; `erlaubt`, `abgelehnt` oder `keine`), die geschriebenen Dateien mit SHA-256 und
  Abweichungen gegen den Stand am Ende des letzten regulär beendeten Zuges (`unterbrochener_zug`
  oder `aussen`), dazu die letzte Entscheidung des Stop-Gate. Gibt es etwas zu melden, steht der
  Befund im Ereignis `goose.wiederaufnahme` am Task und in der Ausgabe (`wiederaufnahme`). Dafür
  schreibt `goose.zug` mit `phase: ende` jetzt auch den Dateistand (`dateien`, `dateistand`,
  `weitere_dateien`). Jede gelesene Datei wird vorher mit der Richtlinie geprüft (Werkzeug
  `proxy_wiederaufnahme` in der Entscheidung, keine Links); eine verbotene Datei wird nie genannt,
  ihre Abweichung steht nur im Ereignis. Nichts wird zurückgesetzt oder gesperrt; der Befund ändert
  keinen Zustand. Ein Strang liest aus seiner Arbeitskopie. Tests KJ-2.1 bis KJ-2.6
  (`tests/wiederaufnahme.rs`; KJ-2.5 Link nur unter Unix) und KJ-2.7 (`tests/koordinator.rs`,
  externer Killer); KI-12.8 prüft zusätzlich den Befund beider Stränge. Gegenproben M-269 bis
  M-277: 9 von 9 erkannt.
- AP 4.J-a, J-V3 (ADR-026): Fortsetzung mit Wiederaufnahme-Hinweis. Hat der Befund dem Modell
  etwas zu sagen (`Befund::hinweis`), hängt `ablauf::nachricht` nach dem Auftrag einen Block an:
  fester englischer Text (`[proxy resume]`; nach einem Abbruch „interrupted … may or may not have
  been applied … do not repeat work that is already done“, nach einem regulären Ende ohne PASS nur
  dieses mit Grund) und Datenzeilen (`| `): letzter Zug, Stop-Gate, Aufrufe ohne Ergebnis,
  Abweichungen ohne SHA-256 und, nur nach einem Abbruch, die geschriebenen Dateien. Höchstens 40
  Datenzeilen, jede sichtbar gemacht und auf `MAX_ZEILE` gekürzt; eine verbotene Datei wird nie
  genannt. Ohne Hinweis ist die Nachricht bitgleich zur bisherigen (Vorlage
  `tests/daten/nachricht_schritt.txt`). Der Block ändert keinen Zustand; abgeschlossen wird weiter
  nur nach bestandenem Stop-Gate. Tests KJ-3.1 bis KJ-3.3 und KJ-3.5 (`tests/wiederaufnahme.rs`),
  KJ-3.4 (`tests/koordinator.rs`, Runde: nur der unterbrochene Strang bekommt den Block).
  Gegenproben M-278 bis M-286: 9 von 9 erkannt.
- AP 4.J-a, J-V4 (ADR-026, D-J4, D-J5): Recovery des Brokers per Befehl. `proxy-goose broker
  zeigen` startet den Broker über den Launcher, gleicht ihn ab und zeigt die Lage (`recovery` mit
  `job_id`, SHA-256 des Befunds und Prüfauftrag: Prüf-Task, Zustand, Workflow, laufende Schritte).
  `proxy-goose broker recover --von <name> --grund <text>` legt im selben Prozess eine
  Broker-Freigabe für genau diesen Befund an (Frist `--frist-s`, Standard 600 s), zeigt sie auf der
  Fehlerausgabe und erteilt sie nur, wenn der Mensch auf der Standardeingabe die ersten 16 Zeichen
  (oder den ganzen) SHA-256 des Befunds tippt; sonst, ohne Eingabe oder nach der Frist wird sie
  zurückgezogen und nichts geändert. Danach `abgleich::recover` (der Broker schließt den Auftrag,
  er läuft nie wieder) und der Prüf-Task geht atomar von `RECOVERY_REQUIRED` nach `FAILED` mit dem
  Grund `broker run lost; recovered with approval <id>; not repeated` (D-J5). Endet ein Prozess
  dazwischen, holt der nächste `broker recover` das Schließen ohne neue Frage nach. Der
  Schritt-Task bleibt `RUNNING`; der nächste `schritt` setzt ihn in seiner Sitzung fort (Hinweis aus
  J-V3) und zieht einen neuen Prüflauf. Ein Befehl statt der im Plan genannten drei, weil der
  Broker bei jedem Start eine Zeile `oeffnen` schreibt (der Befund und sein SHA-256 ändern sich je
  Prozess) und `harness.lock` einen zweiten Prozess am Event Store ausschließt. Genesis und Aufheben
  der Integrität bleiben ohne Befehl (E-6). `proxy-sandbox`: `FreigabeInhalt::lesen` ist öffentlich
  (nur lesend). Tests KJ-4.1 bis KJ-4.4 (`tests/broker_recovery.rs`, Testbroker), KJ-4.5
  (`tests/e2e_wiederaufnahme.rs`, Windows-CI, echter Broker und GCC: Abbruch des Prozesses während
  `cc1` im Container, Recovery mit Bestätigung, Fortsetzung bis `COMPLETED`; neuer CI-Schritt mit
  eigener Broker-Konfiguration `PSB_WA_KONFIG`), KJ-4.6 im Architekturtest (ein Start des Brokers
  im Programm, Entscheidung nur mit `Principal::User`). Gegenproben M-287 bis M-296: 10 von 10
  erkannt.
- AP 4.J-a, J-V5 (ADR-026, A-J8): Nachweis „Gruppe E: Abbruch/Neustart ohne doppelte Schritte“
  **ohne Modell** (Skript-Server, keine Aussage über ein Modell). Nur Tests, kein
  Produktionscode. Szenario in der Form von E01 mit eigenem Inhalt
  (`tests/gemeinsam/gruppe_e.rs`). `tests/wiederaufnahme_e.rs` (alle Plattformen, Testbroker,
  externer Killer): KJ-5.1 Abbruch nach Schritt 2, KJ-5.2 mitten in Schritt 3 nach einem
  Schreibaufruf, KJ-5.3 Verlust des Brokers im Prüflauf von Schritt 3 mit `broker recover`, KJ-5.4
  K = 2 während beider Züge, KJ-5.5 zwei Abbrüche hintereinander, KJ-5.6 manipulierte Projektion.
  Gezählt je Fall: eine Ziehung und ein Abschluss je Schritt, keine Modellanfrage und kein
  Schreibaufruf für einen abgeschlossenen Schritt, Hash-Kette und Projektion gültig.
  `tests/e2e_wiederaufnahme.rs` (Windows-CI, KJ-4.5 und KJ-5.3) läuft jetzt über dieselben vier
  Schritte mit derselben Zählung. Gegenproben M-297 bis M-302: 4 von 6 erkannt; M-298 und M-300
  ändern nur eine Markierung ohne Wirkung auf die Ziehung (`bereitstellen` zieht nur aus
  `AWAITING_APPROVAL`) und bleiben deshalb unerkannt. Angriffsfälle AJ-1 bis AJ-8 in
  `docs/POLICY_ATTACK_CASES.md`, Zustände in `docs/TASK_STATES.md`.
- AP 4.J-a abgenommen am 22.12.2026, 01:24 (CI-Lauf 50930670672 zu `92e4408` 12/12 PASS);
  `docs/STATUS.md` und ADR-026 nachgetragen. Gruppe E mit Modell bleibt offen (4.K).
- AP 4.J-b, J-V7 (Spezifikation `ap4/AP4_4J_B_SPEZIFIKATION_MEMORY.md`, freigegeben am 22.12.2026,
  01:34, F-M1 bis F-M10; ADR-027): Memory-Einträge mit Nachweis. Format und Regeln als reine Logik in
  `proxy_knowledge::gedaechtnis`; Ablage als Ereignis `goose.wissen` am System-Task `projektwissen`,
  Text als Artefakt. Das System trägt genau einen Eintrag je abgeschlossenem Workflow ein, in
  derselben Transaktion wie der Abschluss und nur aus Nachweisen und freigegebenem Plan (Ausgabe von
  `schritt`: `wissen` mit `id` oder `grund`); ein Mensch mit `proxy-goose wissen anlegen`, `zeigen`,
  `zurueckziehen` (Freigabe `wissen:<Eintrags-Hash>`, sofort verbraucht). `aufgabe anlegen` lehnt die
  Id `projektwissen` ab. Tests KJ-7.1 bis KJ-7.9; `tests/wiederaufnahme_e.rs` prüft zusätzlich, dass
  nach Abbrüchen genau ein Eintrag mit allen Dateien entsteht. Gegenproben M-303 bis M-318: 16 von
  16 erkannt.
- AP 4.J-b, J-V8 (ADR-027, Nachtrag ADR-023): Abruf. Schicht `wissen` der Context Engine mit
  höchstens 8 Titeln gültiger Einträge und Werkzeug `proxy_knowledge__memory` für den Text; beides
  nur mit erlaubender Regel und nur, wenn der Arbeitsordner Einträge hat. Ohne Einträge sind die
  Anfragen eines Zuges bitgleich zu J-V7 (verglichen mit und ohne J-V8, drei Anfragen mit
  Verdichtung). Budget: 100 ‰ für `wissen` nur mit Einträgen, je 50 ‰ von `ausschnitte` und
  `diagnosen`; `budget.rs` prüft die Mindestgröße je Schicht deshalb ohne `wissen`, dazu ein neuer
  Test mit den genauen Werten beider Fälle. `tests/lesewerkzeuge.rs` erwartet `memory` in der
  Werkzeugliste des Servers. Tests KJ-8.1 bis KJ-8.8. Gegenproben M-319 bis M-335: 17 von 17
  erkannt.
- AP 4.J-b, J-V9 (ADR-027): Nachweis. Angriffsfälle AJ-9 bis AJ-17 (`docs/POLICY_ATTACK_CASES.md`),
  Tests KJ-9.1 bis KJ-9.6 (`tests/gedaechtnis_angriffe.rs`): Anweisungen in einem Eintrag bleiben
  Daten, verändertes Artefakt, fremder Arbeitsordner, zweiter Workflow sieht den Eintrag des ersten
  und nach einer Dateiänderung nicht mehr, kein Weg über `proxy_index__artifact`, verbotene oder
  verlinkte Datei. Gegenproben M-336 bis M-339: 4 von 4 erkannt. Skript-Server, kein Modell: Ob
  Memory Aufgaben schneller oder besser macht, ist nicht gemessen (4.K, eigene Freigabe).
- AP 4.J-b abgenommen am 22.12.2026, 11:10 (CI-Lauf 50942598752 zu `995706b` 12/12 PASS, nach
  Wiederholung eines macOS-Jobs ohne Runner); `docs/STATUS.md` und ADR-027 nachgetragen. AP 4.J ist
  damit abgeschlossen.
- AP 4.K-a, K-V2 (ADR-028, F-K1, F-K2): Prüfplan Version 3. Rezepte mit `abbildung` (Ordner im
  Arbeitsordner unter anderem Namen in der Kette) und `beigaben` (feste Textdateien im Plan);
  `Rezept::echter_name`, `echte_pfade`, `ist_beigabe`; Diagnosen und Testausgaben an das Modell mit
  den Pfaden im Arbeitsordner, Event Store unverändert; der Kern prüft jede Beigabe vor der Kette.
  `proxy-tasks`: Testschritte in Version 2 und 3. Versionen 1 und 2 behalten Form und Hash.
  `bench/k2/` mit Vorlagen für `clib`. Tests AK-1 bis AK-7, KK-2.1 bis KK-2.5, dazu
  `tests/k2_vorlagen.rs`. Der bestehende Test „unbekannte Version“ prüft jetzt Version 4, weil es
  Version 3 gibt. Gegenproben M-340 bis M-360: 21 von 21 erkannt.
- AP 4.K-a, K-V3 (ADR-028, F-K3 bis F-K6): `proxy-goose aufgabe freigeben --ohne-pruefplan` und
  `aufgabe beenden` (Aufgabe ohne Prüfplan, endet `NOT_VERIFIED`; Kern: `proxy_tasks::unchecked`,
  `TaskManager::unchecked_start`, `TaskTx::request_unchecked_start`, `TaskTx::decide`), `store
  anlegen` (`proxy_sandbox::ablage::anlegen`), `broker einrichten` (erstes Journal, mit Bestätigung
  eines Menschen), `plan vorlegen --vorlage`, `kennzahlen`. `zug`: `--auftrag` ist nicht mehr
  Pflicht, wenn der Auftrag im Event Store steht, und im ersten Zug einer Sitzung dann abgelehnt.
  Tests AK-8 bis AK-12, AK-14, KK-3.1 bis KK-3.4, `MB-01` bis `MB-06` (Windows-CI), neuer
  Architekturtest. Gegenproben M-361 bis M-390: 30 von 30 erkannt.
- AP 4.K-a, K-V4 (ADR-028, F-K7 bis F-K9): Messablauf K2 in `bench/k2/` (`paket_bauen.sh`,
  `paket_pruefen.sh`, `k2_block.ps1`, `k2_auswerten.sh`, Arbeitspläne, Regeln), ohne Messung.
  `proxy-goose zug` und `schritt`: `--frist-s` und `--mitschrift` (`steuerung.rs`,
  `zug_gesteuert`); `goose.zug` mit `frist`. `kennzahlen`: `prueflaeufe.offen`.
  `Store::open_read_only`; lesende Befehle von `proxy-goose` schreiben nie und laufen neben einem Zug.
  `cli::programm` (Inhalt von `main.rs`), `examples/proxy-goose-ci.rs` nur für die CI. Tests AK-13,
  KK-4.1 bis KK-4.6, `K2-01` bis `K2-13`. Gegenproben M-391 bis
  M-427 ohne M-413 (Bedingung war überflüssig und ist entfernt): 36 von 36 erkannt.
- AP 4.K-a, K-V5 (ADR-028): Anleitung `bench/k2/ANLEITUNG.md` in zwölf Einzelschritten mit Vorlage für die
  Konfiguration des Brokers; Test `K2-20` führt ihre Befehle aus. Gegenproben M-428 bis M-432: 5 von
  5 erkannt.
- AP 4.K-a abgenommen am 22.12.2026, 16:33 (CI-Lauf 51067307090 zu `575eca1` 15/15 PASS, nach
  Wiederholung eines macOS-Jobs ohne Runner); `docs/STATUS.md` und ADR-028 nachgetragen.
- AP 4.K-b, K-V6a (ADR-029, D-K5 Variante B, D-KB1 bis D-KB5), nur Vorarbeit, ohne Messung:
  `bench/k2/server/k2_server.sh` und `k2_relais.pl` (Modellserver in der VM `k1-bench` ohne Netz, davor ein
  Weiterleiter nur auf `127.0.0.1`, neuer Schlüssel je Start), im Messpaket als
  `server/k2-server.tar`. `proxy-goose profil pruefen` zeigt den Seed des Servers
  (`ServerAngaben::seed`), `k2_block.ps1` hält bei einem falschen oder fehlenden Seed an. Anleitung um
  Modellserver (M1 bis M5) und Messung ergänzt, vier statt drei Probeaufgaben (C01). Tests `KS-1` bis
  `KS-7`, `K2-06`, `K2-07`, `K2-21`. Gegenproben M-433 bis M-464: 32 von 32 erkannt; M-447, M-448, M-452
  und M-453 erst, nachdem `server_pruefen.sh` Wartezeiten begrenzt und eine zweite Verbindung prüft.
- AP 4.K-b, K-V6b (Einrichtung und Probelauf, freigegeben am 22.12.2026, 18:43): `bench/k2/ANLEITUNG.md`
  berichtigt. Messordner unter `E:\ProxySandbox` statt im Benutzerordner, wo das Konto nichts anlegen
  darf (bekannt seit der Abnahme von AP 3, D-1 und D-2); Ordner für das Testprogramm unter
  `abnahme-9a18fea`, weil der Container direkt unter `E:\ProxySandbox` nicht lesen darf. Blöcke mit `throw`
  stehen in `& { }`, sonst liefen eingefügte Zeilen nach einem Fehler weiter; der Test
  `anleitung_hat_zwoelf_schritte` prüft das. Schritt 8 fragt die Bestätigung selbst ab, höchstens
  fünfmal, und startet `broker einrichten` erst mit den richtigen 16 Zeichen; vorher zählte ein
  Zeilenumbruch, der vor der Frage im Fenster ankam, als Antwort (drei Versuche auf dem Messrechner,
  jedes Mal nichts angelegt). `proxy-goose` ist unverändert. K2-22 tippt Schritt 8 in ein echtes
  Konsolenfenster (`bench/k2/test/konsole.ps1`), auch Strg+C; K2-23 prüft Event Store und Journal nach
  ungültigen Eingaben. Der erste Lauf damit zeigte: Auf Codepage 65001 schreibt Windows PowerShell 5.1
  eine Bytemarke vor weitergereichte Eingaben, `broker einrichten` lehnte die richtigen Zeichen ab; der
  Block setzt die Kodierung für diesen Aufruf. K2-03 verlor je nach Zeitpunkt des harten Endes eine
  Datei des Skript-Servers (E02 `FAIL` in der Auswertung); die Fortsetzung schreibt sie neu.
- AP 4.K-d (ADR-030, D-V1 bis D-V4): Schwächen aus der Messung K2. Hilfe nach einem `edit` ohne Treffer
  (`aenderungen::AenderungsOperation`, `proxy_index::naechste`) und Hinweise zu Pfaden mit führendem
  Schrägstrich, nicht angebotenen Werkzeugen und Rezeptnamen (V2); Bitte um einen echten Aufruf, wenn das
  Modell einen Werkzeugaufruf als Text schreibt (`textaufruf::TextaufrufOperation`, V3); Ereignis
  `goose.datei_geaendert`; Prüfplan Version 4 mit `einzeldateien` und neue Vorlage für `clib` mit
  `library.json` und Selbsttest des Testrahmens (V4); Gegenproben in `vorlagen_pruefen.sh`; Fall `K2-08`.
- AP 4.K-e (ADR-031, E-V1 bis E-V5): Nach jeder Verdichtung stellt der Proxy die ursprünglichen Nachrichten
  wörtlich, genau einmal und in ihrer Reihenfolge wieder her (Modul `originale`, E-V1), prüft das am
  gespeicherten Gespräch und hält es als `goose.originale` fest (E-V5). Ohne Bestätigung geht keine Anfrage an
  das Modell. Zu lange Aufträge lehnt er vor dem Zug ab, statt sie zu kürzen (E-V4).
- AP 4.L, L-1 (ADR-032): Crate `proxy-diagnostics` und `--spur <ordner>`, `--spur-inhalte ja` an `zug`,
  `schritt` und `planen`: jeder Schritt eines Laufs mit Trace-ID, Modul, Zeiten, Status, Hashes und Größen in
  einer Datei je Prozess, Texte nur auf Wunsch und getrennt. Ohne die Option ist alles wie bisher.
- AP 4.L, L-2: `proxy diagnose auswerten` führt Spur, Event Store, Serverlog und Messreihen zusammen und
  schreibt `trace.json`, Tabellen und einen Bericht als eine HTML-Datei. Liest auch Läufe ohne Spur.
- AP 4.L, L-3: `ressourcen/` mit dem Programm `proxy-ressourcen` (C11): CPU gesamt und je Kern, RAM, einzelne
  Prozesse und NVIDIA-Karten in festen Abständen, nur lesend. `bench/k2/k2_block.ps1` mit `-Spur` und
  `-Ressourcen`, beide aus, solange niemand sie angibt.
- Paket 1 aus der Ursachenanalyse (ADR-033), MA-01: Modul `grundanweisung` mit Werkzeugliste je Zug und eigenem
  Systemtext statt der Vorlage von Goose; Ereignisse `goose.werkzeuge` und `goose.werkzeug_nicht_angeboten`;
  Modul `meldungen` mit einem nächsten Schritt zu jeder `prueflauf::Fehlerart`.
- Paket 1, MA-01: Die Regel zu abgelehnten Aufrufen im Systemtext verbietet, eine Ablehnung zu umgehen; ein
  anderer Weg nur, wenn er für sich erlaubt ist. Neue Tests `ausweichen.rs` (AE-9).
- Paket 1, MA-02: `build` und Stop-Gate antworten zu unveränderten Dateien mit dem festgehaltenen Ergebnis, ohne
  Prüflauf (Modul `ohne_lauf`, Ereignis `goose.build_ohne_lauf`).
- Paket 1, MA-03: Prüfplan Version 5 mit `testprogramme`; Werkzeug `build` mit dem Feld `test` für ein einzelnes
  Testprogramm; Warnung zu geänderten Quellen, die der Plan nur liest.

- Schritt 5 (ADR-036, freigegeben am 26.12.2026, 13:51): Ablauf für eigene C-Projekte. `proxy-goose projekt neu` legt
  ein Projekt an, `proxy-goose auftrag` führt mit einem Befehl vom Auftrag bis zum Bericht, `proxy-goose bericht` zeigt
  ihn erneut. Zustimmung mit `ja` und vier angezeigten Zeichen. Dazu `aufgabe abbrechen`, `aufgabe anlegen
  --projektordner` und eine Einstellungsdatei für die Pfade.
- Schritt 6 (ADR-037, freigegeben am 26.12.2026, 16:44): Mit der Einstellung `arbeitsordner` schreibt das Modell im ganzen
  Projekt; Projekte außerhalb starten nicht. Jeder Bericht endet mit „Einsicht“ (Zeiten, Ablehnungen, langsamster
  Schritt, Verweis auf den ausführlichen Bericht). Die Messung ist bei Aufträgen an, ohne Texte.
- Schritt 6b (ADR-038, beauftragt am 26.12.2026, 18:01): Mit `zugriff = laufwerk` liest das Modell auf allen lokalen
  Laufwerken und ändert auf dem Laufwerk des Proxy nach einer Rückfrage je Ordner. Neu: `proxy-goose bereiche`, `zugriff
  zeigen|freigeben|ablehnen`, die Einstellungen `zugriff` und `gesperrt`, der Abschnitt „Außerhalb des Projekts“ im Bericht.
- Schritt 6, MA-07 und MA-08: Als Text geschriebene Werkzeugaufrufe und gleiche Fehler stehen im Event Store und halten
  sichtbar an; der Bericht nennt jede ungeprüfte Datei.
- ADR-041 (freigegeben am 28.12.2026, 18:48): Das Modell kann das Programm eines eigenen Projekts in der Sandbox starten
  (`proxy_verify__start`, mit Argumenten und Eingabetext) und Dateien löschen, die es im selben Auftrag selbst angelegt hat
  (`proxy_files__delete`, mit Kopie). Beides steht im Bericht. Das Modell erfährt den Aufbau des Projekts.
- ADR-042 (freigegeben am 28.12.2026, 21:08): Nach jedem `write` und `edit` erfährt das Modell sofort, wenn eine JSON-Datei
  ungültig ist oder in C und C++ eine Klammer kein Gegenstück hat, mit Zeile, Spalte und den Zeilen darum.
- ADR-043 (freigegeben am 28.12.2026, 21:11): Prüfpläne dürfen `max_starts` nennen; Programmstarts zählen dann für sich, höchstens
  8 je Schritt, und verbrauchen keine Prüfläufe. Am Ende vergleicht das Modell einmal jedes Beispiel des Auftrags mit der
  echten Ausgabe. Nach einem Halt genügen `weiter` und `ja`, um am selben Auftrag mit neuen Prüfläufen weiterzuarbeiten.
- ADR-046 (freigegeben am 30.12.2026, 15:10): Broker 0.6.0 kennt eine eigene Kette für `rustc` (`"art":"rust"`, nur `.rs` und
  `.rmeta`) mit zwei festen Umgebungswerten (`CARGO_MANIFEST_DIR`, `CARGO_PKG_VERSION`). In `proxy-sandbox` neu:
  `kette_oeffnen_rust`, `datei_schreiben_rust`, `start_rust`, Garantietabelle für 0.6.0.
- ADR-047 (freigegeben am 30.12.2026, 17:53): Prüfpläne dürfen Rust übersetzen (Planversion 6, Rezept mit Paketordnern und dem Hash
  eines Rust-Pakets). Der Proxy ruft `rustc` je Paket über die Rust-Kette auf, ohne `cargo` und Bauskripte, und meldet Fehler mit
  Datei, Zeile und Vorschlag. Tests und Clippy laufen nicht: Ein Auftrag endet höchstens mit Warnung, der Bericht schreibt
  „übersetzt, Tests nicht ausgeführt“. Fremde Pakete baut `rustprobe/paket.py` einmal vorab. Eine Vorlage für den Einsatz fehlt noch.
- ADR-048 (Text freigegeben am 31.12.2026, 02:21 UTC): Broker 0.7.0 und Protokoll psb/3. Jeder Startauftrag nennt sein Profil.
  `nachweis` verhält sich wie bisher, `shell` führt ein Skript mit `cmd.exe` und Kindprozessen in einer Arbeitskopie aus, mit
  eigenen Grenzen (`shell.*`). In `proxy-sandbox` neu: `start_shell`, `HelloErgebnis::shell` und je Profil eine Garantietabelle.
  Ein Broker mit psb/2 wird abgelehnt, das Journal gilt ohne Migration weiter. Der Proxy nutzt die Shell noch nicht.
- ADR-048, Nachtrag: Jede Arbeitskopie hat eine eigene Kennung (`proxy_sandbox::arbeitskopie::anlegen`), und der Broker leert den
  Paketordner des Containers vor und nach jedem Lauf im Profil `shell`.
- ADR-049 (freigegeben am 31.12.2026, 12:38 UTC): Projekt-Shell im geführten Auftrag, mit `shell = an` in der
  Einstellungsdatei, Vorgabe aus. Neu sind das Werkzeug `proxy_shell__shell`, die Arbeitskopie je Auftrag, eine Freigabe für bis zu
  200 Kommandos, Prüfpläne mit festem Kommando für CMake und Cargo (Planversion 7), die Prüfung in einer frischen Kopie, die
  Übernahme genau der geprüften Dateien und die Befehle `proxy-goose shell` und `proxy-goose uebernahme`.
- ADR-050: Die Vorlage `core` prüft alle Regeln von `clib_meta check` und die Quellen in `CMakeLists.txt`, die Vorlage `meta` baut die
  Unit-Tests von `clib_meta` und führt sie aus. Zeilen `NOT CHECKED: ` eines bestandenen Testlaufs stehen in der Antwort an das Modell
  und als Warnung am Stop-Gate.
- `shelltest/`: Paket für den Test der Projekt-Shell auf dem eigenen Rechner. `proxy-shell-einrichten` legt den Container
  `proxy.shelltest` an und gibt `NUL` nur für ihn frei, mit Rücknahme; `Shell-Test.ps1` prüft, richtet ein und startet die Angriffe
  (`PSB_E2E_SHELL_ZIELRECHNER=ja`). Der Workflow `Shell-Paket` stellt jeden Schritt als Benutzer ohne Administratorrechte nach.

### Sicherheit
- ADR-049: `shell` steht allein in einer Antwort, und solange ein Kommando läuft, ist die Kopie für andere Werkzeuge gesperrt.
  Baudateien, vorhandene Skripte und Löschungen kommen nur nach einem Ja zur ganzen Liste ins Projekt, `.git`, Programme und
  Bibliotheken nie. Die Shell von Goose bleibt gesperrt (Fälle AM-1 bis AM-10).
- ADR-048: Ohne den Abschnitt `shell.*` oder ohne die Freigabe von `NUL` für die SID des Containers bleibt die Shell aus. Der
  Broker setzt keine Rechte. Belege des Profils `nachweis` gelten nie für `shell`. Der Abgleich im Harness lehnt eine
  Journalzeile des Profils `shell` ab, solange der Proxy keine solchen Aufträge erteilt.
- ADR-048, Nachtrag: Ein Skript liest und schreibt nur noch in seiner eigenen Arbeitskopie. Der Broker lehnt Kopien ab, die anderen
  Containern offen stehen. Ersetzt ein Skript den Ordner des Containers durch einen Link, löscht der Broker dort nichts mehr, auch
  nicht im Profil `nachweis`. Ein mehr als 64 Ebenen tiefer Rest sperrt keinen Start mehr.
- ADR-047: Fremde Pakete und ihre Makros kommen nur aus einem Rust-Paket, dessen Hash im freigegebenen Prüfplan steht; vor jeder
  Kette prüft der Proxy jede Datei darin. Eigene Bauskripte und Makro-Pakete laufen nie, ein Rezept kann keine Schalter nennen, die
  etwas laden oder ausführen, und Links im Projekt halten vor dem Lauf an.
- ADR-046: `rustc` startet nur in der Rust-Kette, dort startet nichts anderes. Beide Arten haben getrennte Listen erlaubter
  Dateien; `.rs` und `.rmeta` bleiben in der C-Kette verboten. Andere Umgebungsvariablen nimmt der Broker nicht an.
- Schritt 6b: Der Proxy selbst, Windows, installierte Programme, `AppData` und Zugangsdaten sind auch zum Lesen gesperrt, auf
  jedem Laufwerk und gegen jede Zustimmung (AH-1 bis AH-13).
- Schritt 6: feste Sperre in eigenen Projekten, in jeder Tiefe und durch keine Regel aufzuheben: `.git`, Dateien mit
  Startwirkung, vorhandene Skripte, alles außerhalb des Projekts (AG-1 bis AG-14). Schließt AF-3 und den Weg über ein
  Git-Repository ohne den Namen `.git`.
- Schritt 5: In eigenen Projekten schreibt das Modell nur in `app`, `src` und `tests`; `.git` ist auch zum Lesen
  gesperrt (AF-1 bis AF-3).
- `tree` von Goose zeigt keine Namen mehr aus einem gesperrten Unterordner (AE-10, ADR-035, freigegeben am
  25.12.2026, 20:29): Der Inspector prüft vorher jeden Eintrag, den das Werkzeug zeigen würde, und lehnt sonst ab.
  Das Modell bekommt den Rat, einen anderen Unterordner zu nehmen.
- AP 4.K-d, AD-13 (Verschärfung, freigegeben am 24.12.2026, 23:44): `edit` braucht zusätzlich zur Erlaubnis
  zum Schreiben die zum Lesen. Goose zeigt bei einem `edit` ohne Treffer Teile der Datei; bisher ging das
  auch bei Dateien, die nach den Regeln nicht gelesen werden dürfen.
- AP 4.J-b, F-M7 (Verschärfung, freigegeben am 22.12.2026, 01:34): Die Werkzeuge der
  Goose-Erweiterungen `memory` und `chatrecall` sind in Proxy-Sitzungen fest gesperrt, vor jeder
  Regel (`remember_memory`, `retrieve_memories`, `remove_memory_category`, `remove_specific_memory`,
  `chatrecall`, alles mit dem Präfix `memory__`).
- P-1: `cc1`/`cc1plus` luden DLLs aus dem Kettenordner (aktuelles Verzeichnis vor `PATH`). Eingaben
  der Kette nur noch mit Endungen von Quellen und Headern (`E_PATH`); vor jedem Kettenschritt prüft der
  Broker den Ordner (nur Quellen, Header, `.s`, `.o`, keine Reparse Points, sonst `E_SETUP`).

### Geändert
- AP 4.D-6 (Vorbereitung): `bench/ablauf/k1_lauf.sh` mit Modus `K1_NETZ=lokal`: `llama-server`
  als eigener Benutzer in einem Netz-Namensraum nur mit Loopback, Agent ohne GPU-Zugriff (Geräte
  an `/dev/null` gebunden, auch für den Prüfer in allen Modi), Ladezeit in der Bemerkung,
  VRAM-Spitze je GPU über `nvidia-smi`, Modellzeit aus dem Serverlog. Neu
  `bench/ablauf/k1_serie.sh` (eine Wiederholung über alle Aufgaben, feste Konfigurationsdatei mit
  SHA-256, fertige Läufe übersprungen, nichts überschrieben) und Entwurf
  `bench/ablauf/konfiguration/K1-qwen3-coder-30b.toml`. `proxy bench satz` nimmt
  `--vram-spitze-mb` (Liste je GPU) und `--modellzeit-s`. Neu `bench/ablauf/wsl_abbild.sh`
  (Wurzeldateisystem der WSL2-Distribution `k1-bench`, gehärtet, ohne Modelldatei, als
  `.tar.gz` für `wsl --import`) und `bench/ablauf/k1_vorpruefung.sh` (GPU, Ladetest, Probe
  A01/D01/E01 unter `PROBE-GPU`, keine Messung).
- AP 4.D-5: `proxy bench ausgabe` liest im Modus `json` das Objekt auch nach dem Startbanner,
  das Goose 1.62.0 auf stdout schreibt (vorher: keine Kennzahlen). Gefunden in der Funktionsprobe
  mit einem lokalen Modell; der Ablauf nutzt `stream-json` und war nicht betroffen. Test
  `json_nach_banner`.
- P-2: Ein Abbruch wird vor jedem Kettenschritt geprüft; danach startet kein Prozess mehr.
- Abgleich nach einem Neustart des Harness: eine offene GCC-Kette führt zu
  `sandbox.kette_abgebrochen` und `RECOVERY_REQUIRED` (Lücke S7), auch ohne offenen Auftrag.
- Aufräumen des Brokers entfernt auch verwaiste `kette_*`-Ordner.
- P-3: Eine gekürzte Ausgabe (> 64 KiB) ist nur bei der Sonde `gcc -###` ein Fehler; bei
  `cc1`/`cc1plus`/`as`/`ld` wird sie als `sandbox.kette_ausgabe` mit `gekuerzt: true` festgehalten
  (3c1474f).
- `docs/ABNAHME_T0_T11.md`, `docs/STATUS.md` und `docs/GCC_EINZELSCHRITTE.md` auf den Stand f0001d5
  gebracht (T1, T2, T5, T7 mit CI-Vorbeleg, Ausführungswege, G-08, P-3, P-5).
- AP 4.K-d (ADR-030): Zeilenanzeige der Lesewerkzeuge und Artefakte `12|Text` ohne Leerzeichen (V1). Das
  Stop-Gate schließt ohne jede Änderung nicht mehr ab (`NACHFRAGE`, dann `NOT_VERIFIED`) und nennt
  geänderte Dateien, die kein Rezept liest, als Warnung (`COMPLETED_WITH_WARNINGS`, V3). 8 Prüfläufe je
  Schritt eines Arbeitsplans, höchstens 32 je Freigabe (Wächter W-9, V5). `k2_block.ps1` wertet eine vom
  Proxy selbst mit `NOT_VERIFIED` beendete Aufgabe nicht mehr als Störung (V7).
- AP 4.K-e (ADR-031): `proxy-context` ohne Schicht `auftrag` und ohne `Budget::mit_wissen`; freier Platz geht
  nach fester Rangfolge an die übrigen Schichten, lange Zeilen des Planschritts werden umbrochen (E-V2). Die
  Vorlagen der Zusammenfassung fragen nach Erkenntnissen, gescheiterten Versuchen, kurzen Codestellen und
  wörtlichen Fehlermeldungen; Zielgröße 10 statt 5 % des Kontexts (E-V3).
- Paket 1 (ADR-033): Ein verbrauchtes Kontingent nimmt einem bestandenen Stand den Nachweis nicht mehr. Der Zug
  endet mit `NOT_VERIFIED` nach drei Aufrufen von `build` ohne Änderung an einem gescheiterten Stand oder nach zwei
  Ablehnungen ohne verbleibenden Lauf (MA-02). Vorlage `core` in Version 5 und beide Vorlagen mit den
  Warnschaltern des Projekts, neue Plan-Hashes (MA-03).
- V-01, V-02 (ADR-039): Zeilenanzeige `12→Text` statt `12|Text`, weil Zeilen einer Markdown-Tabelle selbst mit `|`
  beginnen. Die Hilfe nach einem `edit` ohne Treffer nennt mitkopierte Zeichen der Anzeige. Neuer Hinweis, wenn alter
  und neuer Text gleich sind.
- `proxy-goose auftrag` (ADR-041): Jeder Auftrag beginnt als ein Schritt; das Modell teilt erst auf, wenn der nicht fertig
  wird. Arbeitsplan und Prüfplan stehen in einer Frage, `ja` genügt. Rückfragen außerhalb des Projekts verlangen weiter den
  Code. Kennungen und erledigte Schritte eines Plans setzt der Proxy selbst ein; ein Plan ohne offenen Schritt wird nicht
  vorgelegt. Das Rezept der Tests liest auch `app`, darum laufen die Tests auch nach einer Änderung nur dort.
- Bericht nach gescheiterten Tests (ADR-042): Ein Absturz heißt Absturz, mit Art und Test. Zeilen bestandener Tests fehlen,
  die Zeilen im Code um die gemeldeten Stellen stehen dabei. `alle.c` neuer Projekte nennt jedes Testprogramm.
- ADR-043, ADR-044: Ruft das Modell dreimal in Folge nur bekannte Ergebnisse ab, prüft das Stop-Gate wie am Ende des
  Zuges. Vorher liefen solche Schleifen bis zur Grenze der Runden.
- ADR-045: `symbols` und `callers` lesen auch Rust (Suchmuster aus Goose, neue Abhängigkeit `tree-sitter-rust`). Aufrufe in
  Makroargumenten stehen getrennt. Gibt es im Bereich keine lesbare Datei, sagen die Antworten das. Meldungen von
  `rustc --error-format=json` werden zu Diagnosen mit Datei, Zeile und Vorschlag. Rezepte und Prüfpläne gibt es weiter nur für C.

### Behoben
- Event Store: Eine Verbindung wartet nicht mehr vergeblich, während eine andere ohne Pause schreibt („database
  is locked“, ADR-035). Sie fragt häufiger, und wer lange schreibt, lässt ihr eine kurze Lücke. Die Grenze von
  10 s bleibt.

- Planung mit echtem Modell (ADR-040): Das Schema von `proxy_plan__submit_plan` nennt jetzt jedes Feld des Plans. Vorher
  ließ der Modellserver nur einen leeren Plan zu. Nach mehr als drei ungültigen Plänen fragt `proxy-goose auftrag`, wie
  es weitergeht, statt mit einem Fehler zu enden. Bericht und Einsicht nennen diesen Fall richtig.

- Diagnose: Ein abgelehnter Aufruf galt als ausgeführt, wenn die Spur ihn vor der Entscheidung beendet hatte. Jetzt zählt
  der Event Store.

- Ein Fehler des Modellservers, mit dem Goose einen Zug beendet, steht jetzt in den `notizen` der Ausgabe
  (`model error: …`). Vorher endete der Zug ohne Angabe eines Grundes.

- Leere Quellen und gleiche Dateinamen in `app` und `src` meldet `build` vor dem Lauf mit Datei und Ausweg, ohne einen
  Lauf zu verbrauchen (ADR-041). Vorher kam nur, dass sich die Dateien nicht zusammenstellen ließen.

- Geänderte Textdateien (etwa `README.md`) neben geprüftem Code machen aus einem fertigen Auftrag kein „nicht geprüft“ mehr
  (ADR-043). Der Bericht nennt sie weiter.

### CI
- Workflow `Rust-Probe` (ADR-047): `faelle` prüft die 62 Rust-Fälle aus K2 bis K3b hinter dem Modellbroker unter Linux, `pruefweg` in
  drei Teilen mit echtem Broker im Container, dazu ausgetauschtes Rust-Paket und Lesen außerhalb der Kette.
- `rustkette_e2e` im Job `broker-e2e` (ADR-046): Rust-Kette mit echtem Broker und Container, mit dem Testprogramm unter dem
  Namen `rustc`. K10 in den Jobs `broker-msvc` und `broker-mingw`: Umgebungswerte im Container.
- Format und Clippy der Anbindung laufen als eigener Job `bridge-lint` neben den Tests; die Tests übersetzen mit
  Zeilennummern statt vollen Debuginfos. „Auftrag E2E“ prüft zusätzlich AUFTRAG-05 bis -08 mit echtem Broker.
- Neuer Schritt „Auftrag E2E“ im Job `gcc-einzelschritte` (Schritt 5).
- Neuer Fall G-09 im Job `gcc-einzelschritte`: was eine Quelle mit einem absoluten `#include` lesen kann (AE-11).
- Windows First (ADR-034): vier Prüfstufen. Der neue Job `stufe` wählt sie nach den Dateien, die sich seit dem
  letzten bestandenen Lauf geändert haben (`.github/ci/`); alles auf drei Systemen startet man von Hand mit
  `umfang=vollstaendig`. Ein neuer Push bricht ältere Läufe desselben Zweigs ab. `cargo deny` der Bridge läuft
  im Job `deny`. Kein Test ist entfallen.
- AP 4.L: Job `ressourcen` (Windows, Linux, macOS), Bau und Tests zusätzlich in `broker-mingw`; Szenario
  K2-09 im Trockenlauf; `proxy-ressourcen.exe` im Paket `proxy-k2-programme`.
- Job `gcc-einzelschritte`: MSYS2-Pakete auf die Versionen des Zielrechners gepinnt (gcc 15.2.0-8,
  binutils 2.45.1-1, crt/headers/winpthreads 13.0.0.r391 u. a., 17 Pakete per `pacman -U`), Versionen
  nach der Installation mit `pacman -Q` geprüft; vorher das jeweils neueste Paket (15.2.0-14).
  Schritt G-00 bis G-08 mit `PSB_GCC_ARBEIT`; neuer Schritt „Abnahmelauf B-3“ (3c1474f, c2d755c).
- Der Arbeitsordner des Abnahmelaufs wird erst im Abnahmeschritt angelegt, weil das Aufräumen von
  `<AC>\Temp` durch den vorherigen Broker ihn sonst löscht (f0001d5).
- Lauf 48160497024 zu f0001d5: 8/8 Jobs grün (G-00..G-08, E2E-T5, E2E-T7, Abnahme T1/T2 PASS).
- AP 4.E-b, B-V4: Job `gcc-einzelschritte` legt den Ordner `C:\Program Files\proxy-verify-pruefling`
  an, darin `pruefling.exe` als Platzhalter (Kopie von `psb_testprog.exe`: der Broker prüft jede
  Datei der Allowlist schon beim Start, PE-6), ergänzt `programm.pruefling` in der
  Verify-Konfiguration, setzt `PSB_VERIFY_PRUEFLING` und nur dort `PSB_VERIFY_ACL=ci` und verlangt
  `VERIFY-06`, `VERIFY-08` bis `VERIFY-11 ok` sowie `VERIFY-ENDE ok`; das Aufräumen entfernt die
  Ordner. Lauf 49326383516 zu 1a1fe6d: E2E FAIL (ohne Platzhalter meldete der Broker
  „Programm pruefling: Programm nicht lesbar (Fehler 2)“ und startete nicht), behoben in 3648968;
  Lauf 49326931269 zu 3648968: E2E PASS (VERIFY-00 bis VERIFY-12, Hash-Kette mit 969 Ereignissen).
- AP 4.K-a, K-V2: neuer Job `k2-paket` (Vorlagen gegen `clib` am festen Commit); Job
  `gcc-einzelschritte` holt `clib` (nur lesend) und verlangt zusätzlich `VERIFY-13` bis `VERIFY-15 ok`.
- AP 4.K-a, K-V3: Job `gcc-einzelschritte` mit eigenem Zustandsordner für `tests/e2e_messbefehle.rs`
  (`MB-01` bis `MB-06`, `MB-ENDE ok`).
- AP 4.K-a, K-V4: Job `k2-paket` baut und prüft das Messpaket; `gcc-einzelschritte` wartet darauf und
  fährt den Trockenlauf mit Windows PowerShell 5.1; neuer Job `k2-auswertung` (Linux) vergleicht die
  Patches mit den Referenzlösungen.
- AP 4.K-a, K-V5: neuer Job `k2-programme` (Windows): Programmpaket `proxy-k2-programme-<commit>` mit
  `SHA256SUMS.txt`, danach die Anleitung Schritt für Schritt mit genau diesen Dateien.
- AP 4.K-b, K-V6a: Job `goose-bridge` (Linux) prüft den Modellserver der Messung K2 mit einem
  Skript-Server (`KS-1` bis `KS-7`); `k2-paket` mit einer dritten Gegenprobe (Lösungszeilen in den
  Dateien für die VM); `k2-auswertung` wertet zusätzlich C01 aus; `k2-programme` verlangt `K2-21 ok`.

## [Unveröffentlicht] – AP 3, Abschluss (S-1, S3-1, SB-1 bis SB-7)

### Geändert (inkompatibel)
- Protokoll **psb/2** ersetzt psb/1 vollständig; psb/1-Clients erhalten `E_VERSION`
  (`broker/protocol/PROTOCOL.md`, `psb-v2.schema.json` ersetzt `psb-v1.schema.json`).
- Der Broker legt `jobs.log` nie mehr selbst an; ein psb/1-Journal führt in den
  Integritätsmodus `journal_v1` (Migration nur mit Freigabe, `docs/JOURNAL_MIGRATION.md`).
- Konfiguration: neuer Pflichtschlüssel `platte_mb` (SB-5); bestehende Konfigurationen müssen
  ergänzt werden.
- Jeder Programmstart mit `CHILD_PROCESS_RESTRICTED` und ohne Konsole (ADR-012): Programme, die
  Kindprozesse brauchen (gcc-Treiber), laufen nicht mehr.
- `TaskManager::record` nur noch für `Principal::System`.

### Hinzugefügt
- psb/2: Modi `ohne_journal`, `abgleich`, `integritaet`; Operationen `journal_lesen`,
  `abgleich_ende`, `integritaet_melden`, `journal_anlegen`, `integritaet_aufheben`; Befund mit
  `befund_sha256`; `recover` mit gebundener Freigabe; Journal-Position in jeder Antwort.
- `proxy-sandbox`: `journal` (strenge Zeilenprüfung), `abgleich` (Anker im Event Store,
  Abgleichtabelle, Freigaben für Genesis/Aufheben/Recover), Modell-Broker für Tests.
- `proxy-tasks`: `TaskManager::atomic`, `record_system`, `consume_approval`.
- Broker: Aufräumen von `<AC>\Temp` und `arbeit_basis` vor und nach jedem Lauf ohne
  Linkverfolgung (SB-4/SB-7), Plattengrenze (SB-5, Ende `platte`), User+Kernel-Zeit gegen
  `cpu_ms` und CPU-Hard-Cap 50 % (SB-6).
- Tests: E2E-00 bis E2E-14, E2E-03K, E2E-SB1-7; `test_appcontainer` K9; `test_psb_win` W-07.
- `docs/DECISIONS.md` ADR-012 bis ADR-014, `docs/ABNAHME_T0_T11.md`.

## [Unveröffentlicht] – AP 3, Paket 3

### Hinzugefügt
- `broker/protocol/`: Protokoll psb/1 (`PROTOCOL.md`, JSON-Schema, Goldbeispiele für gültige
  und ungültige Anfragen sowie Antworten).
- `broker/third_party/jansson`: Jansson 2.15.1 unverändert (PE-3), Herkunft und Signaturprüfung
  in `broker/PROVENANCE.md`.
- `broker/src/psb_nachricht.c`, `psb_broker.c`: strenge Prüfung der Nachrichten, Sitzung,
  ein Slot (`BUSY`), Journal-Logik mit Hash-Kette, Modus `recovery`.
- `broker/src/psb_win.c`, `broker_main.c`: Programm `proxy-sandbox-broker.exe` mit Named Pipe
  (eine Instanz, nur lokal, DACL nur für den eigenen Benutzer und SYSTEM), Prüfung von
  Elternprozess und Client-PID, Start-Token über stdin, Journal `jobs.log` nur zum Anhängen,
  Prüfung der Allowlist-Programme vor jedem Start (PE-6).
- `sb_konfig`: Schlüssel `zustand_basis` (PE-5) und `programm.<name>` (PE-6, 1..16 Einträge,
  Verbotsliste für Shells, Skript-Hosts und Interpreter).
- Crate `proxy-sandbox`: psb/1-Typen mit strenger Prüfung, Client, Launcher (Kindprozess im
  Job Object, PID-Prüfung der Pipe, Wächter für Fristen) und Harness-Anbindung
  (`im_sandbox_ausfuehren`, Ereignisse `sandbox.*`).
- `proxy-tasks`: `record` für `sandbox.*`-Ereignisse, `ready_approval`.
- Tests: `test_psb` (Goldbeispiele, Sitzung, Slot, Journal, 200.000 Mutationen), `test_psb_win`,
  Architekturtest (`unsafe` und Prozessstart), E2E-Tests E2E-01 bis E2E-11 im neuen CI-Job
  `broker e2e (windows-2025, MSVC + Rust)`.
- ADR-011; ADR-006 um die zweite `unsafe`-Stelle `proxy-sandbox/src/win.rs` erweitert.

### Geändert
- `proxy-policy/src/fs.rs`: fehlender `SAFETY`-Kommentar ergänzt (nur Kommentar).
- `THIRD_PARTY_NOTICES.md`: veraltete Einträge für `toml`, `toml_datetime` und `winnow`
  an `Cargo.lock` angepasst.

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
