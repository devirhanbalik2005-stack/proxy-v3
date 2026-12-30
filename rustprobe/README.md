# Probe: `rustc` im Container (T-1a, ADR-045)

Beantwortet eine Frage, bevor am Broker etwas geändert wird: Läuft `rustc` im vorhandenen AppContainer, mit
Kindprozess-Sperre und ohne neue Rechte?

- `src/rustprobe.c` startet ein Programm über `sb_kern` aus `broker/`, mit denselben Sperren und Grenzen wie der
  Broker, und schreibt einen Bericht als JSON. Der Kern wird eingebunden, nicht kopiert und nicht geändert.
- `probe.py` führt die Läufe R0 bis R7 aus: Version, gutes Paket, Fehler im Quelltext, verbotener Kindprozess,
  Schreiben und Lesen außerhalb, `proxy-policy` mit Makro-Bibliotheken bei drei Speichergrenzen, `clippy-driver`
  (nur Messung). Am Ende steht `PROBE-ENDE ok` oder der Grund.
- Läuft nur im Workflow `Rust-Probe` auf einem GitHub-Rechner und nur mit `SB_CI_WEGWERFPROFIL=1`. Nicht auf einem
  eigenen Rechner starten: Die Probe legt ein AppContainer-Profil an und entfernt es wieder.
- `python rustprobe/probe.py --simulieren …` prüft unter Linux nur den Ablauf des Skripts. Alle Aussagen über den
  Container sind dann NOT_EXECUTED.

## Prüfweg für Rust (T-1b Schritt 2, ADR-047)

- `paket.py <projekt> <ziel>` baut das Rust-Paket: Metadaten und Makros der fremden Pakete aus `Cargo.lock`, mit einer Liste
  aller Dateien und Prüfsummen. Hier laufen `cargo` und Bauskripte, einmal vorab und außerhalb des Proxy. Ausgabe ist der Hash, den
  der Prüfplan nennt.
- `faelle/` enthält die Rust-Fälle aus den Messungen K2 bis K3b: je Lauf der Patch, den das Modell hinterließ (nur `.rs` und
  `Cargo.toml`), und in `soll.json` die Fehler laut `cargo check`. `faelle.py <repo> <ziel>` stellt daraus die 62 Projekte wieder her,
  `--soll` ermittelt die Liste neu.
- Der Workflow prüft sie zweimal: unter Linux hinter dem Modellbroker (`faelle_aus_den_messungen`), unter Windows mit echtem Broker
  im Container (`crates/proxy-sandbox/tests/e2e_rust.rs`).

Gehört zu keinem Paket und wird nicht mit dem Proxy ausgeliefert.
