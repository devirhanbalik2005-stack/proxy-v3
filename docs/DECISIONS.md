# Architekturentscheidungen (ADR)

Format: Kontext, Entscheidung, Folgen. Status jeweils „angenommen“, sofern
nicht anders angegeben.

## ADR-001: rusqlite statt sqlx

- **Kontext:** Goose verwendet sqlx (async, tokio). Der Event Store braucht
  kurze, synchrone Transaktionen mit `BEGIN IMMEDIATE` und reproduzierbare
  Builds auf drei Betriebssystemen.
- **Entscheidung:** `rusqlite` 0.43 mit Feature `bundled` (SQLite wird mit
  ausgeliefert und mitkompiliert).
- **Folgen:** Keine tokio-Abhängigkeit im Kern; gleiche SQLite-Version
  überall. Bei der späteren Goose-Anbindung läuft der Store in einem eigenen
  Thread bzw. über `spawn_blocking`. Ein C-Compiler ist für den Build nötig
  (MSVC Build Tools unter Windows).

## ADR-002: Hash-Kette mit Versionspräfix und Längenpräfixen

- **Entscheidung:** Format `proxy-event-v1`, Felder längenpräfixiert,
  Payload als kanonisches JSON.
- **Folgen:** Manipulation, Löschung und Umordnung von Ereignissen werden
  erkannt. Ein späteres Format bekommt ein neues Präfix (`v2`). Die Kette
  schützt nicht gegen jemanden, der die ganze Datei neu schreibt; dafür ist
  später ein externer Anker (z. B. signierter Kopf-Hash) vorgesehen.

## ADR-003: Projektionen in derselben Transaktion

- **Entscheidung:** Ereignis und Projektion werden gemeinsam geschrieben;
  zusätzlich gibt es den Neuaufbau aus Ereignissen als Prüfung.
- **Folgen:** Kein Zwischenzustand nach Absturz; Abweichungen (z. B. manuelle
  Änderungen der Projektion) werden von `projection_matches_events` und
  `proxy status` erkannt.

## ADR-004: Jeder Weg nach READY braucht eine Freigabe

- **Kontext:** Die Übergangstabelle erlaubt `BLOCKED`, `NEEDS_REVIEW` und
  `RECOVERY_REQUIRED` → `READY`. Ohne zusätzliche Prüfung könnte ein Task über
  `BLOCKED` die Freigabe umgehen.
- **Entscheidung:** Jeder Übergang nach `READY` verlangt eine erteilte
  Freigabe desselben Tasks, die dabei verbraucht wird. Nur Menschen
  (`Principal::User`) entscheiden Freigaben.

## ADR-005: Lexikalische Pfadprüfung, `..` wird abgelehnt

- **Entscheidung:** Pfade werden ohne Dateisystemzugriff kanonisiert, mit
  getrennten Regeln für Windows und Posix, die auf jedem Betriebssystem
  getestet werden. Mehrdeutiges wird abgelehnt statt interpretiert, auch
  jedes `..`. Links und Hardlinks prüft danach eine eigene Schnittstelle
  (`FsCheck`) gegen das echte Dateisystem.
- **Folgen:** Einige gültige, aber ungewöhnliche Namen werden abgelehnt
  (z. B. `datei~1.txt` als vermuteter 8.3-Name). Das ist beabsichtigt.

## ADR-006: `unsafe` nur an zwei gekapselten Stellen

- **Entscheidung:** Workspace-Lint `unsafe_code = "deny"`. Ausnahmen:
  1. `proxy-policy/src/fs.rs`, Modul `fs::win` (ein Aufruf von
     `GetFileInformationByHandle` für die Hardlink-Zahl unter Windows).
  2. `proxy-sandbox/src/win.rs` (ab AP 3, Paket 3; PE-4, freigegeben mit Auflagen am
     07.12.2026): Job Object mit `KILL_ON_JOB_CLOSE` für den Broker-Prozess und
     `GetNamedPipeServerProcessId` zur Prüfung, dass die Pipe dem gestarteten Broker gehört.
     Das Modul ist privat (`mod win`), nur unter Windows gebaut und bietet zwei sichere
     Schnittstellen (`JobObjekt`, `pipe_server_pid`). Grundlage ist `windows-sys` 0.61.
- **Auflagen (PE-4) und Umsetzung:** Jeder `unsafe`-Block trägt einen `SAFETY`-Kommentar;
  `tests/architektur.rs` (Crate `proxy-sandbox`) prüft auf allen Plattformen, dass `unsafe`
  nur in diesen zwei Dateien vorkommt, dass jeder Block einen `SAFETY`-Kommentar hat und dass
  `win` privat und nur unter Windows eingebunden ist. Dabei fiel ein fehlender
  `SAFETY`-Kommentar an `mem::zeroed` in `fs.rs` auf; er ist ergänzt. Beide Schnittstellen
  laufen in jedem E2E-Test der Windows-CI (Job Object bei jedem Broker-Start, PID-Prüfung bei
  jeder Verbindung). Ein fremder Pipe-Server wird dort nicht nachgestellt. Die
  Sicherheitsprüfung steht in STATUS.md (Paket 3).
- **Nachtrag (AP 4.C, R-2, Freigabe F-1):** `win.rs` liest zusätzlich Besitzer und DACL eines
  geöffneten Objekts (`OpenProcessToken`, `GetTokenInformation`, `CreateWellKnownSid`,
  `GetSecurityInfo`, `GetAclInformation`, `GetAce`, `EqualSid`, `ConvertSidToStringSidW`,
  `LocalFree`; Feature `Win32_Security_Authorization` von `windows-sys`). Nur lesende Aufrufe, eine
  sichere Schnittstelle (`win::sicherheit`), jeder Block mit `SAFETY`; die Regel steht in
  `ablage::regel` (ADR-017). Weiterhin genau zwei Dateien mit `unsafe`.
- **Nachtrag (Schritt 6b, ADR-038):** `fs::win` fragt zusätzlich die Laufwerke ab (`GetLogicalDrives`,
  `GetDriveTypeW`), nur lesend, sichere Schnittstelle `fs::local_drives`. Weiterhin dieselben zwei Dateien.

## ADR-007: Toolchain fest auf Rust 1.95.0

- **Entscheidung:** `rust-toolchain.toml` mit 1.95.0 (gleiche Version wie die
  Goose-Basis), `Cargo.lock` eingecheckt, CI mit `--locked` und fest
  versionierten Werkzeugen (cargo-nextest, cargo-deny).

## ADR-008: Keine Goose-Integration vor der Fork-Analyse

- **Entscheidung:** AP 1 enthält keinen Goose-Code und keine Abhängigkeit zu
  Goose. Die Integration beginnt erst, wenn das Fork-Repository verfügbar und
  analysiert ist. Später wird Goose über einen festen Commit eingebunden, nicht
  kopiert.

## ADR-009: Netzwerkziele ohne Namensauflösung

- **Entscheidung:** Hosts werden streng geparst und exakt verglichen; mehrdeutige
  numerische Formen werden abgelehnt; IPv4-mapped IPv6 wird zu IPv4. Die Engine
  löst keine Namen auf.
- **Folgen:** Schutz gegen DNS-Rebinding muss die durchsetzende Schicht leisten
  (aufgelöste Adresse festhalten und erneut prüfen). Offen, siehe STATUS.md.

## ADR-010: Sandbox-Broker in C auf Basis des vorhandenen AK2a-Kerns

- **Entscheidung:** Code wird nur über einen eigenen C-Prozess ausgeführt
  (`broker/`). Er übernimmt den AK2a-Kern aus dem PoC `sandbox_poc.c` V5 und
  baut ihn um (Herkunft: `broker/PROVENANCE.md`). Es gibt keine zweite
  Sandbox. Rust bleibt für Harness, Task Manager, Policy und Orchestrierung
  zuständig und spricht den Broker über eine versionierte Named Pipe an
  (4-Byte-Längenpräfix + JSON).
- **Festlegungen E-1 bis E-8 (freigegeben am 07.12.2026):**
  - E-1: Code in `proxy-v3/broker/`. Das Original des PoC, SID, lokale Pfade
    und ACL-Details kommen nicht ins öffentliche Repository, sondern bleiben in
    der lokalen Konfiguration auf E:.
  - E-2: gcc 15.2 ucrt64 auf dem Zielrechner; MSVC und MSYS2 UCRT64 GCC in der CI.
  - E-3: normaler AppContainer, kein LPAC. Ein Wechsel bräuchte neue ACLs und
    damit eine gesonderte Freigabe; Entscheidung nach der Messung zu SB-3.
  - E-4: Rahmung mit 4-Byte-Längenpräfix statt JSON-Zeilen.
  - E-5: Plattenplatz misst der Broker selbst; kein VHDX, keine Admin-Rechte.
  - E-6: PoC-Grenzen bleiben (120 s, 60 s CPU, 8 Prozesse, 512 MB/1 GB,
    64 KB Ausgabe); neu CPU-Hard-Cap 50 % und Plattengrenze 1 GB, nur im Broker.
  - E-7: Alte PoC-Berichte werden nicht gelesen; T0–T11 gelten bis zum
    freigegebenen Abnahmelauf als NICHT AUSGEFÜHRT.
  - E-8: Alte Laufordner auf dem Zielrechner bleiben unverändert.
- **Folgen:** Höchstens ein Sandbox-Lauf gleichzeitig, weitere Anfragen
  erhalten `BUSY`. Änderungen an Sandbox-Konfiguration, ACLs oder
  AppContainer-Profil auf dem Zielrechner brauchen eine gesonderte Freigabe.

## ADR-011: psb/1 zwischen Harness und Broker; Jansson als JSON-Parser im Broker

- **Entscheidung (AP 3, Paket 3, freigegeben am 07.12.2026 mit PE-1 bis PE-6):**
  - PE-1: Der Broker ist ein Kindprozess des Rust-Harness (`proxy-sandbox::launcher`). Er liegt
    in einem Job Object mit `KILL_ON_JOB_CLOSE`; stirbt das Harness, stirbt der Broker. Das
    Start-Token (256 Bit) geht über stdin; stdin bleibt offen, EOF bedeutet geordnetes Ende.
  - PE-2: Trennt die Verbindung, bricht der Broker den laufenden Auftrag ab
    (`abbruch: verbindung`) und schreibt das Journal. Das Harness setzt die Aufgabe auf
    `RECOVERY_REQUIRED`, wenn es den Broker verliert.
  - PE-3: Kein eigener JSON-Parser. Der Broker nutzt Jansson 2.15.1 (unverändert, Herkunft in
    `broker/PROVENANCE.md`) mit `JSON_REJECT_DUPLICATES`; Schema, Typen, Bereiche und
    unbekannte Felder prüft `psb_nachricht.c` danach streng. Höchstens 64 KiB je Nachricht.
    Rust nutzt `serde_json` mit `deny_unknown_fields` und eigener Prüfung (`Pruefen`).
  - PE-4: siehe ADR-006.
  - PE-5: Journal `jobs.log` in `zustand_basis` (nur Anhängen, Hash-Kette, andere dürfen nur
    lesen). Der Ordner darf keine AppContainer-ACE haben; ACLs werden nur gelesen, nie geändert.
  - PE-6: Explizite Allowlist `programm.<name>` mit absoluten Pfaden; Shells, Skript-Hosts und
    Interpreter sind verboten. Vor jedem Start: kanonischer Pfad gleich dem konfigurierten,
    kein Reparse Point, nicht im AppContainer-Profil, keine Schreibrechte für AppContainer auf
    Datei und Ordner; die Datei bleibt bis nach `CreateProcessW` offen (ohne Schreibfreigabe).
- **Protokoll:** `broker/protocol/PROTOCOL.md`, JSON-Schema und Goldbeispiele in
  `broker/protocol/`. Beide Seiten prüfen gegen dieselben Beispiele.
- **Folgen:** Genau ein Slot (`BUSY`). Ein unvollständiger Auftrag wird nie automatisch
  wiederholt: der Broker startet im Modus `recovery`, bis `recover` mit Begründung kommt; die
  `job_id` bleibt gesperrt. Das Journal wird nie automatisch repariert; ein beschädigtes
  Journal verhindert den Start des Brokers.

## ADR-012: S-1 Startpfad – Kindprozesse gesperrt, GCC nur als Einzelschritte

- **Verweis (31.12.2026):** ADR-048 erlaubt Kindprozesse in einem zweiten Profil `shell`. Für das Profil `nachweis`, also für jeden
  heutigen Lauf, gilt dieser Text unverändert.
- **Entscheidung (AP 3, F3, 08.12.2026):** Jeder Prozess, den der Broker startet, laeuft mit
  `PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED` und ohne
  Konsole (`DETACHED_PROCESS`, Ein-/Ausgabe ueber Pipes). Die Richtlinie ist nicht konfigurierbar und
  ueber psb/2 nicht abschaltbar (`sb_kern.c`, `sb_auftrag_pruefen` lehnt den Testschalter ab).
- **Folge fuer GCC:** Der Treiber `gcc`/`g++` startet `cc1`, `as`, `collect2`, `ld` als Kinder und
  laeuft unter der Richtlinie nicht. GCC ist nur noch als **Einzelschritte** moeglich: `gcc -###` liefert
  die Schritte, jeder Schritt (`cc1`/`cc1plus`, `as`, `ld` statt `collect2`, ohne `-plugin`) ist ein
  eigener Broker-Auftrag. Die Schrittsteuerung (Allowlist-Eintraege, Zerlegung, Pruefung der Argumente)
  war nach AP 3 nicht umgesetzt; umgesetzt mit Broker 0.5.0 (Kette) und dem GCC-Controller (ADR-015). LTO und `-pipe` sind
  nicht moeglich (brauchen Kinder).
- **Belege:**
  - [CI, M0] Start eines Kindes unter der Richtlinie scheitert mit 367 (`ERROR_CHILD_PROCESS_BLOCKED`);
    mit Konsole scheitert schon der Hauptprozess (0xC0000142), deshalb ohne Konsole.
  - [CI, M7b, Lauf A auf 9aeb4f7] Einzelschritte unter AppContainer + Richtlinie: C (3 Dateien),
    C++ (Ausnahmen, Threads) und SQLite bauen, Ausgabe gleich Soll; ebenso mit Restricted Token
    (`_rt`) und ohne LTO-Plugin. Gegenprobe: `collect2` und der Treiber scheitern unter der Richtlinie
    (`CreateProcess: No such file or directory`).
  - [CI, Broker] `test_appcontainer` K9, `e2e` E2E-03K: Kind blockiert, `prozesse_gesamt` 1 (Ergebnis
    in der CI zu 04d4d45 und f76070b bestanden).
- **Verworfene Alternativen:**
  - Debug-Torwache als Schutz: kurze Flucht ueber `DEBUG_ONLY_THIS_PROCESS` wird nie erkannt
    ([CI, M2F] 0/40 bei 50 und 200 ms Abgleich, Marker 40/40). Der Abgleich Job-Zaehler gegen Torwache
    erkennt nur lange Fluchten nachtraeglich ([CI, M2F] 10/10 je Grenze, ca. 206 ms nach Start, der
    Code lief bereits). Keine Schutzwirkung, nicht uebernommen.
  - GCC-Treiber mit erlaubter Kindkette (ohne Richtlinie): `-wrapper` und Plugins fuehren beliebigen
    Code aus, der weitere Prozesse starten kann. [CI, M7a] Torwache blockiert `-wrapper verboten`, aber
    die Flucht unter dem Wrapper bleibt unerkannt. Nicht uebernommen.
  - ACG (Arbitrary Code Guard) je Prozess: `cc1`/`cc1plus` scheitern mit 0xC0000604 ([CI, M7b]).
    Nicht fuer Compiler; fuer andere Programme nicht gemessen, daher nicht aktiviert.
  - Restricted Token zusaetzlich: mit den GCC-Einzelschritten vertraeglich ([CI, M7b `_rt`]), fuer den
    Broker-Startpfad nicht umgesetzt und nicht gemessen. Kandidat fuer AP 4.
- **Keine Schutzwirkung behauptet fuer:**
  - W^X ueber geschuetzte DACL: [CI, M7b-WX] das gebaute Programm liess sich im AppContainer starten
    (2 von 3 Szenarien; das dritte scheiterte an einer fehlenden DLL, nicht an der DACL). Das
    Kriterium "Start scheitert mit 5" ist **nicht erfuellt**. Ausfuehren des Gebauten verhindern heute
    nur die Kind-Richtlinie (im Container) und die Allowlist des Brokers (kanonischer Pfad, keine
    Schreibrechte des Containers auf Datei und Ordner).
  - Code in Plugins (`-fplugin`, DLLs) laeuft im jeweiligen Schritt mit; er bleibt im AppContainer und
    im Job, kann aber keine Kinder starten. ACG ist fuer Compiler nicht moeglich.

## ADR-013: S3-1 – psb/2, Anker im Event Store, Abgleich und gebundene Freigaben

- **Entscheidung (AP 3, F4):** psb/2 ersetzt psb/1 (kein Downgrade). Das Journal des Brokers ist die
  Quelle fuer das, was ausgefuehrt wurde; der Event Store haelt mit `sandbox.anker` (System-Ereignis:
  `broker_id`, `n`, `sha256`, `grund`) fest, bis wohin das Harness es geprueft hat.
- **Regeln:**
  - Der Broker legt ein Journal nur mit Freigabe an (Genesis, `OPEN_EXISTING`, Archiv statt Loeschen).
  - Nach jedem Start gleicht das Harness ab Anker+1 ab (`proxy-sandbox::abgleich`). Automatisch geschieht
    nur: verankern und eine Aufgabe in RUNNING ohne Ende nach RECOVERY_REQUIRED setzen. Jede Zeile ohne
    passende Absicht, eine Kuerzung, ein fremdes Journal oder ein abweichender Hash fuehrt in den
    Integritaetsmodus; daraus fuehrt nur eine Freigabe (neu beginnen oder uebernehmen).
  - Freigaben fuer Genesis, Aufheben und Recover haengen an der System-Aufgabe `sandbox-broker`. Ihr
    Gegenstand (kanonisches JSON) bindet `befund_sha256`, `nonce`, Journal-Position, `broker_id`,
    Gueltigkeit und ggf. `job_id`. Nur ein Mensch (`Principal::User`) entscheidet; das Harness
    verbraucht die Freigabe in derselben Transaktion wie den neuen Anker.
  - Absicht (`sandbox.angefordert`) und RUNNING werden in einer Transaktion geschrieben
    (`TaskManager::atomic`); `record` ist auf `Principal::System` beschraenkt.
  - Ein Lauf wird nur gestartet, wenn Anker = Position des Brokers.
- **Belege:** [Code] Modelltests `abgleich.rs` (13), `harness.rs` (6), `tasks.rs` (18), C `test_psb`
  (lokal 18591 Pruefungen, 0 Fehler; CI). [CI] `e2e` E2E-00..E2E-14 auf echtem Broker (Migration
  psb/1, fremde Zeilen, Absturz, Kuerzung, Absturzserie).
- **Grenzen (fail-safe, dokumentiert):**
  - Absturz nach einer Genesis "neu beginnen", bevor das Harness verankert (G2), und Absturz nach der
    Zeile `integritaet_aufgehoben` vor dem Commit im Harness (I1) erfordern eine neue Freigabe.
  - Die Gueltigkeit (`gueltig_bis_ms`) einer Freigabe wird beim Verbrauch geprueft, nicht erneut beim
    spaeteren Abgleich der Journal-Zeile.
  - Ein Integritaetsbefund waehrend des Betriebs (Modus `bereit`) wird nur im Harness festgehalten;
    der Broker nimmt `integritaet_melden` nur im Modus `abgleich` an. Das Harness startet danach keine
    Laeufe mehr.
  - Keine DACL-Pruefung des Event Store und keine Instanzsperre des Harness (offen, AP 4).

## ADR-014: Teststrategie Absturz – externer Killer statt Testhaken

- **Entscheidung (AP 3, F2):** Keine Testhaken im Broker oder im Harness. Abstuerze werden in der CI
  durch hartes Beenden des Broker-Prozesses von aussen erzeugt (`Broker::hart_beenden`: Schliessen
  des Job Object mit `KILL_ON_JOB_CLOSE`), Abstuerze an exakten Stellen zwischen Schreiben und Antwort
  im Rust-Modell (`testbroker.rs`, `verloren_nach`) und im C-Modell (`test_psb`).
- **Begruendung:** Testhaken im Produktionscode vergroessern die Angriffsflaeche und muessten im
  Release-Build nachweislich fehlen. Ein externer Killer braucht keinen Code im Produkt.
- **Abdeckung:** E2E-11 (Absturz waehrend eines Laufs), E2E-14 (10 Abbrueche zu festen Zeitpunkten
  0 bis 2600 ms), Modelltests G1-G3, S1-S4, E1, R1, V1, X1-X4.
- **Grenze:** Ein externer Killer trifft die Stelle "Zeile auf der Platte, Antwort nicht gesendet" nur
  zufaellig. Diese Stelle ist nur im Modell nachgewiesen [Code], nicht am echten Broker.

## ADR-015: GCC als Kette von Einzelschritten ueber den Broker (Kette: AP 3, Controller: AP 4)

- **Entscheidung (AP 4, 08.12.2026):** GCC laeuft unter ADR-012 als **Kette**: das Harness
  (`proxy-sandbox::gcc`) zerlegt einen Bauauftrag mit Sonden `gcc -###` (je Phase `-S`, `-c`, Link)
  und startet jeden Compiler-, Assembler- und Linker-Aufruf als **eigenen Broker-Auftrag** (eigene
  `job_id`, Journalzeile `start`, AppContainer, Job Object, Kind-Richtlinie). Die Sonde ist selbst ein
  Broker-Auftrag. `collect2` wird durch `ld` ersetzt, `-plugin`/`-plugin-opt*` entfallen.
- **Broker 0.5.0 (psb/2, additiv):** `kette_oeffnen`, `datei_schreiben` (nur vor dem ersten Schritt),
  `datei_lesen` (Reparse Points, harte Links und Pfade ausserhalb des Kettenordners abgelehnt, SHA-256
  doppelt geprueft), `kette_schliessen`; `start` mit optionaler `kette_id` (Kettenordner als `cwd`);
  `argv` bis 128. Die Kette schreibt keine Journalzeile (Journalformat unveraendert, keine Migration).
  Nach einer neuen Verbindung ist eine Kette verwaist und wird verworfen.
- **Fehlerregel:** Kein automatischer Neuversuch. Jeder Fehler beendet die Kette (`FAILED`,
  `BLOCKED`, `CANCELLED` oder `RECOVERY_REQUIRED`); eine Freigabe gilt fuer genau eine Kette. Eine
  nach einem Neustart des Harness offene Kette wird nie fortgesetzt (`sandbox.kette_abgebrochen`,
  `RECOVERY_REQUIRED`, Luecke S7).
- **Pruefung:** Optionen nur aus einer Allowlist (`-fplugin`, `-wrapper`, `-B`, `@datei`, `-flto`,
  `-save-temps`, `-Wl,` u. a. abgelehnt); Sondenausgabe fail closed (Version, Programm je Phase,
  Anzahl Schritte, genau ein erwartetes `-o`, keine Temp-Pfade, kein Plugin/Wrapper/LTO).
- **Belege:**
  - [CI, Lauf 48093033403 zu b5ca139, Job `gcc-einzelschritte`] GCC 15.2.0-14 (MSYS2 UCRT64,
    binutils 2.47) im Wegwerf-AppContainer: G-01 C mit 3 Dateien in 10 Auftraegen, G-02 C++17 in 8
    Auftraegen, Ausgabe jeweils gleich dem Referenzbau ausserhalb; G-03 Objekte; G-04
    Uebersetzungsfehler -> `FAILED` nach 3 Starts, kein Neuversuch; G-05 verbotene Optionen, nichts
    gestartet; G-06 Gegenprobe: `gcc -c` im Container scheitert (`cannot execute ... cc1.exe:
    CreateProcess`), `prozesse_gesamt` 1.
  - [CI, gleicher Lauf] `test_psb` 18.927 Pruefungen (P-10 Kette), `test_psb_win` mit W-08 (169
    MSVC / 168 MinGW), E2E-00..14 und SB1-7 unveraendert bestanden.
  - [Modell] 13 Tests in `gcc.rs` (u. a. manipulierte Sonde, Broker-Verlust beim 3. Start, Abbruch,
    Absturz des Harness zwischen zwei Schritten).
- **Verworfen:** Harness liest/schreibt direkt im Arbeitsordner (folgt Links des Containers); Treiber
  mit erlaubten Kindern (ADR-012); `TEMP` auf den Arbeitsordner und Aufraeumen aus (schwaecht SB-7).
- **Nachtrag (Abschlusspruefung AP 3, P-1):** `cc1`/`cc1plus` luden DLLs aus dem Kettenordner, weil
  das aktuelle Verzeichnis vor `PATH` durchsucht wird; eine Eingabe `zlib1.dll` wurde geladen ([CI] Lauf
  48099625761, Exit `0xC000012F`). Behoben: Eingaben nur Quellen und Header (Broker und Harness), vor
  jedem Schritt Pruefung des Kettenordners (nur Quellen, Header, `.s`, `.o`, keine Reparse Points). Abbruch
  wird vor jedem Schritt geprueft (P-2). Belege: P-10, W-08, `gcc.rs` `dll_als_eingabe_abgelehnt`, G-07.
- **Keine Schutzwirkung behauptet fuer:** Code in Plugins/DLLs der Toolchain selbst (laeuft im
  jeweiligen Schritt mit, ohne Kinder); die Toolchain gilt als vertrauenswuerdig und liegt ausserhalb
  des Schreibbereichs des Containers. Das gebaute Programm fuehrt nur die CI ausserhalb aus.

## ADR-016: Garantietabelle im Harness, gebunden an Backend, Protokoll- und Broker-Version (B-2)

- **Entscheidung (AP 4.C, 10.12.2026; Spezifikation `ap3/B2_GARANTIETABELLE_SPEZIFIKATION.md`,
  Variante B, F-1 bis F-4):** Das Harness fuehrt eine feste Tabelle `crates/proxy-sandbox/garantien/tabellen.json`
  (Modul `proxy-sandbox::garantien`). Je Kombination aus Backend, Protokollversion und Broker-Version
  meldet sie fuer G-01 bis G-26 `ENFORCED` (mit Bedingung und CI-Belegen `e2e:`, `gcc:`, `ctest:`) oder
  `NOT_SUPPORTED` (mit Grund). Keine Protokollaenderung, keine neue Pipe-Operation, nichts im Broker.
- **Gate (F-2, fail closed):** `lauf_vorpruefen` prueft nach READY, Freigabe und Abgleich die
  verlangten Garantien: `MINDESTGARANTIEN` (G-01, G-03..G-07, G-10..G-12, G-14..G-18, G-21, G-23) fuer
  jeden Lauf, bei GCC-Ketten zusaetzlich G-22. Fehlt eine, gilt `HarnessFehler::NichtZulaessig`
  („Garantie <Name>: NOT_SUPPORTED (<Grund>)“) ohne Ereignis, ohne Uebergang und ohne Auftrag an den
  Broker. Unbekannte Broker- oder Protokollversion, ein anderes Backend (Linux, macOS: „kein Backend“)
  oder keine Verbindung: alles `NOT_SUPPORTED`.
- **Quelle der Version:** die Gegenstelle selbst (`proto` und `broker` aus dem letzten erfolgreichen
  `hello` des Clients, `SandboxDienst::garantien`), nicht die vom Aufrufer gelieferte `BrokerInfo`.
  Abweichung von der Spezifikation (dort `garantien(proto, broker)` ohne Angabe der Quelle): Die
  `BrokerInfo` ist frei gesetzt (Tests „0.4.0“, E2E „e2e“) und belegt nichts ueber den verbundenen
  Broker. Die Daten stehen in einer JSON-Datei statt im Rust-Code, damit die CI (T-5) dieselbe Quelle liest.
- **Nachweis (F-3):** `sandbox.angefordert` (Einzellauf und jeder Schritt einer Kette) bekommt das
  additive Feld `garantien` mit `backend`, `proto`, `broker`, `tabelle_version`, `sha256` (ueber die
  kanonische JSON-Form der Tabelle) und `verlangt`. Bestehende Ereignisse bleiben gueltig; der Abgleich
  liest die Felder einzeln und ignoriert das neue Feld.
- **F-4:** G-02 (IPv6 extern) bleibt `NOT_SUPPORTED`, bis T3 auf dem Zielrechner IPv6 aussagekraeftig
  geprueft ist; dann nur mit neuer `tabelle_version`.
- **Gegen Abweichung:** T-1 (Tabelle kennt `PSB_BROKER_VERSION` aus `broker/include/psb.h` und
  `protokoll::VERSION`), T-2 (jede Garantie genau einmal, `ENFORCED` mit Beleg, `NOT_SUPPORTED` mit
  Grund; T-2b: jeder Beleg steht im Testcode), T-3 (fail closed), T-4 (Gate im Modell mit `TestBroker`:
  Aufgabe bleibt READY, 0 Starts, keine Journalzeile, kein Ereignis; Kette ohne G-22 abgelehnt), T-5
  (CI: `garantien/Belege-Pruefen.ps1` in `broker e2e`, `gcc einzelschritte` und `broker (MSVC)`; jede
  Zeile `<ID> ok` eines Belegs im Log desselben Laufs, C-Belege: CTest bestanden und kein Fall als
  `NICHT AUSGEFUEHRT` gemeldet; Gegenprobe ohne `E2E-T7 ok` muss scheitern).
- **Regel:** Jede Aenderung an Durchsetzungs-Code im Broker erhoeht `PSB_BROKER_VERSION` und braucht
  einen neuen Tabelleneintrag mit Belegen (sonst scheitert T-1). Hochstufen von `NOT_SUPPORTED` auf
  `ENFORCED` nur mit neuer `tabelle_version` und Beleg.
- **Keine Schutzwirkung behauptet fuer:** die Werte der Grenzen (der Harness weiss nur, dass sie
  gesetzt sind; ihr Hash steht in jedem Lauf, RB-4); einen ausgetauschten Broker, der „0.5.0“ meldet
  (S-4, RB-2); `ENFORCED` heisst in der CI belegt, nicht auf dem Zielrechner (RB-3, dort T0 bis T11).

## ADR-017: Event Store fuer das Harness: Rechte und Instanzsperre (R-2)

- **Entscheidung (AP 4.C, 10.12.2026; Spezifikation `ap4/R2_SPEZIFIKATION.md`, F-1 bis F-4):** Ein
  Prozess, der Laeufe steuert, oeffnet den Event Store nur ueber `proxy_sandbox::ablage::oeffnen`.
  Reihenfolge, jeder Schritt fail closed: Ordner pruefen, Sperre `harness.lock` im Ordner nehmen,
  Datei pruefen (oder neu anlegen), `Store::open`, danach Datei, `-wal` und `-shm` pruefen.
  Lesende Werkzeuge (`proxy status`) brauchen weder Sperre noch Pruefung.
- **Regel Windows (F-2):** Besitzer ist der eigene Benutzer, SYSTEM oder Administratoren; eine DACL
  ist vorhanden; jede Zulassen-ACE (nicht nur vererbt) mit einem Schreibrecht (`FILE_WRITE_DATA`,
  `FILE_APPEND_DATA`, `FILE_WRITE_EA`, `FILE_WRITE_ATTRIBUTES`, `FILE_DELETE_CHILD`, `DELETE`,
  `WRITE_DAC`, `WRITE_OWNER`, `GENERIC_WRITE`, `GENERIC_ALL`) gilt nur fuer diese drei; Verweigern
  ist erlaubt, unbekannte ACE-Arten nicht. Keine Links oder Reparse Points.
- **Regel Linux und macOS:** keine Symlinks, kein Schreibrecht fuer Gruppe und Andere, Ordner,
  Datei und Sperre mit demselben Besitzer; eine neue Datei entsteht mit 0600 (SQLite legt `-wal`
  und `-shm` mit denselben Rechten an).
- **Sperre (F-3):** Windows wie `broker.lock` (ohne Freigabe fuer andere, geloescht beim Schliessen,
  kein Reparse Point), sonst `File::try_lock` (flock). Beides ohne `unsafe`.
- **Schreiben zwischen Prozessen (R-2 c):** schon erfuellt: jede Schreibtransaktion ist
  `BEGIN IMMEDIATE` und liest den Vorgaenger der Hash-Kette in der Transaktion (Test mit zwei
  Verbindungen und 500 Ereignissen).
- **`unsafe` (F-1):** Besitzer und DACL liest `proxy-sandbox/src/win.rs` (Nachtrag zu ADR-006);
  `ablage` bleibt frei von `unsafe`.
- **Belege:** R2-1 (Regel, Modell), R2-2 (Sperre), R2-3 (Unix-Modus und Links), R2-4 (zwei
  Verbindungen), R2-6 (zweiter Prozess), Windows echt im Job `test (windows-2025)` (Temp-Ordner
  erfuellt die Regel, echte DACL gelesen), R2-5 im Job `broker e2e` (nach `icacls` mit
  Schreibrecht fuer `S-1-5-11` am Ordner und `S-1-1-0` an der Datei abgelehnt).
- **Keine Schutzwirkung behauptet fuer:** Prozesse desselben Benutzers (S-4); Rechteaenderungen nach
  dem Oeffnen (nur Besitzer oder Administratoren koennen sie vornehmen).

## ADR-018: Goose-Anbindung in eigenem Workspace (AP 4.C)

- **Verweis (31.12.2026):** ADR-048 nimmt ein Werkzeug `shell` von Proxy von der Sperre unten aus. Die Shell von Goose bleibt
  gesperrt. Bis zur Freigabe der Anbindung ist jedes Werkzeug `shell` gesperrt.
- **Entscheidung (AP 4.C, 11.12.2026, 00:14; D-G1 Option A, D-G2, D-G3; Grundlage E-4 aus 4.B):**
  Goose ist der Upstream-Stand `9cb35ed` (Crate `goose` ohne Features) mit zwei additiven Patches
  (seit 15.12.2026 drei: P-C, ADR-022).
  Er liegt nicht im Repository: `goose-bridge/holen` (`goose-holen`, nur `git`) holt ihn flach
  nach `goose-bridge/upstream/goose`, wendet die Patches an und prüft Commit und Baum-Hash;
  `--pruefen` ruft nie ab, nichts wird gelöscht. Die Anbindung lebt im eigenen Workspace
  `goose-bridge/` mit eigener `Cargo.lock`, `deny.toml` und `THIRD_PARTY_NOTICES.md`; der
  Kern-Workspace schließt ihn aus (`exclude`) und bleibt ohne Goose-Abhängigkeit.
- **Patches (IK-10):** P-A `StateMachineServicesConfig::extra_inspectors` (Inspectors des
  Einbetters vor den Goose-eigenen); P-B `TurnSettings::extra_operations` (Operationen des
  Einbetters vor Stop-Hook, Abbruch bei Fehler und Zuggrenze, weil der Stop-Hook jedes Zugende
  beansprucht). Beide mit Goose-Tests, in der CI unter Linux. Nachtrag 15.12.2026 (ADR-022,
  Skill-Sperre): P-C `StateMachineServicesConfig::skills` (Standard `true` = Goose unverändert;
  `false` lässt die Skill-Operation aus Operationen und Slash-Befehlen weg), mit Goose-Tests
  `embedder_skills::*` und den Skill-Tests von Goose als Gegenprobe.
- **Lizenzen (D-G2):** nur im Bridge-Workspace zusätzlich BSD-2-Clause, BSD-3-Clause, ISC,
  BSL-1.0, MIT-0, MPL-2.0. `cargo deny` kennt keine Wildcard-Ausnahme je Crate: `wildcards =
  "warn"`, die CI lässt die Meldung nur für das Crate `goose` zu (Pfadabhängigkeiten von Goose).
- **Richtlinie in Goose:** `PolicyInspector` ist der erste Inspector. Goose überspringt einen
  Inspector, der einen Fehler meldet (fail open in `ToolInspectionManager`); der Inspector meldet
  deshalb nie einen Fehler, sondern lehnt ab. Deny-by-default, `require_approval` wird `Deny`
  (Freigaben nur über den Proxy, Goose läuft mit `GooseMode::Auto`), erlaubt wird nur eine im
  Event Store festgehaltene Entscheidung (`policy.decision`). Unabhängig von Regeln gesperrt:
  `shell`, `execute_javascript`, `read_image` mit URL, `manage_extensions` und `manage_schedule`
  (Invarianten; die beiden letzten seit der Abnahme von 4.C am 11.12.2026, 01:50: Erweiterungen
  mit eigenem Prozess bzw. Aufträge außerhalb des Task; seit 15.12.2026 auch `load_skill`,
  ADR-022) sowie IK-5 `read_image` auf Nicht-Bilder
  und `analyze` auf C/C++. Plugin-Hooks sind aus (leerer `HookManager`).
- **Hinweis an das Modell (IK-5):** Goose antwortet auf jede Ablehnung mit demselben festen Text;
  zu den Sperren oben spielt `HinweisOperation` (P-B) danach einen Hinweis nur für das Modell ein.
  Gründe aus Policy-Regeln bleiben intern.
- **Sitzungen:** Goose behält seine Sitzungen im eigenen Goose-Ordner neben dem Event Store
  (`GOOSE_PATH_ROOT`, Unix 0700); der Proxy hält die Zuordnung Sitzung ↔ Task als Ereignisse mit
  Projektion fest (G-3). `proxy-goose` legt Sitzungen an, listet, meldet ab und prüft.
- **Umgebung (IK-1a):** `GOOSE_MAX_TOOL_RESPONSE_SIZE` = Kontext × 3/8 Zeichen (32.768 Token →
  12.288), `GOOSE_DISABLE_KEYRING`; andere `GOOSE_*` entfernt der Launcher vor dem Laufzeitsystem.
- **Architektur:** kein `unsafe` (`forbid`), kein Prozessstart in `goose-bridge/crates/*/src`
  (Architekturtest); ausgenommen nur das Entwicklungswerkzeug `holen`.
- **Grenzen (offen):** Noch kein Zug mit einem Modell (Profile 4.G). Ohne `shell` hat Goose
  `9cb35ed` kein Werkzeug, das Textdateien liest (`lesen` folgt mit IK-5 in 4.F). Große
  Werkzeugausgaben legt Goose im System-Temp-Ordner ab, außerhalb des Arbeitsordners (IK-1, 4.H).
  Ohne feste Zugeinstellungen fehlen die Hinweise (die Sperren gelten). Stdio-MCP-Server über den
  Launcher: E-2, 4.F.
- **Status:** angenommen; 4.C abgenommen am 11.12.2026, 01:50.

## ADR-019: Freigabe je Prüfplan (AP 4.E-1)

- **Status:** angenommen; 4.E-a (V-1 bis V-6) abgenommen am 11.12.2026, 17:31; 4.E-b
  (Spezifikation freigegeben am 11.12.2026, 17:42, B-V1 bis B-V5) abgenommen am 14.12.2026, 18:18. Spezifikation 4.E-1 freigegeben am 11.12.2026, 02:08 (F-E1 bis F-E4 wie empfohlen, Standard 8 Läufe und 4 Stunden).
- **Kontext:** Bis AP 4.C braucht jeder Lauf `READY` mit einer eigenen menschlichen Freigabe, und
  eine Freigabe gilt für genau eine GCC-Kette. Das Stop-Gate (IK-4) soll vor dem Abschluss eines
  Task mehrfach bauen, ohne jeden Bau einzeln freizugeben (E-3 aus 4.B).
- **Entscheidung:** Ein Mensch gibt einen festen Prüfplan über seinen SHA-256 frei
  (`pruefplan:<sha256>`); die Freigabe ist ein Kontingent von höchstens 8 Läufen, höchstens
  24 Stunden gültig. Jeder Lauf ist ein Kind-Task des Systems, den eine Ziehung nach `READY` führt
  (Wächter W-1 bis W-7 in `proxy-tasks`, Zähler und Zustand der Freigabe aus den Ereignissen). Eine
  Ziehung trägt genau eine GCC-Kette eines Rezepts des Plans; vor dem ersten Schritt werden
  Plan-Hash, Broker-Version, Konfigurations-Hash und Garantietabelle geprüft (W-8). Ein Task mit
  vorgelegtem Plan schließt nur mit einem bestandenen Prüflauf je Rezept zum angegebenen
  Dateistand ab (F-E4). Einzelläufe und das Ausführen gebauter Programme bleiben bei einer
  Freigabe je Lauf (4.E-b mit eigener Spezifikation).
- **Unverändert:** Nur `Principal::User` entscheidet Freigaben; jeder Weg nach `READY` braucht eine
  erteilte Freigabe; verbrauchte, abgelehnte und zurückgezogene Freigaben sind nicht
  wiederverwendbar; Garantie-Gate (B-2), Journal-Abgleich (S3-1) und Sperre des Event Store (R-2)
  gelten für jeden Prüflauf.
- **Annahme:** Ein Prüflauf baut ein Rezept (eine Kette je Ziehung); ein Plan hat 1 bis 4 Rezepte.
- **Kanonische Form (Befund, Option A am 11.12.2026, 13:48):** Im Workspace `goose-bridge/`
  schalten Goose-Abhängigkeiten `serde_json/preserve_order` ein; `serde_json` sortiert dort
  Objekte nicht mehr. `proxy_store::canonical_json` schreibt deshalb ausdrücklich mit rekursiv
  sortierten Schlüsseln; Event Store (`append`, `verify_chain`), Broker-Freigaben
  (`FreigabeInhalt`) und Prüfplan nutzen sie. Im Kern-Build ist die Ausgabe Byte für Byte wie
  zuvor (Test), im Bridge-Build jetzt dieselbe (Test `goose-bridge/.../tests/kanonisch.rs` mit
  festem Plan-Hash). `present_check_plan` rechnet den Plan-Hash nach (`check_plan_sha256`), und
  `gcc_kette_ausfuehren` noch einmal vor dem ersten Schritt.
- **Werkzeug `build` (V-4, D-E1):** eingebaute Goose-Erweiterung `proxy_verify` im Prozess der
  Bridge (`goose::builtin_extension`); der Aufruf `proxy_verify__build` läuft durch den Inspector
  (`mcp` und `read` auf den Arbeitsordner). Der Server findet die Bridge über die Sitzung im
  `_meta` des Aufrufs (`agent-session-id`; nur verknüpfte Sitzungen, mehrdeutige werden
  abgelehnt). Ablauf in `proxy_sandbox::prueflauf`: Rezept, Auftrag und Broker (W-8) vor der
  Ziehung, Prüf-Task `<task>.pruef-<n>` des Systems, Ziehung, Kette, PASS mit den Nachweisen
  `build`, `dateistand`, `rezept` am Prüf-Task. Die Bridge liest nur Dateien, die auf ein Muster des
  Rezepts passen, aus dem Arbeitsordner des Plans (muss der der Sitzung sein); jede Datei ist eine
  Aktion `read` mit Entscheidung im Event Store, Links (auch Ordner) und Überschreitung der Grenzen
  von psb/2 lehnen den Lauf ab, bevor gezogen wird. Ohne Broker (Linux, macOS, nicht eingerichtet)
  meldet das Werkzeug „nicht verfügbar“ (D-E4). Während eines Laufs hält die Bridge den Event
  Store gesperrt; Aufrufe anderer Sitzungen warten. [offen] Wie `proxy-goose` unter Windows den
  Broker startet und abgleicht und wie ein Mensch einen Plan über die Befehlszeile vorlegt und
  freigibt, gehört nicht zu V-6 (E2E über die Bibliothek); bei der Abnahme 4.E-a (11.12.2026,
  17:31) entschieden: Klärung mit dem Auftraggeber vor 4.G (Zug mit Modell), auch vor der Messung
  (D-E6).
- **Stop-Gate (V-5, IK-4, IK-2):** P-B-Operation `proxy_stop_gate`
  (`proxy-goose-bridge::stopgate`) nach den Hinweisen (IK-5) und vor dem Stop-Hook von Goose; sie
  greift nur am Zugende eines Task in `RUNNING` mit vorgelegtem Prüfplan. Je Rezept liest sie die
  Dateien wie `build` (Aktion `read` als `proxy_stop_gate`) und sucht einen bestandenen Prüflauf
  zum aktuellen Dateistand (Regel des Abschlusswächters F-E4); fehlt einer, zieht sie selbst. PASS:
  Ereignis `goose.stop_gate` mit den Nachweisen, Zugende, der Task bleibt `RUNNING` und schließt
  mit dem Nachweis `pruefplan` ab. FAIL: Diagnosen als Nachricht nur für das Modell, der Zug geht
  weiter. Rundengrenze ist das freigegebene Kontingent (höchstens 8); ist es verbraucht, endet der
  Task mit `NOT_VERIFIED`. IK-2: dieselben Fehler (Fingerabdruck aus Datei und Text, ohne Zeilen)
  in 3 Läufen in Folge oder nur noch ein Lauf übrig: zuerst eine Lagemeldung
  (`goose.lagemeldung`); kommen dieselben Fehler danach noch einmal, endet der Task mit
  `NOT_VERIFIED` (auch wenn `build` die Läufe zog; `build` zieht dann nicht mehr). Ohne Ziehung
  (Dateien unverändert seit einem gescheiterten Lauf mit Compiler-Diagnosen, nicht lesbar, Auftrag
  ungültig) hält das Gate höchstens 2-mal in Folge an; ohne Diagnosen (etwa ein Absturz von GCC)
  baut es dieselben Dateien neu. Kein Lauf möglich (Plan nicht freigegeben, abgelaufen,
  verbraucht, anderer Arbeitsordner, kein Broker unter Linux und macOS oder kein Prüfdienst
  eingerichtet): `NOT_VERIFIED`, fail closed. `NOT_VERIFIED` geht über `VALIDATING`, mit Nachweis
  `pruefplan` (`FAILED` mit `<prüf-task>:<dateistand>` oder `NOT_EXECUTED` mit dem Plan-Hash) und
  Ereignis in einer Transaktion. Alle Zähler kommen aus dem Event Store, nicht aus dem Gespräch.
- **E2E (V-6, D-E4):** `goose-bridge/crates/proxy-goose-bridge/tests/e2e_verify.rs` (nur Windows,
  `--ignored`) im CI-Job `gcc einzelschritte`: echter Broker 0.5.0 über den Launcher, eigenes
  Journal mit Genesis-Freigabe eines Menschen, Abgleich, Garantietabelle aus dem `hello`, GCC 15.2.0
  im AppContainer, Dateien über `RealFs`. Ablauf: `build` über MCP wie in Goose (FAIL mit echter
  Diagnose), Stop-Gate bei unveränderten Dateien ohne Ziehung, nach der Korrektur Stop-Gate-PASS und
  Abschluss mit Nachweis (falscher Nachweis abgelehnt), auf einem zweiten Task viermal derselbe
  Fehler: Lagemeldung nach 3 Läufen, dann `NOT_VERIFIED`; Hash-Kette geprüft. Das Stop-Gate wird
  als Goose-Operation direkt aufgerufen, ohne Modell und ohne Agentenschleife (Zug mit Modell in
  4.G). Unter Linux und macOS gibt es keinen echten Lauf (fail closed, Modelltests).
- **Testlauf (Nachtrag 4.E-b; Spezifikation `ap4/AP4_4E_B_SPEZIFIKATION_ENTWURF.md`, F-B1 A,
  F-B2, F-B3, F-B4):** Ein Plan der Version 2 darf je Rezept mit Ziel `programm` einen Testschritt
  tragen (höchstens 8 Argumente aus `[A-Za-z0-9_.=:-]`, Wandzeit 1 bis 300 s); die Freigabe nennt
  ausdrücklich, dass das gebaute Programm im Container läuft, und ein Broker ohne
  `programm.pruefling` macht den Plan ungültig (B-11, B-12). Nach bestandener Kette legt der
  Harness das gelinkte Programm unter dem Pfad von `programm.pruefling` ab (neue Datei, dann
  Umbenennen; keine Links), liest es zurück und vergleicht den SHA-256
  (`sandbox.pruefling_abgelegt`). Der Test-Task `<prüf-task>.test` wird über die Ziehung seines
  Prüf-Task `READY` (`approval.test_drawn`, kein weiteres Kontingent), Wächter WT-1 bis WT-6 in
  `proxy-tasks` (Testziehung an Plan, `k`, Rezept und SHA-256 der Ablage gebunden), WT-5 und WT-7
  im Harness unmittelbar vor `start`. Bestanden nur mit Ende `normal` und Exit 0; F-E4 verlangt bei
  Rezepten mit Testschritt den Nachweis `test` eines bestandenen Testlaufs derselben Ziehung
  (B-14). Rückmeldung an das Modell: Kopf `FAIL: tests of recipe '<name>' failed (exit <n>,
  <ende>)`, die letzten höchstens 40 Zeilen der Ausgabe, jede mit `| ` als Daten markiert (B-13).
  Bricht ein Lauf nach der Ziehung ab (etwa Ablage oder Testlauf), meldet `build` `Check aborted:
  <grund>. Check run <k> of <m> was used and did not complete.` (nicht „Build not run“).
  IK-2 zählt gleiche Testfehler (Fingerabdruck aus `datei:zeile:`-Zeilen ohne Zeilennummer, sonst
  Ende, Exit-Code und die ersten 3 Zeilen ohne Ziffern; getrennt von dem der Compiler-Diagnosen).
  Über die Spezifikation hinaus, als Verschärfung: Ein Einzellauf startet `pruefling` nie, auch
  nicht mit eigener Freigabe (sonst liefe eine ältere Datei ohne Bindung, B-1). [Annahme] Das
  Stop-Gate baut Dateien, die seit einem Test mit Ende `normal` und Exit ≠ 0 unverändert sind,
  nicht neu (dasselbe Programm liefert dasselbe Urteil); nach Zeitgrenze, Abbruch oder Fehler des
  Laufs schon. Der Broker prüft jede Datei der Allowlist schon beim Start; deshalb muss vorab ein
  Platzhalter `pruefling.exe` liegen, den nur eine Testziehung ersetzt und startet. E2E (B-V4) im
  Job `gcc einzelschritte`: Ordner `C:\Program Files\proxy-verify-pruefling`, VERIFY-06 bis
  VERIFY-12 (Test rot über `build`, Stop-Gate ohne Ziehung, Test grün über das Gate mit Abschluss
  und Hash der abgelegten Datei, B-7 Kindprozess, Schreiben außerhalb, Speicher und Wandzeit, B-9
  kein Rest, B-6 beschreibbarer Ordner und Junction nur im Wegwerf-Runner, Hash-Kette). Netz
  (G-01 bis G-05) prüft das E2E des Brokers, ein Testlauf verlangt diese Garantien (WT-7).
  Zielrechner: Anleitung `docs/PRUEFLING_ZIELRECHNER.md`, nicht ausgeführt (F-B4).
- **Tests:** `crates/proxy-tasks/tests/check_plan.rs` (A-1 bis A-7, A-9 bis A-11, A-14, W-7),
  `proxy-sandbox` `pruefplan` (A-12, W-8 als Planprüfung) und `gcc` (A-8, A-13, Rezeptbindung,
  Plan nach der Ziehung geändert, kein Einzellauf aus einer Ziehung), `prueflauf` (PASS mit
  Nachweis und Abschluss, FAIL mit Ausgabe, ungültiger Auftrag und geänderter Broker ohne Ziehung,
  gescheiterte Ziehung, Broker verloren, abgelaufener Plan, neueste Freigabe) und
  `goose-bridge/.../tests/pruefung.rs` (MCP-Aufrufe wie Goose: PASS, FAIL mit Diagnosen, keine
  Freigabe, kein Broker, fremde oder fehlende Sitzung, anderer Arbeitsordner, Richtlinie, Links),
  `goose-bridge/.../tests/stopgate.rs` (Stop-Gate mit aufgezeichneten K1-Folgen E01-3, B03-3 und
  A03-3 aus `tests/daten/k1_folgen.json`: Fehler bis PASS und Abschluss, Stillstand mit
  Lagemeldung und `NOT_VERIFIED`, neue Fehler beenden die Folge, Rundengrenze, Kontingent,
  unveränderte Dateien, Fehlschlag ohne Diagnosen, keine Freigabe, kein Broker, kein Prüfdienst,
  Richtlinie, Stillstand über `build`) und `tests/e2e_verify.rs` (V-6, oben). 4.E-b:
  `proxy-tasks/tests/check_plan.rs` (WT-1 bis WT-6, B-2 bis B-4, B-14), `proxy-sandbox`
  `pruefplan` (B-11, B-12), `pruefling` (Ablage, Links), `prueflauf` (PASS und FAIL mit Test,
  B-1, B-5, B-8, WT-5, F-B3, IK-2 mit Testläufen), `harness` (Prüfling nie über eine
  Einzelfreigabe), `diagnose` (Bericht und Fingerabdruck der Testausgabe),
  `goose-bridge/.../tests/testlauf.rs` (`build` und Stop-Gate mit Test, B-13, IK-2, unveränderte
  Dateien, Zeitgrenze) und `tests/e2e_verify.rs` (VERIFY-06 bis VERIFY-12).
- **Nachtrag (AP 4.I, I-V6, ADR-024):** Ein Schritt-Task eines Arbeitsplans hat keinen eigenen
  Prüfplan; er baut mit dem des Workflow-Task (Inhaber, `pruefung::inhaber`: Task mit Ziehung
  `approval.plan_drawn` eines Schritts → Eltern-Workflow). Plan, Kontingent, Ziehungen, Prüf-Tasks
  (Kinder des Workflow, W-1 bis W-7 unverändert), IK-2 und Lagemeldung zählen am Workflow;
  Entscheidungen des Stop-Gate, `NOT_VERIFIED` und Artefakte am Schritt-Task. Als bestandener Lauf
  für einen Schritt zählt nur einer, dessen Ziehung (`approval.drawn`) nach dem letzten Übergang
  des Schritt-Task nach `RUNNING` liegt (wie AB-1 für den Abschluss); ein früherer Lauf mit
  demselben Dateistand belegt den Schritt nicht. `proxy-tasks` und `proxy-sandbox` bleiben dafür
  unverändert; Tasks ohne Arbeitsplan bauen wie bisher mit ihrem eigenen Prüfplan.
- **Nachtrag (AP 4.I-b, I-V11 bis I-V13, ADR-025):** Parallele Stränge teilen den Prüfplan des
  Workflow und sein Kontingent (NB-9; Auffrischen und Neuprüfen verbrauchen Läufe daraus, R-B2).
  Eine Strang-Sitzung baut die Dateien ihrer Arbeitskopie; der Prüfplan nennt weiter den
  Hauptordner (Vergleich mit dem logischen Ordner). Alle Züge eines Prozesses teilen einen
  Brokerzugang, Läufe nacheinander; wer wartet, ändert keinen Zustand und zieht nach einem Abbruch
  keinen Lauf (I-V10). Die Nachweise einer Übernahme lesen den Prüfplan auch mit verbrauchter
  Freigabe, ohne einen Lauf zu ziehen (Befund I-V12, `pruefung::plan_der_nachweise`); W-1 bis W-8,
  F-E1 und F-E4 unverändert, `proxy-tasks` und `proxy-sandbox` dafür unverändert.

## ADR-020: Schreibweise auf der Platte in der Dateisystemprüfung der Richtlinie (AP 4.F, Befund I-6)

- **Status:** entschieden am 14.12.2026, 21:16 (Karte „Genaue Schreibweise erzwingen“).
- **Befund:** `proxy-policy` vergleicht Pfade unter Posix mit Groß-/Kleinschreibung. APFS (Standard
  unter macOS) findet Dateien aber auch in anderer Schreibweise und Unicode-Form. Unter macOS
  hätte `.GIT/config` eine Verbotsregel für `<proj>/.git` und `GEHEIM/x` eine für `<proj>/geheim`
  umgangen: keine Verbotsregel passt, die Erlaubnis für das Projekt schon, und das Dateisystem
  öffnet die verbotene Datei. Betroffen waren die Goose-Werkzeuge mit Pfad seit 4.C, nur unter
  macOS; eine Sitzung mit Modell lief bis dahin nicht.
- **Entscheidung:** `RealFs` verlangt für jeden vorhandenen Bestandteil des Pfades genau die
  Schreibweise, mit der ihn der Ordner darüber auflistet (`FsInfo::misspelled_component`); sonst
  `deny` als Invariante („spelled differently on disk“). Auf allen Systemen, also auch unter
  Windows (`SRC\a.c` für `src\a.c` wird abgelehnt). Nicht vorhandene Bestandteile (neue Dateien)
  prüft sie nicht. Die Regeln selbst vergleichen weiter wie bisher (Windows ohne, Posix mit
  Groß-/Kleinschreibung).
- **Verworfen:** unter macOS ohne Groß-/Kleinschreibung vergleichen (auf Volumes mit
  Unterscheidung würden Erlaubnisregeln weiter, Unicode-Formen blieben offen); nur dokumentieren.
- **Folgen:** Pfade in Konfiguration und Aufrufen müssen so geschrieben sein wie auf der Platte.
  Je vorhandenem Bestandteil eine Auflistung des übergeordneten Ordners (Kosten bei `search` über
  viele Dateien). `proxy-index` prüft die Schreibweise zusätzlich selbst und nennt dem Modell den
  Namen auf der Platte (`Arbeitsordner::wie_auf_platte`). Momentaufnahme wie die Linkprüfung.
- **Tests:** `proxy-policy` `fs` (Vergleich mit der Auflistung), `tests/attack_cases.rs` X09, X10,
  W33 (simuliert), `tests/real_fs.rs` `spelling_as_on_disk` (echtes Dateisystem; greift unter
  Windows und macOS, unter Linux findet das Dateisystem keine andere Schreibweise),
  `proxy-knowledge` `k2_laden_ohne_links`, `proxy-index` `i6_schreibweise_wie_auf_der_platte`,
  Bridge `i6_verbotener_ordner_bleibt_zu`.

## ADR-021: Lesende Werkzeuge und clib-Wissen für das Modell (AP 4.F)

- **Status:** Plan mit D-F1 bis D-F8 freigegeben am 14.12.2026, 21:17 (Karte „Wie empfohlen
  freigeben“); umgesetzt in F-V1 bis F-V6. **4.F abgenommen am 14.12.2026, 22:17** (Karte
  „Abnehmen, sobald CI grün“; CI-Lauf 49394725965 zu `e19d785` 12/12 Jobs PASS).
- **Kontext:** In einer Proxy-Sitzung ist `shell` gesperrt (ADR-012, 4.C). Goose `9cb35ed` hat dann
  kein Werkzeug, das Textdateien liest; in K1 scheiterten 41 `analyze`-Aufrufe an C-Dateien und
  34 `read_image`-Aufrufe an Textdateien (IK-5). Die `clib`-Registry war für das Modell nicht
  erreichbar (IK-8).
- **Entscheidung:**
  - Zwei eingebaute Goose-Erweiterungen im Prozess der Bridge (D-F1), wie `proxy_verify`:
    `proxy_index` mit `read`, `search`, `symbols`, `includes`, `callers` und `proxy_knowledge` mit
    `find_function`, `describe`, `contract`, `check_usage` (D-F3, englische Namen und Antworten).
    Die Logik liegt in den Kern-Crates `proxy-index` und `proxy-knowledge` (ohne Goose,
    deterministisch); kein neuer Prozess, keine Änderung am Launcher.
  - C und C++ mit tree-sitter 0.27, `tree-sitter-c` 0.24, `tree-sitter-cpp` 0.23 (D-F2; reiner
    C-Code, MIT); keine Rust-Symbole (die Textsuche deckt sie ab). `search` sucht festen Text, kein
    Regex, optional ohne Groß-/Kleinschreibung und nur in Dateien mit bestimmten Endungen.
  - Index im Speicher je Bridge, bei jeder Abfrage nach Größe und Änderungszeit nachgeführt
    (D-F4); keine Datenbank. Grenzen 20.000 Dateien, 2 MiB je Datei, 64 MiB gesamt; ausgelassen
    werden Links und Reparse Points, versteckte Einträge, `target`, `build`.
  - Richtlinie (D-F5): Der Inspector prüft jeden Aufruf als `mcp` und als `read` mit dem Pfad, wie
    das Werkzeug ihn auflöst (ohne Pfad: der Arbeitsordner). Das Werkzeug prüft selbst noch
    einmal: die Datei, oder den Bereich und jeden Ordner und jede Datei darunter vor dem Auflisten
    oder Lesen (`includes` zusätzlich den Arbeitsordner). Jede Ablehnung steht im Event Store,
    mehr als 50 je Aufruf brechen ab. Gelesen wird nur innerhalb des Arbeitsordners, ohne Links,
    nur normale Dateien mit einem Hardlink, geprüft am geöffneten Handle, mit der Schreibweise wie
    auf der Platte (ADR-020). Inhalte und Registry-Texte sind als Daten gekennzeichnet,
    Steuerzeichen sichtbar. Alle Werkzeuge lesen nur; keine Regel wurde gelockert.
  - IK-5-Hinweise (D-F6): Die Ablehnungen von `shell`, `read_image` auf Text und `analyze` auf
    C/C++ bleiben; ihr Hinweis nennt `proxy_index__read`, `__search` und `__symbols` („if these
    tools are in your tool list“).
  - `proxy_knowledge` liest nur `clib_registry.json` aus `clib_meta registry` (D-F7; `kind:
    clib-registry`, `schema_version` 2, sonst `NOT_SUPPORTED`). Sperrliste = `known_issues` mit
    `severity: high`; eine gesperrte Funktion wird nie als geeignet genannt, immer mit „DO NOT USE“
    und Ersatz. Die knappen Hinweise (unter 200 Zeilen, deterministisch) gehen als Anweisung der
    Erweiterung in den Systemprompt; in den Arbeitsordner wird nichts geschrieben. Der Pfad zur
    Registry ist ein Parameter von `Bridge::lesewerkzeuge`; `proxy-goose` reicht ihn mit dem Zug
    durch, sobald Sitzungen mit Modell laufen (4.G), wie bei `Bridge::pruefung`.
  - Antworten bleiben unter der Ausgabegrenze von Goose (IK-1a, 12.288 Zeichen bei 32k Kontext,
    davon 1.000 Reserve), sonst legte Goose sie in eine Datei, die das Modell ohne `shell` nicht
    lesen könnte.
  - Nachweis ohne Messung (D-F8): Tests und Angriffsfälle I-1 bis I-6, K-1 bis K-5; E2E unter
    Windows mit echten Pfaden; Auswertung der Fragen D01 bis D05 ohne Modell. Die Messung „Gruppe D
    besser als K1“ folgt nach 4.G mit eigener Freigabe.
- **Verworfen:** stdio-MCP-Server über den Launcher (eigener Prozess, Änderung am Launcher); eigener
  Scanner statt tree-sitter (versteht den Broker-Code nicht, keine Aufrufer); persistenter Index in
  SQLite (zweiter Zustand, der veralten kann); Regex-Suche; `AGENTS.md` im Arbeitsordner; Lesen der
  `library.json` statt der Registry.
- **Folgen:** Neue Abhängigkeiten im Kern: `tree-sitter`, `tree-sitter-language`, `tree-sitter-c`,
  `tree-sitter-cpp`, `streaming-iterator`, `regex` mit `regex-automata`, `regex-syntax`,
  `aho-corasick` (cargo-deny PASS). Je vorhandenem Pfadbestandteil eine Auflistung (ADR-020) und
  je Eintrag eines Bereichs eine Entscheidung der Richtlinie: eine Suche über viele Dateien kostet
  Zeit (lokal: die 13 Aufrufe der Auswertung D01 bis D05 am Baum `e32301c` zusammen 0,7 s,
  Debug-Build). `search` nennt
  die umgebende Funktion eines Treffers nicht (Format nach D-F3); das Modell leitet sie aus
  `symbols` ab. `clib` `db1a0e0` hat nur `libs/core` mit Schema v2, die Sperrliste ist dort leer.
- **Tests:** `proxy-index` (`tests/lesen_suchen.rs`, `tests/symbole.rs` mit Broker-Quellen als
  Fixture, `tests/aufgaben_d.rs` mit `--ignored`), `proxy-knowledge` (`tests/registry.rs`, K-1
  bis K-5), Bridge (`tests/lesewerkzeuge.rs`, `tests/lesewerkzeuge_anweisung.rs`,
  `tests/lesewerkzeuge_windows.rs` mit `--ignored`), `abbildung` (Inspector, Hinweise).

## ADR-022: Resource Manager und Zug mit Modell (AP 4.G-a)

- **Status:** Plan `ap4/AP4_4G_PLAN.md` mit D-G1 bis D-G8 freigegeben am 14.12.2026, 23:14 (Karte
  „Wie empfohlen freigeben“); umgesetzt in G-V1 bis G-V6 (4.G-a). Nicht Teil von 4.G-a: Start
  und Stopp von Modellservern durch den Proxy (4.G-b, E-5) und jede Messung. **Abnahmeprüfung
  15.12.2026:** Kriterien des Plans (Abschnitt 7) erfüllt (CI-Lauf 49442033364 zu `a7a74c6`
  12/12 PASS). Entscheidung 15.12.2026, 11:23: `load_skill` ohne feste Sperre, unter vier
  Bedingungen (siehe Befunde). Die Prüfung dieser Bedingungen fand zwei Wege des Skill-Systems
  von Goose außerhalb des PolicyInspectors (S-1, S-2). **Entscheidung 15.12.2026, 11:47 (ersetzt
  11:23): vollständige Sperrung des Skill-Systems** auf allen drei Wegen; Analyse und Plan
  `ap4/AP4_4G_SKILLSPERRE.md` (Variante V5) am 15.12.2026, 12:11 freigegeben (Karte „Wie geplant
  freigeben“); umgesetzt in `65f975d` (siehe Entscheidung, Skill-Sperre), CI-Lauf 49535990581
  12/12 PASS. **4.G-a abgenommen am 15.12.2026, 14:30** (Karte „4.G-a abnehmen“).
- **Kontext:** Bis 4.F gab es keinen Zug mit Modell (H-G1). Gemessen ist nur die K1-Konfiguration
  (H-G2). Einen `llama-server` zu starten ist ein Systemeingriff (H-G3, E-5). `BLOCKED` taugt
  nicht als Warteschlange, weil jeder Weg zurück nach `READY` eine neue Freigabe braucht (H-G6).
  Die Bridge sollte keine Prozesse starten (G-4, H-G7). Freigaben gab es nur über die Bibliothek
  (H-G8).
- **Entscheidung:**
  - Crate `proxy-models` im Kern (D-G2; Rust, ohne Goose, ohne Netz): Profildatei (TOML, Format 1)
    mit GPUs, Profilen, Servern und Routing-Tabelle; geprüft werden Loopback-URL ohne Benutzerinfo
    (RM-1), SHA-256 des Modells, Kontext und Slots, Optionen von `llama-server` gegen eine
    Allowlist, VRAM-Bedarf je GPU unter 90 % des Speichers (RM-3) und dass jede geroutete Stufe
    einen Server hat. Gelesen wird die Datei wie der Event Store (`ablage::geschuetzt_lesen`,
    RM-4). Profile sind Daten (D-G3); `tief` = K1-Konfiguration, `standard` erst nach einer
    Auswahlmessung.
  - Slots = `--parallel` des Servers; Warteschlange im Prozess nach Stufe und Reihenfolge, mit
    Frist (RM-9); **Warten ändert den Task-Zustand nicht** (D-G7, kein `BLOCKED`, Wächter
    unverändert). Routing: Regel der Rolle zuerst; ohne Regel ein lokaler `DecisionProvider`
    (`LokalerEntscheider`, nur `Choice` aus den gerouteten Stufen, höchstens 16 Ausgabe-Tokens) auf
    dem S1-Server, vorher dessen Identität (RM-2); jede andere Antwort, ein Fehler oder keine
    Antwort → Standardstufe mit Grund (RM-5). Goose fragt keine eigenen Entscheider
    (`context_relevance` und `auto_effort` aus).
  - Provider (D-G4): der `OpenAiProvider` von Goose auf `/v1/chat/completions` (nie die
    Responses-API), ohne System-Proxy, im zählenden `ProfilProvider` (Name `proxy`, nicht in der
    Goose-Registry). 4.G-a verbindet nur mit einem Server, den ein Mensch startet;
    `proxy-goose profil befehl` zeigt die Befehlszeile, `profil pruefen` prüft die laufenden
    Server. Vor jedem Zug vergleicht der Proxy Alias, Modellpfad, Kontext je Slot und Slots aus
    `/props` mit dem Profil (RM-2; höchstens 1 MiB, Gesamtfrist, RM-10). Der API-Schlüssel kommt
    nur aus der Umgebungsvariablen, die das Profil nennt (RM-8).
  - `proxy-goose zug` (D-G5): RM-7 vor allem anderen (Sitzung mit genau diesem Task, Task
    `RUNNING`, Arbeitsordner wie Verknüpfung, Goose-Sitzung und Prüfplan); dann Broker, Routing,
    Identität, Goose mit Bridge, Erweiterungen `developer`, `proxy_verify`, `proxy_index`,
    `proxy_knowledge` (Registry über `--registry`) und genau ein Zug. `PASS` des Stop-Gate in
    diesem Zug → der Aufrufer schließt den Task mit den Nachweisen `pruefplan` ab (F-E4).
    Kontext und Ausgabegrenze kommen aus der Profildatei (IK-1a, kleinster Kontext je Slot).
  - **G-4 präzisiert:** Die Bridge-Bibliothek startet keine Prozesse. Das Programm `proxy-goose`
    startet unter Windows nur den Broker und nur über `proxy_sandbox::launcher`
    (`src/broker_start.rs`, eingebunden nur von `src/main.rs`); der Broker muss mit dem Event
    Store abgeglichen sein (`Lage::Bereit`), sonst kein Zug (Genesis und Recovery brauchen einen
    Menschen). Der Schalter `erhoeht_erlaubt_ci` ist im Produktionscode nie gesetzt. Der
    Architekturtest prüft beides.
  - Prüfplan per Befehl (D-G6): `plan vorlegen`, `plan freigeben`, `plan ablehnen` mit dem SHA-256
    des zuletzt vorgelegten Plans, nur einmal, freigeben nur vor Ablauf (RM-6). Freigabebefehle
    führt nur ein Mensch aus; das Modell erreicht die Befehlszeile nicht.
  - Nachweis (D-G8): jeder Modellaufruf als Ereignis (Profil, Server, Stufe, Slot-Anfrage,
    Wartezeit, Dauer, Tokens, Ergebnis); Tests gegen einen Skript-Server (kein Modell, keine
    Leistungsaussage).
  - **Skill-Sperre (Entscheidung 15.12.2026, 11:47; Plan `ap4/AP4_4G_SKILLSPERRE.md`, V5):** Alle
    drei Wege hängen in Goose `9cb35ed` an der Skill-Operation, die `build_state_machine` ohne
    Bedingung einbaut; zwei eingebaute Skills stehen immer im Systemprompt, einen Schalter gibt es
    nicht. Patch P-C (ADR-018) gibt dem Einbetter `StateMachineServicesConfig::skills`;
    `Bridge::dienste` setzt immer `false`, auch ohne feste Zugeinstellungen, und Unteragenten laufen
    über dieselben Dienste. Damit: keine Skill-Liste im Systemprompt (S-1), `/skills` und
    `/<skill>` sind keine Befehle und der Text geht als Auftrag an das Modell (S-2), `load_skill`
    wird nicht angeboten. Zusätzlich ist `load_skill` Invariante der Bridge (auch mit Präfix, vor
    jeder Regel) mit Hinweis an das Modell. Unverändert: PolicyInspector, `proxy-policy`,
    `proxy-tasks`, `proxy-store`, P-A, P-B, alle anderen Operationen und Slash-Befehle von Goose,
    Projekthinweise.
- **Abweichungen vom Plan:** Die Ereignisse heißen `goose.modell_aufruf` und `goose.routing` statt
  `modell.aufruf`: die Bridge schreibt über `TaskManager::record_goose`, der nur `goose.*`
  annimmt (ADR-018); `proxy-tasks` bleibt unverändert. Die Identität kommt nur aus `/props`
  (llama.cpp `e21cdc1` liefert dort alle vier Werte); `/v1/models` wird nicht gebraucht.
  Skill-Sperre: Einen Aufruf eines nicht angebotenen Werkzeugs beantwortet Goose schon im
  Inferenzschritt („Tool 'load_skill' was not available in this request“), vor den Inspectors.
  Im ganzen Zug gibt es deshalb für `load_skill` keine `policy.decision` (Plan: Ablehnung mit
  Invariantengrund); die Invariante selbst ist über den Inspector geprüft, auch gegen eine
  erlaubende Regel.
- **Befunde:**
  - Vor der Skill-Sperre: Goose `9cb35ed` bot dem Modell neben den Werkzeugen der Erweiterungen
    `load_skill` an (Skill-Operation von Goose). Der Aufruf geht wie jeder andere durch die Inspectors (die
    Freigabe-Operation läuft vor der Skill-Operation) und wird abgelehnt, solange keine Regel ihn
    erlaubt. Ein Auftrag mit `!` am Anfang wäre in Goose ein direkter `shell`-Aufruf ohne Modell;
    er geht ebenso durch die Richtlinie und wird über die Invariante für `shell` abgelehnt. Beides
    ist im ganzen Zug getestet.
  - Entscheidung 15.12.2026, 11:23 (**ersetzt** durch die vollständige Sperrung um 11:47):
    `load_skill` bleibt grundsätzlich verfügbar (keine feste Sperre), damit das Skill-System erweitert werden kann, und unterliegt vollständig dem
    PolicyInspector. Bedingungen: Das Laden eines Skills erteilt keine zusätzlichen Berechtigungen;
    Skills umgehen keine Sicherheitsregeln, Werkzeugsperren oder Freigabegrenzen; nicht
    vertrauenswürdige Skills werden nicht automatisch als vertrauenswürdige Anweisungen behandelt;
    Schutzmechanismen und Architekturgrenzen bleiben unverändert.
  - **S-1 (Abnahmeprüfung, im ganzen Zug nachgestellt):** Die Skill-Operation von Goose schreibt
    Name und Beschreibung jedes gefundenen Skills ohne Werkzeugaufruf in den Systemprompt
    („# Skills … at your disposal“). Gesucht wird in `<Arbeitsordner>/.agents/skills`,
    `.goose/skills`, `.claude/skills` (Inhalt des Repositorys), in Plugin-Ordnern des Projekts,
    im Home-Ordner (`~/.agents/skills`, `~/.claude/skills`, `~/.config/agents/skills`), im
    Goose-Konfigurationsordner und unter zwei eingebauten Skills. Gelesen wird ohne
    PolicyInspector und ohne Pfadregeln; ein Skill aus dem Repository erscheint mit seiner
    Beschreibung als Anweisung. Widerspricht den Bedingungen 2 und 3. **Geschlossen** durch P-C
    (Tests `embedder_skills::no_skills_in_the_system_prompt`,
    `s1_skills_im_projekt_erreichen_das_modell_nicht`).
  - **S-2:** Ein Auftrag `/<skill>` (Slash-Befehl von Goose) lädt den Inhalt des Skills als
    Nachricht des Benutzers in das Gespräch, ohne Entscheidung der Richtlinie (im Test 0
    `policy.decision`). Erreichbar nur für den, der den Auftrag schreibt; der Inhalt kann aber aus
    dem Repository stammen. Widerspricht den Bedingungen 2 und 3. **Geschlossen** durch P-C
    (Tests `embedder_skills::skill_commands_do_not_load_a_skill`,
    `s2_skill_befehle_laden_keinen_skill`).
  - **S-3 (Hinweis für die Erweiterung):** Erlaubte eine Regel `load_skill`, käme der Inhalt als
    Werkzeugantwort ohne Kennzeichnung als Daten zurück, und Zusatzdateien eines Skills würden
    außerhalb der Pfadregeln gelesen. Eine Erweiterung des Skill-Systems braucht dafür eine
    eigene Quelle mit Prüfung je Datei. Entfällt mit der Sperre (`load_skill` wird nicht angeboten
    und ist Invariante).
  - Verwandt, nicht Teil der Skill-Sperre: Goose lädt auch `.goosehints` und `AGENTS.md` aus dem
    Arbeitsordner in den Systemprompt (Projekthinweise). Bleibt unverändert; braucht bei Bedarf
    eine eigene Entscheidung.
  - Weiterleitungen: Der HTTP-Client von Goose (`with_loopback_http_only`) folgt Weiterleitungen
    zu Loopback-`http` und zu beliebigem `https`. Den Schlüssel entfernt `reqwest` bei einem
    Wechsel des Hosts; den Inhalt eines Aufrufs bekäme ein Prozess auf dem Port des Profils aber
    auch ohne Weiterleitung. Hingenommen für 4.G-a (Server startet ein Mensch); in 4.G-b mit dem
    Start durch den Proxy neu zu bewerten.
  - Goose vergibt Sitzungskennungen je Goose-Ordner fortlaufend; die eingebauten Erweiterungen
    der Bridge sind prozessweit je Sitzung angemeldet. Ein Prozess `proxy-goose` macht genau
    einen Zug; in Tests laufen Züge nacheinander.
- **Verworfen:** `BLOCKED` als Warteschlange (H-G6); Goose' eigener Entscheider als Schattenversuch;
  Start des Modellservers in 4.G-a; eigenes Harness-Programm im Kern (der Kern kennt Goose nicht);
  `TransportPolicy::SameOrigin` (nutzt den System-Proxy).
- **Folgen:** Keine neue Abhängigkeit außerhalb der vorhandenen Locks (`oi-kit-providers`,
  `futures`, tokio-Features `time`/`net`); Goose-Patches unverändert (P-A, P-B); keine neuen
  Rechte, kein Wächter gelockert. Offen bis zur Messung mit eigener Freigabe: „VRAM bleibt unter
  der Grenze“ und „Modellaufrufe je Aufgabe sinken“ auf echter Hardware, Auswahl für `standard`,
  Messort (D-E6), D-F8.
- **Tests:** `proxy-models` (Profile RM-1, RM-3, RM-4; Slots und Warteschlange RM-9; Routing),
  Bridge `tests/modell.rs` (RM-2, RM-5, RM-8, RM-9, RM-10), `tests/plan.rs` (RM-6),
  `tests/zug.rs` (ganzer Zug mit Testbroker, RM-7, RM-2, Entscheider, Goose-eigene Wege,
  Profilbefehle, IK-1a), Windows-E2E `tests/e2e_zug.rs` mit echtem Broker und GCC (ZUG-00 bis
  ZUG-03), Architekturtest `bridge_startet_den_broker_nur_im_programm`.

## ADR-023: Context Engine (AP 4.H)

- **Status:** Plan `ap4/AP4_4H_PLAN.md` mit D-H1 bis D-H11 freigegeben am 15.12.2026, 14:58 (Karte
  „Wie empfohlen freigeben“); Umsetzung H-V1 bis H-V10 abgeschlossen am 15.12.2026 (`50cd997` bis
  `fdd1f74`, Doku H-V10 `9d79378`). **4.H abgenommen am 15.12.2026, 22:16** (Karte „4.H abnehmen“; CI-Lauf
  49630027033 zu `9d79378` 12/12 PASS; Vorlage `ap4/AP4_4H_ABNAHME.md`). Abnahme ohne Messung (D-H1): Das
  Roadmap-Kriterium „Tokens je Aufgabe sinken bei gleicher Erfolgsquote“ bleibt bis zur Messung
  K1 + IK-1 (Teilmenge A, C, E, eigene Freigabe) offen.
- **Kontext:** K1 (4.D-6): 130 Verdichtungen in 41 Läufen, 36 der 40 abgebrochenen Läufe betroffen,
  ein Kontextüberlauf durch eine einzelne Werkzeugausgabe. IK-1a (Ausgabegrenze) ist seit 4.C/4.G
  umgesetzt; IK-1b bis d (Verdichtung, Neuladen, Schutz) und die Bausteine der Roadmap (Schichten
  mit Budget, Artefaktablage, Zusammenfassungs-Cache, stabiler Prompt-Anfang) fehlten. Goose
  `9cb35ed` verdichtet ab 80 % des Kontexts mit Vorlagen, die ausdrücklich lange Zusammenfassungen
  verlangen; die Werte kamen aus Goose-Standard, Umgebung oder `config.yaml`.
- **Entscheidung (umgesetzt in H-V1 bis H-V9):**
  - Kein neuer Goose-Patch (D-H10); nur öffentliche Felder von `TurnSettings`, der dokumentierte
    Vorlagenweg von Goose und P-B.
  - H-V1 (IK-1b, D-H4, D-H5), Modul `proxy-goose-bridge::verdichtung`: Die Bridge setzt je Zug
    Schwelle 0,8, Grenze = Kontext des Servers, Verdichtung im Gespräch, keine
    Tool-Paar-Zusammenfassung. Sie legt vor jedem Zug drei kürzere Vorlagen in
    `<Goose-Ordner>/config/prompts/` ab (Zielgröße 5 % des Kontexts in Wörtern), ersetzt
    abweichende und prüft den SHA-256. Ein Zug startet nur, wenn Goose aus dem Goose-Ordner dieses
    Event Store liest (`GOOSE_PATH_ROOT`), `config/` und `config/prompts/` keine Links sind und im
    Vorlagenordner nichts anderes liegt (Goose läse dort auch `system.md`).
  - H-V2 (Modul `proxy-goose-bridge::kontext`, Operation `proxy_kontext` über P-B zwischen Hinweisen
    und Stop-Gate): Steht im Gespräch eine Zusammenfassung von Goose, schreibt die Bridge genau ein
    Ereignis `goose.verdichtung` (D-H9) mit laufender Nummer je Task, SHA-256 und Länge der
    Zusammenfassung, Eingabe-Tokens der letzten Anfrage, geänderten Dateien mit SHA-256,
    `dateistand` und letzter Stop-Gate-Entscheidung. Ob eine Zusammenfassung schon festgehalten
    ist, liest die Bridge aus dem Event Store (über Züge und Neustarts). Geänderte Dateien sind die
    Pfade der Schreibaufrufe dieses Task, die die Richtlinie ganz erlaubt hat (keine Ablehnung zum
    selben Aufruf); jede wird vor dem Lesen wie von einem lesenden Werkzeug geprüft (`read`,
    Entscheidung mit Werkzeug `proxy_kontext` im Event Store), ohne Links, nur normale Dateien. Eine
    verbotene Datei steht nur als `verweigert` darin. Kann die Bridge nicht festhalten, endet der
    Zug mit Fehler (fail closed). Das Gespräch verändert H-V2 nicht.
  - H-V3 (D-H2, neues Kern-Crate `proxy-context`): Schichten `auftrag`, `plan` (bis 4.I leer),
    `dateien`, `ausschnitte`, `vertraege`, `diagnosen` in fester Reihenfolge. Budget 10 % des
    Kontexts des Profils bei etwa drei Zeichen je Token, höchstens 48.000 Zeichen; Anteile je Schicht
    150/100/100/250/150/250 Promille, mindestens 200 Zeichen je Schicht (alles Annahmen, Konstanten,
    Abstimmung erst mit Messung). Ein Kontext unter 7.170 Token ist ein Fehler statt eines Überlaufs.
    Leere Schichten entfallen; eine zu große Schicht wird gekürzt (erste ganze Zeilen, Anfang der
    nächsten, Vermerk) und verdrängt keine andere. Inhalte sind Daten: jede Inhaltszeile beginnt mit
    `| `, Steuer- und Formatzeichen sichtbar (`proxy_index::text::sichtbar`); Rahmen und Kopfzeilen
    (mit SHA-256 des gezeigten Inhalts) erzeugt nur das Crate. Keine Datei-, Netz-, Prozess- oder
    Umgebungszugriffe, kein Event Store (Architekturtest); Abhängigkeiten nur `proxy-index`, `sha2`,
    `thiserror` (keine neue externe).
  - H-V4 (IK-1c, D-H3, D-H9): R-H1 bestätigt (KF-4.1 vor der Umsetzung gescheitert: nach der
    Verdichtung gingen an das Modell nur Zusammenfassung, Fortsetzungstext und die neu gestellte
    Diagnose des Stop-Gate, kein Auftrag). `zug` meldet je Zug Auftrag und Budget an
    (`Bridge::kontext_zug`; Kontext unter 7.170 Token: kein Zug). Nach jeder Verdichtung hängt
    `proxy_kontext` vor der nächsten Inferenz genau eine Nachricht nur für das Modell an
    (`proxy_context`): Auftrag, geänderte Dateien mit SHA-256 (verbotene nicht genannt; ein Link
    wird schon von der Richtlinie abgelehnt), letzte Diagnose des Stop-Gate, nur wenn seine letzte
    Entscheidung `FAIL` war. Ereignis `goose.kontext` ohne Inhalte; additives Feld `diagnosen` in
    `goose.stop_gate` bei `FAIL`. Einmal je Zusammenfassung: Notiz an der Nachricht (übersteht
    einen Neustart) und Schutz in der Operation gegen eine Schleife. Stellt Goose eine frühere
    Schicht als letzte Aufgabe neu, blendet die Operation die Kopie für das Modell aus. Die
    Vorlage `compaction_request.md` sagt dem Modell, dass Proxy diese Angaben neu einspielt.
    Grenze: Fehlschläge aus eigenen `build`-Aufrufen des Modells stehen nicht in der Schicht (nur
    im Gespräch und in der Zusammenfassung); die Diagnose kann älter sein als die Dateien (ihr Kopf
    nennt den Prüflauf).
  - H-V5 (IK-1d, D-H6): Drei Verdichtungen eines Task in Folge ohne neuen Nachweis (gleicher
    `dateistand` und gleiche letzte Stop-Gate-Entscheidung in den Ereignissen `goose.verdichtung`)
    beenden ihn mit `NOT_VERIFIED`, Grund `kontext_erschoepft`, Nachweis `kontext`
    `NOT_EXECUTED` mit den Folgenummern; der Zug endet (`yielded_with`). Zähler nur aus dem Event
    Store. Gemeinsame Funktion `pruefung::nicht_verifiziert` (das Stop-Gate-Ende `beenden` nutzt
    sie auch): Ereignis `goose.stop_gate` und Übergänge über `VALIDATING` in einer Transaktion,
    keine Freigabe. Nur bei `RUNNING` (ein von außen beendeter Task bleibt, wie er ist). Ein
    eigener Bauaufruf des Modells zählt nach dem Plan nicht als neuer Nachweis.
  - H-V6 (D-H7, R-H4, R-H11), Modul `proxy-goose-bridge::artefakte`: Was die Proxy-Werkzeuge
    kürzen, legt die Bridge als Artefakt ab und hängt an die unveränderte Antwort einen Verweis
    `artifact:<sha256>` (englisch wie alle Texte an das Modell; der Plan schrieb `artefakt:`).
    Abgelegt wird bei `proxy_index__read`, wenn eine gezeigte Zeile länger als 400 Zeichen ist
    (der ganze Text der Datei, wie er für die Seite gelesen wurde), bei `proxy_index__search` und
    `proxy_index__callers`, wenn die Antwort Treffer auslässt (die volle Liste im selben Format),
    und bei `proxy_verify__build` nach `FAIL`, wenn die Ausgabe mehr nicht leere Zeilen hat, als der
    Bericht zeigt (40; die ganze Ausgabe). Nur wenn die Richtlinie das neue Werkzeug
    `proxy_index__artifact` in der Sitzung erlauben würde (Auswertung wie im Inspector über
    `abbildung::planen`, ohne Ereignis, weil nichts gelesen wird); sonst bleibt jede Antwort wie
    bisher. Ablage `<Ordner des Event Store>/artefakte/<sha256>`: R-2-Rechte des Ordners, außerhalb
    jedes Arbeitsordners, unter Unix `0700`/`0600`; einmal schreiben (neue Datei im selben Ordner,
    umbenennen, zurücklesen und prüfen), nie überschreiben, in 4.H nichts löschen. Ereignis
    `goose.artefakt` (SHA-256, Bytes, Zeilen, Quelle, Aufruf, `neu`), nie der Inhalt; es ist der
    Besitznachweis je Task (derselbe Inhalt: eine Datei, je Task ein Ereignis). Das Werkzeug
    `proxy_index__artifact` (`sha256`, `start_line`, `max_lines`): Der Inspector prüft nur `mcp`
    (kein Pfad); das Werkzeug prüft `mcp` noch einmal und hält die Entscheidung fest, nimmt nur 64
    Zeichen `0-9a-f`, nur Artefakte mit eigenem Ereignis (fremde und unbekannte gleich
    beantwortet), öffnet den Ordner ohne Link und die Datei über `open_regular_file` (kein Link,
    ein Hardlink), prüft Größe und SHA-256 und zeigt die Zeilen nummeriert als Daten (lange Zeilen
    bis zur Seitengröße, Steuer- und Formatzeichen sichtbar). Grenzen: 4 MiB je Artefakt, 64 MiB je
    Task (Annahme); darüber der Auszug mit Hinweis. `proxy-index` additiv: `lesen_mit_text` und
    `Seite::gekuerzt`, `Suchauftrag::mit_volltext` und `Suchergebnis::volltext`,
    `index::aufrufer_mit`; die Antworten an das Modell bleiben gleich. Die interne Hilfe
    `anfuegen` zählt jetzt fortlaufend (gleiche Ausgabe, linear statt quadratisch für lange
    Listen). Goose-eigene Temp-Ablage großer Ausgaben unverändert (D-H10). Grenzen: Fehler der
    Ablage erfährt nur das Modell (Hinweis ohne Pfad), nicht der Event Store; `symbols` und
    `includes` legen nichts ab (nicht im Plan).
  - H-V7 (D-H3): Die Schicht enthält zusätzlich `ausschnitte` und `vertraege`. Ausschnitte: zuerst
    die Orte der letzten fehlgeschlagenen Prüfung (Feld `diagnosen` des Stop-Gate, erkannt mit
    `proxy_sandbox::diagnose::zerlegen`, höchstens 8 Orte; je Ort 3 Zeilen davor und danach
    innerhalb des innersten umgebenden Symbols, dazu dessen erste Zeile; schon gezeigte Zeilen am
    Rand entfallen), dann die Symbole der geänderten C/C++-Dateien (je Symbol seine erste Zeile,
    höchstens 10 Dateien zu 30 Symbolen, über `proxy_index`). Verträge: die in diesen Ausschnitten
    und Dateien gerufenen Funktionen der clib-Registry (`proxy_knowledge::abfragen::vertrag`), jede
    einmal, gesperrte zuerst (der Vertrag nennt `DO NOT USE: known issue …`), höchstens 6. Ohne
    Registry entfällt die Schicht; die Registry ist dieselbe wie für `proxy_knowledge`
    (`Lesewerkzeuge::registry`, `Bridge::kontext_zug_mit`). Geprüftes Lesen gibt es einmal:
    `Bridge::lesen_pruefen` (Richtlinie `read`, Entscheidung im Event Store) nutzen die
    Lesewerkzeuge und die Context Engine; je Schicht wird jede Datei höchstens einmal geprüft,
    gelesen über den Index (keine Links, nur normale Dateien, Größengrenze). Verbotene Dateien
    ergeben keinen Ausschnitt und keine Verträge; der Text der Diagnose selbst bleibt (Ausgabe der
    Prüfung). Die Schicht kommt nach jeder Verdichtung und einmal zu Beginn jedes Zuges vor der
    ersten Inferenz, dort ohne den Auftrag (die Nachricht davor) und nur, wenn es etwas gibt
    (Ereignis `goose.kontext` mit `anlass` `zugbeginn`). Sie wird am Ende angehängt; frühere
    Schichten bleiben stehen (kein rollendes Ausblenden, D-H3), danach folgt nur der
    Zugkontext von Goose (`<turn-context>`). Goose verdichtet erst nach den Operationen: Eine
    Schicht zu Zugbeginn geht dann in die Verdichtung ein, und die neu gestellte Kopie blendet
    H-V4 aus. Grenzen: Orte nur aus Diagnosen des Compilers (Testausgaben ohne Ort); ein Ort mit
    absolutem Pfad außerhalb des Arbeitsordners entfällt; der Ausschnitt zeigt die Datei, wie sie
    jetzt ist (die Diagnose kann älter sein); welche Symbole sich geändert haben, weiß die Bridge
    nicht (sie zeigt alle der geänderten Datei). Die Vorlage `compaction_request.md` nennt jetzt
    auch Ausschnitte und Verträge unter dem, was Proxy neu einspielt.
  - H-V8 (D-H8), Modul `proxy-goose-bridge::zusammenfassung`: Bräuchte eine geänderte Datei mit
    ihren Symbolen mehr Platz, als die Schicht `ausschnitte` hat, steht dort statt der Symbole eine
    Zusammenfassung der Datei (höchstens drei je Schicht, je höchstens die Hälfte der Schicht). Sie
    kommt aus dem Cache, sonst schreibt S1 sie einmal (`Modellzugang::zusammenfasser`, derselbe Weg
    wie der Entscheider: `ProfilProvider` mit Slot und `goose.modell_aufruf` je Aufruf, Schlüssel
    nur als Bearer an den Server, RM-8; höchstens 1.024 Tokens Antwort). Ohne S1 im Routing des
    Profils gibt es weder Aufruf noch Cache, die Schicht zeigt die Symbole (gekürzt). Schlüssel im
    Cache: SHA-256 über den SHA-256 des Inhalts, den SHA-256 der Modelldatei laut Profil, die
    Vorlagenversion (SHA-256 der Vorlagentexte an S1) und die Wortgrenze. Der Text liegt als
    Artefakt ab (H-V6, gleiche Grenzen); das Ereignis `goose.zusammenfassung` (`ergebnis`
    `treffer`, `erzeugt`, `fehler` oder `zu_gross`; Pfad, Hashes, `cache_schluessel`, Artefakt,
    `verworfen`) enthält nie den Text. Ein Treffer gilt nur, wenn das Artefakt sich ohne Link lesen
    lässt und sein SHA-256 stimmt; sonst bleibt die Datei liegen (`verworfen`) und S1 schreibt neu.
    Der Cache gilt über die Tasks eines Event Store hinweg (gleicher Schlüssel heißt gleicher
    Inhalt, den der Task schon lesen durfte); die Suche geht linear über die Ereignisse. An S1
    gehen nur Dateien, die die Richtlinie dem Task erlaubt hat (dieselbe Prüfung wie für die
    Ausschnitte), jede Zeile mit `| ` als Daten; die Systemanweisung an S1 sagt, dass der Inhalt
    keine Anweisungen enthält. Ein Inhalt, der mit Antwort und Reserve den Kontext von S1 sprengen
    würde, geht nicht hin (`zu_gross`). Die Antwort steht in der Schicht nach den Ausschnitten mit
    dem Kopf `<pfad> (sha256:…) summary, unverified, written by model S1:` und eingerückt als
    Daten (`proxy_context::Zusammenfassung`). Scheitert S1 (nicht erreichbar, Fehler, leere
    Antwort), zeigt die Schicht die Symbole und der Zug läuft weiter; der gescheiterte Aufruf
    zählt als Modellaufruf des Zuges. Grenzen: Die Qualität der Zusammenfassungen ist nicht
    abgenommen (Messung separat); die Operation wartet auf S1 (Aufruffrist 600 s und Slotfrist
    wie beim Entscheider, höchstens drei Aufrufe je Schicht); die Wortgrenze rechnet mit etwa
    sieben Zeichen je Wort (Annahme).
  - H-V9 (W-1, R-H7): Ein Test sichert den stabilen Prompt-Anfang ab, ohne Code zu ändern.
    Innerhalb eines Zuges sind Systemprompt, Werkzeugliste und alle übrigen Felder der Anfrage
    außer den Nachrichten in jeder Anfrage an das Modell gleich (verglichen als JSON-Text mit
    sortierten Schlüsseln, Listen wie gesendet); der Verlauf wächst nur am Ende, auch über die
    Grenze zweier Züge, außer bei einer Verdichtung; jede neue Schicht steht am Ende ihrer Anfrage
    (danach nur der Zugkontext von Goose). Die Anfrage, mit der Goose verdichtet, hat ihre eigene
    Vorlage und zählt nicht mit. Kontrollfälle: Hinweisdateien eines Unterordners
    (`AGENTS.md`, `.goosehints`) hängt Goose nach dem ersten Werkzeugaufruf mit einem Pfad dort an
    den Systemprompt an (`### Subdirectory Hints`); der Anfang ändert sich dann einmal. Die
    Abweichung wird erkannt und als bekannt markiert; an Goose ändert sich nichts, die
    Hinweisdateien bleiben außerhalb von 4.H (D-H11). Befund [Code] zu W-1: Goose `9cb35ed`
    rechnet das Datum auf die Stunde gerundet aus, die Vorlage `system.md` rendert es aber nicht;
    die Zeit steht im Zugkontext (`<turn-context>`) im Gespräch. Ein Stundenwechsel ändert den
    Anfang deshalb nicht; der Test hält fest, dass das Datum nicht im Systemprompt steht. Ob ein
    Server den gleichen Anfang tatsächlich aus dem Cache nimmt (Trefferquote), misst der Test
    nicht (Messung separat).
- **Befunde [Code]:** Ohne `GOOSE_PATH_ROOT` (Bibliothek ohne das Programm `proxy-goose`) läse Goose
  Konfiguration und Vorlagen aus dem Home-Ordner des Benutzers; das verhindert jetzt die Prüfung des
  Goose-Ordners. `Config::global()` liest zusätzlich die systemweite Datei `/etc/goose/config.yaml`
  (Windows `%PROGRAMDATA%\goose\config.yaml`); sie ist nur mit Administratorrechten schreibbar. Für
  die Verdichtung wirkt sie nach H-V1 nicht mehr; andere Schlüssel daraus sind unverändert
  (Bestand, nicht Teil von 4.H).
- **Tests:** `verdichtung::tests` (Zielgröße, Vorlagen, Werte), `tests/verdichtung.rs` KF-1.1 bis
  KF-1.7 im ganzen Zug mit Skript-Server (kein Modell); Gegenproben M-1 bis M-7 erkannt. H-V2:
  KF-2.1 (ein Ereignis, Dateien mit SHA-256, verbotene Datei nur `verweigert`, kein Inhalt, zwei
  Leseentscheidungen), KF-2.2 (zwei Verdichtungen, Nummern 1 und 2), KF-2.3/2.4 (Operation direkt:
  Wiederholung, unbekannte Sitzung, Neustart); Gegenproben M-8 bis M-14 erkannt. H-V3:
  `crates/proxy-context/tests/schichten.rs` KF-3.1 bis KF-3.6 und Einheitentests; Architekturtest
  `context_engine_ohne_datei_netz_und_store`; Gegenproben M-15 bis M-24 erkannt. H-V4:
  `tests/kontext.rs` KF-4.1 bis KF-4.8, Operation direkt (einmal je Zusammenfassung, Kopie
  ausgeblendet, nach dem Zug keine Schicht), `letzte_diagnose_nur_nach_fail`,
  `zu_kleiner_kontext_kein_zug`; Gegenproben M-25 bis M-32 erkannt (M-25 und M-31 zuerst als
  Endlosschleife: daraufhin der Schutz in der Operation; M-29 war gleichwertig und wurde ersetzt).
  H-V5: `tests/schutz.rs` KF-5.1 bis KF-5.6 und `folge_ohne_neuen_nachweis`; Gegenproben M-33
  bis M-36 erkannt (N = 4 und N = 2, ohne Dateistand, ohne Zustandsprüfung, ohne Schutz; die
  Zustandsprüfung erst mit dem von außen beendeten Task in KF-5.6). H-V6: `tests/artefakte.rs`
  KF-6.1 (Suche, `read` mit langer Zeile, `callers`, `build` mit langer und mit kurzer Ausgabe),
  KF-6.2 bis KF-6.9; `artefakte::tests` (Namen, Seiten), `abbildung::tests::artefakt_nur_mcp`;
  `proxy-index`: `read_gekuerzte_zeilen_und_volltext`, `search_volltext_neben_der_trefferliste`,
  `aufrufer_mit_mehr_stellen`; Angriffsfälle A01 bis A12 in `docs/POLICY_ATTACK_CASES.md`. H-V7:
  `tests/schichten.rs` KF-7.1 (Symbole zu Zugbeginn, Ort der Diagnose nach einer Verdichtung),
  KF-7.2, KF-7.3 (Budget, gekürzt), KF-7.4 (verbotene Datei, auch als Ort und über einen Link),
  KF-7.5, KF-7.6 und `zugbeginn_mit_verdichtung_genau_eine_schicht`; `tests/kontext.rs`
  `h_v7_zugbeginn_direkt_einmal_je_zug`; `kontext::tests` (Ort im Symbol, Orte, Verträge);
  Angriffsfälle A13 bis A15. H-V8: `tests/zusammenfassung.rs` KF-8.1 bis KF-8.6,
  `h_v8_verbotene_datei_geht_nicht_an_s1`, `h_v8_zu_gross_fuer_s1`; `zusammenfassung::tests`
  (Schlüssel, Anfrage, Wortgrenze); `proxy-context`: `h_v8_zusammenfassung_ungeprueft_gekennzeichnet`
  und KF-3.5 mit Zusammenfassung; Angriffsfälle A16 bis A18; Gegenproben M-65 bis M-76 erkannt.
  H-V9: `tests/praefix.rs` KF-9.1 (zwei Züge, im zweiten Schicht zu Zugbeginn, Verdichtung und
  Schicht danach), KF-9.2 (Gegenproben: ein Zeichen mehr im Systemprompt, andere Reihenfolge der
  Werkzeuge, Schicht mitten im Verlauf), KF-9.3 (`AGENTS.md` in `src/`); Gegenproben M-77
  (wechselnde Werkzeugbeschreibung) und M-78 (frühere Schicht nach der Verdichtung nicht
  ausgeblendet) erkannt.
- **Offen nach der Umsetzung:** Roadmap-Kriterium Tokens je Aufgabe, Qualität der
  Zusammenfassungen und Trefferquote eines Prefix-Cache (alle erst mit einer Messung, eigene
  Freigabe); Hinweisdateien (`AGENTS.md`, `.goosehints`, auch in Unterordnern) bleiben eine eigene
  Entscheidung (D-H11); Budgetanteile, Wortgrenze und Grenzen der Ablage sind Annahmen; die Suche im
  Cache geht linear über die Ereignisse; die Operation wartet auf S1 (Fristen wie beim
  Entscheider). CI auf macOS: zwischen `ff4a763` und `fdd1f74` bekamen acht macOS-Jobs keinen
  Runner (abgebrochen nach 15 Minuten, NOT_EXECUTED, kein Testfehler); `9d79378` lief auf allen
  drei Plattformen grün.
- **Nachtrag (AP 4.J-b, J-V8, ADR-027):** Siebte Schicht `wissen` (Titel gültiger Memory-Einträge)
  nach der Plan-Schicht. Nur wenn es gültige Einträge gibt, bekommt sie 100 ‰ des Budgets;
  `ausschnitte` und `diagnosen` geben je 50 ‰ ab (`Budget::mit_wissen`). Ohne Einträge gelten die
  bisherigen Anteile, und die Nachricht ist bitgleich. Der kleinste zulässige Kontext bleibt 7.170
  Token. Das Ereignis `goose.kontext` nennt die gezeigten Einträge (`wissen`).
- **Nachtrag (AP 4.K-e, ADR-031):** Die Schicht `auftrag` und `Budget::mit_wissen` gibt es nicht mehr. Der
  Auftrag steht als eigene Nachricht im Gespräch, die übrigen Schichten teilen freien Platz nach fester
  Rangfolge.

## ADR-024: Planning Engine und Arbeitsplan (AP 4.I)

- **Status:** Plan `ap4/AP4_4I_PLAN.md` mit D-I1 bis D-I13 freigegeben am 15.12.2026, 23:20 (Karte
  „Wie empfohlen freigeben“). Zuschnitt (D-I1): 4.I-a (I-V1 bis I-V9: Planformat, Freigabe,
  PLAN-Zug, Befehle, Schritt-Tasks nacheinander, Planänderung, keine doppelte Ausführung) jetzt;
  4.I-b (Koordinator mit parallelen Strängen, Workspace Manager) mit eigener Spezifikation nach der
  Abnahme von 4.I-a. Umgesetzt: I-V2 bis I-V9. **4.I-a abgenommen am 16.12.2026, 12:58** (Karte
  „Abnehmen, zuerst 4.I-b“; CI-Lauf 49729619172 zu `41cab0f` 12/12 PASS); 4.J beginnt erst nach
  4.I-b. Spezifikation I-V1
  (`ap4/AP4_4I_SPEZIFIKATION_ARBEITSPLAN.md`, Arbeitsplan-Freigabe in `proxy-tasks`, D-I2
  Variante B) freigegeben am 15.12.2026, 23:46 (Karte „Wie empfohlen freigeben“, F-I1 bis F-I6).
  IK-7 bleibt bis zur Messung außerhalb von 4.I (D-I10); Abnahme ohne Messung (D-I11).
- **Kontext:** E-3 (4.B) verlangt eine Freigabe je Workflow mit festem, im Event Store gebundenem
  Plan; IK-6 (4.C-1) eine lesende PLAN-Phase, einen Plan als JSON nach Schema und je Schritt einen
  Kind-Task. Die Plan-Schicht der Context Engine (ADR-023) war bis 4.I leer. Ein Schema
  `task_plan.schema.json` oder ein Crate `proxy-orchestrator` gibt es im Repository nicht (nur als
  Konzept aus Proxy 3.0, W-I3).
- **Entscheidung (I-V2, D-I4, D-I6):** Kern-Crate `proxy-plan`, reine Logik (Architekturtest
  `planformat_ohne_datei_netz_und_store`; Abhängigkeiten nur `proxy-store` für `canonical_json`,
  `serde_json`, `sha2`, `thiserror`):
  - Format 1 mit `format`, `task`, `ziel`, `schritte` (je Schritt `id`, `titel`, `beschreibung`,
    `abhaengig_von`, `dateien`, `kriterien`, `rolle`); `version`, `vorgaenger` und `erledigt`
    setzt nur der Proxy. Unbekannte Felder werden abgelehnt: Ein Plan trägt keine Befehle,
    Werkzeuge, Rechte, Modelle oder Server und **gewährt keine Rechte**.
  - Grenzen: 1 bis 16 Schritte, Id `[a-z0-9][a-z0-9-]{0,15}` eindeutig, Task-Id
    `<workflow>.schritt-<id>` höchstens 128 Zeichen, Ziel 500, Titel 120, Beschreibung 2.000
    Zeichen, je Schritt höchstens 8 Kriterien zu 300 Zeichen und 32 Dateien, Plan höchstens 64 KiB
    kanonisch. Texte ohne Steuerzeichen (mehrzeilige nur mit `\n`, `\t`; nie `\r`), ohne Bidi-,
    Null-Breite- und Zeilentrennzeichen. Pfade lexikalisch wie ADR-005 (relativ, `/`, kein `..`, `.`,
    `\`, `:`, keine leeren Teile, keine Teile mit Punkt oder Leerzeichen am Ende); sie sind nur
    Erwartungen und werden nie geöffnet. Rolle aus der Profildatei.
  - Abhängigkeiten zeigen nur auf frühere Schritte; damit ist die Planreihenfolge eine
    topologische Ordnung und ein Zyklus unmöglich.
  - Hash: SHA-256 des kanonischen JSON der vollständigen Form (`Plan::to_value`, alle Felder);
    Schlüsselreihenfolge, Leerraum und weggelassene leere Listen ändern ihn nicht.
  - `pruefen` sammelt alle Fehler mit Ort (höchstens 32, englisch für das Modell); `lesen` prüft
    einen gespeicherten Plan wieder vollständig (Version, Vorgänger, Vermerke `erledigt` mit Hash
    des Inhalts).
  - `fortschreiben`: neue Version `n + 1` mit Vorgänger-Hash; erledigte Schritte müssen unverändert
    bleiben und werden vermerkt; Ids von Schritt-Tasks, die nicht erfolgreich abgeschlossen sind,
    werden nicht wieder verwendet.
  - `naechster` (nur aus Plan und Stand aus dem Event Store): laufenden Schritt fortsetzen, bei
    einem gescheiterten anhalten, sonst den ersten offenen mit erledigten Abhängigkeiten beginnen;
    ein erledigter Schritt wird nie gewählt. `fortschritt` (k von n), `unterschied` (für die Anzeige
    vor der Freigabe), `schicht` (Text der Plan-Schicht: Titel, Beschreibung, Kriterien, erwartete
    Dateien, Abhängigkeiten, erledigte Schritte).
- **Präzisierung gegenüber dem Plan (mit F-I5 bestätigt):** Eine
  Wiederholung erledigter Arbeit ist ein **neuer Schritt mit neuer Id** (im Unterschied für den
  Menschen sichtbar, eigene Freigabe) statt einer Markierung „wiederholen“ am erledigten Schritt;
  so gehört jeder Schritt genau einem Schritt-Task, und kein Task läuft zweimal.
- **Entscheidung (I-V3, Spezifikation I-V1):** Modul `proxy_tasks::work_plan`. Das System legt
  einen Arbeitsplan vor (`present_work_plan`, Ereignis `arbeitsplan.vorgelegt`, Freigabe mit
  Gegenstand `arbeitsplan:<sha256>`); ein Mensch erteilt **eine** Freigabe je Planversion
  (F-I1, kein Ablauf F-I2); Start-Ziehung des Workflow (`draw_workflow_start`) und je Schritt
  eine Ziehung für einen frischen System-Kind-Task `<workflow>.schritt-<id>` (`draw_step`), höchstens
  ein aktiver Schritt (F-I3); Abschlusswächter AB-1 (Schritt nur mit Nachweis `schritt` = bestandener
  Prüf-Task des Workflow, gezogen nach Schrittbeginn) und AB-2 (Workflow nur mit Nachweis
  `arbeitsplan`, alle Schritte erfolgreich; verbraucht die Freigabe). Planänderung nur nach
  Zurückziehen der alten Freigabe und ohne offenen Schritt-Task (F-I6). Prüf-Tasks bleiben Kinder
  des Workflow und ziehen aus dessen Prüfplan (W-1 bis W-7 unverändert, D-I3). Gemeinsame Teile
  aus `check_plan.rs` wiederverwendet (`fresh_system_child`, `approval_history`,
  `completion_evidence`, `task_event_rows`); W-7 unverändert.
- **Abweichungen von der Spezifikation (strenger, bei der Umsetzung festgelegt):**
  - Ereignis der Ziehung heißt `approval.plan_drawn` statt `approval.drawn`. Grund: `ready_approval`
    wertet `approval.drawn` als Freigabe eines Sandbox-Laufs (Harness `lauf_mit_freigabe`,
    `im_sandbox_ausfuehren`); mit eigenem Namen trägt eine Arbeitsplan-Ziehung nie einen
    Sandbox-Lauf, Builds laufen nur über Prüf-Tasks.
  - V-2 als „Workflow ohne Eltern-Task“ (oberste Ebene) statt „kein Schritt- oder Prüf-Task“.
  - V-6 verlangt zusätzlich, dass jeder erfolgreich abgeschlossene Schritt-Task unverändert und
    vermerkt im neuen Plan steht (nicht nur, dass Vermerke stimmen).
  - Gewöhnliche Übergänge nach `READY` sind auch für Schritt-Tasks gesperrt (Spezifikation 5.2
    nannte den Workflow).
  - Z-9 (keine zweite Ziehung desselben Schritts) ist zusätzliche Absicherung: Z-2 (frischer Task,
    keine frühere Ziehung) weist jeden solchen Fall vorher ab.
- **Tests:** `crates/proxy-plan/tests/plan.rs` (KI-2.1 bis KI-2.14, Fortschreiben, Lesen,
  Auswahl, Unterschied, Plan-Schicht, Fehlergrenze), `pruefung::tests` (Ids, Pfade, verbotene
  Zeichen), Architekturtest; Gegenproben M-79 bis M-96 erkannt. I-V3:
  `crates/proxy-tasks/tests/work_plan.rs` (ganzer Ablauf mit einer Freigabe, Planänderung mit neuer
  Freigabe, A-I1 bis A-I15, S-2, Z-7), Angriffsfälle in `docs/POLICY_ATTACK_CASES.md`. Gegenproben
  M-97 bis M-133: 34 von 37 erkannt (M-101, M-102 und M-119 erst nach zusätzlichen Tests). Nicht
  erkannt, weil ein anderer Wächter denselben Fall vorher abweist: M-114 (Z-5 „als erledigt
  vermerkt“: ein Vermerk verlangt den abgeschlossenen Task mit derselben Id, Z-2), M-118 (Z-9,
  hinter Z-2) und M-126 (AB-1, Eltern-Task laut Projektion; die Prüfung der Ziehung laut
  Ereignissen weist ab). Diese drei Prüfungen bleiben als zusätzliche Absicherung.
- **Entscheidung (I-V4, D-I5, D-I12):** PLAN-Zug in der Goose-Bridge (`src/planung.rs`, Befehl
  `planen`). Der Zug läuft am Workflow-Task der obersten Ebene; Goose bekommt nur lesende
  Werkzeuge: `proxy_index__*`, `proxy_knowledge__*`, `developer` nur mit `tree` (über
  `available_tools`) und die eingebaute Erweiterung `proxy_plan` mit `submit_plan` (wie
  `proxy_verify` im Prozess der Bridge, Dienst je Sitzung). Kein Broker, kein Sandbox-Lauf, keine
  Ziehung.
  - **Phasen-Invariante** in `abbildung::phasenregel`, nach den bisherigen Invarianten und **vor**
    jeder Regel: in `PLANNING` nur die Werkzeuge oben (Grund `invariant: phase PLAN is read-only …`),
    in `AWAITING_APPROVAL` und `NEEDS_REVIEW` keines (`… phase PLAN has ended …`), `submit_plan` in
    jedem anderen Zustand abgelehnt (`… only in phase PLAN`). Eine erlaubende Regel ändert daran
    nichts; die Richtlinie entscheidet für zugelassene Werkzeuge wie bisher.
  - **Einreichung:** `proxy_plan::pruefen` mit den Rollen der Profildatei; gibt es einen früheren
    Plan, `fortschreiben` mit dem Stand der Schritt-Tasks aus dem Event Store. Ein gültiger Plan
    wird in einer Transaktion mit `present_work_plan` vorgelegt (Freigabeanfrage,
    `AWAITING_APPROVAL`) und als `goose.plan_einreichung` (Ergebnis, Versuch, Hash, Version,
    Vorgänger, Freigabe) festgehalten; danach ist der Zug für Werkzeuge beendet. Ein ungültiger
    Plan liefert die Fehlerliste (`ort: text`) als Werkzeugantwort und wird mit Hash der Eingabe
    festgehalten. Die vierte ungültige Einreichung (höchstens 3 erlaubt, [Annahme] aus dem Plan)
    setzt den Task nach `NEEDS_REVIEW`; ein Mensch entscheidet.
  - **Prüfungen vor dem ersten Modellaufruf** (`zug::Zugart::Plan`): Sitzung und Arbeitsordner wie
    beim Ausführungszug, Task ohne Eltern-Task, Zustand `CREATED`, `ANALYZING` oder `PLANNING`,
    keine offene oder erteilte Arbeitsplan-Freigabe (erst zurückziehen). Der Zug führt den Task als
    System nach `PLANNING`. Umgekehrt lehnt der Ausführungszug (`zug`) einen Workflow-Task mit
    Arbeitsplan ab (Ausführung nur schrittweise, I-V6).
  - Gemeinsamer Zugkern `zug::goose_zug` für Ausführungs- und PLAN-Zug (keine zweite Kopie der
    Goose-Anbindung); Prüfung durch den Broker nur, wenn der Zug einen Broker hat.
  - Das Modell kann nichts freigeben: kein Werkzeug dafür, `decide` bleibt dem User vorbehalten,
    Plantext ist nur Daten (KI-4.8).
- **Abweichungen vom Plan (I-V4):**
  - Der Befehl `planen` ist schon mit I-V4 entstanden (Plan: I-V5), weil KI-4.7 und die Zugtests
    ihn als Weg in den PLAN-Zug brauchen; die übrigen Befehle bleiben bei I-V5.
  - Kein Hinweis der Plan-Schicht in `kontext.rs`: Die Anweisung für die PLAN-Phase steht in der
    Zugnachricht (`[proxy plan] Phase PLAN …`, mit Hinweis auf eine Vorversion); die Plan-Schicht
    der Context Engine füllt I-V6.
  - Die Phasen-Invariante sperrt zusätzlich alle Werkzeuge in `AWAITING_APPROVAL` und
    `NEEDS_REVIEW` (Plan: nur „nach gültiger Einreichung gesperrt“). So greift die Sperre auch
    im Inspector und nicht nur im Dienst.
  - Der PLAN-Zug nimmt einen Task auch in `CREATED` oder `ANALYZING` an und führt ihn nach
    `PLANNING` (Plan: Task in `PLANNING`); eine offene oder erteilte Freigabe muss vorher
    zurückgezogen sein.
  - Die [Annahme] aus D-I5 ist bestätigt: Goose bietet `developer` mit `available_tools` nur `tree`
    an (KI-4.1, genaue Werkzeugliste). Ein Goose-Patch ist nicht nötig (D-I12); P-A, P-B und P-C
    unverändert.
- **Tests (I-V4):** `goose-bridge/crates/proxy-goose-bridge/tests/planung.rs` mit Skript-Server, kein
  Modell: KI-4.1 und KI-4.2 (genaue Werkzeugliste, gültige Einreichung), KI-4.3 (Fehlerliste, zweite
  Einreichung gültig), KI-4.4 zweifach (Inspector: `write`, `edit`, `developer__write`,
  `proxy_verify__build` in `PLANNING` trotz erlaubender Regel abgelehnt; im Zug: `write`, `edit`,
  `proxy_verify__build`, `shell` nicht angeboten und nicht erlaubt, Datei unverändert), KI-4.5 bis KI-4.9 und eine neue Version
  nach Ablehnung (Version 2 mit Vorgänger-Hash). Angriffsfälle AW-1 bis AW-5 in
  `docs/POLICY_ATTACK_CASES.md`. Gegenproben M-134 bis M-150: 15 von 17 erkannt (M-146 erst mit
  einer kompilierbaren Mutation). Nicht erkannt, weil eine andere Prüfung denselben Fall vorher
  abweist: M-147 (Sperre im Dienst nach der Vorlage; die Phasen-Invariante lehnt im Zustand
  `AWAITING_APPROVAL` jeden Aufruf schon im Inspector ab) und M-148 (Zustandsprüfung `PLANNING`
  im Dienst; dahinter Phasen-Invariante und V-2 in `present_work_plan`). Beide bleiben als
  zusätzliche Absicherung.
- **Entscheidung (I-V5, D-I8):** Befehle für den Menschen in `proxy-goose`; die Logik steht in
  `src/arbeitsplan.rs` und wird vom PLAN-Zug mitbenutzt (Prüfen und Fortschreiben, Vorlage, Stand
  der Schritt-Tasks), die Befehle in `src/cli/aufgaben.rs`.
  - `aufgabe anlegen`: Workflow-Task (`Principal::User`) und Auftrag als `goose.auftrag` (Text,
    SHA-256, Zeichen, Name) in **einer** Transaktion. Der PLAN-Zug nimmt den Auftrag aus dem Event
    Store; `--auftrag` gilt nur für Tasks ohne gespeicherten Auftrag (nie beide Quellen).
  - Dateien (Auftrag, Plan) liest `proxy_sandbox::ablage::geschuetzt_lesen` wie Regeln und Profile:
    kein Link oder Reparse Point, nur für den eigenen Benutzer beschreibbar, Größe begrenzt
    (Auftrag 16 KiB, Plandatei 256 KiB, kanonisch weiter 64 KiB), UTF-8. Ein Plan kommt nie aus
    einem Argument.
  - `arbeitsplan freigeben`, `ablehnen`, `zurueckziehen`: nur mit `--von` (Pflicht) und dem Hash
    des zuletzt vorgelegten Plans; freigeben nur `PENDING` in `AWAITING_APPROVAL`, nur einmal;
    ablehnen nur `PENDING`; zurückziehen `PENDING` oder `GRANTED`. Danach führt das System einen
    wartenden Workflow nach `PLANNING` zurück und hält Art, Name und Grund als
    `goose.arbeitsplan_ruecknahme` fest (eine Transaktion). Der nächste PLAN-Zug nennt die
    Rücknahme und den Grund als Daten (jede Zeile mit `| `).
  - `aufgabe zeigen` und `arbeitsplan zeigen` lesen nur aus dem Event Store (Fortschritt und
    nächster Schritt mit `proxy_plan::fortschritt`/`naechster`; Unterschied mit
    `proxy_plan::unterschied`; kanonische Form zum Nachrechnen des Hash).
  - `arbeitsplan vorlegen` (D-I8): ein Plan des Menschen durchläuft dieselben Prüfungen wie im
    PLAN-Zug (`zug::Zugart::Plan`, `proxy_plan::pruefen` mit den Rollen der Profildatei,
    Fortschreiben); `goose.plan_einreichung` mit `quelle` = `mensch` und `von`.
- **Abweichungen vom Plan (I-V5):**
  - `--von` ist für alle drei Entscheidungen Pflicht (Plan: KI-5.4 „Freigabe ohne `--von`“);
    anders als beim Prüfplan (`plan freigeben`) gibt es keinen Rückgriff auf `USERNAME`/`USER`.
    `aufgabe anlegen` und `arbeitsplan vorlegen` behalten den Rückgriff.
  - Auftrag nach den Regeln für mehrzeilige Plantexte (`proxy_plan::text_fehler`, dafür öffentlich
    gemacht): `\t` ist erlaubt (Plan: „keine Steuerzeichen außer Zeilenumbruch“), dafür auch
    Bidi-Steuerung und Null-Breite verboten; `\r\n` wird `\n`, ein Byte-Order-Mark am Anfang
    entfällt (Windows), Leerraum am Ende entfällt.
  - Der Grund einer Rücknahme steht in einem eigenen Ereignis der Bridge, nicht in `decide`
    (`proxy-tasks` unverändert). Entscheidung und Rückführung sind zwei Transaktionen; bricht der
    Befehl dazwischen ab, holt derselbe Befehl die Rückführung nach (`"nachgeholt": true`), ohne
    zweite Entscheidung.
  - Zurückziehen bei laufendem Workflow ändert dessen Zustand nicht (ohne erteilte Freigabe zieht er
    keinen Schritt mehr); ebenso hat ein Workflow in `NEEDS_REVIEW` nach zu vielen ungültigen
    Plänen noch keinen Befehl zurück nach `PLANNING`. Beides kommt mit `arbeitsplan neu` (I-V7).
  - KI-5.3 simuliert die Schritte über die Bibliothek; die Ausführung bringt I-V6.
- **Tests (I-V5):** `goose-bridge/crates/proxy-goose-bridge/tests/cli_arbeitsplan.rs` mit
  Skript-Server, kein Modell: KI-5.1 bis KI-5.6 (davon KI-5.3 zweifach mit gescheitertem Schritt),
  Auftrag aus genau einer Quelle, Zurückziehen nach `PLANNING`, Plan aus Datei vom Menschen,
  nachgeholte Rückführung, Freigabe nur für wartenden Workflow. Angriffsfälle AM-1 bis AM-9 in
  `docs/POLICY_ATTACK_CASES.md`. Gegenproben M-151 bis M-168: 17 von 18 erkannt. Nicht erkannt:
  M-164 (Prüfungen `zug::Zugart::Plan` vor einer Vorlage durch den Menschen), weil V-2 und V-5 in
  `present_work_plan` dieselben Fälle abweisen; die Prüfung bleibt, damit der Weg des Menschen
  dieselben Fehler früher und gleich meldet wie der PLAN-Zug.
- **Entscheidung (I-V6, D-I3, D-I6, D-I7):** Befehl `proxy-goose schritt --task <workflow>`
  (`src/ablauf.rs`), höchstens ein Zug je Aufruf, Zustand nur aus dem Event Store:
  - `ablauf::lage` entscheidet ohne Änderung: Workflow abgeschlossen (nur Meldung), fertig (alle
    Schritte erledigt → Abschluss), gescheiterter Schritt (Workflow `RUNNING` → `BLOCKED`) oder
    Zug (`naechster`: `Beginnen` oder `Fortsetzen`). Ein Zug nur mit freigegebenem, nicht
    verbrauchtem und nicht abgelaufenem Prüfplan des Workflow (`prueflauf::freigegebener_plan`)
    für genau den angegebenen Arbeitsordner; sonst Fehler mit Hinweis auf `plan vorlegen` und
    `plan freigeben` (D-I3: ein Mensch legt einen neuen Prüfplan vor).
  - Ziehung 0 (`draw_workflow_start`) und `RUNNING` in einer Transaktion. Schritt-Task
    `<workflow>.schritt-<id>` mit den Abhängigkeiten des Plans (`TaskManager::create`), dann in
    einer Transaktion `CREATED` → `ANALYZING` → `PLANNING` → `AWAITING_APPROVAL`, `draw_step`,
    `RUNNING`. Ein Schritt in `CREATED` bis `RUNNING` wird fortgesetzt (fehlende Übergänge
    nachgeholt, keine zweite Ziehung).
  - D-I7: je Schritt-Task genau eine aktive, mit ihm verknüpfte Goose-Sitzung (Rolle aus dem Plan,
    `Bridge::sitzung_anmelden`); beim Fortsetzen dieselbe. Mehrere verknüpfte Sitzungen oder ein
    anderes Projekt: Fehler, ein Mensch entscheidet.
  - Zugart `Schritt` (`zug::zustand_pruefen`): Schritt-Task `RUNNING`, aus einem Arbeitsplan
    gezogen, Kind seines Workflow, Workflow `RUNNING`. Der Ausführungszug (`zug`) lehnt
    Schritt-Tasks ab (Hinweis auf `schritt`), wie schon Workflow-Tasks mit Arbeitsplan (I-V4).
  - Prüfplan-Inhaber (`pruefung::inhaber`, Nachtrag in ADR-019): Ein Schritt-Task baut mit dem
    Prüfplan seines Workflow; Prüf-Tasks, Kontingent, IK-2 und Lagemeldung am Workflow,
    Entscheidungen des Gate, `NOT_VERIFIED` und Artefakte am Schritt-Task. Als bestanden zählt
    nur ein Lauf, der nach dem letzten Übergang des Schritt-Task nach `RUNNING` gezogen wurde
    (AB-1).
  - Abschluss nur durch den Proxy: nach `PASS` des Gate im Zug (Ereignis `goose.stop_gate` des
    Schritt-Task) und Schritt-Task noch `RUNNING` in einer Transaktion `goose.schritt_abweichung`
    (falls nötig), `VALIDATING`, `COMPLETED` oder `COMPLETED_WITH_WARNINGS` mit `schritt` je
    Prüf-Task und `pruefplan` je Rezept. Nach dem letzten Schritt Workflow `VALIDATING` →
    `COMPLETED` mit `arbeitsplan` (Hash) und den `pruefplan`-Nachweisen des zuletzt
    abgeschlossenen Schritts (AB-2 verbraucht die Freigabe); Warnungen der Schritte werden zu
    Warnungen des Workflow (`<schritt-task>: <warnung>`, `COMPLETED_WITH_WARNINGS`).
  - D-I6: geschriebene Pfade des Schritt-Task (von der Richtlinie ganz erlaubte Schreibaufrufe,
    Kategorie `write`, wie für die Dateien-Schicht) relativ zum Arbeitsordner gegen `dateien` (unter Windows ohne Unterschied der
    Groß-/Kleinschreibung); Abweichung als Warnung, keine Sperre.
  - Plan-Schicht (`proxy_context::PlanSchritt` über `Zugquellen::plan`): „step k of n“, Titel,
    Beschreibung, Kriterien, erwartete Dateien, erledigte Schritte mit Titel und Kurzform des
    Nachweises; zu Zugbeginn und nach jeder Verdichtung neu eingespielt (H-V4, H-V7), Budget wie
    in 4.H. Die Nachricht an das Modell (`[proxy step]`) sagt, dass Text keinen Schritt
    abschließt.
  - Scheitert ein Schritt (`NOT_VERIFIED`, `FAILED`, `CANCELLED`), hält derselbe Aufruf den
    Workflow an (`RUNNING` → `BLOCKED`); ein späterer Aufruf ebenso, falls der erste abbrach.
  - Die Befehlszeile startet den Broker nur, wenn `lage` einen Zug ergibt; sonst `KeinBroker`.
- **Abweichungen vom Plan (I-V6):**
  - `proxy_plan::schicht_mit` neu (Kurzform des Nachweises je erledigtem Schritt, Plan: „nur mit
    Titel und Nachweis-Kurzform“); `schicht` ruft es ohne Nachweis auf. `proxy-context` und
    `PlanSchritt` unverändert (Titel, Kriterien und erledigte Schritte stehen im Text).
  - Ort der Inhaber-Logik: `pruefung.rs` (Plan: `pruefung.rs`/`stopgate.rs`); `stopgate.rs`
    unverändert, weil das Gate dort nur `Dienst::tor_in` ruft.
  - Anlegen und Ziehen des Schritt-Task sind zwei Transaktionen (`TaskManager::create` hat keine
    Variante in `TaskTx` mit Eltern und Abhängigkeiten, `proxy-tasks` bleibt unverändert). Bricht
    der Aufruf dazwischen ab, setzt der nächste beim angelegten Task fort.
  - Ohne `dateien` im Schritt gibt es keine Erwartung und keine Abweichung (Format 1 erlaubt eine
    leere Liste).
  - KI-6.2 zählt die Anfrage der Verdichtung selbst nicht (Goose fasst dort ohne Plan-Schicht
    zusammen); geprüft werden die Anfragen davor und danach.
  - KI-6.7 deckt eine aktive und eine gescheiterte Abhängigkeit ab (gescheitert: Workflow
    angehalten, kein Zug des abhängigen Schritts).
  - KI-6.6 „verbrauchter Prüfplan“ mit Kontingent 1 und einem Fehler im Quelltext: der Schritt
    endet `NOT_VERIFIED`, der Workflow `BLOCKED`.
- **Tests (I-V6):** `goose-bridge/crates/proxy-goose-bridge/tests/ablauf.rs` über
  `cli::run_mit` mit Skript-Server (kein Modell) und Testbroker: KI-6.1 bis KI-6.10 (KI-6.6
  zweifach: ohne, abgelaufener und fremder Prüfplan; verbrauchter Prüfplan), dazu
  `angehaltener_schritt_wird_nicht_fortgesetzt` (Schritt-Task `BLOCKED`: kein Zug), dazu
  `proxy-plan` `plan_schicht_mit_nachweis_der_erledigten_schritte`. Angriffsfälle AS-1 bis AS-9
  in `docs/POLICY_ATTACK_CASES.md`. Gegenproben M-169 bis M-195: 23 von 27 erkannt (M-183
  erst mit dem Test zum angehaltenen Schritt, der dafür hinzukam). Nicht erkannt, weil eine
  andere Prüfung denselben Fall vorher abweist; alle bleiben als zusätzliche Absicherung:
  M-184 (Zweig „Abhängigkeit offen“ in `lage`: für einen gültigen, kreisfreien Plan liefert
  `naechster` ihn nie, solange kein Schritt aktiv oder gescheitert ist; dahinter der Wächter
  `depends_on` für `RUNNING`), M-190 (Workflow `RUNNING` in der Zugart `Schritt`: `lage` und der
  Start führen ihn vorher dorthin, Z-7 in `draw_step`), M-191 (Schritt-Task Kind des Workflow:
  Z-2 und Z-5 in `draw_step`),
  M-192 (Arbeitsordner des Prüfplans des Inhabers in `sitzung_pruefen_als`: `lage` prüft ihn
  vorher).
- **Entscheidung (I-V7, D-I8, F-I5, F-I6):** Planänderung in `src/planaenderung.rs`
  (`planaenderung::aendern`), ausgelöst von einem Menschen (`proxy-goose arbeitsplan neu --von
  --grund`) oder vom Modell im Schritt-Zug (Werkzeug `proxy_plan__request_replan`, Argument
  `reason`):
  - Zulässig für einen Workflow-Task ohne Eltern-Task in `RUNNING`, `READY`, `BLOCKED` oder
    `NEEDS_REVIEW` (auch ohne Plan); in `AWAITING_APPROVAL` verweist der Befehl auf `arbeitsplan
    ablehnen`/`zurueckziehen`, in `PLANNING` auf `planen`. Für das Modell nur aus dem laufenden
    Schritt: Schritt-Task `RUNNING` und aus dem Plan gezogen, Workflow `RUNNING`, Freigabe
    erteilt. Grund Pflicht (Regeln für mehrzeilige Plantexte, höchstens 2.000 Zeichen).
  - Erst die Freigabe zurückziehen (`cancel_approval`; Mensch mit Namen, für das Modell das
    System): ab hier keine Ziehung mehr. Dann in einer Transaktion jeden offenen Schritt-Task →
    `CANCELLED` (F-I6, V-6), Workflow `RUNNING`/`READY` → `BLOCKED` → `PLANNING` (aus `BLOCKED`
    und `NEEDS_REVIEW` direkt) und Ereignis `goose.planaenderung` (Quelle, Name oder Sitzung,
    Aufruf und Schritt, Grund, Version, Hash, Freigabe vorher, abgebrochene Tasks, `nachgeholt`).
  - Im Schritt-Zug hat `proxy_plan` nur `request_replan` (`planung::erweiterung_schritt`, Dienst
    nur für die Sitzung und den Schritt dieses Zuges, höchstens eine Änderung je Zug); im PLAN-Zug
    gibt es das Werkzeug nicht, und `submit_plan` gibt es im Schritt-Zug nicht. Phasen-Invariante:
    `request_replan` nur in `RUNNING`. Nach der Änderung ist der Schritt-Task `CANCELLED`; jeder
    weitere Werkzeugaufruf im Zug wird abgelehnt, das Stop-Gate greift nicht (kein `RUNNING`).
    `schritt` meldet die Änderung (`planaenderung`, `meldung`) ohne Fehler.
  - Der nächste PLAN-Zug zeigt den Grund der Änderung (statt einer Rücknahme) und die vorige
    Version als Daten: Ziel und je Schritt das kanonische JSON mit Stand `[done]`, `[used]` oder
    `[open]`. Die neue Version schreibt `proxy_plan::fortschreiben` fort (erledigte Schritte
    unverändert und vermerkt, Ids abgebrochener Schritte gesperrt); sie braucht eine neue
    Freigabe. Danach startet `schritt` den Workflow mit einer neuen Ziehung 0 und setzt beim
    ersten offenen Schritt fort.
  - `aufgabe zeigen` nennt den Grund der Planänderung, die die laufende PLAN-Phase auslöste
    (`planaenderung`; nach der nächsten Vorlage nicht mehr).
- **Abweichungen vom Plan (I-V7):**
  - Der laufende Schritt endet direkt `CANCELLED` (Plan: „laufender Schritt `BLOCKED`“), wie es
    die freigegebene Spezifikation verlangt (F-I6, V-6: jeder Schritt-Task final, bevor eine neue
    Version vorgelegt wird). „Nicht begonnene Schritt-Tasks“ gibt es nicht: Ein Schritt-Task
    entsteht erst beim Beginn des Schritts.
  - Zwei Transaktionen (Freigabe zurückziehen, dann der Rest): `TaskTx` hat kein
    `cancel_approval`, `proxy-tasks` bleibt unverändert. Bricht der Prozess dazwischen ab, zieht
    der Workflow keinen Schritt mehr; `arbeitsplan neu` holt den Rest nach (`nachgeholt`, die
    Freigabe wird nicht ein zweites Mal angefasst). Ebenso nach `arbeitsplan zurueckziehen` an
    einem laufenden Workflow und für einen Workflow in `NEEDS_REVIEW`; das schließt die beiden
    offenen Punkte aus I-V5.
  - „Erledigte Schritte übernimmt der Proxy mit Task und Inhalts-Hash“: Die neue Version muss die
    erledigten Schritte unverändert enthalten, der Proxy vermerkt sie (`fortschreiben` wie seit
    I-V2); damit das Modell sie genau übernehmen kann, zeigt der PLAN-Zug sie als kanonisches
    JSON. Die vorige Version steht auch nach einer Ablehnung oder Rücknahme in der Nachricht.
    [Annahme] Die Größe dieser Nachricht (höchstens etwa ein Plan, 64 KiB) ist nicht gemessen
    (Tokenmessung offen).
  - KI-7.5 prüft die Start-Ziehung aus der Freigabe von Version 1 vor und nach der Freigabe von
    Version 2 über die Bibliothek; die Schritt-Ziehung aus einer alten Freigabe deckt
    `proxy-tasks` `planaenderung_mit_neuer_freigabe` (I-V3) ab.
  - Argument des Werkzeugs heißt `reason` (englische Werkzeugschnittstelle wie `plan`); `--von` ist
    wie bei den Entscheidungen aus I-V5 Pflicht.
- **Tests (I-V7):** `goose-bridge/crates/proxy-goose-bridge/tests/planaenderung.rs` über
  `cli::run_mit` mit Skript-Server (kein Modell) und Testbroker: KI-7.1 bis KI-7.3 und KI-7.5
  (Änderung nach Schritt 2 durch den Menschen bis zum Abschluss mit Version 2), KI-7.4 (geänderter
  erledigter Schritt, wieder verwendete Id), KI-7.6 (`request_replan` im PLAN-Zug, ohne Grund,
  Grund kein Text; Phasen-Invariante), Planänderung durch das Modell bis zum Abschluss mit Version
  2 (Nachricht des PLAN-Zuges mit Grund und Stand, ungültige Einreichung), zulässige Zustände und
  Nachholen nach `zurueckziehen`. Die Hilfen der Schritt-Tests liegen gemeinsam in
  `tests/gemeinsam/ablaufhilfe.rs`. Angriffsfälle AN-1 bis AN-9 in
  `docs/POLICY_ATTACK_CASES.md`. Gegenproben M-196 bis M-221: 21 von 26 erkannt (M-220 erst, nachdem der
  Test die genaue Meldung `--grund is required` prüft; vorher traf die Prüfung auch den Hinweis
  der Ablehnung in `AWAITING_APPROVAL`). Nicht erkannt, weil eine andere Prüfung denselben Fall
  vorher abweist; alle bleiben als zusätzliche Absicherung: M-198 (Schritt-Task `RUNNING` und
  gezogen in `aendern` für das Modell: die Phasen-Invariante lässt `request_replan` nur bei
  laufendem Task der Sitzung zu, der Dienst ist nur für die Sitzung des laufenden Schritts
  eingetragen), M-205 (Workflow `RUNNING` und offene Freigabe für das Modell: ein laufender
  Schritt setzt beides voraus, Z-7 in `draw_step`), M-206 (Task der Sitzung gleich dem
  Schritt-Task im `Schrittdienst`: Eintrag je Sitzung), M-207 (nur eine Planänderung je Zug:
  nach der ersten ist der Schritt-Task `CANCELLED`, die Phasen-Invariante sperrt den zweiten
  Aufruf, dahinter die Zustandsprüfung in `aendern`). M-217 (Zugfehler trotz Planänderung kein
  Fehler des Befehls) ist mit dem Skript-Server nicht auslösbar: Goose meldet Fehler des Anbieters
  als Nachricht und beendet den Zug (`error_outcome` in `oi-kit-agent/src/inference.rs`), ein
  Fehler im Ereignisstrom selbst entsteht im Test nicht; derselbe Zweig ist auch in `zug.rs` und
  `planung.rs` ohne Test.
- **Entscheidung (I-V8, D-I9):** Keine doppelte Ausführung, ohne Testhaken im Produktionscode
  (ADR-014):
  - `schritt` entscheidet nur aus dem Event Store (`ablauf::lage`), neu als Erstes: Die Projektion
    der Tasks, Abhängigkeiten und Freigaben muss dem entsprechen, was die Ereignisse ergeben
    (`TaskManager::projection_matches_events`, dieselbe Prüfung wie `proxy-goose pruefen`). Sonst
    endet der Aufruf ohne Zug, Ereignis und Zustandswechsel mit `ablauf::PROJEKTION_ABWEICHEND`
    (Plan AW-15, KI-8.3). Die Hash-Kette prüft `lage` nicht (weiter `proxy-goose pruefen`): Wer die
    Datei schreiben kann, kann auch eine gültige Kette schreiben; davor schützt R-2.
  - Absturzfenster: Ziehung 0 und `RUNNING` des Workflow sowie Ziehung und `RUNNING` eines
    Schritts sind je eine Transaktion (seit I-V6). Nach einem Abbruch setzt der nächste Aufruf
    fort: Schritt-Task angelegt, nicht gezogen → genau eine Ziehung; Schritt `RUNNING` mit oder
    ohne Sitzung, auch mit begonnener Arbeit → Zug in der verknüpften Sitzung, keine Ziehung;
    Stop-Gate bestanden, Schritt nicht abgeschlossen → abgeschlossen wird nur nach dem Gate des
    eigenen Zuges, ein bestandener Lauf zum selben Dateistand gilt dort ohne neue Ziehung aus dem
    Prüfplan; alle Schritte erledigt, Workflow offen → Abschluss ohne Zug und ohne Broker;
    Workflow abgeschlossen → Meldung, nichts geschieht (KI-8.2). Zwischen dem Anlegen der
    Goose-Sitzung und ihrer Verknüpfung bleibt bei einem Abbruch höchstens eine nicht verknüpfte
    Goose-Sitzung (alle ihre Werkzeugaufrufe werden abgelehnt); der nächste Aufruf legt eine neue
    an.
  - Wie unterbrochene Arbeit zu bewerten ist (die Datei eines abgebrochenen Zuges bleibt und gilt
    im nächsten Zug als vorhanden), die Wiederaufnahme der Goose-Sitzung über ihren Verlauf
    hinaus, Memory und die Gruppe-E-Messung bleiben in 4.J (D-I9).
- **Abweichungen vom Plan (I-V8):**
  - Der externe Killer trifft nur von außen sichtbare Stellen: Das Programm `proxy-goose` läuft
    als eigener Prozess ohne Broker und wird hart beendet (`Child::kill`), während der
    Skript-Server eine Antwort zurückhält: im ersten Modellaufruf eines Schritts (nach Ziehung,
    `RUNNING` und Sitzung) und mitten im Zug nach einer geschriebenen Datei. Die übrigen Fenster
    (zwischen Anlegen und Ziehung, zwischen Gate-PASS und Abschluss, zwischen letztem Schritt und
    Workflow-Abschluss) bildet der Test mit denselben Aufrufen der Task Engine nach wie das
    Programm, so wie ADR-014 exakte Stellen im Modell nachweist. Das Fenster „zwischen Ziehung
    und `RUNNING`“ gibt es nicht (eine Transaktion).
  - Der Abgleich vergleicht die ganze Projektion (alle Tasks und Freigaben), nicht nur die des
    Workflow: Eine Abweichung irgendwo hält jeden Schritt-Zug im Event Store an (fail closed).
    [Annahme] Der Aufwand (alle Ereignisse je Aufruf neu abspielen) ist gegenüber einem Modellzug
    klein; nicht gemessen.
  - Ein Abbruch zwischen den beiden Transaktionen von `planaenderung::aendern` ist seit I-V7
    abgedeckt (`neu_nach_zurueckziehen_holt_die_rueckfuehrung_nach`).
- **Tests (I-V8):** `goose-bridge/crates/proxy-goose-bridge/tests/ablauf_abbruch.rs` (Skript-Server,
  kein Modell; fortgesetzt wird im Prozess mit dem Testbroker): `ki_8_1_und_8_2_abbruch_des_prozesses`
  (externer Killer zweimal, danach KI-8.2 im Prozess und als eigener Prozess),
  `ki_8_1_schritt_angelegt_nicht_gezogen`, `ki_8_1_gate_bestanden_nicht_abgeschlossen` (auch: ein
  Zug ohne eigenes Gate schließt trotz des alten PASS nicht ab),
  `ki_8_1_schritte_erledigt_workflow_offen` (Abschluss durch den eigenen Prozess ohne Broker),
  `ki_8_3_manipulierte_projektion` (Schritt in der Projektion wieder `RUNNING`: kein Zug, kein
  Ereignis, kein Modellaufruf, auch nicht als eigener Prozess, `pruefen` mit Exit 4; mit
  richtiger Projektion läuft Schritt 2). Nach jedem Fall Hash-Kette und Projektion geprüft. Der
  Killer nutzt `Child::kill` wie der bestehende Absturztest des Event Store und läuft auf Linux,
  macOS und Windows. Angriffsfälle AD-1 bis AD-6 in `docs/POLICY_ATTACK_CASES.md`. Gegenproben
  M-222 bis M-228 (Abgleich, altes Gate-PASS, Abschluss ohne Zug, Anlegen, Sitzung, Ziehung,
  Fortsetzen eines angelegten Schritts): 7 von 7 erkannt.
- **Befund und Behebung (I-V8, Windows-CI):** In den CI-Läufen von 9ab3222 und 8d92ce7 brach der
  eigene Prozess `proxy-goose` unter Windows im ersten Modellaufruf mit einem Stapelüberlauf ab
  („thread 'main' has overflowed its stack“, Exit 0xc00000fd), bevor der Killer ihn traf
  (`ki_8_1_und_8_2_abbruch_des_prozesses`, Job `goose-bridge (windows-2025)`). Ursache: Der
  Hauptthread hat unter Windows 1 MiB Stapel, `RUST_MIN_STACK` der CI gilt nur für neu gestartete
  Threads, und Goose baut tiefe async-Stapel. Bis dahin lief kein Test einen Goose-Zug im eigenen
  Prozess; die übrigen Tests rufen `cli::run_mit` in einem Testthread auf. Behebung in
  `src/main.rs`: Die Umgebung für Goose wird weiter zuerst im Hauptthread gesetzt, solange nur er
  läuft; danach läuft `cli::run_mit` in einem Arbeitsthread mit 8 MiB Stapel (wie
  `RUST_MIN_STACK` der Goose-CI). Exit-Codes bleiben, eine Panik ergibt wie bisher 101.
  Gegenprobe unter Linux mit `ulimit -s 1024` (1 MiB Hauptstapel): Der alte Stand bricht mit
  demselben Überlauf ab, der neue besteht. [Annahme] Ob ein Release-Build unter Windows mit
  1 MiB ausgekommen wäre, ist nicht geprüft; Aufrufe von `zug` oder `schritt` als eigener Prozess
  unter Windows vor diesem Stand können ebenso abbrechen.
- **Entscheidung (I-V9):** End-to-End-Test des Arbeitsplans mit echtem Broker und GCC
  (`goose-bridge/crates/proxy-goose-bridge/tests/e2e_arbeitsplan.rs`, nur Windows, `--ignored`, im
  CI-Job `gcc einzelschritte` mit eigener Broker-Konfiguration und frischem Journal). Die Befehle
  laufen wie im Programm (`cli::run_mit`), `schritt` startet den Broker über den Launcher; Modell
  ist der Skript-Server (kein Modell). Menschliche Entscheidungen über die Befehlszeile mit
  `--von`. Ablauf: Auftrag (`aufgabe anlegen`) → PLAN-Zug mit Schreibversuch und Einreichung →
  Freigabe → Prüfplan → Schritt 1 mit Bau-FAIL im Container und Korrektur → Gate PASS →
  Planänderung (`arbeitsplan neu`) und Version 2 ohne Freigabe: kein Zug → Freigabe → Schritt 2 →
  Workflow `COMPLETED` → Hash-Kette und Projektion (Kennungen `PLAN-00` bis `PLAN-ENDE`).
- **Abweichungen vom Plan (I-V9):**
  - E2E-2: `write` erreicht im PLAN-Zug den Inspector nicht. Das Werkzeug wird dort gar nicht
    angeboten (D-I5, `available_tools`), Goose weist den Aufruf ab („Tool 'write' was not
    available in this request“), bevor er ausgeführt oder geprüft wird. Der Test prüft das, die
    unveränderte Datei und dass keine Entscheidung `write` erlaubt. Die Phasen-Invariante des
    Inspector als zweite Linie belegt `tests/planung.rs` (KI-4.4, echter Inspector mit Richtlinie).
  - E2E-3 prüft „Planänderung ohne Freigabe bleibt stehen“ an Version 2 nach einer Änderung
    durch den Menschen (kein Zug, keine Ziehung, kein Broker-Start), danach geht es mit der
    Freigabe weiter; der Ablauf ist ein Test mit Kennungen wie `e2e_zug.rs`.
  - Den Ablauf habe ich vor dem ersten CI-Lauf unter Linux mit dem Testbroker durchgespielt (Datei
    nur vorübergehend, nicht im Repository); maßgeblich ist der Lauf in der Windows-CI.
  - Die Angriffsszenarien des Plans (Abschnitt 8.2, AW-1 bis AW-18) stehen mit ihren Tests in
    `docs/POLICY_ATTACK_CASES.md`, Abschnitt „Angriffsszenarien des Plans 4.I“. Die Fälle AW-1
    bis AW-5 im Abschnitt „PLAN-Zug (I-V4)“ sind eigene Fälle dieses Abschnitts, nicht die
    gleichnamigen des Plans.
- **Folgen:** Keine neue externe Abhängigkeit (`proxy-tasks` hängt neu von `proxy-plan` ab, die
  Bridge mit I-V4 ebenso). `proxy-policy`, `proxy-store` und Broker durch I-V2 bis I-V9
  unverändert, `proxy-tasks` durch I-V4 bis I-V9 unverändert (I-V5 macht nur
  `proxy_plan::text_fehler` öffentlich, I-V6 ergänzt `proxy_plan::schicht_mit`),
  `proxy-sandbox` und `proxy-context` durch I-V6 bis I-V9 unverändert, die Kern-Crates durch I-V7
  bis I-V9 gar nicht, `.github` nur mit dem neuen Testaufruf aus I-V9, Goose-Patches unverändert; bestehende Freigaben,
  Prüfpläne, Ziehungen und Ausführungszüge ohne Arbeitsplan verhalten sich wie bisher.
- **Nachtrag (AP 4.I-b, ADR-025):** Optionales Planfeld `parallel` (K, 1 bis 4) in Format 1; es
  steht nur in der vollständigen Form, wenn es angegeben ist, Pläne ohne das Feld behalten ihren
  Hash. Z-8 wird zu Z-8' (höchstens K gezogene, nicht finale Schritt-Tasks; bei K = 1 wörtlich
  Z-8, Meldung unverändert); alle anderen Wächter (V-1 bis V-6, S-1 bis S-4, Z-1 bis Z-7, Z-9,
  Z-10, AB-1, AB-2) bleiben. `proxy_plan::bereite` ergänzt `naechster`. `proxy-goose schritt`
  arbeitet bei K > 1 als Koordinator (Runden, Arbeitskopien, Übernahme); bei K = 1 verhalten sich
  Ablauf, Ausgabe und Tests wie in 4.I-a (F-P8). Planänderung (I-V7) und Fortsetzen (I-V8) gelten
  je Strang; eine Planänderung aus einem Strang bricht zusätzlich die anderen Züge der Runde ab.

## ADR-025: Parallele Stränge, Workspace Manager und Koordinator (AP 4.I-b)

- **Status:** Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md` mit F-P1 bis F-P10 (darin die Änderungen
  am Sicherheits- und Freigabemodell S-A, S-B, S-C) freigegeben am 16.12.2026, 16:49 (Karte „Wie
  empfohlen freigeben“). Reihenfolge (F-P1): I-V10 Nebenläufigkeit in einem Prozess, I-V11
  Workspace Manager, I-V12 Koordinator, I-V13 Nachweis. Umgesetzt: I-V10, I-V11, I-V12, I-V13. **4.I-b abgenommen am 21.12.2026, 17:56** (Karte „Abnehmen wie vorgelegt“, einschließlich der Stufe der Rolle ohne Entscheider in Runden; CI-Lauf 50837392643 zu `eb5449a` 12/12 PASS). Kein
  Goose-Patch (F-P9).
- **Kontext:** 4.I-a führt die Schritte eines Arbeitsplans nacheinander aus (ADR-024, Z-8). 4.I-b
  soll unabhängige Schritte gleichzeitig ausführen, jeden in einer eigenen Goose-Sitzung und einer
  eigenen Arbeitskopie. Die Bestandsaufnahme der Spezifikation (Abschnitt 2, NB-1 bis NB-12) zeigte,
  dass die Bridge bis dahin genau einen Zug je Prozess annahm.
- **Entscheidung (I-V10, Nebenläufigkeit in einem Prozess):**
  - Dienste je Sitzung (NB-1): Die eingebauten Erweiterungen finden ihren Dienst prozessweit über
    die Sitzung des Aufrufs und verlangen genau einen Treffer. Bisher kannten Prüf- und Lesedienst
    jede verknüpfte Sitzung der Bridge; zwei gleichzeitige Züge hätten jeden Aufruf von `build`
    und `proxy_index__*` mit „this session is linked more than once“ abgewiesen. Neu meldet ein
    Zug seinen Lesedienst (`Bridge::lesewerkzeuge_fuer`) und, mit eigenem Broker, seinen
    Prüfdienst (`Bridge::pruefung_fuer`) nur für die eigene Sitzung an
    (`Sitzungsauswahl::Nur`). `Bridge::pruefung` und `Bridge::lesewerkzeuge` bleiben wie bisher
    (`Alle`).
  - Ein Broker für mehrere Züge (NB-3, F-P6): `Bridge::pruefung_fuer` mit einer Liste von
    Sitzungen meldet einen Prüfdienst mit einem Brokerzugang für alle an; `zug::zug_gemeinsam`
    führt einen Zug mit diesem Dienst aus (`Pruefquelle::Gemeinsam`), ohne einen eigenen
    anzumelden. Prüfläufe laufen nacheinander (Sperre des Event Store und des Zugangs, NB-2); kein
    `BUSY` zwischen eigenen Läufen. `proxy-sandbox` bleibt unverändert.
  - Abbruch vor dem Lauf (R-B6): Goose bricht den Aufruf eines eingebauten Werkzeugs nach seiner
    Frist ab (ohne eigene Angabe 300 s, `DEFAULT_EXTENSION_TIMEOUT`, über die Goose-Konfiguration
    änderbar). Ein Prüflauf prüft den Abbruch bisher erst in der Kette, also nach der Ziehung
    (`proxy-sandbox/src/prueflauf.rs:521`). Neu prüft `build` den Abbruch, sobald es Event Store
    und Brokerzugang hat, und antwortet ohne Ziehung mit `ABGEBROCHEN_VOR_DEM_LAUF`. Eine
    ausdrückliche Frist für `proxy_verify` legt I-V12 fest (Wartezeit bis K−1 fremde Läufe).
  - Vorlagen der Verdichtung (NB-4, F-P7): `verdichtung::vorlagen_belegen` legt die Vorlagen wie
    bisher ab und belegt sie bis zum Ende des Zuges. Läuft im Prozess schon ein Zug mit Vorlagen
    einer anderen Kontextgröße im selben Goose-Ordner, startet der neue Zug nicht
    (`VORLAGEN_BELEGT`, vor jedem Modellaufruf und ohne Zustandsänderung); bei gleicher
    Kontextgröße laufen beide.
  - Unverändert nach Prüfung: Goose-Sitzungen mehrerer Züge in einer Datei (NB-5, kein
    gemeinsamer `SessionManager` nötig), relative Pfade gegen das Arbeitsverzeichnis der Sitzung
    (NB-6, kein Goose-Patch), Slots je Profil (NB-7), Ergebnis je Task aus den eigenen Ereignissen
    (NB-8), geteiltes Kontingent je Prüfplan (NB-9, gilt für Schritte eines Workflow, Test in
    I-V12), prozessweite Umgebung (NB-10), mehrere Threads der Laufzeit (NB-11; die Laufzeit je
    Runde legt I-V12 fest). NB-12 (Z-8') folgt in I-V12.
- **Tests (I-V10):** `goose-bridge/crates/proxy-goose-bridge/tests/nebenlaeufig.rs` (Skript-Server,
  kein Modell, keine Leistungsaussage; Testbroker mit nachgebautem GCC):
  `ki_10_1_zwei_zuege_gleichzeitig_ein_broker` (KI-10.1, KI-10.4, KI-10.5: zwei Züge
  gleichzeitig mit einem Broker, je eigener Ordner und Server, eine Goose-Datenbank; beide bauen,
  bestehen und schließen ab, jede Datei im Ordner ihrer Sitzung, `proxy_index__read` liest im
  eigenen Ordner, je Task ein Prüflauf, Hash-Kette und Projektion gültig),
  `ki_10_1b_eigener_broker_nur_fuer_die_eigene_sitzung`, `ki_10_2_dienste_je_sitzung` (alte
  Anmeldung: zwei Dienste mehrdeutig; neue: jede Sitzung genau einmal bedient),
  `ki_10_3_langer_prueflauf_mit_zwei_threads` (Prüflauf mit 1,5 s Verzögerung, zwei Threads der
  Laufzeit: beide enden, der zweite Lauf wartet auf den ersten),
  `ki_10_3b_abbruch_beim_warten_zieht_keinen_lauf` (Abbruch beim Warten auf den Event Store:
  kein Lauf, keine Ziehung), `ki_10_6_vorlagen_verschiedener_kontextgroesse_nacheinander`.
  KI-10.7: die übrigen Tests der Bridge unverändert. Gegenproben M-229 bis M-235 (Auswahl ohne
  Wirkung, Lesedienst für alle, eigener Prüfdienst für alle, Abbruchprüfung entfernt,
  Kontextprüfung entfernt, Belegung ohne Freigabe, `pruefung_fuer` ohne Auswahl): 7 von 7
  erkannt. Bericht `ap4/AP4_4I_B_NEBENLAEUFIGKEIT.md` (Projektdatei).
- **Folgen (I-V10):** Keine neue Abhängigkeit; nur `proxy-goose-bridge` geändert (Kern-Crates,
  `proxy-sandbox`, Broker, Goose-Patches unverändert). Ein Zug mit eigenem Broker verhält sich
  wie bisher, nur sein Prüf- und Lesedienst bedienen keine fremde Sitzung mehr. Mehrere Züge
  gleichzeitig startet bis I-V12 nur ein Aufrufer der Bibliothek (Tests); `proxy-goose`
  verhält sich unverändert.
- **Entscheidung (I-V11, Workspace Manager mit einem Strang; S-A, S-B):** Modul
  `goose-bridge/crates/proxy-goose-bridge/src/strang.rs`. Bis I-V12 legt nur ein Aufrufer der
  Bibliothek Kopien an (`ablauf::Schrittoptionen { kopie: true }`,
  `cli::run_mit_schrittoptionen`); das Programm `proxy-goose` arbeitet unverändert im Hauptordner.
  - Kopie (SW-1 bis SW-8): `<Ordner des Event Store>/straenge/<schritt-task>/`, nur für einen
    gezogenen Schritt-Task in `RUNNING` ohne Strang. Liegt der Ordner `straenge` im Hauptordner oder
    umgekehrt, gibt es keinen Strang. Kopiert wird jede reguläre Datei, die die Richtlinie dem
    Schritt-Task zu lesen erlaubt (Entscheidung `read` je Datei mit Werkzeug `proxy_strang`,
    festgehalten); `.git`, `.svn`, `.hg` nicht. Links, Abzweigungen, Dateien mit mehreren harten
    Verweisen, Namen, die unter Windows nicht gingen (`:`, reservierte Namen, ADR-005; auf allen
    Plattformen geprüft), und unter Windows und macOS Namen, die sich nur in der Schreibweise
    unterscheiden: kein Strang. Lehnt die Richtlinie eine Datei wegen einer Invariante ab (statt
    wegen einer Regel), ist das ebenfalls kein Auslassen, sondern kein Strang. Grenzen 20.000
    Dateien, 256 MiB, höchstens 4 Kopien (die Größe wird vor dem Lesen geprüft). SHA-256 jeder Kopie
    wie die Quelle; Basis (Name und SHA-256) als Artefakt; Ereignis `goose.strang` (`anlegen`:
    Ordner, logischer Ordner, Basis, Zahl, Bytes, ausgelassene Dateien, Sitzung) in derselben
    Transaktion wie die Verknüpfung der Goose-Sitzung (`verknuepfung::anmelden_mit`). Scheitert das
    Anlegen, bleibt keine Kopie zurück; der Schritt arbeitet mit Meldung im Hauptordner.
  - Abbildung (S-A): Eine Strang-Sitzung hat als Arbeitsordner die Kopie (Goose-Arbeitsverzeichnis);
    der logische Ordner (Hauptordner) steht in `goose.strang` und wird beim Start aus dem Event
    Store geladen. Inspector, Lesewerkzeuge, Prüflauf und Stop-Gate bilden jeden Pfad lexikalisch
    von der Kopie auf den Hauptordner ab und lassen die Richtlinie über den logischen Pfad
    entscheiden; der physische steht als `goose.strang_pfad` in `policy.decision`. Ein Pfad außerhalb
    der eigenen Kopie (Hauptordner, andere Kopie, anderes Laufwerk) wird ohne Regelprüfung mit
    `invariant: a strand works only inside its own working copy` abgelehnt, `..` schon von der
    lexikalischen Prüfung; der physische Pfad wird zusätzlich auf Links, Abzweigungen, harte
    Verweise und Schreibweise geprüft. Ist eine Abbildung nicht (mehr) bekannt, entscheidet die
    Richtlinie über den physischen Pfad und lehnt mangels Regel ab. Die Abbildung liegt in
    `strang.rs` (nicht in einem eigenen `abbildung.rs`, wie die Spezifikation schrieb: dort liegt
    seit AP 4.C die Abbildung der Werkzeugaufrufe auf Aktionen). Prüfplan, RM-7 und Abweichung
    vergleichen mit dem logischen Ordner, das Goose-Arbeitsverzeichnis mit der Kopie.
  - Übernahme (S-B, UW-1 bis UW-9): nach dem Stop-Gate-PASS des Strangs, vor dem Abschluss des
    Schritts, unter der Sperre des Event Store. UW-2 verlangt einen bestandenen Lauf dieses
    Schritts für den aktuellen Stand der Kopie je Rezept. Geänderte Dateien = Kopie gegen Basis;
    Dateien, die in Kopie und Hauptordner gleich sind, zählen nicht. Fehlt eine Datei der Basis in
    der Kopie: Konflikt. Hat sich der Hauptordner seit der Basis nicht geändert, folgt der schnelle
    Vorlauf: zuerst wird vorhergesagt, ob der Hauptordner nach dem Schreiben den geprüften Stand je
    Rezept hätte (sonst Konflikt, nichts geschrieben; Befund aus I-V11: eine Datei eines Rezepts
    ohne Leseerlaubnis fehlt der Kopie, ihr PASS gälte nicht für den Hauptordner), dann je Datei
    die Schreibentscheidung (Werkzeug `proxy_uebernahme`, eine Ablehnung: Konflikt, nichts
    geschrieben), dann `goose.uebernahme` `beginn` (Dateien mit Hash vorher und nachher,
    Nachweise, Basis), Schreiben über eine Hilfsdatei `.<name>.proxy-neu` und Umbenennen (Rechte
    einer ersetzten Datei bleiben; eine fremde Hilfsdatei im Hauptordner wird nicht angetastet)
    mit SHA-256-Prüfung danach, dann `ende` mit dem Dateistand des Hauptordners (weicht er vom
    geprüften ab: Konflikt). Erst danach Abschluss des Schritts mit den Nachweisen des Laufs und
    Entfernen der Kopie (`goose.strang` `entfernt`). Hat sich der Hauptordner ohne Überschneidung
    geändert: Auffrischen der Kopie (neue Basis, `auffrischung`), das Stop-Gate verlangt im nächsten
    Aufruf einen neuen Lauf; höchstens 3 Auffrischungen, dann Konflikt. Überschneidung, im
    Hauptordner gelöschte Datei der Basis [Entscheidung in I-V11: Löschen wird weder übernommen noch
    aufgefrischt] oder ein unlesbarer Stand: Konflikt (`goose.uebernahme` `konflikt`), Schritt und
    Workflow `BLOCKED` in einer Transaktion, die Kopie bleibt zur Ansicht. Nach einem Abbruch
    zwischen `beginn` und `ende` setzt der nächste Aufruf ohne Zug fort (UW-8: jede Datei mit Hash
    vorher oder nachher → Rest schreiben, sonst Konflikt). Kopien nach Konflikt, Abbruch oder
    Planänderung entfernt der Abschluss des Workflow; bis dahin nennt `aufgabe zeigen` sie je
    Schritt (`kopie`: Ordner, Auffrischungen, Konflikt, unterbrochene Übernahme).
- **Tests (I-V11):** `tests/strang.rs` (Skript-Server, kein Modell; Testbroker mit nachgebautem
  GCC): KI-11.1 (Kopie, Hashes, Leseverbot und `.git` nicht kopiert, Ereignis, Basis, Entscheidungen
  mit beiden Pfaden; ohne PASS keine Übernahme), KI-11.2 (Abzweigung bzw. Link auf einen Ordner,
  harter Verweis; unter Unix Link auf eine Datei, `:` und reservierter Name; unter Linux zwei
  Schreibweisen erlaubt), KI-11.3 (Regel des Menschen gilt in der Kopie, Pfade nach außen
  abgelehnt; unter Windows auch anderes Laufwerk und UNC), KI-11.3b (Link bzw. Abzweigung in der
  Kopie), KI-11.4/11.5 (Lauf liest die Kopie, schneller Vorlauf, `ende` mit Dateistand, Kopie
  entfernt), KI-11.5b (Rezeptdatei ohne Leseerlaubnis), KI-11.5c (Schreibverbot zur Zeit der
  Übernahme), KI-11.6 und 11.6b (Auffrischen, alter PASS gilt nicht, höchstens 3), KI-11.7 und
  11.7b (Überschneidung; gleiche Änderung), KI-11.8 und 11.8b (gelöscht in Kopie bzw.
  Hauptordner), KI-11.9 und 11.9b (Abbruch zwischen `beginn` und `ende`, nachgebildet über ein
  echtes Scheitern des Schreibens: Fortsetzen ohne Zug bzw. Konflikt), KI-11.10 (Dateien, Bytes,
  Zahl der Kopien). Dazu Einheitentests in `strang.rs` (Namen, Schreibweise, Abbildung, Schreiben
  mit Hash-Prüfung). Abweichung von der Spezifikation: den externen Killer für KI-11.9 gibt es
  erst mit I-V12, weil das Programm bis dahin keine Kopie anlegt (KI-12.8).
- **Folgen (I-V11):** Nur `proxy-goose-bridge` geändert; keine neue Abhängigkeit; Kern-Crates,
  `proxy-policy` (Engine), `proxy-sandbox`, Broker und Goose-Patches unverändert. Ohne
  `Schrittoptionen::kopie` (also im Programm bis I-V12) verhalten sich `schritt` und alle Züge wie
  in 4.I-a; die Ausgabe von `schritt` hat nur mit Strang das Feld `strang`.
- **Entscheidung (I-V12, Koordinator):** Grenze K als optionales Planfeld `parallel` (ganze Zahl 1
  bis 4, `proxy_plan::MAX_PARALLEL`); es steht nur in der vollständigen Form, wenn es angegeben ist,
  gehört dann zum Hash, den der Mensch freigibt, und gewährt keine Rechte (S-C). Pläne ohne Feld
  behalten ihren Hash; `arbeitsplan zeigen` nennt `parallel` (ohne Feld 1), der Unterschied
  zweier Versionen `~ parallel geändert`. `proxy_plan::bereite`: alle offenen Schritte mit
  erledigten Abhängigkeiten in Planreihenfolge, leer nach einem gescheiterten. Kernwächter Z-8'
  (`proxy-tasks`, statt Z-8): eine Schritt-Ziehung nur, wenn weniger als K gezogene, nicht finale
  Schritt-Tasks des Workflow da sind, K aus dem zuletzt vorgelegten Plan; bei K = 1 wörtlich Z-8
  (gleiche Meldung). Koordinator in `ablauf.rs` (`runde`, `runde_lage`): `proxy-goose schritt`
  bleibt der Befehl und arbeitet bei K > 1 im freigegebenen Plan als Koordinator, je Aufruf eine
  Runde. Lage wie I-V8 (Projektion gleich den Ereignissen, Workflow, Freigaben, Prüfplan), dann
  begonnene Übernahmen laufender Stränge ohne Zug zu Ende (UW-8, UW-9). Kandidaten: laufende
  Stränge (keine neue Ziehung), dann angelegte und bereite Schritte. Je Runde höchstens K Züge
  (`--straenge <n>` senkt K, hebt es nie; 1 bis 4), eine neue Ziehung nur bei weniger als K
  gezogenen Strängen, je Server höchstens seine Slots, nur Stränge mit der Kontextgröße des ersten
  (F-P7, NB-4); wer nicht dran ist, steht mit Grund unter `wartend` und wird nicht gezogen.
  [Entscheidung in I-V12] Die Stufe eines Strangs ist in einer Runde die seiner Rolle ohne
  Entscheider (Regel, sonst Standardstufe; `goose.routing` nennt den Grund), weil Slots und
  Kontextgröße vor der Ziehung feststehen müssen und der Entscheider erst nach einem Modellaufruf
  antwortet; der Zug nutzt genau diese Stufe. Je Strang eine Arbeitskopie (I-V11); lässt sich
  keine anlegen, arbeitet der Schritt im Hauptordner und läuft dann allein. Alle Züge einer Runde
  laufen gleichzeitig in einer Laufzeit mit mindestens K + 1 Threads (NB-11), mit einem
  Prüfdienst und einem Brokerzugang für alle Sitzungen (NB-1, NB-3); `build` hat in einer Runde die
  Frist K × Kettenfrist + 60 s (R-B6). Nach den Zügen übernimmt das System nacheinander in
  Planreihenfolge jeden Strang mit eigenem PASS; ein später übernommener wird aufgefrischt und baut
  im nächsten Aufruf neu. Ein Fehler eines Zuges oder einer Übernahme betrifft nur diesen Strang
  (`fehler` in der Ausgabe, Exit-Code 1). Ist ein Strang gescheitert, enden die übrigen regulär,
  danach geht der Workflow nach `BLOCKED`; Ziehungen gibt es nur zu Beginn einer Runde.
  Planänderung in einem Strang (`request_replan`): der Plandienst meldet sie dem Koordinator, der
  die übrigen Züge über ein Abbruchsignal an Goose beendet (`reply` mit `CancellationToken`, kein
  Patch); die Kopien bleiben. Ausgabe einer Runde: `parallel` (K, wirksam), `runde` (je Strang wie
  `schritt`), `wartend`, Zustand und Fortschritt des Workflow.
- **Befund (I-V12):** Verbraucht ein scheiternder Strang den letzten Lauf des geteilten Prüfplans
  (NB-9), lehnte die Übernahme eines anderen, schon bestandenen Strangs ab, weil sie den Prüfplan
  nur „freigegeben, nicht verbraucht“ las. Die Nachweise einer Übernahme lesen den Prüfplan jetzt
  auch mit verbrauchter Freigabe (es wird kein Lauf gezogen; wartend, abgelehnt, zurückgezogen oder
  abgelaufen bleibt ein Fehler), wie beim Abschluss im Hauptordner (KI-12.6, Gegenprobe M-255).
- **Befund 2 (I-V12):** Bricht die Übernahme eines Strangs nach `beginn` ab (UW-8), hätte die Runde
  einen anderen bestandenen Strang trotzdem übernommen; die spätere Fortsetzung der ersten
  Übernahme hätte dann einen Stand im Hauptordner hinterlassen, den kein Prüflauf gebaut hat (die
  Fortsetzung prüft nur die eigenen Dateien). Jetzt gilt: Solange eine begonnene Übernahme nicht
  beendet ist, übernimmt die Runde keinen anderen Strang (er bleibt `RUNNING` mit Kopie und
  Meldung), und der nächste Aufruf beginnt keinen Zug, bis sie beendet ist (`wartend` mit Grund);
  danach wird der andere Strang aufgefrischt und baut den gemeinsamen Stand (KI-12.8b, Gegenproben
  M-257, M-258).
- **Tests (I-V12):** `proxy-plan` KI-12.1 (Hash mit und ohne Feld, Hash ohne Feld wie vor I-V12,
  Grenzen 0, 5, Text, Bruch, `null`, Unterschied, Fortschreiben) und KI-12.3 (`bereite`);
  `proxy-tasks` KI-12.2 (dritte Ziehung bei K = 2 abgelehnt, K = 3 erlaubt; die Z-8-Tests gelten für
  K = 1 unverändert); Bridge `tests/koordinator.rs` (Skript-Server mit Antworten je Strang, kein
  Modell): KI-12.4 (Slots; Kontextgrößen), KI-12.5 (zwei Stränge gleichzeitig, Prüfläufe
  nacheinander ohne `BUSY`, Wartende ohne Zustandswechsel, Auffrischen und Neubau, abhängiger
  Schritt danach), KI-12.6, KI-12.7, KI-12.8 (externer Killer mit zwei laufenden Strängen im
  Modellaufruf: Fortsetzen in Sitzung und Kopie ohne zweite Ziehung; die Unterbrechung der
  Übernahme selbst ist weiter mit einem echten Schreibfehler nachgebildet, KI-11.9 und KI-12.8b,
  nicht mit externem Killer), KI-12.8b, KI-12.9, KI-12.10; Einheitentests der Auswahl und der
  Frist. Gegenproben M-248 bis M-258 (Z-8' ohne K, Z-8' ohne Grenze, Auswahl ohne Abhängigkeiten,
  Grenze der Slots entfernt, Kontextgröße nicht verglichen, `--straenge` hebt K, kein Abbruch bei
  Planänderung, Übernahme verlangt unverbrauchten Prüfplan, gescheiterter Strang hält den Workflow
  nicht an, Übernahme trotz unterbrochener Übernahme, Züge trotz unterbrochener Übernahme): 11 von
  11 erkannt.
- **Folgen (I-V12):** `proxy-plan` (Feld, `bereite`, Unterschied), `proxy-tasks` (nur Z-8') und
  `proxy-goose-bridge` geändert; `tokio-util` ist jetzt eine normale Abhängigkeit der Bridge (schon
  im Lock über Goose, keine neue externe Abhängigkeit). Workflows ohne `parallel` > 1 laufen wie in
  4.I-a ohne Kopie (F-P8); die Ausgabe von `schritt` bleibt dort gleich.
- **Nachweis (I-V13):** „Parallele Stränge ohne Kollision“ mit Skript-Server (kein Modell):
  KI-13.1 (zwei unabhängige Stränge, beide übernommen, der Endstand des Hauptordners ist genau der
  Stand des letzten bestandenen Laufs, kein Konflikt, Kopien entfernt, Hash-Kette und Projektion
  gültig), KI-13.2 (überlappende Datei: genau ein Konflikt, der zuerst übernommene Strang bleibt,
  nichts vom zweiten geschrieben, Schritt und Workflow `BLOCKED`, der nächste Aufruf tut nichts),
  KI-13.3 (abhängiger Schritt erst nach beiden Übernahmen gezogen, Ereignisfolge; seine Kopie
  enthält beider Dateien, sein Lauf baut den gemeinsamen Stand), alle in `tests/koordinator.rs`;
  KI-13.4 `tests/e2e_straenge.rs` (Windows-CI, Job `gcc einzelschritte`, `--ignored`, echter
  Broker über den Launcher und GCC 15.2.0): PLAN-Zug mit `parallel` 2, Freigaben durch einen
  Menschen, Runde 1 mit zwei gleichzeitigen Strängen, Bau-FAIL in einem und Korrektur, Übernahme
  und Auffrischen, Runde 2 mit Neubau und Übernahme, Workflow `COMPLETED`, Kennungen `STRANG-00`
  bis `STRANG-ENDE`. Die CI legt dafür eine eigene Broker-Konfiguration mit frischem Journal an
  (`PSB_STRANG_KONFIG`) und ruft den Test in einem neuen Schritt auf; sonst ist `.github`
  unverändert. Die gemeinsamen Hilfen der Windows-E2E stehen jetzt in
  `tests/gemeinsam/e2ehilfe.rs` (aus `e2e_arbeitsplan.rs` verschoben, unverändert), die der
  Strang-Tests in `tests/gemeinsam/strangdateien.rs`. Angriffsfälle AK-1 bis AK-16 mit ihren
  Tests in `docs/POLICY_ATTACK_CASES.md`. Gegenproben M-259 (Vorlauf trotz geändertem Hauptordner,
  erkannt von KI-13.1 bis KI-13.3), M-260 (Überschneidung nicht erkannt, KI-13.2), M-261 (Auswahl
  ohne Abhängigkeiten, KI-13.3): 3 von 3 erkannt. Das Windows-E2E läuft nur in der CI.

## ADR-026: Recovery und Wiederaufnahme (AP 4.J-a)

- **Status:** Plan `ap4/AP4_4J_PLAN.md` mit D-J1 bis D-J10 freigegeben am 21.12.2026, 23:22 (Karte
  „Wie empfohlen freigeben“). 4.J ist geteilt (D-J1): 4.J-a Recovery (J-V1 bis J-V5) mit eigener
  Abnahme; 4.J-b Memory erst nach einer eigenen Spezifikation mit Freigabe (J-V6). Umgesetzt: J-V1,
  J-V2, J-V3, J-V4 (Bedienweg abweichend vom Plan: ein Befehl mit Bestätigung statt drei getrennter
  Befehle, freigegeben am 22.12.2026, 00:45 mit der Karte „Ein Befehl mit Bestätigung“), J-V5.
  **4.J-a abgenommen am 22.12.2026, 01:24** (Karte „Abnehmen wie vorgelegt“; CI-Lauf 50930670672 zu
  `92e4408` 12/12 PASS).
- **Kontext:** Belegte Schritte werden seit 4.I-a übersprungen (Auswahl nur aus dem Event Store,
  Abschluss nur mit Nachweis, Absturzfenster I-V8, ADR-024). Offen blieb nach D-I9, wie
  unterbrochene Arbeit fortgesetzt und bewertet wird. Ein unterbrochener Zug war im Event Store
  nicht erkennbar: Es gab kein Ereignis für das Ende eines Zuges.
- **Entscheidung (J-V1, D-J2):** Jeder Zug schreibt im gemeinsamen Ablauf (`zug::goose_zug`) das
  Ereignis `goose.zug`: `beginn` unmittelbar vor der ersten Nachricht an Goose (nach Routing,
  Prüfung des Servers, Erweiterungen und Provider; was davor scheitert, ist kein Zug), `ende` nach
  dem Strom mit Ausgang. Reihenfolge des Ausgangs: eigene Planänderung der Sitzung
  (`goose.planaenderung` am Eltern-Task mit ihrer `session_id`), Abbruch durch den Koordinator,
  Task `CANCELLED`, Fehler im Strom, letzte Entscheidung des Stop-Gate im Zug (`PASS` →
  `gate_pass`, sonst `gate_fail`), Grenze (`ResourceExhausted` von Goose, etwa `--max-schritte`),
  sonst `ohne_gate`. `zug::letzter_zug` ordnet ein Ende dem letzten Beginn derselben Sitzung zu.
- **Entscheidung (J-V2, D-J3, D-J10):** Vor der Fortsetzung einer Sitzung (`proxy-goose schritt`,
  Strang einer Runde) stellt `wiederaufnahme::befund` fest: letzter Zug, offene Werkzeugaufrufe der
  Goose-Sitzung (nur nach einer Unterbrechung; Werkzeug, Pfad aus der Entscheidung der Richtlinie,
  Entscheidung), Dateien des Task mit SHA-256 und Abweichungen gegen den Dateistand im letzten
  `goose.zug`-Ende (Herkunft `unterbrochener_zug`, wenn der unterbrochene Zug die Datei nach diesem
  Ende schreiben durfte, sonst `aussen`), letzte Entscheidung des Stop-Gate. Ereignis
  `goose.wiederaufnahme` nur, wenn es etwas zu melden gibt. Jede gelesene Datei wird vorher mit der
  Richtlinie geprüft (Werkzeug `proxy_wiederaufnahme`, eigener Name, damit die Zählung der
  Kontext-Lesungen aus 4.H unverändert bleibt); eine verbotene Datei oder ein Link wird nie genannt,
  eine Abweichung daran steht nur im Ereignis. Nichts wird zurückgesetzt (D-J3), nichts gesperrt und
  kein Prüflauf wiederholt (D-J10).
- **Entscheidung (J-V3):** Die Fortsetzung bekommt den Befund als Daten in derselben Sitzung
  (`Befund::hinweis`, angehängt von `ablauf::nachricht` nach dem Auftrag): fester englischer Text
  und Datenzeilen (`| `, höchstens `MAX_HINWEIS_ZEILEN` = 40, je Zeile `proxy_index::text::sichtbar`
  mit `MAX_ZEILE`). Nach einem Abbruch: „interrupted“, Aufrufe ohne Ergebnis mit Entscheidung der
  Richtlinie und die geschriebenen Dateien; nach einem regulären Ende ohne PASS nur dieses mit Grund.
  Abweichungen ohne SHA-256 (das Modell braucht nur Pfad, Herkunft und ob es die Datei gibt). Ohne
  Hinweis bleibt die Nachricht bitgleich (Anfang des Prompts stabil, H-V9). Der Block ist kein
  Abschlussweg: abgeschlossen wird nur nach bestandenem Stop-Gate des eigenen Zuges.
- **Entscheidung (J-V4, D-J4, D-J5):** Recovery des Brokers per Befehl in einem Prozess:
  `proxy-goose broker zeigen` (Lage, Befund-SHA-256, Prüfauftrag) und `proxy-goose broker recover
  --von <name> --grund <text>`. `recover` startet den Broker einmal, gleicht ab, legt die
  Broker-Freigabe für den Befund dieses Abgleichs an, fragt auf der Fehlerausgabe und erteilt sie
  nur mit der getippten Bestätigung des Menschen auf der Standardeingabe (erste 16 Zeichen des
  SHA-256 oder der ganze, innerhalb der Frist); dann `abgleich::recover` und Prüf-Task
  `RECOVERY_REQUIRED` → `FAILED` mit Grund (D-J5, `Principal::System`, atomar). Sonst wird die
  Freigabe zurückgezogen. Der Plan sah drei getrennte Befehle (anfordern, freigeben, ausführen) vor.
  Das geht nicht ohne Änderung am Sicherheitsmodell: Der Broker schreibt bei jedem Abgleich
  (`abgleich_ende`) eine Zeile `oeffnen` ins Journal, Befund und SHA-256 ändern sich also mit jedem
  Prozess, und `BindungPruefen` verlangt die Gleichheit; `harness.lock` (R-2) lässt keinen zweiten
  Prozess an den Event Store. Die Bestätigung ersetzt den getrennten Befehl `freigeben`; der Mensch
  sieht Auftrag, Prüf-Task und Befund, bevor er bestätigt. Genesis und Aufheben der Integrität
  bleiben ohne Befehl (E-6; das erste Journal legt seit AP 4.K-a `broker einrichten` an, ADR-028).
- **Begründung:** Ein Ende ist nur dann im Event Store, wenn der Prozess den Zug regulär beendet
  hat; ein fehlendes Ende ist deshalb ein sicheres Zeichen für einen Abbruch. Gehen Goose-Datenbank
  und Event Store auseinander (kein gemeinsames Commit), gilt der Zug als unterbrochen; das führt
  nur zu einem zusätzlichen Hinweis, nie zu einem Zustandswechsel (R-J2).
- **Nachweis:** KJ-1.1 bis KJ-1.4 in `tests/wiederaufnahme.rs` (KJ-1.3 mit externem Killer,
  ADR-014), KJ-1.5 in KI-12.7. Gegenproben M-262 bis M-268. Nicht getestet: Ausgang `fehler`
  (Skript-Server kann keinen Fehler im Strom auslösen). J-V2: KJ-2.1 bis KJ-2.6 in
  `tests/wiederaufnahme.rs` (offene Aufrufe nachgebildet in der Goose-Sitzung, KJ-2.5 nur Unix),
  KJ-2.7 in `tests/koordinator.rs` (Strang, externer Killer), Gegenproben M-269 bis M-277. J-V3:
  KJ-3.1 bis KJ-3.3 und KJ-3.5 in `tests/wiederaufnahme.rs`, KJ-3.4 in `tests/koordinator.rs`,
  Gegenproben M-278 bis M-286. J-V4: KJ-4.1 bis KJ-4.4 in `tests/broker_recovery.rs` (Testbroker,
  der bei jedem Start wie der echte eine Zeile `oeffnen` schreibt), KJ-4.5 in
  `tests/e2e_wiederaufnahme.rs` (nur Windows-CI: Abbruch des Prozesses während `cc1` im Container,
  externer Killer, Recovery, Fortsetzung bis `COMPLETED`), KJ-4.6 im Architekturtest, Gegenproben
  M-287 bis M-296. J-V5 (Gruppe E ohne Modell, Zählung nach G-E1 und G-E2 aus dem Event Store):
  KJ-5.1 bis KJ-5.6 in `tests/wiederaufnahme_e.rs`, KJ-5.3 zusätzlich mit echtem Broker in
  `tests/e2e_wiederaufnahme.rs`; Gegenproben M-297 bis M-302, davon M-298 und M-300 ohne Wirkung
  auf die Ziehung und nicht erkannt. Das ist kein Nachweis über ein Modell; die Gruppe-E-Messung
  bleibt in 4.K mit eigener Freigabe.
- **Folgen:** Eine Ereignisart mehr je Zug (zwei Ereignisse). KF-5.1 erwartet nach dem Ende des Task
  zusätzlich das Ende des Zuges. J-V2: Am Ende jedes Zuges liest die Bridge die geschriebenen
  Dateien des Task (mit Prüfung der Richtlinie je Datei); bei einer Fortsetzung zusätzlich einmal
  vor dem Zug. Keine Änderung an Richtlinie, Freigaben, Task-Zuständen,
  Broker oder Journal. J-V4: zwei Befehle mehr; `proxy-sandbox` macht nur
  `FreigabeInhalt::lesen` öffentlich (lesend); Freigaberegeln, Task-Zustände, Broker und Journal
  unverändert (vorhandene Übergänge und `abgleich::recover`). Die CI hat einen Schritt mehr im Job
  `gcc einzelschritte` (eigene Broker-Konfiguration mit frischem Journal).

## ADR-027: Memory mit Nachweis (AP 4.J-b)

- **Status:** Spezifikation `ap4/AP4_4J_B_SPEZIFIKATION_MEMORY.md` (J-V6) mit F-M1 bis F-M10
  freigegeben am 22.12.2026, 01:34 (Karte „Wie empfohlen freigeben“, einschließlich der Verschärfung
  F-M7). Umgesetzt: J-V7 (Ablage), J-V8 (Abruf), J-V9 (Nachweis). **4.J-b abgenommen am
  22.12.2026, 11:10** (Karte „Abnehmen wie vorgelegt“; CI-Lauf 50942598752 zu `995706b` 12/12 PASS).
- **Kontext:** Master 6.7 verlangt, dass geprüftes Wissen über Aufgaben hinweg verfügbar bleibt und
  ungeprüfte Behauptungen eines Modells nicht dauerhaft werden. Goose bringt eigene Erweiterungen
  mit: `memory` speichert, was das Modell ihm gibt, `chatrecall` liest frühere Gespräche; beides
  ohne Nachweis und außerhalb des Event Store.
- **Entscheidung (Quellen, D-J6, F-M4):** Einträge schreibt nur das System (genau einer je Workflow,
  in der Transaktion, die ihn nach `COMPLETED` oder `COMPLETED_WITH_WARNINGS` bringt; feste Vorlage
  aus Nachweisen und dem freigegebenen Plan, nie Text aus Antworten des Modells) oder ein Mensch
  (`proxy-goose wissen anlegen`). Das Modell hat keinen Schreibweg. Lässt sich ein Systemeintrag
  nicht vollständig binden (keine geschriebene Datei, mehr als 32, Datei ohne SHA-256) oder der Text
  nicht ablegen, gibt es keinen, der Workflow schließt trotzdem ab und die Ausgabe von `schritt`
  nennt den Grund (`wissen: {id, grund}`).
- **Entscheidung (Ablage, F-M1, F-M9):** Ereignis `goose.wissen` (`art` `eintrag` oder `rueckzug`) am
  System-Task `projektwissen` (Muster `sandbox-broker`), der Text als Artefakt neben dem Event Store
  (4.H, H-V6), nie im Ereignis. Keine Tabelle, keine Migration, keine Änderung an `proxy-tasks`.
  Nichts wird gelöscht; ein Rückzug ist ein weiteres Ereignis und endgültig. Einen Task mit dieser Id
  legt kein Mensch mehr an; stammt er in einem alten Event Store nicht vom System, ist Memory dort
  aus.
- **Entscheidung (Nachweis eines Menschen, F-M2, F-M3):** Freigabe mit dem Gegenstand
  `wissen:<Eintrags-Hash>`, erteilt durch `Principal::User` und mit dem Eintrag in einer Transaktion
  verbraucht. Den SHA-256 der Dateien rechnet der Befehl. Ohne Dateibindung nur ausdrücklich mit
  `--ohne-dateien`; der Index kennzeichnet solche Einträge.
- **Entscheidung (Gültigkeit):** Nie gespeichert, bei jedem Abruf geprüft: Format und Hash (GW-1),
  Arbeitsordner (GW-3), nicht zurückgezogen (GW-2), Nachweis im Event Store (GW-4), Artefakt mit
  SHA-256 (GW-5), jede gebundene Datei von der Richtlinie erlaubt, kein Link und mit demselben
  SHA-256 (GW-6). GW-3 steht vor GW-2 (Abweichung von der Reihenfolge der Spezifikation): Über
  Einträge anderer Arbeitsordner erfährt niemand etwas, auch keinen Rückzug.
- **Entscheidung (Abruf, F-M5, F-M6):** Schicht `wissen` der Context Engine mit höchstens 8 Titeln
  (Menschen zuerst, je neueste zuerst, höchstens 64 zusätzlich geprüfte Dateien) und Werkzeug
  `proxy_knowledge__memory` für den Text. Beides nur mit erlaubender Regel und nur, wenn es im
  Arbeitsordner einen nicht zurückgezogenen Eintrag gibt; sonst bleiben Kontext, Werkzeugliste und
  Systemprompt bitgleich (stabiler Anfang des Prompts, H-V9). Das Werkzeug prüft Richtlinie und GW-1
  bis GW-6 erneut. In einem Strang gilt der Hauptordner als Arbeitsordner, die Dateien prüft die
  Bridge in der Kopie.
- **Entscheidung (Sicherheitsmodell, Verschärfung, F-M7):** Feste Invariante der Bridge gegen
  `remember_memory`, `retrieve_memories`, `remove_memory_category`, `remove_specific_memory`,
  `chatrecall` und alles mit dem Präfix `memory__`, vor jeder Regel. Bisher waren sie nur nicht
  geladen; eine Regel `categories = ["mcp"]` ohne `tools` hätte sie erlaubt.
- **Begründung:** Event Store, Freigaben, Artefakte und Leseprüfung gab es schon; ein neues Crate,
  eine Tabelle oder eine Datenbank wären Doppelungen. Format und Regeln sind reine Logik in
  `proxy-knowledge` (`gedaechtnis`, Architekturtest), Ablage und Prüfung liegen in der Bridge.
- **Grenzen:** Der Proxy prüft Form, Herkunft und Dateistand eines Eintrags, nicht ob sein Text
  stimmt; ein Mensch kann Text eintragen, den er irgendwo kopiert hat. Die Kennzeichnung als Daten
  schließt nicht aus, dass ein Modell eine Anweisung darin befolgt; Rechte, Freigaben und Stop-Gate
  hängen nie an einem Eintrag. Geheimnisse werden nicht erkannt. Der Arbeitsordner wird wörtlich
  verglichen: Eine andere Schreibweise desselben Ordners gilt als fremd. Ändert das Modell eine
  gebundene Datei mitten im Zug, steht der Titel noch in der schon gesendeten Schicht (D-H3); das
  Werkzeug lehnt dann ab.
- **Nachweis:** KJ-7.1 bis KJ-7.4, KJ-7.6, KJ-7.7, KJ-7.9 in `tests/gedaechtnis.rs`, KJ-7.5 in
  `tests/inspector.rs` und `abbildung::tests`, KJ-7.8 im Architekturtest
  (`memory_format_ist_reine_logik`); KJ-8.1 bis KJ-8.8 in `tests/gedaechtnis_abruf.rs`, Budget in
  `proxy-context`; KJ-9.1 bis KJ-9.6 in `tests/gedaechtnis_angriffe.rs`. Skript-Server und
  Testbroker, kein Modell. Gegenproben M-303 bis M-339: 37 von 37 erkannt. Angriffsfälle AJ-9 bis
  AJ-17 in `docs/POLICY_ATTACK_CASES.md`.
- **Folgen:** Ein Ereignis `goose.wissen` je Abschluss und ein Artefakt mehr; mit Einträgen je Schicht
  höchstens 64 zusätzliche Entscheidungen der Richtlinie. Wer `proxy_knowledge__*` oder alle
  MCP-Werkzeuge erlaubt, erlaubt auch `proxy_knowledge__memory`. Ob Memory Aufgaben schneller oder
  besser macht, sagt erst eine Messung (4.K, eigene Freigabe, F-M10).

## ADR-028: Messfähigkeit des Proxy (AP 4.K-a)

- **Status:** Plan 4.K freigegeben am 22.12.2026, 11:36 (D-K1 bis D-K9), Spezifikation
  `ap4/AP4_4K_A_SPEZIFIKATION_MESSFAEHIGKEIT.md` freigegeben am 22.12.2026, 11:53 (Karte „Wie empfohlen
  freigeben“, F-K1 bis F-K9, darunter drei Änderungen am Freigabemodell: F-K1, F-K3, F-K5). Umgesetzt:
  K-V2 bis K-V5. **4.K-a abgenommen am 22.12.2026, 16:33** (Karte „Abnehmen wie vorgelegt“; CI-Lauf
  51067307090 zu `575eca1` 15/15 PASS). Gemessen ist nichts; die Messung K2 (4.K-b) braucht eine eigene
  Freigabe.
- **Kontext:** Das Aufgabenpaket (4.D) prüft Änderungen an `clib` und an `proxy-v3`. Der Proxy baut nur,
  was ein Mensch als Prüfplan freigibt, und eine Kette kennt höchstens 4 Ordnerebenen und nur
  Quellen und Header. `clib` liegt tiefer (`libs/core/include/clib/core/…`), braucht zwei von CMake
  erzeugte Header und hat je Test ein eigenes `main`. Mit den Planversionen 1 und 2 kann der Proxy
  dort nichts prüfen.
- **Entscheidung (Prüfplan Version 3, F-K1):** Ein Rezept darf `abbildung` (höchstens 8 Einträge
  `von` -> `nach`) und `beigaben` (höchstens 16 feste Textdateien) tragen. `dateien`, `quellen` und
  `-I` nennen weiter die Namen in der Kette; die Bridge liest `nach/…` aus `von/…`. Ein Plan hat
  Version 3 genau dann, wenn ein Rezept eines der Felder benutzt. Die Versionen 1 und 2 behalten Form
  und Hash (feste Werte im Test).
- **Entscheidung (Beigaben im Plan, F-K2):** Der Text steht im Plan und damit im freigegebenen Hash,
  nicht als Verweis auf eine Datei. Eine Datei gleichen Namens im Arbeitsordner wird weder gelesen noch
  benutzt. Der Kern prüft vor jeder Kette, dass jede Beigabe mit genau diesem Inhalt im Auftrag steht
  und mindestens eine Quelle aus dem Projekt kommt. Steuerzeichen, unsichtbare Zeichen und Zeichen,
  die die Anzeige umordnen, sind verboten: Der Mensch gibt frei, was er sieht.
- **Entscheidung (Pfade):** Die Richtlinie und jede Meldung sehen die Pfade im Arbeitsordner.
  Diagnosen und Testausgaben an das Modell nennen sie ebenfalls; ersetzt werden nur ganze Namen, die
  wirklich in der Kette waren. Beigaben tragen den Zusatz `(check plan file)`. Der Event Store behält
  die unveränderte Ausgabe, und die Fehlerfolge (IK-2) rechnet weiter mit ihr.
- **Entscheidung (Aufgabe ohne Prüfplan, F-K3):** Manche Aufgaben ändern nur Dateien, die kein Prüfplan
  bauen kann. Ein Mensch startet sie mit `aufgabe freigeben --ohne-pruefplan`, indem er genau den
  SHA-256 ihres Auftrags freigibt (Gegenstand `ohne-pruefplan:<sha256>`, eine Transaktion bis
  `RUNNING`). Nur für Aufgaben ohne Eltern-Aufgabe, Arbeitsplan und Prüfplan; nur das System fordert
  an, nur ein Mensch entscheidet. Der Kern lässt eine so gestartete Aufgabe nicht `COMPLETED` werden,
  solange kein später freigegebener Prüfplan bestanden ist; `aufgabe beenden` schließt sie mit
  `NOT_VERIFIED`. Ob sie so gestartet wurde, liest der Kern aus den Ereignissen.
- **Entscheidung (Auftrag im ersten Zug):** `zug` nimmt den im Event Store stehenden Auftrag. Im
  ersten Zug einer Sitzung ist `--auftrag` dann abgelehnt, damit das Modell genau den Text bekommt,
  den der Mensch freigegeben hat. Spätere Züge dürfen eine Nachricht mitgeben (etwa den
  Fortsetzungssatz nach einem Abbruch); Routing und Auftrags-Schicht bleiben beim Auftrag aus dem
  Event Store.
- **Entscheidung (`store anlegen`, F-K4):** Der einzige Befehl, der einen Event Store anlegt. Er ersetzt
  nie etwas (auch keine liegengebliebene Begleitdatei), folgt keinem Link und verlangt einen Ordner,
  den nur der eigene Benutzer beschreiben kann. Geprüft wird vor und unter der Sperre.
- **Entscheidung (`broker einrichten`, F-K5):** Legt nur das **erste** Journal an, mit derselben
  Bestätigung wie `broker recover` (ein Mensch tippt den Anfang des Befund-Hash, mit Frist). Der Anker
  im Event Store wird vor dem Start des Brokers geprüft: ein verknüpfter Broker schriebe beim Abgleich
  sonst schon eine Zeile. Ein vorhandenes Journal wird nie ersetzt oder archiviert; „Integrität
  aufheben“ hat weiter keinen Befehl (E-6).
- **Entscheidung (Vorlage, F-K6):** `plan vorlegen --vorlage` füllt nur Ablaufzeit und Broker-Bindung vom
  laufenden, abgeglichenen Broker. Freigegeben wird immer der fertige Plan mit seinem Hash.
- **Entscheidung (Kennzahlen):** `kennzahlen` zählt, was in den Ereignissen einer Aufgabe und ihrer
  Unteraufgaben steht. Fehlende Angaben werden als fehlend gezählt, nie geschätzt; ein Zug ohne Ende
  wird genannt, weil ein dabei laufender Modellaufruf in keinem Ereignis steht.
- **Entscheidung (Frist und Mitschrift, F-K9):** `zug` und `schritt` haben `--frist-s` und
  `--mitschrift`. Die Frist bricht den Zug an Goose ab: ein Modellaufruf endet sofort, ein Prüflauf
  nach dem laufenden Auftrag der Kette. So bleibt beim Broker kein Auftrag offen; ein hartes Ende von
  außen könnte mitten in einen Prüflauf treffen. **Abweichung vom Wortlaut der Spezifikation**
  („wartet auf dessen Ende“): Gewartet wird auf den laufenden Auftrag, nicht auf die ganze Kette;
  der Prüflauf zählt dann als abgebrochen. Der Task bleibt `RUNNING`, der nächste Zug geht weiter.
  Die Mitschrift hat die Form von `goose run --output-format stream-json`, damit dieselbe
  Auswertung wie bei K1 gilt. Sie ist immer eine neue Datei außerhalb des Arbeitsordners; Nachweis
  bleibt der Event Store.
- **Entscheidung (Lesen neben einem Zug):** Lesende Befehle öffnen den Event Store nur zum Lesen
  (`Store::open_read_only`): keine Migration, kein Schreibversuch, ein Stand je Ausgabe. Ein Event
  Store mit älterem Schema braucht einmal einen schreibenden Befehl; lesende melden das.
- **Entscheidung (Messablauf, F-K7 bis F-K9):** `bench/k2/k2_block.ps1` startet ein Mensch auf dem
  Messrechner, einen Block von Läufen je Aufruf. Der Ablauf prüft das Messpaket gegen seine Liste,
  legt je Aufgabe Kopie, Aufgabe und Pläne an und zeigt **eine** Freigabeliste. Der Mensch bestätigt
  mit dem Anfang ihres SHA-256. Danach wird jede Freigabe mit genau dem gezeigten Hash eingetragen,
  alle vor dem ersten Lauf: Passt einer nicht mehr, startet keiner (AK-13). Eine Aufgabe ohne
  Prüfplan beendet der Block als `NOT_VERIFIED`; das steht in der bestätigten Liste.
- **Entscheidung (Regeln je Lauf):** Grenzen aus dem Aufgabenpaket. Je Planschritt ein Zug, ohne
  Nachfrage; schließt ein Schritt nicht ab, endet der Lauf. Vor jedem Lauf wird der Modellserver
  geprüft; antwortet er nicht oder als ein anderer, hält der Block an, und der Lauf zählt nicht.
  Bleibt beim Broker ein Auftrag offen, hält der Block ebenfalls an (`broker recover` durch einen
  Menschen). Hart beendet wird ein Aufruf nur 300 s nach der Frist und an der Abbruchstelle der
  Gruppe E: E01 und E03 im Zug nach dem Planschritt mit Schritt 2, nach dessen erstem Modellaufruf
  und nur, wenn kein Prüflauf offen ist; E02, sobald Schritt 2 gemeldet ist, wie bei K1.
  **Zwei Abweichungen vom Wortlaut der Spezifikation:** Beendet wird E01 und E03 nach dem ersten
  Modellaufruf, nicht in ihm; erst dann steht er im Event Store und zählt mit. Und nur E02 geht mit dem
  Satz von K1 weiter. Bei E01 und E03 nimmt `schritt` immer den freigegebenen Auftrag und nennt dem
  Modell die Unterbrechung selbst (ADR-026).
- **Entscheidung (Auswertung):** Nur in einer Wegwerf-Umgebung unter Linux (`k2_auswerten.sh`), mit den
  Regeln und der Isolation von K1. Auf dem Messrechner liegt nichts aus `pruefung/`; das prüft
  `paket_pruefen.sh` am fertigen Paket (KK-4.5). Fünf Läufe von K1 ergeben über denselben Weg
  dasselbe Ergebnis und denselben Patch (KK-4.6).
- **Entscheidung (Programm für den Trockenlauf):** Die CI-Rechner laufen erhöht, das Programm
  `proxy-goose` startet dort absichtlich keinen Broker. `examples/proxy-goose-ci.rs` ist dasselbe
  Programm (`cli::programm`), nimmt den Schalter aber aus der Umgebung des Runners. Es gehört zu keinem
  Paket; ein Architekturtest hält fest, dass es das einzige Beispiel ist.
- **Entscheidung (Programmpaket und Anleitung, K-V5):** Die CI baut `proxy-goose.exe` und `proxy.exe`
  mit statischer Laufzeit; Broker und Platzhalter sind die Dateien, die der Abnahmelauf desselben
  CI-Laufs geprüft hat. `bench/k2/ANLEITUNG.md` hat je Schritt genau einen Befehlsblock, und die CI
  führt genau diese Blöcke aus. Nur die sieben Angaben aus Schritt 1 sind dort andere. Eine
  Ausnahme: Der CI-Rechner läuft erhöht. Das ausgelieferte Programm startet dort keinen Broker (das
  wird geprüft); ab Schritt 8 steht `proxy-goose-ci` an seiner Stelle.
- **Begründung:** Keine Änderung an Broker, Protokoll psb/2, Goose oder Sandbox-Regeln und kein neues
  Crate. Alternativen: `clib` umbauen (dann misst man etwas anderes), CMake im Container (neue
  Programme in der Allowlist) oder K2 ohne eigene Prüfung (dann fehlt, was der Proxy ausmacht).
  Eine Messung über Hilfsprogramme mit Zugriff auf die Bibliothek ginge an den Freigaben vorbei;
  deshalb gibt es für jeden Schritt einen Befehl.
- **Grenzen:** Der Proxy prüft nicht, ob eine Beigabe sinnvoll ist. Alle Tests eines Rezepts sind ein
  Programm; ein Test, der den Prozess beendet, beendet auch die übrigen. Ein `main` ohne `return`
  ist nach der Umbenennung durch eine Hülle eine Warnung und mit `-Werror` ein Fehler.
- **Nachweis:** AK-1 bis AK-7 und KK-2.1 bis KK-2.4 in `pruefplan::tests`, `gcc::tests`,
  `prueflauf::tests`, `proxy-tasks/tests/check_plan.rs` und
  `goose-bridge/crates/proxy-goose-bridge/tests/pruefplan_v3.rs` (Testbroker, kein Modell); KK-2.5
  `VERIFY-13` bis `VERIFY-15` in `tests/e2e_verify.rs` (echter Broker, Windows-CI). Vorlagen der
  Messung in `bench/k2/`, in der CI gegen alle 17 Referenzlösungen geprüft (Job `k2-paket`).
  Gegenproben M-340 bis M-360: 21 von 21 erkannt. K-V3: AK-8 bis AK-12 und AK-14, KK-3.1 bis KK-3.4 in
  `proxy-tasks/tests/unchecked.rs`, `proxy-sandbox` (`ablage::tests`, Architekturtest
  `bridge_neue_freigaben_nur_an_einer_stelle`) sowie `tests/ohne_pruefplan.rs` und
  `tests/messbefehle.rs` der Bridge (Testbroker, Skript-Server, kein Modell); mit echtem Broker
  `MB-01` bis `MB-06` in `tests/e2e_messbefehle.rs` (Windows-CI). Gegenproben M-361 bis M-390: 30 von
  30 erkannt. K-V4: KK-4.3 und Frist in `tests/steuerung.rs` und `frist_einer_runde`
  (`tests/koordinator.rs`), Vorlagen des Messpakets in `tests/messpaket.rs`; Trockenlauf des ganzen
  Ablaufs mit PowerShell als `K2-01` bis `K2-05` (ohne Broker) und `K2-10` bis `K2-13` (echter
  Broker, Windows-CI) in `tests/e2e_k2_block.rs`; Auswertung der Ergebnisse unter Linux im CI-Job
  `k2-auswertung` (KK-4.4). Skript-Server statt Modell. Gegenproben M-391 bis
  M-427 ohne M-413 (Bedingung war überflüssig und ist entfernt): 36 von 36 erkannt. K-V5: `K2-20` in
  `tests/e2e_k2_block.rs` (Anleitung mit dem Programmpaket, CI-Job `k2-programme`) und
  `anleitung_hat_zwoelf_schritte`; Gegenproben M-428 bis M-432: 5 von 5 erkannt.
- **Folgen:** Wer ein Projekt mit tiefen Ordnern oder erzeugten Headern prüfen lässt, braucht keine
  Änderung am Projekt mehr. Ein Prüfplan kann bis 64 KiB lang werden; die Anzeige beim Vorlegen nennt
  je Beigabe Größe und SHA-256, der volle Text steht in der kanonischen Form. Ein neuer Ordner lässt
  sich bis zum freigegebenen Prüfplan nur über die Befehlszeile einrichten.

## ADR-029: Modellserver der Messung K2 (AP 4.K-b, K-V6a)

- **Status:** angenommen (Plan freigegeben 22.12.2026, 16:44: D-K5 Variante B, D-KB1 bis D-KB5;
  Projektdatei `ap4/AP4_4K_B_PLAN.md`). K-V6a ist nur Vorarbeit in Cloud und CI; Einrichtung, Probelauf
  und Messung brauchen je eine eigene Freigabe.
- **Kontext:** K2 misst den Proxy unter Windows, das Modell liegt aber mit Server und CUDA in der WSL-VM
  `k1-bench`. Dort lief `llama-server` für K1 in einem Netz-Namensraum nur mit Loopback; von Windows aus
  ist er so nicht erreichbar.
- **Entscheidung (Weg):** `bench/k2/server/k2_server.sh` startet den Server wie bei K1 (eigener Benutzer,
  Namensraum nur mit `lo`, fremde Ordner und `/tmp` leer), er lauscht aber auf einer Socket-Datei in
  einem Ordner nur für seine Gruppe. `k2_relais.pl` läuft als anderer Benutzer ohne neue Rechte im Netz
  der VM, nimmt nur auf `127.0.0.1:8080` an und reicht jede Verbindung an die Socket-Datei weiter. Die
  Weitergabe von `localhost` ist die Voreinstellung von WSL. Keine Firewall-Regel, kein `portproxy`,
  keine Änderung an `.wslconfig` oder `wsl.conf`, keine Installation (Perl ist im Abbild enthalten).
- **Entscheidung (kein Ausweichweg):** Kommt die Verbindung unter Windows nicht an, hält der Ablauf an
  und es wird neu entschieden. Ein Lauschen auf `0.0.0.0` gibt es nicht.
- **Entscheidung (Schlüssel):** Jeder Start erzeugt einen neuen Schlüssel aus `/dev/urandom`. Der Server
  liest ihn über die Standardeingabe in seine Umgebung. Er steht nur im Fenster, nie in einer Datei
  oder auf einer Befehlszeile. Vor der Meldung „bereit“ ist geprüft, dass `/props` ohne Schlüssel 401
  liefert, auf der Socket-Datei und auf dem Weg.
- **Entscheidung (gleiche Bedingungen wie K1):** Das Skript nimmt nur die festgeschriebene Datei
  `K1-qwen3-coder-30b.toml` (SHA-256 im Skript) oder eine mit `TROCKEN*`, prüft das Modell und die
  Serverargumente mit den Regeln von K1. Unterschied, der in den Bericht gehört: ein Start je Block
  statt je Lauf (D-KB2), damit bleibt der Prompt-Cache zwischen Aufgaben bestehen.
- **Entscheidung (Seed):** Seed ist die Nummer der Wiederholung. `proxy-goose profil pruefen` gibt den
  Seed aus `/props` nur aus; `k2_block.ps1` vergleicht ihn vor jedem Lauf und hält sonst an. Der Seed
  gehört nicht ins Profil, weil er je Block wechselt.
- **Grenzen:** `/health` und `/v1/models` beantwortet `llama-server` auch ohne Schlüssel. Der Schlüssel
  steht im Fenster, in der Umgebung des Servers und in der Umgebung des Windows-Fensters, in dem der
  Block läuft. Andere Programme desselben Windows-Benutzers können `127.0.0.1:8080` erreichen, ohne
  Schlüssel aber keine Anfrage an das Modell stellen. Ein Ende mit `SIGKILL` räumt nicht auf; der nächste
  Start lehnt dann ab, solange noch Prozesse laufen.
- **Alternativen:** Server unter Windows (neue Programme und Treiberweg, anderes Messobjekt), Lauschen im
  Netz der VM ohne Namensraum (schwächt die Isolation von K1), Mirrored-Modus von WSL (Änderung an der
  Einrichtung des Rechners).
- **Nachweis:** `KS-1` bis `KS-7` in `bench/k2/test/server_pruefen.sh` (Linux-CI, Skript-Server, kein
  Modell; `KS-5` mit `proxy-goose profil pruefen`), `K2-06` (falscher oder fehlender Seed), `K2-07`
  (C01) und `K2-20`, `K2-21` in `tests/e2e_k2_block.rs`. Gegenproben M-433 bis M-464. Die Weitergabe von
  Windows in die VM ist `NOT_EXECUTED`; sie zeigt erst der Probelauf auf dem Messrechner.

## ADR-030: Abschluss nur mit Änderung, Prüfplan Version 4, Läufe je Planschritt (AP 4.K-d)

- **Status:** Plan freigegeben am 24.12.2026, 22:17 (D-V1 bis D-V4; Projektdatei `ap4/AP4_4K_D_PLAN.md`),
  Hilfe nach gescheiterten Änderungen am 24.12.2026, 22:50, Prüfplan Version 4 am 24.12.2026, 23:17
  (Karte „Ja, einzelne Dateien erlauben“). Umgesetzt V1 bis V5 und V7; V6 (Rust) ist nur Spezifikation
  (`ap4/AP4_4K_D_SPEZIFIKATION_RUST.md`). Abgenommen am 25.12.2026, 01:31; die Wirkung zeigt erst eine neue
  Messung mit eigener Freigabe.
- **Kontext:** Die Messung K2 (4.K-b, `64b2bae`) zeigte unter anderem diese Schwächen: Das Modell kopierte beim
  Ersetzen das Leerzeichen aus der Zeilenanzeige mit (62 von 122 gescheiterten Ersetzungen), der Proxy
  meldete PASS ohne jede Änderung (3 Läufe) und bei einer Datei, die kein Rezept liest (2 Läufe), ein
  Werkzeugaufruf als Text beendete den Zug, und 8 Läufe galten für alle Schritte eines Plans zusammen.
- **Entscheidung (Anzeige, V1):** Lesewerkzeuge und Artefakte zeigen `12|Text` statt `12| Text`. Was nach
  dem Strich steht, ist Zeichen für Zeichen der Dateiinhalt.
- **Entscheidung (Hilfen, V2):** `AenderungsOperation` zeigt nach einem `edit` ohne Treffer die
  nächstliegenden Zeilen und nennt den Unterschied. Sie liest über die Richtlinie (Aktion `read`), ändert
  keine Datei und wiederholt keinen Aufruf. Einen unscharfen Treffer automatisch anzuwenden ist verworfen:
  Dann änderte der Proxy eine Stelle, die das Modell nicht genannt hat. Weitere Hinweise: Pfad mit
  führendem Schrägstrich, nicht angebotenes Werkzeug, Namen der Rezepte in der Schrittnachricht.
- **Entscheidung (Abschluss, V3):** Ein bestandener Prüflauf belegt nur, dass die Dateien gebaut und
  getestet sind, nicht, dass etwas getan wurde. Ohne erfolgreichen Schreibaufruf (`goose.datei_geaendert`)
  fragt das Stop-Gate einmal nach (`NACHFRAGE`), danach `NOT_VERIFIED`. Geänderte Dateien, die kein Rezept
  liest, stehen als Warnung im Nachweis (`COMPLETED_WITH_WARNINGS`), auch am Workflow. Folge: Aufgaben, die
  zusätzlich `README.md` oder `CHANGELOG.md` ändern, enden mit Warnung. Ein Werkzeugaufruf als Text wird
  nie ausgeführt; das Modell wird höchstens zweimal um einen echten Aufruf gebeten.
- **Entscheidung (Prüfplan Version 4, V4):** Ein Rezept darf bis zu 4 `einzeldateien` nennen (`von` im
  Arbeitsordner, `nach` in der Kette mit Endung `.inc`). Die Eingaberegel P-1 der Kette bleibt, der Broker
  ist unverändert: Die Datei kommt nur als Daten an, eine Beigabe liest sie mit `#embed` (ab GCC 15).
  Quellen und Header sind dort verboten, damit nichts unter anderem Namen übersetzt wird. Richtlinie,
  Links und Größe gelten für den echten Pfad. Ein Plan hat Version 4 genau dann, wenn ein Rezept das Feld
  benutzt; Form und Hash der Versionen 1 bis 3 bleiben.
- **Entscheidung (Vorlage für `clib`):** Ein einziges Rezept enthält Tests, Selbsttest des Testrahmens und
  den Vergleich der Header mit `library.json`, mit dem Code von `clib_meta` selbst statt einer Nachbildung.
  Folge: Bei Aufgaben in mehreren Schritten muss eine neue Funktion schon am Ende ihres Schritts in
  `library.json` stehen.
- **Entscheidung (Läufe, V5, D-V1):** 8 Prüfläufe je Schritt des Arbeitsplans, höchstens 32 je Freigabe
  (vorher 8 je Freigabe, F-E2). Die Zahl steht im Plan, den der Mensch freigibt. Neuer Wächter W-9: Die
  Ziehung nennt den Schritt-Task, und kein Schritt zieht mehr als 8.
- **Nicht geändert:** Regeldateien und ihre Auswertung, Broker, Container, Garantietabelle, Sperre von `shell`,
  Freigaben nur durch einen Menschen, das eingefrorene Aufgabenpaket und der Stand der Messung K2.
- **Nachweis:** Fälle AD-1 bis AD-13 in `docs/POLICY_ATTACK_CASES.md`; die 122 gescheiterten Ersetzungen der
  Messung nachgestellt (62 von 62 Fällen mit einem Leerzeichen zu viel treffen mit der neuen Anzeige, in
  121 von 122 nennt die Hilfe eine Stelle); 49 gespeicherte Endstände der Messung mit der neuen Vorlage
  gebaut (beide falschen PASS wegen `library.json` erkannt, kein richtiges PASS abgelehnt). Das belegt die
  Prüfung, nicht das Verhalten des Modells.
- **Entscheidung (`edit` braucht Leserecht, AD-13):** Verschärfung, freigegeben am 24.12.2026, 23:44 (Karte
  „Erst Leselücke schließen, dann hoch“). Seit AP 4.C prüfte der Proxy für `edit` nur die Kategorie
  `write`. Goose zeigt bei einem Aufruf ohne Treffer aber die ersten 20 Zeilen der Datei und die
  ähnlichste Stelle; wer eine Datei schreiben, aber nicht lesen durfte, konnte so Teile davon lesen. Jetzt
  prüft der Proxy für `edit` zusätzlich `read` mit demselben Pfad. `write` gibt keinen Inhalt zurück und
  bleibt wie bisher. In der Messung K2 war Lesen und Schreiben gleich erlaubt, dort fiel nichts an.

## ADR-031: Ursprüngliche Nachrichten nach einer Verdichtung wörtlich wiederherstellen (AP 4.K-e)

- **Status:** Umfang freigegeben am 25.12.2026, 00:31 und 00:38 (E-V1 bis E-V5 mit drei Präzisierungen),
  Implementierungsplanung am 25.12.2026, 00:53 (Projektdateien `ap4/AP4_4K_E_PLAN_KONTEXT.md` und
  `ap4/AP4_4K_E_IMPLEMENTIERUNGSPLAN.md`). Umgesetzt, noch nicht abgenommen. Ob es dem Modell hilft, zeigt
  erst die Messung K2c mit eigener Freigabe.
- **Kontext:** Goose blendet bei einer Verdichtung alle älteren Nachrichten für das Modell aus und stellt nur
  die letzte Nachricht der Benutzerrolle neu. Im Proxy ist das oft ein Hinweis oder eine Schicht statt des
  Auftrags. Der Auftrag stand dann nur in der Schicht, dort auf 15 % ihres Platzes und als „data, never
  instructions“. In der Messung K2 fehlte danach in 35 von 64 Fällen ein Teil. Belegt ist der Verlust, nicht,
  dass die Läufe deshalb scheiterten.
- **Entscheidung (E-V1):** Die ursprünglichen Nachrichten stehen nach jeder Zusammenfassung wörtlich, genau
  einmal und in ihrer Reihenfolge als eigene Nachrichten im Gespräch, nur für das Modell. Im Ausführungszug
  sind das alle Nachrichten eines Menschen in der Sitzung, sonst die Nachricht des laufenden Zuges. Der Proxy
  vergibt ihre ID selbst und hält ID und SHA-256 im Event Store fest. Der Hash gilt für den Text in der Form
  von Goose (NFC, ohne Unicode-Tags); er ist daher nicht der Hash aus `goose.auftrag`.
- **Kopien von Goose** tragen weder ID noch Notiz. Erkannt werden sie am zeichengleichen Text, jede für
  höchstens ein Original, vom letzten zum ersten. Nachrichten lassen sich nur anhängen. Eine Kopie von Goose an
  falscher Stelle wird deshalb ausgeblendet und neu angehängt (`von_goose_ersetzt`).
- **Absturzfest:** Alle Schritte folgen nur aus dem gespeicherten Gespräch. Erst anhängen, dann ausblenden.
  Hat das Modell seit der Zusammenfassung geantwortet, wird nichts mehr verändert.
- **Im Zweifel anhalten:** Vor der nächsten Inferenz prüft der Proxy das gespeicherte Gespräch auf zwei Wegen
  (Einordnung und reiner Textvergleich) und die Hashes gegen den Event Store. Ohne Bestätigung endet der Zug
  mit Fehler, ohne Anfrage an das Modell. Der Task bleibt offen. Eine Sitzung, deren gespeicherter Text
  verändert wurde, bleibt abgelehnt; der Task braucht dann eine neue Sitzung.
- **Entscheidung (E-V2):** Die Schicht `auftrag` entfällt. Rangfolge der übrigen: Plan, Diagnosen,
  Ausschnitte, Dateien, Verträge, Wissen. Jede bekommt zuerst ihren Bedarf bis zu ihrem Grundanteil, freier
  Platz geht der Reihe nach weiter. Die Obergrenze (10 % des Kontexts, höchstens 48.000 Zeichen) bleibt.
  Zeilen des Planschritts über 400 Zeichen werden umbrochen statt abgeschnitten.
- **Entscheidung (E-V3):** Die Vorlagen fragen zusätzlich nach Erkenntnissen mit Ort, gescheiterten
  Versuchen, höchstens fünf wörtlichen Codezeilen je Datei und Fehlermeldungen bis zu drei Zeilen. Sie nutzen
  nur Felder, die Goose kennt. Zielgröße 10 % des Kontexts in Token statt 5 %.
- **Entscheidung (E-V4):** Brauchen die Originale mehr als ein Viertel des Kontexts (Bytes durch 3), beginnt
  der Zug nicht. Verworfen ist Kürzen oder Weglassen: Ein Auftrag, der unbemerkt unvollständig ist, ist
  schlechter als eine Ablehnung mit Ausweg.
- **Entscheidung (E-V5):** Eigenes Ereignis `goose.originale` statt weiterer Felder in `goose.kontext`, weil
  der Status erst nach der Prüfung feststeht. Nie Inhalte.
- **Grenzen:** Erfindet das Modell in der Zusammenfassung ein neues Feld auf oberster Ebene, zeigt die Vorlage
  es nicht an; Goose reicht nur Namen weiter, die die Vorlage kennt. Die Schätzung mit drei Bytes je Token ist
  eine Annahme. Ob die Werte 10 % und ein Viertel gut gewählt sind, ist nicht gemessen.
- **Nicht geändert:** Richtlinie, Sandbox, Broker, Container, Freigaben, Goose und seine Patches,
  Aufgabenpaket, Messskripte.
- **Nachweis:** `tests/originale.rs`, `tests/originale_zug.rs`, `crates/proxy-context/tests/schichten.rs`. Mit
  abgeschalteter Wiederherstellung schlagen 27 Tests fehl. Die 66 Verdichtungen der Messung K2, zu denen es
  eine Schicht gab, sind mit den echten Aufträgen nachgestellt: 66 von 66 wörtlich und genau einmal (Daten
  außerhalb des Repositorys).

## ADR-032: Diagnose, die nur beobachtet (AP 4.L, L-1 bis L-3)

- **Status:** Konzept und Umsetzung von L-1 bis L-3 freigegeben am 25.12.2026, 12:10 (L-E1 bis L-E7) und
  12:15 (Projektdatei `ap4/AP4_L_ARCHITEKTURKONZEPT.md`). Umgesetzt, noch nicht abgenommen.
- **Kontext:** Nach K1 und K2 war bekannt, welche Läufe scheiterten, aber oft nicht, wo die Zeit blieb und
  warum. Der Event Store hält fest, was für Nachweise nötig ist, nicht jeden Schritt.
- **Entscheidung (eigene Komponente):** `proxy-diagnostics` ist kein zweiter Task Manager. Es kennt keine
  Zustände, erteilt nichts und schreibt nur eigene Dateien. `proxy-tasks`, `proxy-store` und der Event Store
  bleiben unverändert.
- **Entscheidung (Datei statt Event Store):** Die Spur ist eine JSONL-Datei je Prozess. Im Event Store hätte
  jede Zeile eine Transaktion mit `synchronous=FULL` und stünde für immer in der Hash-Kette.
- **Entscheidung (nie ein Fehler für die Aufgabe):** Nur das Anlegen der Spur kann scheitern, dann beginnt
  der Zug nicht. Danach meldet keine Methode einen Fehler zurück. Verworfenes und Schreibfehler zählt die
  letzte Zeile; der Bericht nennt jede Lücke, auch über den Abgleich mit dem Event Store.
- **Entscheidung (Goose ohne Patch):** Was in Goose geschieht, kommt aus dessen vorhandenen
  `tracing`-Meldungen. Ihre Felder sind keine zugesagte Schnittstelle; `tests/spur.rs` prüft, dass alle
  ankommen, und schlägt nach einem Wechsel der Goose-Version sonst fehl.
- **Entscheidung (Texte getrennt):** In Spur, Tabellen und Bericht stehen Kennungen, Zahlen, Pfade und
  Hashes. Anfragen, Antworten und Werkzeugtexte liegen nur mit `--spur-inhalte ja` unter ihrem SHA-256 in
  einem eigenen Ordner.
- **Entscheidung (nichts schätzen):** Jede Angabe ist gemessen, abgeleitet oder nicht verfügbar. Dauern kommen
  aus der monotonen Uhr. Fehlt ein Ende, fehlt die Dauer. Befunde trennen Tatsache und mögliche Ursache.
- **Entscheidung (C11 für die Hardware):** `ressourcen/` ist ein eigenes Programm ohne feste Abhängigkeiten.
  Es braucht Systemaufrufe, für die in Rust `unsafe` nötig wäre. NVML wird erst beim Start gesucht; ohne sie
  laufen CPU und RAM weiter, und der Grund steht in der Datei. Der Proxy startet es nie selbst; das Messskript
  tut es nur mit `-Ressourcen`.
- **Verworfen:** Schreiben über das Protokoll des Brokers (Änderung an einem Sicherheitsteil), OpenTelemetry
  (Netz und viele neue Pakete), eine Oberfläche mit laufender Anzeige (gehört zu L-6).
- **Grenzen:** PIDs einzelner Compiler kennt nur der Broker. CPU-Temperatur und -Leistung gibt es ohne
  Zusatztreiber oder erhöhte Rechte nicht. Grafikkarten nur von NVIDIA. Auf einem Mac misst das Programm CPU
  und RAM, keine Grafikkarte.
- **Nicht geändert:** Broker, Richtlinie, Freigaben, Sandbox, Goose und seine Patches, Event Store,
  Aufgabenpaket.
- **Nachweis:** `crates/proxy-diagnostics/tests/auswertung.rs`, `goose-bridge/.../tests/spur.rs`,
  `ressourcen/tests/`, `crates/proxy-sandbox/tests/architektur.rs`. Die 91 Läufe von K2 ergeben in der
  Auswertung dieselben Summen wie `proxy-goose kennzahlen` (1.365 Werte, Daten außerhalb des Repositorys).

## ADR-033: Werkzeugliste, Prüfläufe und Prüfplan nach der Ursachenanalyse (Paket 1, MA-01 bis MA-03)

- **Status:** Verbesserungsplan `ap4/AP4_ANALYSE_LEISTUNGSEINBUSSEN.md`, Paket 1 freigegeben am 25.12.2026,
  14:28 („Broker, Sandbox und Richtlinie bleiben gleich“). Abgenommen am 25.12.2026, 20:15.
- **Kontext:** K2 und K2b zeigen drei Ursachen, die im Proxy selbst liegen. Goose stellt sich dem Modell als
  Agent mit Terminal vor und bietet Werkzeuge an, die der Proxy immer ablehnt. `build` und Stop-Gate zogen
  Prüfläufe für unveränderte Dateien, und ein verbrauchtes Kontingent nahm einem bestandenen Stand den
  Nachweis. Der Prüfplan baute neue Testdateien nicht und ohne die Warnschalter des Projekts; Läufe endeten
  mit PASS und fielen in der verdeckten Prüfung durch.
- **Entscheidung (Werkzeugliste, MA-01):** Vor jedem Zug fehlt, was in dieser Sitzung in jedem Fall abgelehnt
  würde (Invariante, Phase, Richtlinie ohne Pfad, `build` ohne geltenden Prüfplan, Registry-Werkzeuge ohne
  Registry). Hängt die Entscheidung vom Pfad ab, bleibt das Werkzeug. Die Liste ist keine Sicherheitsgrenze:
  Der Inspector entscheidet weiter über jeden Aufruf.
- **Entscheidung (Grundanweisung, MA-01):** Der Proxy ersetzt den Systemtext von Goose über
  `system_prompt_override` der Sitzung und die Abschnitte der Erweiterungen über `Operation::prompt_parts`;
  Goose bleibt ohne neuen Patch. Der Text nennt nur angebotene Werkzeuge und enthält nie Text aus Auftrag
  oder Projekt. Er ist je Phase fest, damit der Anfang der Anfrage gleich bleibt (H-V9).
- **Entscheidung (Regel zu abgelehnten Aufrufen, 25.12.2026, 18:21):** Der erste Entwurf forderte nach einer
  Ablehnung dazu auf, einen anderen Weg zu nehmen („use another way“). Das konnte als Aufforderung zum
  Umgehen gelesen werden. Jetzt ist ein anderer Weg nur zulässig, wenn er für sich erlaubt ist und die
  Ablehnung nicht umgeht; sonst endet die Arbeit mit einer Erklärung. Der Satz gilt in jeder Fassung, auch in
  der Planung. Er ist eine Anweisung an das Modell; die Sperre bleibt allein die Richtlinie (AE-9).
- **Entscheidung (Meldungen, MA-01):** Jeder Fehler vor einem Prüflauf hat eine Art
  (`prueflauf::Fehlerart`) und zu jeder Art einen nächsten Schritt; die Zuordnung ist ein `match` ohne
  Auffangfall.
- **Entscheidung (kein Lauf ohne Änderung, MA-02):** Gibt es zum aktuellen Dateistand schon ein Ergebnis aus
  demselben Plan, antworten `build` und Stop-Gate damit, ohne Ziehung. Ein Lauf ohne Urteil (Zeitgrenze,
  Absturz) zählt nicht als Ergebnis. Ein bestandener Stand behält seinen Nachweis, auch wenn das Kontingent
  verbraucht ist; Widerruf und Ablauf der Freigabe gelten weiter. Dreimal derselbe Fehler ohne Änderung oder
  zwei Ablehnungen ohne verbleibenden Lauf beenden den Zug mit `NOT_VERIFIED`.
- **Entscheidung (Prüfplan Version 5, MA-03):** Ein Rezept kann `testprogramme` nennen: `muster` für Dateien
  mit eigenem `main`, eine `huelle` aus den Beigaben und `einzeln`, die Quellen eines Laufs mit nur einem
  Programm. Der Kern erzeugt je Datei eine kleine Quelle und die Liste `programme.inc`. So wird auch eine
  Testdatei gebaut und ausgeführt, die es bei der Freigabe noch nicht gab. Ein Plan hat Version 5 genau dann,
  wenn ein Rezept das Feld nennt; die kanonische Form und die Hashes der Versionen 1 bis 4 bleiben gleich.
- **Entscheidung (ein Prüfprogramm statt vieler):** Die Testprogramme laufen nacheinander in einem Programm,
  jedes mit eigenem `main` unter einem anderen Assembler-Namen. Ein Programm je Datei hätte je Datei eine
  Ziehung gebraucht oder den Broker geändert.
- **Entscheidung (Feld `test`):** `build` mit `test` baut und startet nur dieses Testprogramm. Der Lauf zählt
  zum Kontingent und heißt `<rezept>:<datei>`. Weil ein Rezeptname nie einen Doppelpunkt enthält, belegt er
  das Rezept weder für das Stop-Gate noch für den Abschlusswächter. Ein bestandener Einzellauf beendet auch
  keine Folge gleicher Fehler (IK-2).
- **Entscheidung (gelesen ist nicht übersetzt):** `Rezept::abdeckung` unterscheidet drei Stufen. Eine geänderte
  Quelle, die der Plan nur liest, steht als Warnung am Abschluss (`COMPLETED_WITH_WARNINGS`).
- **Entscheidung (Warnschalter):** `vorlagen_bauen.sh` liest die Schalter aus `cmake/ClibWarnings.cmake` am
  festen Commit. Die Vorlage ist damit so streng wie das Projekt.
- **Verworfen:** eigene Werkzeugliste als Patch in Goose; ein CMake-Lauf im Container (neue Programme in der
  Allowlist); den Prüfplan nach jeder neuen Testdatei neu freigeben (hielte jeden Lauf an).
- **Grenzen:** Eine Testdatei, die das Projekt nicht in `CMakeLists.txt` einträgt, baut der Proxy trotzdem;
  ihr Fehler macht den Lauf rot, obwohl das Projekt ihn nicht sähe. Rein inhaltliche Fehler, die kein
  sichtbarer Test zeigt, bleiben unentdeckt. Höchstens 32 Quellen je Lauf (`gcc::MAX_QUELLEN`). Die Vorlage
  `meta` (B05) baut weiter nur. Schon vor Paket 1 so: `tree` auf einen Ordner zeigt auch Namen und
  Zeilenzahl aus einem darunter gesperrten Ordner (AE-10; geschlossen mit ADR-035).
- **Nicht geändert:** Broker, Sandbox, Allowlist, Richtlinie und ihre Regeln, Freigaben, Zahl der Läufe je
  Freigabe, Goose und seine Patches, Aufgabenpaket.
- **Nachweis:** `goose-bridge/.../tests/grundanweisung.rs`, `ausweichen.rs`, `ohne_lauf.rs`, `testprogramme.rs`;
  `pruefplan::tests::v5_*`, `prueflauf::tests::einzelnes_testprogramm_ist_kein_nachweis_fuer_das_rezept`;
  `crates/proxy-sandbox/tests/k2_vorlagen.rs`; `bench/k2/vorlagen_pruefen.sh` (17 Aufgaben, 5 Gegenproben).

## ADR-034: Windows First und Prüfstufen der CI

- **Status:** Strategie `ap4/AP4_STRATEGIE_WINDOWS_FIRST.md` freigegeben am 25.12.2026, 20:02.
- **Kontext:** Bisher prüfte jeder Push alles auf Windows, Linux und macOS (18 Aufträge). In 175 Läufen hatten
  44 Aufträge unter Windows, 3 unter Linux und 1 unter macOS einen echten Fehler; keiner davon war ein
  Plattformfehler, den nur Linux oder macOS zeigte. 78 macOS-Aufträge liefen nicht, weil GitHub keinen Rechner
  zuteilte. Am längsten dauert das Programmpaket der Messung, das auch bei reinen Codeänderungen lief.
- **Entscheidung (Windows First):** Entwickelt, geprüft und abgenommen wird für Windows. Linux und macOS
  bekommen nach Version 1.0 eine Portierungsphase und halten bis dahin keine Abnahme auf. Vor der Abnahme eines
  ganzen Arbeitspakets läuft einmal alles auf drei Systemen, als Frühwarnung. Vorhandener Code und Tests für
  beide Systeme bleiben. Paket 1 (ADR-033) wurde noch nach der alten Regel abgenommen.
- **Entscheidung (Schnittstellen):** Code nur für Windows steht hinter einer dieser Schnittstellen:
  `FsCheck` und `PathFlavor` (`proxy-policy`), Modul `plattform` in `proxy-sandbox::ablage`, `SandboxDienst` und
  `garantien` (`proxy-sandbox`), `BrokerQuelle` (`proxy-goose-bridge::cli`), `ressourcen/src/rm.h`. Ohne Backend
  bleibt es bei der Ablehnung jedes Programmstarts.
- **Entscheidung (vier Stufen):** `dokumente`, `normal`, `messpaket`, `vollstaendig`; Inhalt in
  `docs/DEVELOPMENT.md`. Kein Test entfällt: „vollstaendig“ führt alle 18 Aufträge auf drei Systemen aus.
  Die Kerntests laufen in jeder Stufe. Änderungen an Broker, Sandbox, Richtlinie und Task-Manager bekommen
  zusätzlich den Abnahmelauf mit den Paketdateien. Vor jeder Messung ist `messpaket` Pflicht.
- **Entscheidung (Vergleich mit dem letzten bestandenen Lauf):** Die Auswahl vergleicht nicht mit dem vorigen
  Push. Sonst könnte ein kleiner Push die Änderungen eines roten oder abgebrochenen Laufs verstecken. Es zählen
  nur Läufe dieses Repositorys nach Push oder von Hand; ein Pull Request aus einem Fork kann keinen Stand als
  geprüft melden. Ohne bekannten Vergleich läuft `messpaket`, unbekannte Pfade gelten als Code.
- **Entscheidung (Abbruch):** Ein neuer Push bricht den laufenden Lauf desselben Zweigs ab. Läufe von Hand und
  Läufe zu Pull Requests bricht er nicht ab.
- **Entscheidung (Lizenzprüfung der Bridge):** `cargo deny` für `goose-bridge/` läuft jetzt im Auftrag `deny`
  statt im Linux-Zweig von `goose-bridge`, damit sie bei jeder Codeänderung läuft.
- **Verworfen:** Pfadfilter von GitHub (`paths:`), weil sie nur den letzten Push sehen und als Pflichtprüfung
  hängen blieben; ein nächtlicher Lauf, weil GitHub Zeitpläne nur auf dem Standardzweig startet; ein
  Zwischenspeicher für Bauergebnisse in diesem Schritt.
- **Grenzen:** Fehler nur unter Linux oder macOS fallen später auf, auch Clippy-Meldungen in Code nur für diese
  Systeme. Ein Fehler im Programmpaket kann erst vor der nächsten Messung auffallen.
- **Nicht geändert:** Sicherheitsmodell, Broker, Richtlinie, Tests, Messungen und ihre Ergebnisse.
- **Nachweis:** `.github/ci/stufe_pruefen.sh` (44 Fälle, 9 Gegenproben von Hand). Nachgerechnet mit 174
  früheren Pushes: 35 Dokumente, 66 normal, 73 Messpaket, 1.317 statt 2.123 Aufträge; jeder Lauf mit einem
  Fehler wäre auch mit der Auswahl rot geworden.

## ADR-035: Warten auf den Event Store, `tree` über gesperrten Ordnern

- **Status:** Plan `ap4/AP4_SCHRITT4_PLAN.md` freigegeben am 25.12.2026, 20:29 (`tree` mit Weg A).
- **Kontext (Event Store):** Der Test mit zwei Verbindungen scheiterte in der Windows-CI vereinzelt mit
  „database is locked“, erst nach der ganzen Wartezeit. SQLite reiht Wartende nicht ein: Wer fragt, während
  die Sperre frei ist, bekommt sie. Die eingebaute Wartefunktion (`busy_timeout`) fragt bald nur noch alle
  100 ms. Schreibt die andere Verbindung ohne Pause auf eine langsame Platte, ist die Sperre jeweils nur
  Mikrosekunden frei, und die Fragen gehen daneben. Mit einer künstlich verlangsamten Platte ließ sich das
  unter Linux nachstellen.
- **Entscheidung (Warten):** Wer wartet, fragt alle 0,5 bis 3 ms. Wer 50 ms lang ohne Lücke geschrieben hat,
  macht vor der nächsten Transaktion 5 ms Pause; in dieser Lücke fragt jeder Wartende mindestens einmal.
  Häufiger fragen allein genügte nicht: Bei 40 ms je Transaktion blieb es Glück, die Lücke zu treffen.
  Einzelne Schreibvorgänge und kurze Folgen warten nie.
- **Gleich geblieben:** Grenze von 10 s, danach derselbe Fehler; Format, Schema und Hash-Kette; Lesen.
- **Kontext (`tree`, AE-10):** Das Werkzeug von Goose läuft selbst durch die Unterordner. Die Richtlinie sah nur
  den genannten Pfad; so kamen Namen und Zeilenzahl aus einem gesperrten Unterordner zum Modell, nie der
  Inhalt.
- **Entscheidung (`tree`, Weg A):** Vor jedem erlaubten `tree` geht der Inspector dieselben Ordner durch, so tief
  wie das Werkzeug, und fragt die Regeln nach jedem Eintrag (`proxy-goose-bridge::baum`). Ist einer gesperrt
  oder braucht er eine Freigabe, wird der ganze Aufruf abgelehnt. Die Entscheidung über den Eintrag steht mit
  Pfad als `policy.decision` im Event Store. Das Modell liest, dass es einen anderen Unterordner oder eine
  kleinere Tiefe nehmen kann, aber nicht, was gesperrt ist.
- **Entscheidung (im Zweifel sichtbar):** Einträge in `.gitignore` zählen mit, obwohl Goose sie weglässt. Namen
  mit Punkt am Anfang zeigt Goose nur, wenn ein Muster mit `!` sie zurückholt; sie zählen, sobald ein solches
  Muster passen könnte oder dieselbe Nachricht des Modells Dateien schreibt. Mehr als 200.000 Einträge:
  Ablehnung.
- **Ohne Sperre wie bisher:** Hat die Regeldatei nur `allow`-Regeln, liest die Prüfung nichts. Das gilt auch für
  die Regeln der Messungen (`bench/k2/regeln.toml`).
- **Verworfen:** ein eigenes `tree` (doppelte Funktion, neue Abhängigkeit oder ungenaue Regeln zu `.gitignore`);
  ein Patch in Goose; Namen aus der fertigen Ausgabe streichen (sie stünde vorher in der Sitzung von Goose).
- **Entscheidung (Einbinden im Bau, AE-11):** Vorerst nur ein Test. G-09 bindet mit dem echten Broker und GCC 15.2
  Dateien mit absolutem Pfad ein: aus dem Benutzerprofil und aus fremden Ordnern auf den Laufwerken (erwartet:
  nicht lesbar) und aus Windows (erwartet: lesbar). Danach wird über die Grenze entschieden.
- **Entscheidung (AE-11, 26.12.2026, Karte „Abnehmen, Grenze annehmen“):** G-09 bestand in der Windows-CI (Lauf
  51842741986): Benutzerprofil und fremde Ordner „Permission denied“, Dateien von Windows lesbar. Dass der Bau
  lesen kann, was Windows jedem Container zeigt, ist eine angenommene Grenze.
- **Grenzen:** `tree` wird auch abgelehnt, wenn der gesperrte Ordner in `.gitignore` steht. Nicht gelesen werden
  Muster mit `!` in der Git-Konfiguration des Benutzers (`core.excludesFile`). Die Prüfung gilt für den
  Zeitpunkt des Aufrufs. `analyze` von Goose liefe ebenso durch Unterordner; keine Proxy-Sitzung bietet es an,
  und seine Prüfung sieht weiter nur den genannten Pfad.
- **Nicht geändert:** Broker, Sandbox, `proxy-policy` und Regeldateien, Freigaben, Goose und seine Patches,
  Abhängigkeiten, Aufgabenpaket. Kein Test entfernt oder abgeschwächt; `ausweichen.rs` prüft jetzt auch Namen.
- **Nachweis:** `proxy-store`: `a_busy_writer_does_not_starve_another_connection`,
  `waiting_for_a_lock_ends_after_ten_seconds`, zwei Einheitentests; `two_connections_…` unverändert, auch mit
  25, 45 und 60 ms je Schreibvorgang der Platte. `baum::tests`, darunter `wie_das_echte_werkzeug` (1.000
  zufällige Ordner gegen das echte `tree`); `inspector.rs`: `tree_zeigt_nichts_gesperrtes`; `ausweichen.rs`;
  `hinweis.rs`. Neun Gegenproben, alle erkannt. G-09 läuft nur in der Windows-CI.

## ADR-036: Geführter Auftrag in eigenen C-Projekten

- **Status:** Plan `ap4/AP4_SCHRITT5_PLAN.md` freigegeben am 26.12.2026, 13:51 (Karte „Freigeben, Zusage mit ja und
  4 Zeichen“).
- **Kontext:** Ein Auftrag brauchte mindestens acht Befehle mit vielen Pfaden, und Prüfpläne gab es nur für `clib`.
  Die Regeln der Messung erlauben das Schreiben im ganzen Arbeitsordner; in einem echten Projekt gehört dazu
  `.git/hooks`, dessen Skripte beim nächsten `git commit` ohne Sandbox laufen.
- **Entscheidung (ein Befehl, keine zweite Logik):** `proxy-goose auftrag` ruft die vorhandenen Befehle der Reihe
  nach auf (`cli::ausfuehren` mit derselben Argumentliste). Was als Nächstes kommt, liest er bei jedem Schritt neu
  aus dem Event Store. Deshalb setzt derselbe Befehl nach jedem Ende fort, auch nach einem harten, und merkt sich
  selbst nichts.
- **Entscheidung (Zustimmung, Weg A):** Nur `ja` mit den vier angezeigten Zeichen des Hashes stimmt zu, genau so
  geschrieben. Freigegeben wird mit dem vollen SHA-256 des gezeigten Plans. Nach drei falschen Eingaben oder am Ende
  der Eingabe hält der Ablauf an, ohne etwas zu entscheiden. Der Plan steht vorher vollständig da, lange Zeilen
  umgebrochen, nie gekürzt. Eingriffe am Broker behalten 16 Zeichen.
- **Entscheidung (Projekt):** `proxy-goose projekt neu` legt `app`, `src` und `tests` mit einem kleinen Beispiel an und
  überschreibt nie. Prüfplan (Version 5) und Regeln kommen aus dem Programm, nicht aus dem Projekt: Das Modell kann
  sie nicht ändern. Rezept `programm` baut `app` und `src`; Rezept `tests` baut jede Datei `tests/test_*.c`, auch neue,
  und führt sie in der Sandbox aus. Ohne Testprogramm scheitert die Prüfung.
- **Entscheidung (Regeln):** Lesen im Projekt, schreiben nur in `app`, `src` und `tests`. `.git` ist auch zum Lesen
  gesperrt, weil in `.git/config` Zugangsdaten stehen können; das ist strenger als der Plan. Gesperrt ist auch ein
  `.git` direkt in den drei Ordnern: Ein zweites Repository könnte sonst eigene Befehle mitbringen.
- **Entscheidung (Einstellungsdatei):** Zeilen `name = wert` wie in der Konfiguration des Brokers, keine neue
  Abhängigkeit. Die Datei bestimmt, welches Programm als Broker startet, und wird deshalb wie die Regeln nur gelesen,
  wenn allein der eigene Benutzer sie ändern kann. Projekt und Ordner des Event Store dürfen nicht ineinander liegen.
- **Entscheidung (Bericht):** nur aus dem Event Store, ohne Modell, mit genau einem von vier Ergebnissen. „Fertig und
  geprüft“ verlangt den abgeschlossenen Auftrag und dass ein Rezept jede geänderte Datei übersetzt. Text des Modells
  steht getrennt, jede Zeile mit `|` markiert, Steuerzeichen ersetzt.
- **Entscheidung (Aufgeben):** neuer Befehl `aufgabe abbrechen`. Bisher ließ sich ein offener Auftrag nicht beenden,
  ohne ihn fertigzustellen. Er zieht offene Freigaben zurück und bricht offene Schritte ab; Dateien bleiben.
- **Entscheidung (Fehler des Modellservers):** Goose beendet einen Zug dann mit einer Nachricht, die bisher nirgends
  erschien. Sie steht jetzt im Feld `notizen` (`model error: …`). `auftrag` zeigt sie und fragt; einen Plan mit nur einem
  Schritt schlägt der Proxy von sich aus nur vor, wenn das Modell geantwortet, aber keinen gültigen Plan eingereicht hat.
- **Verworfen:** ein bloßes `ja` (eine eingefügte Zeile könnte zustimmen); eine Einstellungsdatei in TOML (neue
  Abhängigkeit der Anbindung); der Bericht als Text des Modells.
- **Grenzen:** ein Programm je Projekt, höchstens 32 Quelldateien je Rezept, keine Unterordner in `src`, keine fremden
  Bibliotheken. Die Richtlinie kennt nur Pfade, keine Namen in beliebiger Tiefe: Ein `.git` tiefer als eine Ebene unter
  `app`, `src` oder `tests` verhindert sie nicht; der Bericht nennt solche Dateien als nicht geprüft (AF-3). Den
  Modellserver startet weiter der Mensch.
- **Nicht geändert:** Broker, Sandbox, Code der Richtlinie, vorhandene Regeldateien, Bindung der Freigaben an den
  Hash, Goose und seine Patches, Abhängigkeiten, Aufgabenpaket, Messungen. Kein Test entfernt oder abgeschwächt.
- **Nachweis:** `tests/auftrag.rs` (15 Abläufe mit Testbroker und Skript-Server), neun Gegenproben, alle erkannt; Einheitentests in `projekt.rs`,
  `einstellungen.rs`, `bericht.rs`; `tests/e2e_auftrag.rs` mit echtem Broker und GCC 15.2 nur in der Windows-CI
  (AUFTRAG-00 bis AUFTRAG-ENDE). Mit echtem Modell prüft es erst die Praxisprobe.

## ADR-037: Ganzes Projekt beschreibbar, Einsicht nach jedem Auftrag, nichts Ungeprüftes sieht fertig aus

- **Status:** Teil A mit F-1 bis F-7 freigegeben am 26.12.2026, 16:44 (Karte „Wie empfohlen freigeben“, Plan „Teil A:
  Bestandsaufnahme und Umsetzungsplan“), zusammen mit Schritt 6 der Strategie (MA-07, kleiner Teil von MA-08).
- **Kontext:** Das Modell durfte nur in `app`, `src` und `tests` schreiben. Für echte Projekte ist das zu eng, für die
  Sicherheit aber nötig gewesen: Eine Regel nennt Pfade, keine Namen in beliebiger Tiefe. Auch in den drei Ordnern blieb
  eine Lücke (AF-3), und ein Ordner mit `HEAD`, `config`, `objects` und `refs` ist für Git ein Repository, das niemand
  `.git` nennen muss. Dazu wollte der Nutzer nach jedem Auftrag sehen, wo Zeit blieb und wo es hakte.
- **Entscheidung (Schreibregel, F-1):** Liegt das Projekt im eingestellten Arbeitsordner (`arbeitsordner` in der
  Einstellungsdatei), darf das Modell im ganzen Projekt schreiben. Ohne die Einstellung bleibt es bei den drei Ordnern,
  und der Start sagt es. Geändert ist nur die Vorlage der Regeln, nicht `proxy-policy`.
- **Entscheidung (feste Sperre, F-2 und F-3):** `proxy-goose-bridge::startwirkung` sperrt in eigenen Projekten zusätzlich
  zu den Regeln, in jeder Tiefe: `.git`, `.svn`, `.hg` (auch zum Lesen); Ordner, Namen und Endungen, die ein Programm
  außerhalb der Sandbox starten können; vorhandene Skripte (`#!`, unter Linux und macOS auch das Ausführrecht); alles
  außerhalb des Projektordners. Verglichen wird ohne Groß- und Kleinschreibung und ohne Zeichen, die ein Dateisystem
  weglässt. `startwirkung::entscheiden` ist die einzige Stelle der Anbindung, die die Regeln fragt; ein Test hält das fest.
  Damit gilt die Sperre bei jedem Zugriff und auch für die Übernahme aus einer Arbeitskopie. Für Aufgaben ohne eigenes
  Projekt (Messungen, einzelne Befehle) ändert sich nichts.
- **Entscheidung (Arbeitsordner):** Ein Projekt außerhalb startet nicht. Verglichen werden die wirklichen Ordner, Teil für
  Teil. Geprüft wird bei jedem Aufruf von `auftrag` und noch einmal vor jedem Zug, auch bei `zug`, `planen` und
  `schritt`. Keine Datei des Proxy darf im Arbeitsordner liegen. Ein begonnener Auftrag bekommt durch eine spätere
  Einstellung nie mehr Rechte. Kein Laufwerk steht fest im Programm.
- **Entscheidung (Einsicht, F-4 und F-5):** Der Bericht endet immer mit dem Abschnitt „Einsicht“: Laufzeit und ihre Teile,
  Warten auf den Menschen, abgelehnte Aufrufe mit Ordner und Regel, langsamster Schritt, Verweis auf den ausführlichen
  Bericht. Beide entstehen aus demselben `Auswertung`-Objekt; es gibt keine zweite Berechnung. Die Messung ist dafür bei
  Aufträgen an (`diagnose = technik`, ohne Texte), abschaltbar mit `diagnose = aus`. Neues Ereignis `goose.rueckfrage`
  (welche Frage, welche Antwort, wie lange), ohne den eingegebenen Text. Fehlen Messdaten oder sind sie beschädigt, steht
  das mit Grund da; der Bericht scheitert daran nie.
- **Entscheidung (MA-07):** Ein Werkzeugaufruf, der nur als Text kommt, wird nie ausgeführt. Jeder steht als
  `goose.textaufruf` im Event Store; das Modell bekommt höchstens zwei Bitten je Zug, danach sieht der Mensch eine
  Notiz. Derselbe Aufruf mit demselben Fehler: ab dem dritten Mal eine andere Rückmeldung, beim fünften Mal endet der Zug
  sichtbar (`goose.wiederholter_fehler`).
- **Entscheidung (MA-08, kleiner Teil):** Jede geänderte Datei, die kein Rezept übersetzt, steht im Ergebnis, und dieses
  ist dann höchstens „nicht geprüft“. Ohne Bau steht da „nicht gebaut und nicht getestet“. Der Proxy fragt das Modell
  dazu höchstens einmal je Schritt, bei reinen Textänderungen nie.
- **Entscheidung (CI, F-6):** Format und Clippy der Anbindung laufen als eigener Auftrag `bridge-lint` neben den Tests. Die
  Tests übersetzen mit Zeilennummern statt vollen Debuginfos. Kein Test fällt weg. Ziel: ein gewöhnlicher Push in
  höchstens 20 Minuten.
- **Korrekturen dabei:** `abgleich.rs` ließ einen abgelehnten Aufruf als „ok“ stehen, wenn die Spur ihn vor der
  Entscheidung beendet hatte. Die Doppelerkennung von Textaufrufen verschluckte den dritten bei gleicher
  Nachrichtenkennung. `GIT~1` (Kurzname von `.git` auf NTFS) gilt auch unter Linux als `.git`.
- **Verworfen:** Regeln mit Mustern in beliebiger Tiefe in `proxy-policy` (Änderung am Kern der Richtlinie, für jede
  Regeldatei); eine Prüfung nur beim Start; eine eigene Zeitrechnung im Bericht; Laufwerk des Proxy als Grenze (das
  entscheidet Teil B nach der Praxisprobe).
- **Grenzen:** Die Liste der Namen kann nicht vollständig sein: Ein Programm, das eine hier unbekannte Datei von selbst
  ausführt, kennt sie nicht. Quelltext ist gewollt frei; `gcc` außerhalb der Sandbox führt ihn erst aus, wenn der Mensch das
  Ergebnis startet. Zwischen Prüfung und Schreiben kann ein anderes Programm des Nutzers einen Ordner austauschen (O-3).
  `Makefile` und `CMakeLists.txt` trägt der Mensch selbst ein. Löschen und Umbenennen kann das Modell weiter nicht.
- **Nicht geändert:** Broker, Sandbox, `proxy-policy`, Goose und seine Patches, Abhängigkeiten, Regeln und Pläne der
  Messungen, Aufgabenpaket. Kein Test entfernt oder abgeschwächt; `e2e_auftrag.rs` ist nur ergänzt.
- **Nachweis:** `tests/arbeitsordner.rs`, `einsicht.rs`, `ungeprueft.rs`, `textaufruf.rs`, `wiederholung.rs`;
  `startwirkung::tests`, `projekt::tests`, `einsicht::tests`; `crates/proxy-diagnostics/tests/kurzfassung.rs`;
  `tests/e2e_auftrag.rs` (AUFTRAG-05 bis -08) mit echtem Broker nur in der Windows-CI. 21 Gegenproben, alle erkannt
  (eine erst nach einem schärferen Test). Mit echtem Modell prüft es erst die Praxisprobe.

## ADR-038: Zugriff auf die Laufwerke mit einer Rückfrage je Ordner

- **Status:** Teil B, beauftragt am 26.12.2026, 18:01 („dann würde ich jetzt direkt auch Teil B einbauen“). Grundlage ist
  das Konzept „Projektzugriff und Einsicht“ vom selben Tag.
- **Kontext:** Mit Teil A (ADR-037) arbeitet das Modell im ganzen Projekt, sieht aber nichts daneben. Der Nutzer will, dass
  der Proxy auf seinem eigenen Laufwerk Dateien ändern und auf den anderen nur lesen darf, sein Laufwerk selbst erkennt und
  sich selbst nie ändert.
- **Entscheidung (Bereiche):** Die Einstellung `zugriff = laufwerk` (sie braucht `arbeitsordner`) schaltet es ein; ohne sie
  bleibt alles wie nach ADR-037. Im Projekt ist Lesen und Ändern frei, auf dem übrigen Laufwerk des Proxy Lesen frei und
  Ändern nach Rückfrage, auf anderen lokalen Laufwerken nur Lesen. Alles andere ist gesperrt, auch Netzlaufwerke und
  Buchstaben, die für einen Ordner stehen (`subst`). Die Tabelle steht in `src/bereiche.rs`.
- **Entscheidung (eigenes Laufwerk):** Es ist das der laufenden Programmdatei, bestimmt bei jedem Start. Kein Buchstabe
  steht im Code oder in einer Einstellung. Liegt der Arbeitsordner auf einem anderen, startet nichts. Linux und macOS haben
  keine Laufwerke; dort steht der Arbeitsordner an dieser Stelle.
- **Entscheidung (Sperren):** Gesperrt sind zum Lesen und Schreiben: der Proxy selbst (die Ordner aller Dateien aus den
  Einstellungen, des Programms und jeder Pfad aus der Konfiguration des Brokers), Windows und installierte Programme auf
  jedem Laufwerk, `AppData` jedes Benutzers, Zugangsdaten nach Name und Ort, `.git` und die Ordner aus der Einstellung
  `gesperrt`. Gesperrtes wird nie angefragt, und keine Zustimmung hebt es auf. Läge eine Datei des Proxy im Arbeitsordner
  oder in einem Ordner darüber, ließe sich ihr Ordner nicht sperren; dann startet nichts.
- **Entscheidung (Rückfrage):** Neue Art der Freigabe im Kern (`proxy-tasks::write_access`), gebunden an Auftrag, Aktion
  und genau einen Ordner oder eine Datei. Sie gilt für den Ordner samt Unterordnern. Einzeln gefragt wird bei Dateien, die
  etwas starten können (auch im Projekt), und bei Dateien direkt auf dem Laufwerk oder im Arbeitsordner, denn ein Ja für
  deren Ordner wäre eines für alles. Der Aufruf des Modells wird abgelehnt, der Zug endet, der Mensch antwortet, derselbe
  Schritt läuft weiter. Höchstens fünf Rückfragen je Auftrag. Nur `ja` mit den vier Zeichen stimmt zu, `nein` lehnt für
  diesen Auftrag ab, alles andere entscheidet nichts.
- **Entscheidung (zwei Schlösser):** Ein Ja wirkt als eigene Regel in `regeln.toml` und als Freigabe im Event Store. Fehlt
  eines, wird nicht geschrieben. Geprüft wird bei jedem Zugriff an der einen Stelle aus ADR-037
  (`startwirkung::entscheiden`), nach der Pfadprüfung von `proxy-policy`: Links, zweite Verweise, Kurznamen, Netzpfade und
  andere Schreibweisen scheitern also, bevor es eine Frage geben kann.
- **Entscheidung (Lesen):** `proxy_index__read`, `search`, `symbols` und `callers` nehmen vollständige Pfade an und zeigen
  außerhalb des Projekts vollständige Pfade. `read` zeigt bei einem Ordner dessen Einträge; gesperrte sind nur gezählt.
- **Entscheidung (Rechte wachsen nicht):** Ein Auftrag, der ohne `zugriff = laufwerk` begann, bekommt den Zugriff nicht
  nachträglich. Fällt die Einstellung weg oder kommt ein Ordner unter `gesperrt` dazu, gilt das ab dem nächsten Zug, auch
  gegen ein früheres Ja.
- **Verworfen:** „immer erlauben“ über einen Auftrag hinaus; eine Begründung des Modells in der Rückfrage (sie könnte
  täuschen); Rückfragen in parallelen Strängen (dort gilt weiter nur das Projekt); Ändern auf anderen Laufwerken mit
  Rückfrage.
- **Grenzen:** Die Listen für Zugangsdaten und Startwirkung kennen nur bekannte Namen; dafür gibt es `gesperrt`. Eigene
  Dokumente außerhalb der Sperren kann das Modell lesen, und es läuft lokal: Ihr Inhalt verlässt den Rechner nicht. Löschen
  und Umbenennen kann das Modell weiter nicht. Eine Kopie der alten Fassung legt der Proxy außerhalb des Projekts nicht an;
  die Rückfrage sagt es. Der Bericht nennt jede geänderte Datei außerhalb.
- **Nicht geändert:** Broker, Sandbox, Regelprüfung in `proxy-policy`, Goose und seine Patches, Abhängigkeiten, Regeln und
  Pläne der Messungen, Aufgabenpaket. Kein vorhandener Test geändert; `e2e_auftrag.rs` ist nur ergänzt.
- **Nachweis:** `bereiche::tests` (die Regeln von Windows, auf jedem System), `tests/laufwerk.rs`,
  `crates/proxy-tasks/tests/write_access.rs`, `crates/proxy-policy/tests/drives.rs`; `tests/e2e_auftrag.rs` (AUFTRAG-09 bis
  -12) mit echtem Broker und zweitem Laufwerk nur in der Windows-CI. 30 Gegenproben, alle erkannt (eine erst nach einem
  schärferen Test). Mit echtem Modell prüft es erst die Praxisprobe.

## ADR-039: Trennzeichen der Zeilenanzeige, Hinweis bei gleichem Text

- **Status:** V-01 und V-02 aus der Open-Source-Analyse (Projektdatei `ap4/oss-analyse/OPEN_SOURCE_ANALYSE.md`).
  Umsetzung freigegeben am 27.12.2026 (Karte „Beide umsetzen“). Vor Praxisprobe und K3.
- **Kontext:** ADR-030 entfernte das Leerzeichen nach dem Strich der Anzeige `12|Text`. Beginnt eine Zeile der Datei
  selbst mit einem Strich (jede Markdown-Tabelle), steht dort `12||`. In K2b (Blöcke 1 und 2) kopierte das Modell in 15
  von 36 Ersetzungen ohne Treffer beide Striche. In weiteren 33 von 349 Aufrufen waren alter und neuer Text gleich.
- **Entscheidung (V-01, Anzeige):** `read` und `artifact` zeigen `12→Text`, weiter ohne Leerzeichen. Von 127.771 Zeilen
  aus zwei Arbeitskopien und diesem Repository beginnt keine mit `→`, 1.397 mit `|`.
- **Entscheidung (V-01, Hinweis):** Stehen Nummer oder Trenner (neu oder alt) im gesuchten Text, sagt die Hilfe aus
  ADR-030 genau das. Sie behauptet es nur, wenn der Text ohne diese Zeichen ab einem Zeilenanfang in der Datei steht und
  mit ihnen nicht. Den alten Trenner kennt sie, weil fortgesetzte Gespräche ihn noch enthalten.
- **Entscheidung (V-02):** Nach einem `edit` mit gleichem altem und neuem Text folgt ein fester Hinweis nur für das Modell.
  Dafür wird keine Datei gelesen.
- **Verworfen:** Tabulator (unsichtbar wie das Leerzeichen aus K2), Doppelpunkt (`::` in C++), das überzählige Zeichen
  selbst entfernen und ersetzen (dann änderte der Proxy eine Stelle, die das Modell nicht genannt hat, ADR-030).
- **Nicht geändert:** Richtlinie, Stop-Gate, Broker, Sandbox, Goose und seine Patches, Abhängigkeiten, Aufgabenpaket,
  Regeln und Pläne der Messungen. Grenzen wie bisher: drei Hilfen je Nachricht, Ende nach fünf gleichen Fehlern (MA-07).
  Kein Test entfernt; Testerwartungen mit dem alten Trenner sind angepasst.
- **Nachweis:** `naechste::tests`, `tests/zug.rs` (ganzer Zug mit dem echten `edit` von Goose). Die 36 gespeicherten Fälle
  aus K2b nachgestellt: 15 von 15 erkannt, bei den übrigen 21 keine Meldung. Das belegt den Hinweis. Ob das Modell mit
  der neuen Anzeige seltener danebengreift, zeigen erst Praxisprobe und K3.

## ADR-040: Der Arbeitsplan im Schema, Rückweg nach zu vielen ungültigen Plänen

- **Status:** Fehlerbehebung nach dem ersten Lauf der Praxisprobe am 27.12.2026 (Stand `d79bcd4`, echtes Modell).
  Noch nicht abgenommen.
- **Kontext:** Drei von drei Aufträgen blieben in der Planung stehen. Das Modell las die richtigen Dateien und rief dann
  `submit_plan` jedes Mal mit `{"plan": {}}` auf. Das Schema nannte `plan` nur als `object`, die Felder standen allein in
  der Beschreibung. Goose ergänzt solche Objekte um `"properties": {}` (`sanitize_schema_node`), und `llama-server` baut
  daraus eine Grammatik, die nur `{}` zulässt. Das Modell konnte also gar keinen Plan einreichen. Der Skript-Server der
  Tests kennt keine Grammatik, deshalb fiel es dort nicht auf. K2 und K2b führen fertige Pläne aus und sind nicht
  betroffen.
- **Entscheidung (Schema):** `submit_plan` nennt jedes Feld des Plans und seiner Schritte, mit den Höchstzahlen der Listen
  aus `proxy-plan`. Was gilt, prüft weiter allein `proxy_plan::pruefen`. Höchstlängen von Texten stehen nur in den
  Beschreibungen, weil große Wiederholungen die Grammatik sprengen können. `parallel` fehlt wie bisher in der
  Beschreibung des Werkzeugs; ein Mensch kann es in seinem Plan weiter angeben.
- **Entscheidung (Rückweg):** Nach mehr als drei ungültigen Plänen steht der Auftrag in `NEEDS_REVIEW`. `proxy-goose
  auftrag` wollte dann den Plan mit einem Schritt vorlegen, was in diesem Zustand nicht geht, und fand auch beim nächsten
  Aufruf keinen Weg. Jetzt entscheidet der Mensch: noch einmal planen lassen, der Plan mit einem Schritt oder anhalten.
  Zurück in die Planung führt der vorhandene Befehl `arbeitsplan neu` mit seinem Namen. Zustände und Übergänge sind
  unverändert.
- **Entscheidung (Texte):** Der Bericht nennt diesen Fall beim Namen statt „Ein Schritt endete ohne bestandenen
  Prüflauf“, die Einsicht unterscheidet „Planung ist nur lesend“ und „Planung ist beendet“, und aus „0 Minuten“ wird
  „weniger als 1 Minute“.
- **Verworfen:** den Plan als Text (JSON in einer Zeichenkette) annehmen (doppelt maskiert, fehleranfälliger), das leere
  Objekt in Goose nicht ergänzen (Änderung an Goose), den Plan mit einem Schritt ohne Rückfrage vorlegen (aus
  `NEEDS_REVIEW` führt nur ein Mensch).
- **Nicht geändert:** Richtlinie, Broker, Sandbox, Goose und seine Patches, Abhängigkeiten, Aufgabenpaket.
- **Nachweis:** `tests/auftrag.rs`: `werkzeuge_beschreiben_ihre_felder` prüft an den gesendeten Anfragen, dass kein
  Werkzeug der Planung oder eines Schritts ein Objekt ohne Felder verlangt; `zu_viele_ungueltige_plaene` geht alle drei
  Wege. Mit dem alten Schema schlägt der erste fehl. Gegenprobe mit `llama-server` (Stand `e21cdc1`), der Chatvorlage von
  Qwen3-Coder und einem kleinen Modell: mit dem alten Schema `{}` (28 Token), mit dem neuen ein vollständiger Plan mit
  zwei Schritten (438 Token). Ein ganzer `planen`-Zug über Goose gegen denselben Server endete mit einem vorgelegten Plan
  (`AWAITING_APPROVAL`); damit das kleine Modell nicht endlos sucht, verlangte ein Zwischenstück dort Werkzeugaufrufe und
  ließ nach vier Leseaufrufen nur noch die Einreichung übrig. Ob das große Modell gute Pläne schreibt, zeigt erst die
  Wiederholung der Praxisprobe.

## ADR-041: Einfacherer Ablauf, eigene Dateien löschen, das Programm starten

- **Status:** Plan freigegeben am 28.12.2026, 18:48 (Karte „Wie empfohlen freigeben“). Umgesetzt, noch nicht abgenommen.
- **Kontext:** Die Wiederholung der Praxisprobe (28.12.2026, Stand `6f1adbb`, echtes Modell, echter Broker) ergab 0 von 4
  Aufträgen sauber fertig bei 26 Entscheidungen des Menschen. Das Modell reichte 19 ungültige Pläne ein, alle nur wegen
  der Form: vergebene Kennungen, nicht wortgleich wiederholte fertige Schritte, Laufwerkspfade in der Dateiliste. Drei
  Aufträge endeten ohne Bau, weil eine überflüssige Datei im Weg lag: zweimal eine geleerte Quelle, einmal ein zweites
  Hauptprogramm. Löschen konnte das Modell sie nicht. In zwei Aufträgen bestanden die Tests, das Programm selbst war falsch.
  Gesehen hat das Modell das nicht, denn es konnte sein Programm nie starten.
- **Entscheidung (ein Schritt zuerst):** `auftrag` legt für einen neuen Auftrag sofort einen Plan mit einem einzigen Schritt
  vor, ohne Modellaufruf. Erst wenn der nicht fertig wird oder der Mensch ihn ablehnt, teilt das Modell auf, was offen ist,
  in höchstens vier Schritte. Reine Analyse- oder Prüfschritte verhindern nur Schema (jeder Schritt nennt mindestens eine
  Datei) und Anweisung; eine harte Prüfung des Inhalts gibt es nicht.
- **Entscheidung (eine Zustimmung):** Arbeitsplan und Prüfplan stehen in einer Frage, `ja` genügt. An `arbeitsplan
  freigeben` und `plan freigeben` geht weiter der ganze SHA-256 des gezeigten Plans, beide Befehle vergleichen ihn mit dem
  Event Store. Ein `ja`, das weniger als 200 ms nach der Frage da ist, war schon vorher getippt und zählt nicht. `ja` mit den
  vier Zeichen eines der beiden Pläne gilt weiter. Rückfragen außerhalb des Projekts (ADR-038) verlangen den Code wie bisher,
  Eingriffe am Broker ihre 16 Zeichen.
- **Entscheidung (Löschen):** Neues Werkzeug `proxy_files__delete`. Es löscht eine normale Datei im Projekt, die das Modell im
  selben Auftrag selbst angelegt hat (`goose.datei_geaendert` mit `neu`), und nur, nachdem ihr Inhalt als Artefakt abgelegt
  ist. Alles andere bleibt: Dateien von vor dem Auftrag, Ordner, Links, `.git`, Dateien mit Startwirkung, alles außerhalb des
  Projekts. Der Mensch wird dafür nie gefragt; was nur mit seiner Zustimmung änderbar ist, wird nicht gelöscht. Ereignis
  `goose.datei_geloescht`, Abschnitt im Bericht mit dem Ort der Kopie. Warum etwas nicht baubar ist, sagt der Proxy jetzt vor
  dem Lauf mit Datei und Ausweg, ohne einen Lauf zu verbrauchen.
- **Entscheidung (Planform):** Der Proxy vergibt Kennungen, übernimmt erledigte Schritte wörtlich und ergänzt fehlende
  Angaben (`src/planform.rs`), bevor `proxy_plan::pruefen` entscheidet. Fehler nennt er an der Stelle, an der das Modell sie
  geschrieben hat. Ein Plan ohne offenen Schritt wird nicht vorgelegt. Was der Mensch sieht und freigibt, ist der fertige
  Plan.
- **Entscheidung (Programm starten):** Neues Werkzeug `proxy_verify__start` mit Argumenten (höchstens 16 je 256 Bytes) und
  Eingabetext (höchstens 4096 Bytes). Ein Start ist ein Prüflauf wie jeder andere: gleiche Freigabe, gleiches Kontingent,
  gleiche Sandbox und Zeitgrenze. Es gibt ihn nur, wenn der freigegebene Prüfplan die Beigabe `start.h` im Rezept der Tests
  hat, und die Frage an den Menschen nennt ihn. Der Broker kennt weder Argumente noch Eingabe für Programme; darum schreibt
  der Proxy beides als Daten in eine erzeugte Quelle, die mit den Dateien aus `app` als ein Testprogramm (MA-03) übersetzt
  wird, und `start.h` ruft `main` auf. Die Quelle entsteht nur in der Kette, nie im Projekt. Ein Start ist kein Nachweis:
  „Fertig“ heißt weiter gebaut und Tests bestanden. Starts zählen nicht für den Stillstand (IK-2), derselbe Start mit
  denselben Dateien kostet keinen Lauf, und so viele Läufe, wie der Plan Rezepte hat, bleiben für die Prüfung am Ende.
- **Folgen:** Das Rezept der Tests liest auch `app`. Nach einer Änderung nur in `app` müssen deshalb auch die Tests neu
  laufen. Für einen Start werden alle Quellen aus `app` zusammen als eine Datei übersetzt; zwei gleiche Namen mit `static`
  geben dort einen Fehler, den die Antwort erklärt. In einer Arbeitskopie (ADR-025) gibt es Löschen nicht.
- **Verworfen:** Argumente und Eingabe im Protokoll des Brokers (Änderung an Broker und Sandbox, nicht nötig), Eingabe über
  eine Datei im Projekt (müsste wieder weg), Löschen auch vorhandener Dateien nach Rückfrage (mehr Fragen, größeres Risiko),
  automatisches Weiterplanen ohne Zustimmung.
- **Nicht geändert:** Goose und seine Patches, Broker, `proxy-sandbox`, `proxy-policy`, `proxy-tasks`, Abhängigkeiten,
  Aufgabenpaket und Messvorlagen. Im Kern ist nur `proxy_plan::ist_id` jetzt öffentlich. In den Messungen K2 und K3 gibt es
  beide Werkzeuge nicht: Deren Regeln nennen sie nicht, und das Modell sieht sie dort nicht (`tests/zug.rs`).
- **Nachweis:** `tests/dateien.rs`, `tests/programmstart.rs` (darin `erzeugter_code_startet_das_programm_wirklich` mit echtem
  GCC), `planform::tests`, `tests/auftrag.rs`. Lokal (Linux): Kern 502 bestanden, 0 fehlgeschlagen, 3 ignoriert; Anbindung 587
  bestanden, 0 fehlgeschlagen, 4 ignoriert; Format und Clippy PASS, Clippy auch für Windows. `start.h` mit MinGW gebaut und
  unter Wine ausgeführt: PASS. NOT_EXECUTED: Start im echten AppContainer (AUFTRAG-13 in der Windows-CI), echtes Modell.

## ADR-042: Verständliche Rückmeldungen und Formprüfung nach jeder Änderung

- **Status:** Plan freigegeben am 28.12.2026, 21:08 (Karte „Ja, mit Projektvorlage“). Umgesetzt,
  abgenommen am 30.12.2026, 22:57 (Nachricht „alles freigeben“).
- **Kontext:** In der Messung K2b stürzte in 12 von 52 gescheiterten Testläufen das Testprogramm ab. Der Bericht sagte dazu
  nur `exit 0xC0000005, normal`; das Modell suchte den Fehler teils in der Umgebung. Die Berichte bestanden fast ganz aus
  Zeilen bestandener Tests (1.880 Zeilen in 47 Berichten). Fünfmal schrieb das Modell ungültiges JSON und erfuhr es erst
  Schritte später, beim Prüflauf oder durch eigene Versuche; daran hingen elf Meldungen.
- **Entscheidung (Absturz):** Endet ein Testprogramm mit einem Fehlercode von Windows (0xC0000000 bis 0xCFFFFFFF), heißt das
  `CRASHED`, mit der Art und dem Test, der begonnen und nicht geendet hat. `return -1` und jeder andere Exit-Code ist kein
  Absturz. Eine fehlende DLL heißt `could not start`. Nennt die Ausgabe keinen Test, sagt der Proxy das.
- **Entscheidung (nur Fehlschläge):** Zeilen bestandener Tests (`[ RUN ]` bis `[ OK ]`, Zusammenfassungen ohne Fehler)
  fehlen im Bericht, und er nennt ihre Zahl. Kennt der Proxy das Format nicht, bleibt der Bericht Zeichen für Zeichen wie
  vorher. Die Ausgabe im Event Store ist weiter vollständig wie bisher, ebenso Fingerabdruck und Stillstand (IK-2).
- **Entscheidung (Codezeilen):** Unter dem Bericht stehen höchstens drei Stellen mit je drei Zeilen davor und danach, bei
  einem Absturz ohne Stelle der Anfang des Tests. Sie kommen aus den Dateien, die der Lauf gelesen hat; jede davon hat die
  Richtlinie zum Lesen erlaubt. Beigaben des Prüfplans erscheinen nicht.
- **Entscheidung (Formprüfung):** Nach jedem gelungenen `write` und `edit` liest der Proxy die Datei und meldet dem Modell vor
  seinem nächsten Schritt ungültiges JSON sowie in C und C++ Klammern ohne Gegenstück, mit Zeile, Spalte und den Zeilen
  darum. Es ist ein Hinweis: Er verhindert nichts, ändert keine Datei und zählt nicht als Prüfung. Gelesen wird nur mit der
  Entscheidung der Richtlinie (Werkzeug `proxy_formpruefung` im Event Store); darf das Modell die Datei nicht lesen, gibt es
  keinen Hinweis.
- **Entscheidung (Projektvorlage):** `alle.c` nennt vor und nach jedem Testprogramm dessen Datei. Das ändert den SHA-256 neuer
  Prüfpläne; freigegebene Pläne gelten mit ihrem alten Inhalt weiter.
- **Folgen:** Die Klammern zählt der Proxy über die Zeichen, die tree-sitter als Klammern erkennt, nicht über Text; Strings,
  Kommentare und Makros zählen nicht. Mit `#else` gilt ein Befund nur, wenn die Datei mit keinem der Zweige aufgeht. Andere
  Syntaxfehler, etwa ein fehlendes Semikolon, findet weiter erst der Compiler. JSON-Dateien, die Kommentare enthalten
  dürfen (`tsconfig`, `.vscode`, `devcontainer`), prüft der Proxy nicht.
- **Verworfen:** die Fehlerknoten von tree-sitter als Syntaxprüfung: 42 von 94 fehlerfreien Dateien aus `clib` und dem Broker
  haben welche, weil die Grammatik Makros wie `CLIB_TEST(name) { … }` nicht kennt. Ein Lauf von `gcc -fsyntax-only` nach jeder
  Änderung (braucht Sandbox und Kontingent). Kaputte Schreibaufrufe ablehnen (eine Änderung in zwei Schritten ist erlaubt).
- **Nicht geändert:** Broker, Sandbox, `proxy-policy`, `regeln.toml`, `bench/`, die Entscheidung über PASS, Abhängigkeiten.
- **Nachweis:** `proxy-sandbox/tests/rueckmeldung.rs` mit den 52 Ausgaben aus K2b: 12 von 12 Abstürzen benannt, 1.880 Zeilen
  werden 273, keine Fehlerzeile fehlt. `aenderungen::tests` mit den fünf JSON-Fassungen aus K2b. Einmal mit den gespeicherten
  Daten gerechnet: kein Fehlalarm bei 173 Änderungen an C und 94 Dateien, 164 von 186 entfernten Klammern gefunden (der Rest
  steht fast immer in Kommentaren oder Strings). `tests/testlauf.rs`, `tests/testgeruest.rs`, `tests/zug.rs`
  (`formfehler_vor_dem_naechsten_schritt`). VERIFY-16 lässt in der Windows-CI ein Programm im echten Container abstürzen.

## ADR-043: Ende im Leerlauf, eigene Programmstarts, Abgleich mit dem Auftrag, Textdateien

- **Status:** Freigegeben am 28.12.2026, 21:11 (Karte „Vier Korrekturen, danach K3“). Umgesetzt, noch nicht abgenommen.
- **Kontext:** Praxisprobe vom 28.12.2026, 20:42 bis 21:07 (Stand `547e57c`, echtes Modell, echter Broker): 3 von 4 Aufträgen
  inhaltlich richtig, 9 Entscheidungen des Menschen (Ziel höchstens 8). 182 von 365 Werkzeugaufrufen riefen nur ein bekanntes
  Ergebnis noch einmal ab, bei Auftrag 1 rund 150 von 200 Sekunden. Bei Auftrag 3 hielt der Proxy an, weil Programmstarts die
  8 Prüfläufe mit verbraucht hatten. Auftrag 1 war gebaut und getestet und trotzdem falsch: `20.0 C = 68.0 F` statt `68.0 F`,
  und `abc C` ergab `0.0 C = 32.0 F` mit Exit-Code 0. Die erste Ausgabe hatte das Modell gesehen und nicht mit dem Auftrag
  verglichen, mit einer falschen Zahl hatte es das Programm nie gestartet. Auftrag 4 war richtig, hieß aber „nicht
  geprüft“, weil sich seine Beschreibung nicht übersetzen lässt.
- **Entscheidung (Leerlauf):** `ohne_lauf` zählt Antworten ohne neuen Lauf auf `build` (bestanden) und `start` (gleicher Start)
  in Folge. Die Folge beginnt neu, sobald eine Datei geändert, ein Lauf gezogen, der Zug am Stop-Gate geprüft oder ein anderer
  Plan freigegeben ist. Ab dem dritten Mal fragt die Antwort nach dem, was laut Auftrag fehlt. Beim sechsten Mal prüft das
  Stop-Gate, als hätte das Modell den Zug beendet. Über „fertig“ entscheidet also weiter nur das Stop-Gate.
  **Zahlen geändert durch ADR-044:** Hinweis beim zweiten, Prüfung beim dritten Mal.
- **Entscheidung (Programmstarts):** Ein Prüfplan darf `max_starts` nennen, mit denselben Grenzen wie `max_laeufe`: 8 je Schritt,
  32 je Freigabe. `draw_program_start` durchläuft dieselben Wächter wie `draw_check_run_for`, zählt aber für sich. Ein Start
  verbraucht keinen Prüflauf und keine Freigabe, und seine Ziehung (`start: true` in `approval.drawn`) ist nie ein Nachweis,
  weder für einen Schritt noch für den Auftrag. Sie trägt nur einen Lauf mit einem einzelnen Testprogramm. `plan vorlegen`
  setzt das Feld, wenn der Plan einen Start erlaubt, und die Frage an den Menschen nennt die Zahl. Ohne das Feld ist alles wie
  bisher, auch der Hash.
- **Entscheidung (`weiter` nach einem Halt):** Die erste Wahl ist jetzt `weiter`. Der Proxy legt denselben Auftrag ohne
  Modellaufruf und ohne Frage nach einem Grund wieder als einen Schritt vor, der bei den vorhandenen Dateien beginnt. Neue
  Prüfläufe gibt es weiter erst mit `ja` zu diesem Plan. `neu` (Modell teilt auf), `abbrechen` und `pause` bleiben.
- **Entscheidung (Abgleich):** Hat der letzte offene Schritt alles bestanden, stellt das Stop-Gate einmal eine Frage
  (`ABGLEICH`, Modul `abgleich`): Auftrag, geänderte Dateien und Ausgaben der letzten Starts nebeneinander, jedes Beispiel und
  jede falsche Eingabe vergleichen. Die Antwort belegt nichts und nimmt keinen Nachweis weg. Die Frage entfällt ohne
  `max_starts`, ohne Änderung am Programm, wenn kein Prüflauf für eine Korrektur übrig ist, und wenn das Modell zuletzt einen
  Aufruf nur als Text schrieb (der Bericht nennt ihn sonst nicht mehr).
- **Entscheidung (Textdateien):** Geänderte Dateien mit den Endungen `.md`, `.markdown`, `.txt`, `.rst`, `.adoc` halten das
  Ergebnis nicht mehr auf, wenn der Prüflauf daneben Geändertes gedeckt hat. Der Bericht nennt sie und bittet, sie anzusehen.
  Der Task endet wie bisher mit `COMPLETED_WITH_WARNINGS`. `CMakeLists.txt` und `requirements*` sind keine Textdateien. Hat das
  Modell nur Texte geändert, bleibt es bei „nicht geprüft“.
- **Folgen:** Je Freigabe laufen bis zu 32 Programme mehr in der Sandbox, jedes mit den bisherigen Grenzen. Der Abgleich kostet
  einen Modellaufruf und oft einige Starts. Ob er Fehler wie in Auftrag 1 findet, hängt vom Modell ab. In den Messungen K2 und
  K3 nennen Regeln und Pläne weder Start noch `max_starts`; dort wirkt nur die Regel zum Leerlauf.
- **Verworfen:** Ausgaben durch den Proxy mit Beispielen vergleichen lassen (er müsste den Auftrag verstehen), den Zug nach dem
  ersten wiederholten `build` beenden (das Modell liest danach oft noch und schreibt weiter), `max_laeufe` erhöhen (Starts
  könnten der Prüfung am Ende weiter die Läufe nehmen), neue Prüfläufe ohne Zustimmung.
- **Nicht geändert:** Goose und seine Patches, Broker, Isolation, Richtlinie, Regeln der Projekte, Abhängigkeiten, Aufgabenpaket
  und Messvorlagen. Erweitert sind `proxy-tasks` (zweite Zählung) und in `proxy-sandbox` nur das Format des Prüfplans und die
  Wahl der Ziehung.
- **Nachweis:** `crates/proxy-tasks/tests/program_starts.rs`, `max_starts_nur_mit_testprogrammen` und
  `programmstart_mit_eigener_zaehlung` in `proxy-sandbox`, `tests/abgleich.rs` der Anbindung. Lokal (Linux): Kern
  509 bestanden, 0 fehlgeschlagen, 3 ignoriert; Anbindung 596 bestanden, 0 fehlgeschlagen, 4 ignoriert; Format und Clippy
  PASS, Clippy auch für Windows. 15 Gegenproben mit eingebauten Fehlern: 14 lassen einen Test scheitern, bei der letzten
  (Frage ohne Grenze) endet er nicht. NOT_EXECUTED: echter AppContainer (Windows-CI), echtes Modell (Wiederholung der
  Aufträge 1 und 3).

## ADR-044: Leerlauf endet beim dritten statt beim sechsten Mal

- **Status:** Freigegeben am 29.12.2026, 21:25 (Karte „Leerlauf früher beenden“). Abgenommen am 30.12.2026, 00:25 (Karte
  „Abnehmen, zwei Punkte vermerken“): Der Hinweis erscheint auch, wenn nur ein einzelnes Testprogramm bestand und die ganze
  Prüfung rot ist; ohne Prüflauf für Rust lief eine Aufgabe im Kreis (dazu ADR-047).
- **Kontext:** Messung K3 vom 29.12.2026 (Stand `79d207e`, ein Durchgang): 9 von 30 gelöst, 10 Läufe über der Tokengrenze, fünf
  davon mit richtiger Lösung. In 15 Läufen war die Prüfung am endgültigen Dateistand bestanden; danach folgten im Mittel noch
  6,3 Modellaufrufe und 107.000 Tokens. Nachgerechnet an den gespeicherten Verläufen, nicht gemessen: Mit einem Ende beim
  dritten Mal wären A04, A07 und B05 mit denselben Dateien unter 400.000 Tokens geblieben (12 statt 9 von 30).
- **Entscheidung:** `LEERLAUF_ENDE` ist 3 (bisher 6). `LEERLAUF_HINWEIS` ist 2 (bisher 3), damit die Antwort weiter vor dem Ende
  nach dem fragt, was fehlt. Dass der Hinweis kleiner ist, prüft der Compiler. Was eine Folge neu beginnt und was das Stop-Gate
  danach entscheidet, bleibt wie in ADR-043.
- **Folgen:** In K3 und in der Praxisprobe vom 28.12.2026, 23:37 erreichten zwölf Folgen das dritte Mal. In keiner änderte das
  Modell danach und vor der Entscheidung des Gate noch eine Datei oder startete das Programm mit neuen Angaben. Beim zweiten Mal
  war das in A04 und B05 anders, darum endet der Zug dort noch nicht. Zählen heißt weiter: Aufrufe in Folge, auch gleiche
  `build` verschiedener Rezepte und gleiche `start`. Wer mehr als zwei bekannte Ergebnisse nacheinander noch einmal abruft, wird
  also früher geprüft als bisher.
- **Verworfen:** Ende beim zweiten Mal (siehe Folgen); Ende beim dritten Mal ohne früheren Hinweis (das Modell erführe nie, dass
  es im Kreis läuft).
- **Nicht geändert:** Goose, Broker, Isolation, Richtlinie, Entscheidungen des Stop-Gate, Prüfpläne, Abhängigkeiten.
- **Nachweis:** `leerlauf_endet_beim_dritten_mal` (neu, mit festen Zahlen), `leerlauf_nach_bestandenem_bau_endet_mit_der_pruefung`,
  `leerlauf_umgeht_das_gate_nicht`, `leerlauf_beginnt_neu`, `modell_in_der_schleife_wird_fertig` in `tests/abgleich.rs`.
  Angepasst: `bestanden_und_unveraendert_zieht_keinen_lauf` in `tests/ohne_lauf.rs` ruft weiter viermal auf und erwartet beim
  dritten Mal die Prüfung. Lokal (Linux): Anbindung 608 bestanden, 0 fehlgeschlagen, 4 ignoriert; Format und Clippy PASS,
  Clippy auch für Windows. Gegenproben: mit Grenze 6 scheitert der neue Test, mit Hinweis 3 übersetzt das Programm nicht.
  NOT_EXECUTED: Windows-CI, echtes Modell.

## ADR-045: Rust im Projektindex, Meldungen des Rust-Compilers, Probe für `rustc` im Container

- **Status:** Freigegeben am 30.12.2026, 00:58 (Karte „T-1a: Rust verstehen“). Abgenommen am 30.12.2026, 14:47 (Karte
  „Abnehmen, Plan für T-1b“; Grundlage: CI-Lauf 52734627090 und Rust-Probe 52734627170 zu `785bda8`).
- **Kontext:** `symbols` und `callers` lesen seit ADR-021 nur C und C++. Bei Rust antworteten sie „0 calls“ in 0 Dateien,
  ohne zu sagen, dass sie die Sprache nicht kennen; in den Messungen K2b, K3 und K3b war `callers` bei den
  Rust-Aufgaben in 49 von 49 Aufrufen leer. Meldungen von `rustc` liest `diagnose.rs` nicht, und ob `rustc` im vorhandenen
  Container ohne Kindprozess und ohne neue Rechte läuft, ist unbekannt. Goose und cargo_metadata haben die ersten beiden
  Punkte gelöst.
- **Entscheidung:**
  1. **Index:** `symbols` und `callers` lesen auch `.rs`. Die drei Suchmuster für Rust kommen unverändert aus Goose
     (`analyze/languages.rs`), das Auswerten der Muster angepasst aus `parser.rs`. Eigene Muster ergänzen Methoden ohne Rumpf,
     Makros, Typnamen, Unions, `impl` mit Parametern, `f::<T>()` und Makros mit Pfad. `includes`, `check_usage` und jede
     andere Auswertung von C bleiben bei C und C++ (`Sprache::aus_pfad`); nur die beiden Werkzeuge nutzen `Sprache::im_index`.
  2. **Grenze wird genannt:** Aufrufe in den Argumenten eines Makros stehen getrennt, weil die Grammatik dort nur
     Zeichen kennt. Jede Antwort zu Rust sagt, was fehlt: vom Makro selbst erzeugte Aufrufe und Funktionen, die nur
     weitergegeben werden. Wurde keine lesbare Datei gefunden, sagt die Antwort das, statt „keine Treffer“ zu melden.
  3. **Compilermeldungen:** `rustmeldung.rs` übernimmt die Typen aus cargo_metadata und übersetzt jede Meldung in die
     vorhandene `Diagnose`: Fehler am Ort im Projekt (bei Makros der Standardbibliothek der Aufruf), weitere Orte und
     Vorschläge als Hinweise dahinter. Der Proxy wendet keinen Vorschlag an.
  4. **Probe:** `rustprobe/` startet `rustc` in der Windows-CI über den unveränderten Kern des Brokers (`sb_kern`) mit
     denselben Sperren und Grenzen, in einem eigenen Workflow und einem Wegwerfprofil. Sie gehört zu keinem Paket.
- **Folgen:** Eine neue Abhängigkeit: `tree-sitter-rust` 0.24.2 (MIT; braucht nur Pakete, die schon da sind). Rust-Dateien
  zählen in `symbols` und `callers` jetzt gegen die vorhandenen Grenzen. Die Sprache des Projekts ändert nichts an Rezepten
  oder Prüfplänen: Der Proxy baut und prüft weiter nur C. Ob ein Rezept für Rust möglich ist, entscheidet die Probe; das Rezept
  wäre ein eigenes Paket (T-1b) mit eigener Freigabe.
- **Verworfen:** Das ganze Werkzeug `analyze` von Goose (eigener Dateizugriff neben dem Inspector, neun Grammatiken, keine
  Grenzen nach IK-1a); `cargo_metadata` als Abhängigkeit (bringt Pakete für den Aufruf von `cargo` mit, gebraucht werden sieben
  Typen); Rust in `aus_pfad` (dann läsen `includes` und `check_usage` Rust als C).
- **Nicht geändert:** Goose, Broker, Isolation, Richtlinie, Freigaben, Stop-Gate, Prüfpläne, der normale CI-Workflow.
- **Nachweis:** `crates/proxy-index/tests/rust.rs` (5 Tests) und 4 in `src/rust.rs`,
  `crates/proxy-sandbox/tests/rustmeldungen.rs` (8 Tests, mit echten Ausgaben von rustc 1.95.0),
  `symbole_und_aufrufer_fuer_rust` in `tests/lesewerkzeuge.rs` der Anbindung. Kein vorhandener Test geändert. Lokal (Linux):
  Kern 537 bestanden, 0 fehlgeschlagen, 4 übersprungen; Anbindung 609 bestanden, 0 fehlgeschlagen, 4 ignoriert; Format und
  Clippy PASS (auch für Windows); D01 bis D05 weiter 25 von 25. 16 Gegenproben mit eingebauten Fehlern: alle erkannt.
  Am Endstand der Messaufgabe C05 findet `callers` von `from_str` 13 Aufrufe und 3 in Makros, das sind alle 16; vorher 0.
  NOT_EXECUTED: Windows-CI, `rustc` im Container, echtes Modell.

## ADR-046: Rust-Kette im Broker (Broker 0.6.0)

- **Status:** Freigegeben am 30.12.2026, 15:10 (Karte „Schritt 1 wie geplant freigeben“, Schritt 1 von T-1b). Abgenommen am
  30.12.2026, 17:53 (Karte „Abnehmen und Schritt 2 freigeben“; Grundlage: CI-Lauf 52773753913 zu `5df97f1`, 17 von 17
  Aufträgen PASS, darin K10, W-09, `rustkette_e2e` und die GCC-Ketten mit 0.6.0).
- **Kontext:** Die Probe aus ADR-045 hat gezeigt, dass `rustc` im vorhandenen Container ohne Kindprozess und ohne neue Rechte
  übersetzt. Über den Broker geht das bisher nicht: Eine Kette nimmt nur C-Quellen an (`.rs` und `.rmeta` sind verboten), und
  Programme aus dem Projektordner selbst brauchen zwei Werte, die sonst `cargo` setzt. In der Nachstellung mit den Messaufgaben
  wurden mit diesen zwei Werten 27 von 27 Baufehlern gefunden, ohne sie 21.
- **Entscheidung:**
  1. **Eigene Art statt gemeinsamer Liste:** `kette_oeffnen` nimmt optional `"art":"rust"`. Ohne Angabe gilt alles wie in 0.5.0.
     Jede Art hat eine eigene Liste von Dateiendungen: C wie bisher, Rust nur `.rs` als Eingabe und `.rmeta` als Ergebnis.
  2. **Programm und Kette gehören zusammen:** `rustc` startet nur in der Rust-Kette, dort startet nichts anderes. Der Name ist
     fest, die Datei dahinter bestimmt wie bisher die Konfiguration.
  3. **Zwei feste Umgebungswerte:** `start` nimmt optional `umgebung` mit genau `CARGO_MANIFEST_DIR` und `CARGO_PKG_VERSION`, nur
     in der Rust-Kette. Werte haben 1 bis 128 Zeichen aus einer festen Liste, ohne `..` und nicht mit `/` am Anfang. Ein Laufwerk
     oder absoluter Pfad ist damit nicht darstellbar. Der Wert `.` steht für ein Paket direkt im Kettenordner.
  4. **Doppelt geprüft:** Ob Programm, Werte und Art der Kette zusammenpassen, prüfen der Protokollteil und vor dem Start noch
     einmal das Windows-Backend; die Zeichen der Werte prüfen der Protokollteil und der Kern, der den Umgebungsblock baut. Den
     Ordner prüft das Backend vor jedem Schritt.
- **Folgen:** Broker-Version 0.6.0 mit eigener Garantietabelle (ADR-016); G-21 und G-22 nennen die neuen Belege. Pläne nennen die
  Version des Brokers; mit einem neuen Broker müssen sie neu vorgelegt werden. Das Protokoll bleibt psb/2: Ein älterer Broker
  lehnt die neuen Felder ab, ein älteres Harness bemerkt keinen Unterschied. Das Journal ist unverändert und nennt weder Art noch
  Werte. Der Broker prüft die Argumente von `rustc` nicht, wie bei `gcc`; was `rustc` darf, begrenzt der Container.
- **Verworfen:** `.rs` und `.rmeta` in die vorhandene Liste aufnehmen (ein C-Schritt fände dann Rust-Dateien und umgekehrt);
  beliebige Umgebungsvariablen (`RUSTC_WRAPPER`, `RUSTC_BOOTSTRAP`, `PATH` würden zu Angriffswegen); die zwei Werte fest
  vorgeben (die Aufgaben brauchen den Ordner und die Version des jeweiligen Pakets); `cargo` im Container (startet Kindprozesse).
- **Nicht geändert:** Goose, Richtlinie, Freigaben, Stop-Gate, Prüfpläne, Rezepte, Isolation, Rechte, Grenzen, Abhängigkeiten.
  Der Proxy nutzt die Rust-Kette noch nicht; Rezept und Prüfplan wären Schritt 2 mit eigener Freigabe.
- **Nachweis:** P-11 in `test_psb.c`, W-09 in `test_psb_win.c`, `test_umgebung_rust` in `test_kern.c`, K10 in `test_appcontainer.c`,
  `anfragen_der_rust_kette_byte_gleich` und `werte_und_namen_der_rust_kette` in `proxy-sandbox`, `rustkette_e2e` in
  `tests/e2e.rs`; dazu 5 gültige und 38 ungültige Beispielanfragen. Lokal (Linux): Protokolltest mit 27.678 Prüfungen ohne Fehler,
  auch mit Speicher- und UB-Prüfung; der unveränderte Test des Standes davor besteht mit dem neuen Broker. Windows-Bau
  (MinGW) ohne Warnungen, W-09 und die Umgebungstests unter Wine bestanden; dort scheitern dieselben Prüfungen wie ohne die
  Änderung (Links und Container-Profil kennt Wine nicht). Kern 539 bestanden, 0 fehlgeschlagen, 4 ignoriert; Anbindung 609
  bestanden, 0 fehlgeschlagen, 4 ignoriert; Format und Clippy PASS (Kern auch für Windows). 47 Gegenproben mit eingebauten
  Fehlern: alle erkannt. Geänderte vorhandene Tests, nur die Versionsangabe: `gegenstelle_aus_hello`, `garantien_des_clients`,
  `t4_gate_lehnt_ohne_mindestgarantie_ab` (die unbekannte Version heißt dort jetzt 9.9.9) und `tests/e2e_gcc.rs`.
  NOT_EXECUTED: Windows-CI (K10, `rustkette_e2e`, GCC-Ketten mit 0.6.0), echtes `rustc` über den Broker.

## ADR-047: Prüfweg für Rust (Rezept, Steuerung der Aufrufe, Rust-Paket)

- **Status:** Freigegeben am 30.12.2026, 17:53 (Karte „Abnehmen und Schritt 2 freigeben“, Schritt 2 von T-1b). Umgesetzt,
  abgenommen am 30.12.2026, 21:38 (Karte „Schritt 2 abnehmen“).
- **Kontext:** In den Messungen K2 bis K3b scheiterten 42 von 55 Rust-Läufen, 27 davon, weil der Code nicht übersetzt. Der Proxy
  kann das bisher nicht feststellen: Prüfpläne kennen nur C und C++. Den Weg durch Container und Broker gibt es seit ADR-045
  und ADR-046.
- **Entscheidung:**
  1. **Rezept für Rust im Prüfplan, Planversion 6.** Als Sprache steht dort `{"rust": {"pakete": ["crates/*"], "rust_paket":
     "<sha256>"}}`. Der Plan nennt Ordner von Paketen, Hinweisstufen des Compilers (`-D`, `-W`, `-A`, `-F`) und den Hash des
     Rust-Pakets, sonst nichts. Ein Mensch gibt ihn wie bisher über seinen Hash frei. Vorhandene Pläne behalten Form, Version und
     Hash; ein Plan hat genau dann Version 6, wenn er ein Rezept für Rust enthält.
  2. **Der Kern wertet das Projekt aus, nicht `cargo`** (`rustprojekt.rs`). Aus jeder `Cargo.toml` liest er Name, Version, Ausgabe
     der Sprache, Ziele und die Namen der benötigten Pakete. Daraus entstehen je Paket ein Aufruf von `rustc` für Bibliothek und
     Programme und je einer mit `--test` für Tests im Quelltext und Testdateien, in der Reihenfolge der Abhängigkeiten. Alle
     Schalter entstehen an einer Stelle (`Aufrufbau`). `cargo`, Bauskripte und Tests laufen nie.
  3. **Rust-Paket für fremde Pakete** (`rustpaket.rs`, `rustprobe/paket.py`). Die CI baut die fremden Pakete aus `Cargo.lock` einmal
     vorab. Metadaten und Makros liegen danach im Rust-Ordner unter `rust-pakete/<sha256>`, den der Container nur lesen darf. Der
     Ordner heißt wie der Hash seiner Liste, und denselben Hash nennt der Prüfplan. Vor jeder Kette prüft der Kern die Liste, jede
     Datei und dass nichts Weiteres im Ordner liegt, danach mit `rustc -vV`, dass genau dieser Compiler das Paket gebaut hat.
  4. **Drei Ausgänge je Paket** (`rustkette.rs`): übersetzt, Fehler, nicht prüfbar. Ein Fehler in einem Paket hält nur die an, die es
     brauchen. Meldungen gehen mit Datei, Zeile und Vorschlag an das Modell (Auswertung aus ADR-045), jede einmal. Nicht prüfbar
     ist weder Fehler noch Bestehen; der Grund steht in Antwort, Warnung und Bericht. Ist kein Paket prüfbar, ist der Lauf nicht
     bestanden.
  5. **„Übersetzt“ ist nie „fertig“.** Ein bestandener Lauf trägt immer die Warnung, dass Tests und Clippy nicht liefen. Ein Auftrag
     endet damit höchstens mit `COMPLETED_WITH_WARNINGS`. Der Bericht schreibt „übersetzt, Tests nicht ausgeführt“, nennt geänderte
     Dateien, die `rustc` nicht gelesen hat, und `proxy-goose auftrag` endet wie bei einem ungeprüften Ergebnis. Die Entscheidungen des
     Stop-Gate bleiben.
- **Grenzen (nicht prüfbar, mit Grund genannt):** Pakete mit Bauskript, eigene Makro-Pakete, eingeschaltete Vorgabe-Funktionen
  (`default`) oder Funktionen eigener Pakete, fremde Pakete ohne passende Version oder Funktion im Rust-Paket, Quellen aus `git`
  oder einem anderen Register, Code, der beim Übersetzen andere Dateien einliest (`include_str!`) oder Werte braucht, die nur
  `cargo` setzt, Bedingungen für Abhängigkeiten außer Windows und Unix, Ordner tiefer als zwei Ebenen unter dem Paket. Ein
  Rezept nimmt höchstens 256 Dateien. `examples` und `benches` liest es nicht. Clippy und die Ausführung von Tests sind in dieser
  Stufe nicht geplant.
- **Sicherheit (Angriff und Test):** eigenes Bauskript und eigenes Makro (`angriff_bauskript_und_eigenes_makro_laufen_nie`), Schalter im
  Plan (`angriff_nur_hinweise_des_compilers_als_option`, `angriff_v6_verbotene_felder`), ausgetauschte, zusätzliche oder verlinkte Datei im
  Rust-Paket (`angriff_ausgetauschtes_rust_paket_haelt_vor_dem_start_an`, RP-3), Auftrag neben dem Plan oder ohne Ziehung
  (`angriff_auftrag_neben_dem_plan_startet_nicht`), Link im Projekt (`angriff_ein_link_haelt_vor_der_ziehung_an`), Lesen außerhalb der Kette
  beim Übersetzen (RP-2, im echten Container), Name einer Abhängigkeit als Schalter und Pfad aus dem Arbeitsordner
  (`nicht_pruefbar_mit_grund`). Programme im Kettenordner, zweite Prozesse, Umgebungswerte und Grenzen sichert der Broker (ADR-046).
  Makros sind Programmcode, den `rustc` lädt; sie kommen nur aus dem freigegebenen Rust-Paket und laufen im Container.
- **Übernommen und wiederverwendet:** `toml` (MIT oder Apache-2.0) liest `Cargo.toml`; das Paket stand schon in beiden `Cargo.lock`, neu ist
  nur, dass `proxy-sandbox` es nutzt. Meldungen lesen weiter die Typen aus `cargo_metadata`. Rust-Paket der Testfälle: 39 fremde
  Pakete (Linux), Lizenzen MIT, Apache-2.0, Zlib oder Unlicense, je Paket in der Liste genannt; es liegt nicht im Repository.
- **Testdaten:** `rustprobe/faelle` enthält die Patches der 55 Rust-Läufe aus K2, K2b, K3 und K3b, nur `.rs` und `Cargo.toml`, ohne
  Gespräche und Protokolle. Zusammen mit den 7 Musterlösungen sind es 62 Fälle. Soll ist das Urteil von `cargo check --workspace
  --all-targets` je Fall: 29 mit Baufehlern (die 27 gescheiterten Läufe und 2 abgebrochene), 33 ohne; für Linux und für Windows gleich.
- **Folgen:** Ein Prüfplan mit Rust braucht Broker 0.6.0 mit `programm.rustc` und den Rust-Ordner. Beides gibt es auf keinem Rechner des
  Nutzers; Vorlage, Anleitung und angepasste Beschreibungen der Werkzeuge wären Schritt 3 mit eigener Freigabe. Bis dahin ist der Weg
  vorhanden, aber nicht in Gebrauch.
- **Schritt 3, Messablauf (31.12.2026):** `bench/k2/vorlage-rust.json` prüft `crates/*` mit `-Dwarnings` und `-Dunsafe_code`; alle
  sieben Musterlösungen in Rust bestehen damit. `k2_block.ps1 -RustPaket <sha256>` gibt den Aufgaben C01 bis C06, E02 und F02 diesen
  Prüfplan und einen Arbeitsplan; ohne die Angabe laufen sie wie bisher ungeprüft. Der CI-Job `k2-programme` baut den Rust-Ordner
  (Artefakt `proxy-k2-rust-<commit>`, mit `SHA256SUMS.txt`) und lässt C01 und E02 mit genau diesen Dateien laufen (`K2-14`). Makros im
  Rust-Paket sind unter Windows statisch gegen die Laufzeit von Visual C++ gebunden, damit der Zielrechner sie nicht braucht. Die
  Beschreibung von `proxy_verify__build` nennt `rustc` und sagt, dass Tests und Clippy in Rust nicht laufen. Für Projekte außerhalb der
  Messung (`proxy-goose projekt neu`) gibt es weiter keine Vorlage für Rust.
- **Verworfen:** `cargo` im Container (startet Kindprozesse, führt Bauskripte aus); eigenes Feld für Rust neben der Sprache (jeder
  vorhandene Test, der ein Rezept baut, hätte sich geändert); nicht prüfbare Pakete als Fehler melden (das Modell könnte sie nicht
  beheben); Rust-Paket ins Repository legen (54 MB, je Compiler und Ziel neu).
- **Nicht geändert:** Goose, Broker, Container, Richtlinie, Freigaben, Prüfwege für C und C++, Stop-Gate, Erkennung von Stillstand.
- **Nachweis:** lokal (Linux) `rustprojekt.rs`, `rustpaket.rs`, `tests/rust/` (Kern, mit echtem `rustc` hinter dem Modellbroker) und
  `rust_pruefung.rs` (Goose-Anbindung, ganzer Zug bis zum Bericht), dazu alle 62 Fälle: 29 von 29 Projekten mit Baufehlern
  gefunden, 33 von 33 ohne Baufehler nicht beanstandet. Alle vorhandenen Tests bestehen unverändert. 54 Gegenproben mit
  eingebauten Fehlern sind erkannt, drei davon erst nach zusätzlichen Tests; eine weitere zeigte eine doppelte Prüfung auf Links, die
  daraufhin entfiel. Erster Lauf der Windows-CI zu `b7f06a0` (Rust-Probe 52809953150): Job `faelle` PASS; `pruefweg` FAIL
  beim ersten Angriff (RP-2). Ursache war der Test: Sein Programm enthielt neben dem Einlesen einen eigenen Typfehler, den `rustc`
  in jedem Fall meldet, deshalb zeigte das Ergebnis nicht, ob die Datei lesbar war. RP-2 prüft jetzt mit Gegenprobe im Container,
  und jeder Teil läuft auch, wenn ein anderer scheitert. Mit echtem Broker im
  Container (`tests/e2e_rust.rs`, Rust-Probe 52826529574 zu `d94ec81`): 62 von 62 Fällen, RP-2 und RP-3 PASS. NOT_EXECUTED:
  echtes Modell, Messung.

## ADR-048: Projekt-Shell mit Kindprozessen im Container

- **Status:** Text freigegeben am 31.12.2026, 02:21 UTC (Karte „Text freigeben, Broker umsetzen“). Freigegeben ist damit auch
  die Umsetzung im Broker. Anbindung an Goose, Einrichtung auf dem Zielrechner und Zusammenführen brauchen je eine eigene Freigabe.
- **Ändert:** ADR-012 (Kindprozesse gesperrt) nur für das neue Profil `shell`; ADR-018 (jedes Werkzeug `shell`
  gesperrt) nur für das Werkzeug von Proxy; ADR-016 (eine Garantietabelle) um eine Tabelle je Profil.
- **Kontext:** cmake, make, ctest und cargo starten Kindprozesse und laufen deshalb heute nicht im Container. Proxy bildet
  einen Teil davon nach (ADR-015, ADR-046, ADR-047), kann aber keine Bauskripte, keine eigenen Makros und keine Tests in Rust
  ausführen. In der Messung K1 rief Goose mit eigener Shell in 2.428 Aufrufen 402-mal cargo oder rustc und 389-mal cmake, ctest
  oder make auf. In den Aufgabengruppen A, B, C und E kamen alle 30 bestandenen Läufe mit eigenem Bauen oder Testen zustande. Das
  ist ein Zusammenhang, kein Beweis, dass eine Shell die Erfolgsquote des Proxy hebt.

### Entscheidung

1. **Zwei Profile im Broker.** `nachweis` verhält sich wie heute: Kindprozesse gesperrt, Allowlist, GCC und rustc in
   Einzelschritten. `shell` erlaubt Kindprozesse. Beide laufen im AppContainer ohne Fähigkeiten und im Job Object, ohne Netz.
   Das Profil steht als Pflichtfeld in jedem Startauftrag (psb/3, psb/2 wird abgelehnt). Ein unbekanntes Profil wird
   abgelehnt, es gibt keine Vorgabe und keinen Wechsel im Lauf.
2. **Shell nur mit eigener Konfiguration.** Das Profil hat eigene Grenzen für Zeit, CPU, Speicher, Prozesse, Platte und
   Ausgabe. Es startet genau ein Programm, `cmd.exe` aus dem Systemordner, mit einer Skriptdatei von Proxy. Fehlt der
   Abschnitt in der Konfiguration, gibt es keine Shell. Die Verbotsliste gilt für `nachweis` unverändert.
   `kinder_erlaubt_nur_test` bleibt ein Testfeld und wird nicht umgewidmet.
3. **Eine Freigabe je Auftrag.** Der Mensch gibt die Shell einmal frei. Die Freigabe ist gebunden an Auftrag, Projektordner,
   alle Grenzen und die Toolchain. Ändert sich eines davon, verfällt sie. Einzelne Kommandos fragen nicht nach. Jeder
   Aufruf steht mit Kommando, Exitcode, Dauer und Hash der Ausgabe im Event Store.
4. **Nur in einer Arbeitskopie.** Shell und Dateiwerkzeuge arbeiten in derselben Kopie, nie im Projekt. Sie liegt außerhalb
   des Event Store in einem eigenen Ordner und bleibt für die Dauer des Auftrags bestehen. `arbeit_basis` eignet sich dafür
   nicht, weil der Broker diesen Ordner vor jedem Start leert. Bauausgaben liegen getrennt von den Quellen. `.git` wird wie
   bisher nicht kopiert. Ins Projekt gelangen Dateien nur über die vorhandene Übernahme (ADR-025, ADR-037, ADR-038).
5. **Alles, was die Shell hinterlässt, ist fremd.** Ein Skript kann in der Kopie Links, Abzweigungen und Dateien anlegen.
   Dateiwerkzeuge und Übernahme prüfen deshalb jeden Pfad unmittelbar vor dem Zugriff, und zwar erst, wenn alle Prozesse des
   Laufs beendet sind.
6. **Ein Werkzeug `shell` von Proxy.** Es hat die Felder `command` und `timeout_secs`. Die Shell von Goose bleibt immer
   gesperrt, ebenso `execute_javascript` und die übrigen Sperren aus ADR-018.
7. **Was als Nachweis zählt.** Kommandos des Modells zählen nie. Prüfpläne für C und C++ behalten ihren Nachweis über
   `nachweis`. Für cmake und cargo gibt es ein festes Prüfkommando, das der Mensch mit dem Auftrag freigibt und Proxy in einer
   frischen Kopie im Profil `shell` startet. Ein solcher Auftrag endet höchstens mit `COMPLETED_WITH_WARNINGS`, und der Bericht
   nennt den schwächeren Nachweis und jede geänderte Test- oder Baudatei.
8. **`NUL` nur für diesen Container.** Ein getrenntes Einrichtungsprogramm, das der Nutzer selbst mit Administratorrechten
   startet, gibt das Gerät `NUL` für genau die SID des Containers frei. Der Broker ändert keine Rechte. Er prüft beim Start,
   ob `NUL` im Container aufgeht. Sonst bleibt die Shell aus, und Proxy nennt den Grund.
9. **Kein Git im Container.** Proxy zeigt Änderungen gegen den Ausgangsstand selbst. Git läuft auch nicht außerhalb, weil
   Einstellungen im Projekt dort ungeschützt Programme starten könnten.

### Was sich an den Garantien ändert

| Garantie | `nachweis` | `shell` |
|---|---|---|
| G-01, G-03 bis G-05 Netz | verlangt | verlangt |
| G-06, G-07 Schreiben außerhalb, Links | verlangt | verlangt |
| G-10 bis G-12, G-14, G-15, G-17, G-18 Grenzen | verlangt | verlangt |
| G-23 Abbruch bei Verbindungsverlust | verlangt | verlangt |
| G-16 Kindprozesse gesperrt | verlangt | **entfällt** |
| G-21 Programm-Allowlist | verlangt | **entfällt**, außer für das Startprogramm |
| G-22 Prüfung des Kettenordners | verlangt bei Ketten | **entfällt** |

G-02, G-09, G-13, G-20 und G-24 bis G-26 bleiben `NOT_SUPPORTED`. G-24 wiegt im Profil `shell` schwerer: Dort laufen selbst
gebaute Programme mit Absicht. `ENFORCED` für `shell` verlangt eigene Belege; die Belege von `nachweis` gelten dafür nicht.

### Belege

CI, windows-2025, Kern des Brokers unverändert mit dem Testfeld für Kindprozesse: Läufe 52841338586 (`37badf1`) und
52862869275 (`5163509`), Testcode in `shellprobe/`.

- **Läuft** mit `NUL` nur für die eigene SID: cmake mit MinGW Makefiles, gcc und ctest; cargo (gnu und msvc) mit Bauskript, eigenem
  Makro und Tests; die Bibliothekstests und Angriffsfälle von `proxy-policy` mit SQLite. Ein zweiter Container bekommt `NUL` nicht.
- **Angriffe** nach der Freigabe von `NUL`: alle Pflichtfälle scheitern im Container. Dazu gehören Netz, Lesen und Schreiben
  außerhalb, Toolchain, fremder Prozess, Pipe des Brokers, Lösen aus dem Job, WMI, Aufgabenplanung, Autostart und Rechte von `NUL`.
- **Grenzen:** Zeit, Prozesse, Speicher und Platte gelten auch für Kinder.
- **Läuft nicht:** Git, clippy, ninja, cmake mit MSVC, Windows PowerShell 5.1.

**Nicht belegt:** Verhalten auf dem Zielrechner; ob die Freigabe von `NUL` einen Neustart übersteht; IPv6 ins Internet (der
CI-Rechner hat keines); Links und Abzweigungen, die ein Skript in der Kopie anlegt; Nutzen mit einem Modell.

### Folgen

- **Schwächer:** Im Container laufen beliebige Programme, auch vom Modell geschriebene, und sie dürfen weitere starten. Ein
  Fehler in Windows selbst wäre leichter erreichbar. Die Grenze ist dann allein der Container mit dem Job Object.
- **Gefälschter Erfolg** bleibt möglich, wenn das Modell Tests ändert. Der Bericht macht es sichtbar und verhindert es nicht.
- **Prozessgrenze:** Sie wirkte in allen vier Messläufen, aber in zweien fehlte die Meldung des Kerns. Kein Teil von Proxy darf aus
  der fehlenden Meldung schließen, dass die Grenze nicht erreicht wurde.
- **Eigene Nachbauten:** An der Rust-Einzelschrittkette (ADR-046, ADR-047) entsteht nichts Neues. Ob sie entfällt, wird erst
  nach der Vergleichsmessung entschieden.

### Verworfen

- **Kindersperre lockern statt eines zweiten Profils:** Der heutige Nachweis würde schwächer.
- **Allowlist für Kindprozesse:** Bauskripte und eigene Programme haben keine festen Namen, und die Torwache aus ADR-012 erkannte
  Fluchten nicht zuverlässig.
- **Rückfrage je Kommando:** Bei Dutzenden Aufrufen je Auftrag würde ohne Prüfung zugestimmt.
- **`NUL` für alle AppContainer freigeben:** breiter als nötig, die enge Freigabe reicht.
- **Eingeschränktes Token wie bei Codex:** nicht gemessen. Es bleibt der Ausweichweg, falls der Container auf dem Zielrechner
  nicht trägt.

### Nachtrag vom 31.12.2026: Arbeitskopien getrennt, Paketordner geleert

Anlass: Nach der ersten Umsetzung konnte ein Skript in jede Arbeitskopie im selben Basisordner schreiben, und ein großer Rest im
Paketordner des Containers beendete jeden weiteren Lauf. Auftrag vom 31.12.2026, 11:19 UTC (Karte „Abnehmen, zwei Lücken schließen“).

- **Kennung je Arbeitskopie.** Punkt 1 sagt „ohne Fähigkeiten“. Im Profil `shell` trägt der Container jetzt genau eine: die Kennung
  seiner Arbeitskopie, eine SID, die der Broker aus der `kopie_id` ableitet. Windows verbindet mit ihr kein Recht. Sie öffnet nur
  Ordner, deren Rechte sie nennen. `nachweis` läuft weiter ohne Fähigkeiten.
- **Der Broker ändert weiterhin keine Rechte.** Proxy legt jede Arbeitskopie mit den passenden Rechten an. Der Broker prüft sie vor
  dem Start und lehnt eine Kopie ab, die einem anderen Container oder allen offen steht.
- **Paketordner.** Der Broker leert ihn vor und nach jedem Lauf, folgt keinem Link und stellt `Temp` wieder her. Er löscht nichts, wenn
  der Ordner des Containers selbst durch einen Link ersetzt wurde; das gilt auch für `nachweis`.
- **Verworfen:** Rechte je Lauf setzen und zurücknehmen (der Broker müsste Rechte ändern, ein Absturz ließe sie offen); ein Container
  je Arbeitskopie (`NUL` bräuchte dann für jeden eine eigene Freigabe); nur eine Arbeitskopie zur Zeit (Punkt 7 braucht zwei).
- **Grenzen:** Namen anderer Arbeitskopien bleiben sichtbar, wenn der Container den Basisordner auflisten darf. Ein Skript kann im
  Paketordner einen Ordner mit gesperrten Rechten hinterlassen, den der Broker eventuell nicht löschen kann; dann startet nichts
  mehr, bis der Nutzer ihn entfernt (nicht gemessen). Der Registry-Speicher des Containers wird nicht geprüft.

### Nachtrag vom 31.12.2026: Einrichtungsprogramm und Paket für den Zielrechner

- **Einrichtungsprogramm (Punkt 8).** `shelltest/einrichten.c` legt den Container `proxy.shelltest` an und entfernt ihn, zeigt die
  Rechte von `NUL`, gibt `NUL` für genau dessen SID frei und nimmt das zurück. Der Name steht fest im Programm. Einen Weg, `NUL` für
  einen anderen Container oder für alle zu öffnen, gibt es nicht. Nur Freigeben und Zurücknehmen brauchen Administratorrechte.
- **Eigener Container.** Der Broker leert im Profil `shell` den Paketordner. Der vorhandene Container behält so seine Dateien.
- **Angriffe auf dem Zielrechner.** Dieselben Tests wie in der CI (`tests/e2e_shell.rs`), mit drei Unterschieden: WMI, Aufgabenplanung
  und Autostart entfallen, weil ihre Gegenprobe echte Einträge anlegt. Das Ändern der Rechte von `NUL` läuft ohne Gegenprobe, weil
  sie Administratorrechte braucht; symbolische Links ebenso, wenn der Entwicklermodus aus ist. Der Lauf meldet das je Angriff.
- **Nicht bekannt:** ob die Freigabe von `NUL` einen Neustart übersteht. `Shell-Test.ps1 -Schritt Stand` zeigt es.

### Bedingungen für die Umsetzung

Jeder Schritt braucht eine eigene Freigabe.

1. **Broker:** Alle heutigen Tests bestehen unverändert. Die Angriffe aus `shellprobe/` laufen als Tests gegen den echten Broker.
   Neue Brokerversion und Garantietabelle je Profil.
2. **Anbindung:** neue Angriffstests für Punkt 5, dazu je ein vollständiger Auftrag mit cmake und mit cargo in der CI.
3. **Zielrechner:** Einrichtung von `NUL` und dieselben Angriffe auf dem Rechner des Nutzers.
4. **Rücknahme:** Gelingt ein Angriff oder laufen cmake und cargo auf dem Zielrechner nicht, bleibt das Profil `shell` aus.
   `nachweis` funktioniert ohne es weiter.

## ADR-049: Goose nutzt die Projekt-Shell

- **Status:** Entwurf freigegeben am 31.12.2026, 12:38 UTC (Karte „Freigeben und umsetzen“). Die Einstellung bleibt aus.
  Zusammenführen und alles auf dem Zielrechner brauchen eine eigene Freigabe.
- **Ändert:** ADR-018 (Sperre für `shell`) nur für das Werkzeug `proxy_shell__shell`; ADR-037 (Dateien mit Startwirkung) und ADR-025
  UW-3 (Löschen ist ein Konflikt) nur für Aufträge mit Shell; ADR-019 um ein Rezept mit festem Prüfkommando.
- **Kontext:** Der Broker startet seit ADR-048 Skripte im Profil `shell`. Der Abgleich lehnte solche Startzeilen ab, und Goose
  kannte das Profil nicht.

### Entscheidung

1. **Einstellung `shell = an`.** Ohne sie ändert sich nichts. Mit ihr arbeitet jeder neue Auftrag in einer Arbeitskopie unter
   `<shell.kopie_basis>\kopie_<UUID>`. `quelle` enthält die Projektdateien ohne Versionsverwaltung und ist der Arbeitsordner der
   Goose-Sitzung. `bau` nimmt Bauausgaben auf und wird nie übernommen. Schritte laufen nacheinander.
2. **Eine Freigabe für die Shell.** Sie steht mit Arbeitsplan und Prüfplan in einer Frage und ist an den SHA-256 einer festen
   Angabe gebunden: Auftrag, Projektordner, Grenzen, Zahl der Aufrufe (höchstens 200), Ablauf (höchstens 24 Stunden), Konfiguration
   des Brokers und die Programme direkt in den Ordnern aus `shell.pfade`. Weicht etwas davon ab, startet nichts.
3. **Jedes Kommando ist ein eigener Task**, den das System aus dieser Freigabe zieht (`approval.shell_drawn`). Kommando, SHA-256 des
   Skripts und Arbeitskopie stehen vor dem Start im Event Store. Der Abgleich verlangt, dass jede Startzeile im Journal dazu passt.
4. **Shell und Dateiwerkzeuge nie zugleich.** Goose lässt alle Aufrufe einer Antwort prüfen, bevor der erste läuft. Ein Skript könnte
   danach einen Ordner durch einen Link ersetzen. `shell` steht deshalb allein in einer Antwort, und bis alle Prozesse des Laufs beendet
   sind, ist die Kopie für jedes andere Werkzeug gesperrt. Danach wird jeder Pfad neu geprüft.
5. **Übernahme.** Proxy bestimmt die Liste der Dateien, prüft genau sie in einer frischen Kopie und übernimmt genau sie. Dateien mit
   Startwirkung, vorhandene Skripte und Löschungen brauchen eine Zustimmung für die ganze Liste, gebunden an Namen und SHA-256. Programme,
   Bibliotheken und Daten der Versionsverwaltung kommen nie ins Projekt. Ein Nein übernimmt nichts.
6. **Nachweis.** Kommandos des Modells zählen nie. C und C++ behalten ihre Rezepte im Profil `nachweis`. Für cmake und cargo nennt der
   Prüfplan (Version 7) ein festes Kommando, das im Profil `shell` läuft. Ein solcher Auftrag endet höchstens mit
   `COMPLETED_WITH_WARNINGS`, und der Bericht nennt jede geänderte Test- und Baudatei.
7. **Fehlt die Shell** (nicht eingerichtet, `NUL` nach einem Neustart nicht freigegeben), hält der Auftrag mit dem Grund an. Er läuft nicht
   ohne Shell weiter.

### Verworfen

- Im Projekt selbst arbeiten; Baudateien ganz sperren (neue Dateien ließen sich nicht eintragen); Baudateien ohne Frage übernehmen (sie
  laufen beim nächsten Bauen ungeschützt); jede Baudatei einzeln fragen; Dateiwerkzeuge durch Kommandos ersetzen.

### Grenzen

- cargo hat kein Netz. Fremde Pakete gehen nur mit einem Ordner `vendor` und passender Einstellung im Projekt.
- Der Hash der Werkzeuge erfasst nur Programme direkt in `shell.pfade`. Der Container darf dort nur lesen.
- Ein Modell kann Tests so ändern, dass sie immer bestehen. Der Bericht zeigt es, verhindert es nicht.

## ADR-050: Die Prüfung kennt die Regeln des Projekts und nennt, was sie nicht prüft

- **Status:** Umgesetzt am 31.12.2026 auf eigenem Zweig, Auftrag vom selben Tag („die 4 genannten Punkte systematisch
  abarbeiten“, Punkt 3). Zusammenführen freigegeben am selben Tag, 17:08 UTC (Nachricht „ja“). Die laufende Messung benutzt die älteren Vorlagen.
- **Ändert:** ADR-028 und ADR-030 (Vorlage `meta` jetzt mit Testlauf, Vorlage `core` mit allen Regeln von `clib_meta check`).
- **Kontext:** Aus K1 bis K3b und der Messung mit Claude Code liegen 205 Läufe zu Aufgaben mit Prüfplan vor. Die Vorlagen
  nannten 25 davon richtig, die nach der amtlichen Prüfung falsch sind:

| Ursache | Läufe | Jetzt erkannt |
|---|---|---|
| `library.json` verletzt eine Regel von `clib_meta check` (Kategorie, Verweis, Beispiel und andere) | 6 | 6 |
| Tests von `clib_meta` übersetzen nicht, die Vorlage baute sie nicht | 3 | 3 |
| Nichts geändert; das Stop-Gate meldet das schon als nicht geprüft | 7 | (am Stop-Gate) |
| Der Code macht etwas anderes als der Auftrag, die eigenen Tests des Modells prüfen es nicht | 9 | 0 |

### Entscheidung

1. **`core` führt das ganze `clib_meta check` für `libs/core` aus**, nicht nur den Vergleich mit den Headern. `categories.json`,
   `TECH_DEBT.md` und `CMakeLists.txt` stehen dafür als einzelne Dateien im Plan. Eine Quelle, die nicht in `CMakeLists.txt`
   steht, und ein Eintrag dort ohne Datei sind Fehler, weil das Projekt so nicht baut.
2. **`meta` baut `clib_meta` mit allen Tests und führt sie aus.** Vier Tests öffnen Dateien, die es im Container nicht gibt. Sie werden
   übersetzt, brechen beim ersten Öffnen ab und zählen nicht als bestanden.
3. **`NOT CHECKED: `** am Anfang einer Zeile eines bestandenen Testlaufs heißt: Das hat die Prüfung nicht geprüft. Der Proxy gibt
   höchstens fünf solche Zeilen je Lauf an das Modell und als Warnung an das Stop-Gate. Der Auftrag endet dann höchstens mit
   `COMPLETED_WITH_WARNINGS`. Die Zeile stammt vom geprüften Programm und kann ein Ergebnis nur abschwächen.
4. **Ein neuer Test, der nicht in `CMakeLists.txt` steht, ist ein Hinweis nach Punkt 3, kein Fehler.** Er läuft im Prüflauf, aber nie im
   Projekt. Als Fehler hätte die Regel fünf richtige Lösungen abgelehnt.

### Ergebnis

An denselben 205 Läufen (GCC 13.3 unter Linux, `#embed` durch Zahlen ersetzt): 16 statt 25 falsche Lösungen gelten noch als richtig, 7
davon hält das Stop-Gate an. Alle 121 richtigen Lösungen, die vorher bestanden, bestehen weiter; zwei richtige sind vorher wie nachher
rot (ein eigener Test scheitert, eine Warnung).

### Verworfen

- Jeder dokumentierte Fehlercode muss in einem Test vorkommen: erkennt einen weiteren Fall, lehnt aber fünf richtige Lösungen ab, und
  `clib` hält sich selbst nicht daran.
- Prüfsätze der Messung in die Vorlage übernehmen: Das misst nichts mehr.

### Grenzen

- Fehler gegen den Auftrag, die kein Test des Modells prüft (neun Läufe), findet keine feste Regel. Der Abgleich nach ADR-043 gilt nur
  für Pläne mit Programmstarts.
- Die Vorlage kennt die Header und Quellen, die es am festen Commit gab. Eine neue Quelle in `clib_meta` wird gelesen, nicht übersetzt.
- Die Zahlen stammen aus gespeicherten Läufen. Ob ein Modell die neuen Meldungen gut nutzt, zeigt erst eine Messung.

## ADR-052: Rust-Prüfung achtet auf `Cargo.lock` und verbotenes `unwrap()`

- **Status:** Umgesetzt am 01.01.2027 auf eigenem Zweig (Karte „Erst Prüfung ergänzen“). Nicht im Messpaket zu `cbf4cfb`.
- **Ändert:** ADR-047, Punkt 4 (was als Fehler zählt) und die Liste der Dateien, die ein Rezept für Rust liest.
- **Kontext:** Im ersten Durchgang der Messung K4 übersetzten alle sechs Aufgaben der Gruppe C, vier fielen trotzdem durch: eine an
  `cargo --locked` (C03), eine an Clippy (C05), eine an Clippy und einem eigenen falschen Test (C01), eine am eigenen Test (C06).

### Entscheidung

1. **`Cargo.lock`.** Gibt es die Datei, vergleicht der Kern für jedes Paket des Rezepts Version und Namen der Abhängigkeiten mit
   `Cargo.toml`, auch die Reihenfolge. Die Meldung nennt die Zeile, die fehlt oder zu viel ist.
2. **`unwrap_used` und `expect_used`.** Nennt `[lints.clippy]` sie mit `deny` oder `forbid`, oder mit `warn` bei `-Dwarnings` im
   Rezept, sind solche Aufrufe Fehler, auch in Tests. Der Kern sucht sie im Quelltext, ohne Typen zu kennen.
3. **Im Zweifel keine Meldung:** wenn das Paket die Regel irgendwo ausnimmt, eine `clippy.toml` sie nennt, das Projekt eine eigene
   Funktion dieses Namens hat oder kein `mod` die Datei einbindet.
4. Beides steht mit den Fehlern von `rustc` in einer Antwort. Die Warnung „Tests und Clippy liefen nicht“ bleibt.

### Nachweis

70 Stände mit `cargo metadata --locked` und `cargo clippy` verglichen: 55 Läufe aus K2 bis K3b, 7 Musterlösungen, 8 Läufe aus K4.
`Cargo.lock`: 70 von 70 gleich. `unwrap`: in allen 40 Ständen, die übersetzen, dieselbe Zahl. Bei Baufehlern prüft Clippy nicht, der Kern
schon. Die Versuche mit Modellbroker stehen in `tests/rust/kette.rs`.

### Verworfen

- **`clippy-driver` im Container:** startet dort nicht, weil er seinen Ordner nicht auflösen kann (ADR-048, Belege). Ob es mit einer
  Anpassung ginge, ist nicht untersucht.
- **Tests in der Rust-Kette:** brauchen einen Linker und damit weitere Programme im Broker. Dafür gibt es die Projekt-Shell
  (ADR-048, ADR-049).

### Grenzen

- Andere Regeln von Clippy prüft der Kern nicht. `Option::unwrap(x)` erkennt er nicht.
- Tests laufen weiter nicht: C06 und der falsche Test in C01 blieben unentdeckt.
- Ob das Modell die Meldungen gut nutzt, zeigt erst eine Messung.
