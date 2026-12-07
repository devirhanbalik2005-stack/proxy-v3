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

## ADR-006: `unsafe` nur an einer Stelle

- **Entscheidung:** Workspace-Lint `unsafe_code = "deny"`. Einzige Ausnahme
  ist das Modul `fs::win` (ein Aufruf von `GetFileInformationByHandle` für
  die Hardlink-Zahl unter Windows), mit Begründung im Code.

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
