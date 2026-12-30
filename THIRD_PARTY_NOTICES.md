# Hinweise zu Drittkomponenten

Dieses Repository verwendet die folgenden Rust-Bibliotheken (Stand
`Cargo.lock`, einschließlich plattformspezifischer und nur für Tests bzw.
den Build benötigter Pakete). Die Lizenzangaben stammen aus den Metadaten der
Pakete auf crates.io; die vollständigen Lizenztexte liegen in den jeweiligen
Paketen. `cargo deny check licenses` prüft sie in der CI gegen die Liste
erlaubter Lizenzen in `deny.toml`.

## SQLite

`libsqlite3-sys` (Feature `bundled`) kompiliert den Quellcode von SQLite mit.
SQLite ist gemeinfrei (Public Domain), siehe https://sqlite.org/copyright.html.

## Jansson (Sandbox-Broker)

Der Sandbox-Broker (`broker/`) enthält Jansson 2.15.1 unverändert unter
`broker/third_party/jansson` (MIT, Copyright (c) 2009-2024 Petri Lehtinen; Lizenztext in
`broker/third_party/jansson/LICENSE`). `src/lookup3.h` darin ist gemeinfrei (Bob Jenkins).
Nicht enthalten ist `src/dtoa.c` (eigene Lizenz); es wird mit `USE_DTOA=OFF` auch nicht gebaut.
Herkunft und Prüfsummen: `broker/PROVENANCE.md`.

## Goose-Bridge

Der eigenständige Workspace `goose-bridge/` (Goose, Apache-2.0, mit den Patches
P-A, P-B und P-C) hat eigene Hinweise in `goose-bridge/THIRD_PARTY_NOTICES.md`. Die
folgende Tabelle gilt nur für den Kern-Workspace.

## Übernommener Quellcode (T-1a, ADR-045)

**Goose** (https://github.com/aaif-goose/goose, Commit `250d77def390b48065d22aa8841e1404361b69d8`,
Apache License 2.0, Lizenztext in `crates/proxy-index/LICENSE-GOOSE-APACHE-2.0`):
`crates/proxy-index/src/rust.rs` enthält die drei Suchmuster für Rust unverändert aus
`crates/goose/src/agents/platform_extensions/analyze/languages.rs` und zwei geänderte Funktionen aus
`parser.rs` im selben Ordner. Die Datei nennt am Anfang, was geändert und ergänzt ist (Abschnitt 4 b).

**cargo_metadata** 0.23.1 (https://github.com/oli-obk/cargo_metadata, Commit
`7cc507b09ac0d87bb83de45f61c17dbfb006f51b`, MIT): `crates/proxy-sandbox/src/rustmeldung.rs` enthält die
Typen aus `src/diagnostic.rs` ohne die Teile für `builder`, `Serialize`, `Hash` und `Display`. Der
Lizenztext nennt dort keine Zeile mit einem Urheber und lautet:

```text
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## Rust-Pakete

| Paket | Version | Lizenz |
|---|---|---|
| aho-corasick | 1.1.5 | Unlicense OR MIT |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 |
| cc | 1.13.0 | MIT OR Apache-2.0 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 |
| digest | 0.10.7 | MIT OR Apache-2.0 |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| errno | 0.3.15 | MIT OR Apache-2.0 |
| fallible-iterator | 0.3.0 | MIT/Apache-2.0 |
| fallible-streaming-iterator | 0.1.9 | MIT/Apache-2.0 |
| fastrand | 2.5.0 | Apache-2.0 OR MIT |
| find-msvc-tools | 0.1.17 | MIT OR Apache-2.0 |
| foldhash | 0.2.0 | Zlib |
| generic-array | 0.14.7 | MIT |
| getrandom | 0.4.4 | MIT OR Apache-2.0 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| hashlink | 0.12.2 | MIT OR Apache-2.0 |
| indexmap | 2.14.2 | Apache-2.0 OR MIT |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| libc | 0.2.191 | MIT OR Apache-2.0 |
| libsqlite3-sys | 0.40.0 | MIT |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| memchr | 2.8.4 | Unlicense OR MIT |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| regex | 1.13.2 | MIT OR Apache-2.0 |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| rsqlite-vfs | 0.2.0 | MIT |
| rusqlite | 0.43.0 | MIT |
| rustix | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| serde | 1.0.229 | MIT OR Apache-2.0 |
| serde_core | 1.0.229 | MIT OR Apache-2.0 |
| serde_derive | 1.0.229 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 |
| sha2 | 0.10.9 | MIT OR Apache-2.0 |
| shlex | 2.0.1 | MIT OR Apache-2.0 |
| smallvec | 1.16.6 | MIT OR Apache-2.0 |
| sqlite-wasm-rs | 0.6.3 | MIT |
| streaming-iterator | 0.1.9 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| tempfile | 3.27.0 | MIT OR Apache-2.0 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 |
| tree-sitter | 0.27.3 | MIT |
| tree-sitter-c | 0.24.2 | MIT |
| tree-sitter-cpp | 0.23.4 | MIT |
| tree-sitter-language | 0.1.9 | MIT |
| tree-sitter-rust | 0.24.2 | MIT |
| typenum | 1.20.1 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| vcpkg | 0.2.15 | MIT/Apache-2.0 |
| version_check | 0.9.5 | MIT/Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| winnow | 1.0.5 | MIT |
| zmij | 1.0.23 | MIT |
