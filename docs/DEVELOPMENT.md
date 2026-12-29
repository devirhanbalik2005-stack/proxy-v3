# Entwicklung

## Toolchain (reproduzierbar)

| Werkzeug | Version | Festgelegt in |
|---|---|---|
| Rust (rustc, cargo, clippy, rustfmt) | 1.95.0 | `rust-toolchain.toml` |
| Abhängigkeiten | exakt | `Cargo.lock` (eingecheckt, Builds mit `--locked`) |
| SQLite | gebündelt über `libsqlite3-sys` 0.40 | `Cargo.lock` |
| cargo-nextest | 0.9.152 | `.github/workflows/ci.yml` |
| cargo-deny | 0.22.3 | `.github/workflows/ci.yml` |
| CI-Runner | ubuntu-24.04, windows-2025, macos-15 | `.github/workflows/ci.yml` |

## Einrichtung unter Windows auf Laufwerk E:

Die gesamte Entwicklung findet auf E: statt. Empfohlene Pfade (Beispiele):

| Zweck | Pfad | Einstellung |
|---|---|---|
| Quellcode | `E:\dev\proxy-v3` | `git clone` dorthin |
| Build-Ausgabe | `E:\dev\cargo-target` | Umgebungsvariable `CARGO_TARGET_DIR` |
| Cargo-Cache und Werkzeuge | `E:\dev\cargo-home` | `CARGO_HOME` (vor der rustup-Installation setzen) |
| Toolchains | `E:\dev\rustup-home` | `RUSTUP_HOME` (vor der rustup-Installation setzen) |
| Temporäre Dateien der Tests | `E:\dev\tmp` | `TMP` und `TEMP` für die Shell, in der getestet wird |

Die Tests legen ihre Datenbanken in temporären Verzeichnissen an und räumen sie
wieder auf. Ohne gesetztes `TMP`/`TEMP` läge dieses Verzeichnis auf C:.

### Ausnahmen, die C: verwenden (vorab kenntlich gemacht)

- **MSVC Build Tools / Windows SDK:** Visual Studio Installer installiert
  gemeinsame Teile immer auf C:, auch wenn ein anderer Zielordner gewählt wird.
  Sie werden für den Linker und das Kompilieren von SQLite benötigt.
- **rustup-Installer:** Ohne vorher gesetzte `RUSTUP_HOME`/`CARGO_HOME` landet
  alles unter `%USERPROFILE%` auf C:.
- **Git-Konfiguration** (`%USERPROFILE%\.gitconfig`) und Windows-eigene
  Caches liegen auf C:; das sind nur kleine Dateien.

## Befehle

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo nextest run --workspace --locked --profile ci   # JUnit: target/nextest/ci/junit.xml
cargo deny --locked check
```

Messprogramm der Diagnose (C11, eigenständig, siehe `ressourcen/README.md`):

```sh
cmake -S ressourcen -B target/ressourcen
cmake --build target/ressourcen --config Release
ctest --test-dir target/ressourcen -C Release --output-on-failure
```

Erzeugte Doku-Tabellen neu schreiben (nach Änderung der Tests bzw. Übergänge):

```sh
PROXY_REGEN_DOCS=1 cargo test -p proxy-tasks --test tasks doc_table
PROXY_REGEN_DOCS=1 cargo test -p proxy-policy --test attack_cases doc_table
```

## Kontextbilder

`goose-bridge/crates/proxy-goose-bridge/tests/kontextbild.rs` vergleicht in sechs Lagen eines
Auftrags die ganze Anfrage an das Modell mit den Dateien in `tests/daten/kontextbild/`: neuer
Auftrag, Baufehler, Absturz im Test, Formfehler, Verdichtung, `weiter`. Systemtext und Werkzeugliste
sind überall gleich und liegen je einmal ab. Platzhalter stehen nur für den Ordner des Tests,
Kennungen, SHA-256, Zeiten und den Namen des Betriebssystems.

Schlägt der Test fehl, nennt er die erste abweichende Zeile. War die Änderung nicht gewollt, liegt der
Fehler im Programm. War sie gewollt, die Bilder erneuern, in `goose-bridge/`:

```sh
PROXY_KONTEXTBILD_NEU=1 cargo test --locked -p proxy-goose-bridge --test kontextbild
git diff -- crates/proxy-goose-bridge/tests/daten/kontextbild
```

Den Unterschied wie Code durchsehen und mit der Änderung zusammen einchecken. Ist `CI` gesetzt, lehnt
der Test das Erneuern ab.

## Prüfstufen der CI

Entwickelt und abgenommen wird für Windows (ADR-034). Welche Prüfungen ein Push braucht, wählt der
Auftrag `stufe` nach den geänderten Dateien. Er vergleicht mit dem letzten **bestandenen** Lauf, nicht
mit dem vorigen Push. Die Zusammenfassung des Laufs zeigt Stufe, Grund und Dateien.

| Stufe | Wann | Was läuft | Dauer |
|---|---|---|---|
| Dokumente | nur Dateien in `docs/` und die Lies-mich-Dateien aus `.github/ci/stufe.sh` | Kerntests unter Windows, weil zwei davon `docs/` mit dem Code vergleichen | rund 3 Minuten |
| Normal | jede andere Änderung | alle Prüfungen unter Windows (Kern, Anbindung mit Clippy als eigenem Auftrag `bridge-lint`, beide Broker-Bauten, Gesamtprobe, GCC im echten Container), Vorlagen und Messpaket, Lizenzen und Sicherheitsmeldungen | rund 16 Minuten |
| Messpaket | Änderung an `bench/`, `abnahme/`, `.github/` oder `rust-toolchain.toml` | zusätzlich Abnahmepaket, Programmpaket, Auswertung und passende Linux-Prüfungen | 22 bis 35 Minuten |
| Vollständig | nur von Hand | alles auf Windows, Linux und macOS | rund 35 Minuten, mit Wartezeit auf macOS auch länger |

Dazu kommen je nach Änderung einzelne Prüfungen:

- Broker, Sandbox, Richtlinie und Task-Manager: der Abnahmelauf mit den Paketdateien.
- `proxy-index`, `proxy-knowledge`, `proxy-bench`: die Kerntests auch unter Linux (Fragen D01 bis D05).
- Goose-Patches und `goose-holen`: die Anbindung auch unter Linux (Goose-eigene Tests).

Ist nicht feststellbar, was sich geändert hat, läuft die Stufe „Messpaket“. Ein unbekannter Pfad gilt als
Code. Ein neuer Push bricht den laufenden Lauf desselben Zweigs ab.

**Von Hand starten:** auf GitHub unter Actions, CI, „Run workflow“ den Zweig und den Umfang wählen, oder

```sh
gh workflow run ci.yml --ref <zweig> -f umfang=vollstaendig   # oder messpaket, automatisch
```

**Pflicht:**

- **vor jeder Messung und vor jedem Paket für den Zielrechner:** `messpaket` am genauen Commit;
- **vor der Abnahme eines ganzen Arbeitspakets** (AP 4, AP 5 und so weiter): einmal `vollstaendig`. Fehler,
  die nur Linux oder macOS zeigt, werden festgehalten und halten die Abnahme nicht auf.

**Neue Prüfung oder neuer Ordner:** Zuordnung in `.github/ci/stufe.sh` ergänzen, dazu einen Fall in
`.github/ci/stufe_pruefen.sh`. Dieser Test läuft als erster Schritt jeder CI und von Hand mit
`bash .github/ci/stufe_pruefen.sh`.

## Regeln

- Code nur für Windows steht hinter einer Schnittstelle (Liste in ADR-034). Vorhandener Code für Linux und
  macOS und seine Tests werden nicht entfernt.

- Keine privaten Pfade, Benutzernamen, Zugangsdaten oder vertraulichen
  Sicherheitsdetails in diesem öffentlichen Repository.
- `unsafe` ist verboten (Ausnahme: ADR-006).
- Nicht ausgeführte Tests werden als „nicht ausgeführt“ gekennzeichnet, nie als
  bestanden.
