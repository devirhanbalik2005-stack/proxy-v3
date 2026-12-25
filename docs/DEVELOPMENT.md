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

## Regeln

- Keine privaten Pfade, Benutzernamen, Zugangsdaten oder vertraulichen
  Sicherheitsdetails in diesem öffentlichen Repository.
- `unsafe` ist verboten (Ausnahme: ADR-006).
- Nicht ausgeführte Tests werden als „nicht ausgeführt“ gekennzeichnet, nie als
  bestanden.
