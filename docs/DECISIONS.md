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
