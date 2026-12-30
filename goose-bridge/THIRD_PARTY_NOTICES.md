# Hinweise zu Drittkomponenten: Goose-Bridge

Gilt für den Workspace `goose-bridge/` (ADR-018). Der Kern-Workspace hat eigene
Hinweise in `../THIRD_PARTY_NOTICES.md`. `cargo deny check licenses` prüft die
Lizenzen in der CI gegen `goose-bridge/deny.toml` (Liste des Kerns, erweitert
nach D-G2 um BSD-2-Clause, BSD-3-Clause, ISC, BSL-1.0, MIT-0 und MPL-2.0).

## Goose (Apache-2.0)

Goose (https://github.com/aaif-goose/goose, Commit
`9cb35ed08b11047936e5ffb9b35197d307a0fad5`) steht unter der Apache License 2.0;
der Lizenztext liegt nach `goose-holen` in `upstream/goose/LICENSE`. Dieser
Workspace enthält keine Goose-Quellen, nur die Patches in `patches/`. Die aus
Goose übernommenen Suchmuster für Rust liegen im Kern (`crates/proxy-index`) und
stehen in `../THIRD_PARTY_NOTICES.md`.

**Geänderte Dateien** (Apache-2.0, Abschnitt 4 b): `goose-holen` ändert beim
Holen durch `P-A.patch`, `P-B.patch` und `P-C.patch` die Dateien
`crates/goose/src/agents/mod.rs`, `crates/goose/src/agents/services.rs`,
`crates/goose/src/agents/state_machine_builder.rs`,
`crates/goose/src/agents/state_machine/tests/mod.rs` und
`crates/goose/src/agents/state_machine/tests/pipeline.rs`. Die Patches selbst
nennen jede Änderung.

**Abgeleitete Vorlagen** (Apache-2.0, Abschnitt 4 b, AP 4.H): Die Dateien
`crates/proxy-goose-bridge/vorlagen/compaction.md`,
`compaction_summary.md` und `compaction_request.md` sind gekürzte und
geänderte Fassungen der gleichnamigen Vorlagen aus
`crates/oi-kit-context-management/src/prompts/` von Goose `9cb35ed`
(weniger Felder, Zielgröße aus dem Kontext, kein Code in der
Zusammenfassung). Die Bridge legt sie zur Laufzeit im Goose-Ordner ab.

## SQLite

`libsqlite3-sys` (Feature `bundled`, über `rusqlite` aus `proxy-store`)
kompiliert den Quellcode von SQLite mit. SQLite ist gemeinfrei (Public Domain),
siehe https://sqlite.org/copyright.html.

## MPL-2.0

`option-ext` steht unter der Mozilla Public License 2.0. Es wird unverändert aus
crates.io eingebunden; der Quellcode ist dort verfügbar.

## Rust-Pakete

Stand `goose-bridge/Cargo.lock` (alle Plattformen, einschließlich nur für Tests
bzw. den Build benötigter Pakete). Lizenzangaben aus den Paket-Metadaten
(`cargo metadata`); die vollständigen Lizenztexte liegen in den jeweiligen
Paketen. Erzeugt aus `cargo metadata --format-version 1 --locked`
(Auflösungsgraph ohne `proxy-goose-bridge` und ohne die Kern-Crates `proxy-*`
aus `../crates`, deren Pakete in `../THIRD_PARTY_NOTICES.md` stehen).

| Paket | Version | Lizenz | Herkunft |
|---|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | crates.io |
| agent-client-protocol | 2.2.0 | Apache-2.0 | crates.io |
| agent-client-protocol-derive | 2.2.0 | Apache-2.0 | crates.io |
| agent-client-protocol-schema | 1.9.1 | Apache-2.0 | crates.io |
| ahash | 0.8.12 | MIT OR Apache-2.0 | crates.io |
| aho-corasick | 1.1.5 | Unlicense OR MIT | crates.io |
| alloc-no-stdlib | 2.0.4 | BSD-3-Clause | crates.io |
| alloc-stdlib | 0.2.4 | BSD-3-Clause | crates.io |
| allocator-api2 | 0.2.21 | MIT OR Apache-2.0 | crates.io |
| android_system_properties | 0.1.6 | MIT OR Apache-2.0 | crates.io |
| anstream | 1.0.0 | MIT OR Apache-2.0 | crates.io |
| anstyle | 1.0.14 | MIT OR Apache-2.0 | crates.io |
| anstyle-parse | 1.0.0 | MIT OR Apache-2.0 | crates.io |
| anstyle-query | 1.1.5 | MIT OR Apache-2.0 | crates.io |
| anstyle-wincon | 3.0.11 | MIT OR Apache-2.0 | crates.io |
| anyhow | 1.0.104 | MIT OR Apache-2.0 | crates.io |
| arboard | 3.7.0 | MIT OR Apache-2.0 | crates.io |
| arrayvec | 0.7.8 | MIT OR Apache-2.0 | crates.io |
| async-channel | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| async-compression | 0.4.47 | MIT OR Apache-2.0 | crates.io |
| async-io | 2.6.0 | Apache-2.0 OR MIT | crates.io |
| async-lock | 3.4.2 | Apache-2.0 OR MIT | crates.io |
| async-process | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| async-signal | 0.2.14 | Apache-2.0 OR MIT | crates.io |
| async-stream | 0.3.6 | MIT | crates.io |
| async-stream-impl | 0.3.6 | MIT | crates.io |
| async-task | 4.7.1 | Apache-2.0 OR MIT | crates.io |
| async-trait | 0.1.92 | MIT OR Apache-2.0 | crates.io |
| atoi | 2.0.0 | MIT | crates.io |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT | crates.io |
| autocfg | 1.5.1 | Apache-2.0 OR MIT | crates.io |
| axum | 0.8.9 | MIT | crates.io |
| axum-core | 0.5.6 | MIT | crates.io |
| base64 | 0.22.1 | MIT OR Apache-2.0 | crates.io |
| base64 | 0.23.1 | MIT OR Apache-2.0 | crates.io |
| bit-set | 0.8.0 | Apache-2.0 OR MIT | crates.io |
| bit-vec | 0.8.0 | Apache-2.0 OR MIT | crates.io |
| bitflags | 1.3.2 | MIT/Apache-2.0 | crates.io |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | crates.io |
| blake3 | 1.8.7 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception | crates.io |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 | crates.io |
| block-buffer | 0.12.1 | MIT OR Apache-2.0 | crates.io |
| blocking | 1.7.0 | Apache-2.0 OR MIT | crates.io |
| borrow-or-share | 0.2.4 | MIT-0 | crates.io |
| brotli | 8.0.4 | BSD-3-Clause AND MIT | crates.io |
| brotli-decompressor | 5.0.3 | BSD-3-Clause/MIT | crates.io |
| bs58 | 0.5.1 | MIT/Apache-2.0 | crates.io |
| bstr | 1.13.1 | MIT OR Apache-2.0 | crates.io |
| bumpalo | 3.20.3 | MIT OR Apache-2.0 | crates.io |
| bytecount | 0.6.9 | Apache-2.0/MIT | crates.io |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| byteorder | 1.5.0 | Unlicense OR MIT | crates.io |
| bytes | 1.12.2 | MIT | crates.io |
| cc | 1.4.6 | MIT OR Apache-2.0 | crates.io |
| cfg-if | 1.0.4 | MIT OR Apache-2.0 | crates.io |
| cfg_aliases | 0.2.2 | MIT | crates.io |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 | crates.io |
| chrono | 0.4.45 | MIT OR Apache-2.0 | crates.io |
| clap | 4.6.9 | MIT OR Apache-2.0 | crates.io |
| clap_builder | 4.6.7 | MIT OR Apache-2.0 | crates.io |
| clap_derive | 4.6.9 | MIT OR Apache-2.0 | crates.io |
| clap_lex | 1.1.1 | MIT OR Apache-2.0 | crates.io |
| clipboard-win | 5.4.3 | BSL-1.0 | crates.io |
| cmov | 0.5.4 | Apache-2.0 OR MIT | crates.io |
| color_quant | 1.1.0 | MIT | crates.io |
| colorchoice | 1.0.5 | MIT OR Apache-2.0 | crates.io |
| combine | 4.6.8 | MIT | crates.io |
| compression-codecs | 0.4.42 | MIT OR Apache-2.0 | crates.io |
| compression-core | 0.4.33 | MIT OR Apache-2.0 | crates.io |
| concurrent-queue | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| const-oid | 0.10.2 | Apache-2.0 OR MIT | crates.io |
| constant_time_eq | 0.4.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | crates.io |
| convert_case | 0.10.0 | MIT | crates.io |
| cookie | 0.18.3 | MIT OR Apache-2.0 | crates.io |
| cookie_store | 0.22.1 | MIT OR Apache-2.0 | crates.io |
| core-foundation | 0.9.4 | MIT OR Apache-2.0 | crates.io |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 | crates.io |
| core_detect | 1.0.0 | MIT/Apache-2.0 | crates.io |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 | crates.io |
| cpufeatures | 0.3.1 | MIT OR Apache-2.0 | crates.io |
| crc | 3.4.0 | MIT OR Apache-2.0 | crates.io |
| crc-catalog | 2.5.0 | MIT OR Apache-2.0 | crates.io |
| crc32fast | 1.5.2 | MIT OR Apache-2.0 | crates.io |
| crossbeam-channel | 0.5.17 | MIT OR Apache-2.0 | crates.io |
| crossbeam-deque | 0.8.8 | MIT OR Apache-2.0 | crates.io |
| crossbeam-epoch | 0.9.21 | MIT OR Apache-2.0 | crates.io |
| crossbeam-queue | 0.3.14 | MIT OR Apache-2.0 | crates.io |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 | crates.io |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 | crates.io |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 | crates.io |
| ctutils | 0.4.6 | Apache-2.0 OR MIT | crates.io |
| darling | 0.24.1 | MIT | crates.io |
| darling_core | 0.24.1 | MIT | crates.io |
| darling_macro | 0.24.1 | MIT | crates.io |
| data-encoding | 2.11.1 | MIT | crates.io |
| defmt | 1.1.1 | MIT OR Apache-2.0 | crates.io |
| defmt-macros | 1.1.1 | MIT OR Apache-2.0 | crates.io |
| defmt-parser | 1.0.0 | MIT OR Apache-2.0 | crates.io |
| deranged | 0.5.8 | MIT OR Apache-2.0 | crates.io |
| derive-new | 0.7.0 | MIT | crates.io |
| derive_more | 2.1.1 | MIT | crates.io |
| derive_more-impl | 2.1.1 | MIT | crates.io |
| digest | 0.10.7 | MIT OR Apache-2.0 | crates.io |
| digest | 0.11.3 | MIT OR Apache-2.0 | crates.io |
| dirs | 6.0.0 | MIT OR Apache-2.0 | crates.io |
| dirs | 7.0.0 | MIT OR Apache-2.0 | crates.io |
| dirs-sys | 0.5.0 | MIT OR Apache-2.0 | crates.io |
| dispatch2 | 0.3.1 | Zlib OR Apache-2.0 OR MIT | crates.io |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 | crates.io |
| document-features | 0.2.12 | MIT OR Apache-2.0 | crates.io |
| dotenvy | 0.15.7 | MIT | crates.io |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 | crates.io |
| either | 1.18.0 | MIT OR Apache-2.0 | crates.io |
| email_address | 0.2.9 | MIT | crates.io |
| encoding_rs | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | crates.io |
| equivalent | 1.0.2 | Apache-2.0 OR MIT | crates.io |
| errno | 0.3.14 | MIT OR Apache-2.0 | crates.io |
| error-code | 3.4.0 | BSL-1.0 | crates.io |
| etcetera | 0.11.0 | MIT OR Apache-2.0 | crates.io |
| event-listener | 5.4.2 | Apache-2.0 OR MIT | crates.io |
| event-listener-strategy | 0.5.4 | Apache-2.0 OR MIT | crates.io |
| fallible-iterator | 0.3.0 | MIT/Apache-2.0 | crates.io |
| fallible-streaming-iterator | 0.1.9 | MIT/Apache-2.0 | crates.io |
| fancy-regex | 0.19.2 | MIT | crates.io |
| fancy-regex | 0.20.2 | MIT | crates.io |
| fastrand | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 | crates.io |
| find-msvc-tools | 0.1.12 | MIT OR Apache-2.0 | crates.io |
| fixedbitset | 0.5.7 | MIT OR Apache-2.0 | crates.io |
| flate2 | 1.1.11 | MIT OR Apache-2.0 | crates.io |
| fluent-uri | 0.4.1 | MIT | crates.io |
| flume | 0.12.0 | Apache-2.0/MIT | crates.io |
| fnv | 1.0.7 | Apache-2.0 / MIT | crates.io |
| foldhash | 0.2.0 | Zlib | crates.io |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 | crates.io |
| fraction | 0.17.0 | MIT OR Apache-2.0 | crates.io |
| fs-err | 3.3.2 | MIT OR Apache-2.0 | crates.io |
| fs2 | 0.4.3 | MIT/Apache-2.0 | crates.io |
| futures | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-concurrency | 7.7.1 | MIT OR Apache-2.0 | crates.io |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-intrusive | 0.5.0 | MIT OR Apache-2.0 | crates.io |
| futures-io | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-lite | 2.6.1 | Apache-2.0 OR MIT | crates.io |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| generic-array | 0.14.7 | MIT | crates.io |
| gethostname | 1.1.0 | Apache-2.0 | crates.io |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | crates.io |
| getrandom | 0.3.4 | MIT OR Apache-2.0 | crates.io |
| getrandom | 0.4.3 | MIT OR Apache-2.0 | crates.io |
| gif | 0.13.3 | MIT OR Apache-2.0 | crates.io |
| globset | 0.4.20 | Unlicense OR MIT | crates.io |
| gloo-timers | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| goose | 1.62.0 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| goose-acp-macros | 1.62.0 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| goose-acp-types | 0.1.0-alpha.16 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| h2 | 0.4.19 | MIT | crates.io |
| hashbrown | 0.12.3 | MIT OR Apache-2.0 | crates.io |
| hashbrown | 0.16.1 | MIT OR Apache-2.0 | crates.io |
| hashbrown | 0.17.1 | MIT OR Apache-2.0 | crates.io |
| hashlink | 0.11.1 | MIT OR Apache-2.0 | crates.io |
| hashlink | 0.12.3 | MIT OR Apache-2.0 | crates.io |
| heck | 0.5.0 | MIT OR Apache-2.0 | crates.io |
| hermit-abi | 0.5.3 | MIT OR Apache-2.0 | crates.io |
| hex | 0.4.3 | MIT OR Apache-2.0 | crates.io |
| hkdf | 0.13.0 | MIT OR Apache-2.0 | crates.io |
| hmac | 0.13.0 | MIT OR Apache-2.0 | crates.io |
| http | 1.5.0 | MIT OR Apache-2.0 | crates.io |
| http-body | 1.1.0 | MIT | crates.io |
| http-body-util | 0.1.5 | MIT | crates.io |
| httparse | 1.10.1 | MIT OR Apache-2.0 | crates.io |
| httpdate | 1.0.3 | MIT OR Apache-2.0 | crates.io |
| hybrid-array | 0.4.15 | MIT OR Apache-2.0 | crates.io |
| hyper | 1.11.1 | MIT | crates.io |
| hyper-rustls | 0.27.9 | Apache-2.0 OR ISC OR MIT | crates.io |
| hyper-util | 0.1.20 | MIT | crates.io |
| iana-time-zone | 0.1.65 | MIT OR Apache-2.0 | crates.io |
| iana-time-zone-haiku | 0.1.2 | MIT OR Apache-2.0 | crates.io |
| icu_collections | 2.3.0 | Unicode-3.0 | crates.io |
| icu_locale_core | 2.3.0 | Unicode-3.0 | crates.io |
| icu_normalizer | 2.3.0 | Unicode-3.0 | crates.io |
| icu_normalizer_data | 2.3.0 | Unicode-3.0 | crates.io |
| icu_properties | 2.3.0 | Unicode-3.0 | crates.io |
| icu_properties_data | 2.3.0 | Unicode-3.0 | crates.io |
| icu_provider | 2.3.1 | Unicode-3.0 | crates.io |
| ident_case | 1.0.1 | MIT/Apache-2.0 | crates.io |
| idna | 1.1.0 | MIT OR Apache-2.0 | crates.io |
| idna_adapter | 1.2.1 | Apache-2.0 OR MIT | crates.io |
| ignore | 0.4.34 | Unlicense OR MIT | crates.io |
| image | 0.24.9 | MIT OR Apache-2.0 | crates.io |
| include_dir | 0.7.4 | MIT | crates.io |
| include_dir_macros | 0.7.4 | MIT | crates.io |
| indexmap | 1.9.3 | Apache-2.0 OR MIT | crates.io |
| indexmap | 2.14.2 | Apache-2.0 OR MIT | crates.io |
| indoc | 2.0.8 | MIT OR Apache-2.0 | crates.io |
| ipnet | 2.12.2 | MIT OR Apache-2.0 | crates.io |
| is_terminal_polyfill | 1.70.2 | MIT OR Apache-2.0 | crates.io |
| itoa | 1.0.18 | MIT OR Apache-2.0 | crates.io |
| jiff | 0.2.37 | Unlicense OR MIT | crates.io |
| jiff-core | 0.1.1 | Unlicense OR MIT | crates.io |
| jiff-static | 0.2.37 | Unlicense OR MIT | crates.io |
| jiff-tzdb | 0.1.8 | Unlicense OR MIT | crates.io |
| jiff-tzdb-platform | 0.1.3 | Unlicense OR MIT | crates.io |
| jni | 0.22.4 | MIT OR Apache-2.0 | crates.io |
| jni-macros | 0.22.4 | MIT OR Apache-2.0 | crates.io |
| jni-sys | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| jni-sys-macros | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| jobserver | 0.1.35 | MIT OR Apache-2.0 | crates.io |
| jpeg-decoder | 0.3.2 | MIT OR Apache-2.0 | crates.io |
| js-sys | 0.3.105 | MIT OR Apache-2.0 | crates.io |
| jsonschema | 0.62.0 | MIT | crates.io |
| jsonschema-regex | 0.62.0 | MIT | crates.io |
| jsonschema-value | 0.62.0 | MIT | crates.io |
| lazy_static | 1.5.0 | MIT OR Apache-2.0 | crates.io |
| libc | 0.2.191 | MIT OR Apache-2.0 | crates.io |
| libredox | 0.1.24 | MIT | crates.io |
| libsqlite3-sys | 0.40.0 | MIT | crates.io |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| litemap | 0.8.3 | Unicode-3.0 | crates.io |
| litrs | 1.0.0 | MIT OR Apache-2.0 | crates.io |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | crates.io |
| log | 0.4.34 | MIT OR Apache-2.0 | crates.io |
| lru | 0.19.2 | MIT | crates.io |
| matchers | 0.2.0 | MIT | crates.io |
| matchit | 0.8.4 | MIT AND BSD-3-Clause | crates.io |
| md-5 | 0.11.0 | MIT OR Apache-2.0 | crates.io |
| memchr | 2.8.3 | Unlicense OR MIT | crates.io |
| memo-map | 0.3.4 | Apache-2.0 | crates.io |
| micromap | 0.3.0 | MIT | crates.io |
| mime | 0.3.17 | MIT OR Apache-2.0 | crates.io |
| mime_guess | 2.0.5 | MIT | crates.io |
| minijinja | 2.24.0 | Apache-2.0 | crates.io |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 | crates.io |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | crates.io |
| mio | 1.2.3 | MIT | crates.io |
| multiversion_no_op | 1.0.0 | Apache-2.0 OR MIT | crates.io |
| nanoid | 0.5.0 | MIT | crates.io |
| ndk-context | 0.1.1 | MIT OR Apache-2.0 | crates.io |
| nix | 0.31.3 | MIT | crates.io |
| ntapi | 0.4.3 | Apache-2.0 OR MIT | crates.io |
| nu-ansi-term | 0.50.3 | MIT | crates.io |
| num | 0.4.3 | MIT OR Apache-2.0 | crates.io |
| num-bigint | 0.4.8 | MIT OR Apache-2.0 | crates.io |
| num-cmp | 0.1.0 | MIT/Apache-2.0 | crates.io |
| num-complex | 0.4.6 | MIT OR Apache-2.0 | crates.io |
| num-conv | 0.2.2 | MIT OR Apache-2.0 | crates.io |
| num-integer | 0.1.47 | MIT OR Apache-2.0 | crates.io |
| num-iter | 0.1.46 | MIT OR Apache-2.0 | crates.io |
| num-rational | 0.4.2 | MIT OR Apache-2.0 | crates.io |
| num-traits | 0.2.19 | MIT OR Apache-2.0 | crates.io |
| oauth2 | 5.0.0 | MIT OR Apache-2.0 | crates.io |
| objc2 | 0.6.4 | MIT | crates.io |
| objc2-app-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| objc2-core-graphics | 0.3.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| objc2-encode | 4.1.0 | MIT | crates.io |
| objc2-foundation | 0.3.2 | MIT | crates.io |
| objc2-io-surface | 0.3.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| objc2-system-configuration | 0.3.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| oi-kit-agent | 0.1.0-alpha.16 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| oi-kit-context-management | 0.1.0-alpha.16 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| oi-kit-download-manager | 0.1.0-alpha.16 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| oi-kit-provider-types | 0.1.0-alpha.16 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| oi-kit-providers | 0.1.0-alpha.16 | Apache-2.0 | Goose 9cb35ed (Pfad) |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | crates.io |
| once_cell_polyfill | 1.70.2 | MIT OR Apache-2.0 | crates.io |
| option-ext | 0.2.0 | MPL-2.0 | crates.io |
| outref | 0.5.2 | MIT | crates.io |
| parking | 2.2.1 | Apache-2.0 OR MIT | crates.io |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | crates.io |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | crates.io |
| pastey | 0.2.3 | MIT OR Apache-2.0 | crates.io |
| pem | 4.0.0 | MIT | crates.io |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | crates.io |
| pin-project | 1.1.13 | Apache-2.0 OR MIT | crates.io |
| pin-project-internal | 1.1.13 | Apache-2.0 OR MIT | crates.io |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | crates.io |
| piper | 0.2.5 | MIT OR Apache-2.0 | crates.io |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| png | 0.17.16 | MIT OR Apache-2.0 | crates.io |
| polling | 3.11.0 | Apache-2.0 OR MIT | crates.io |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT | crates.io |
| portable-atomic-util | 0.2.8 | Apache-2.0 OR MIT | crates.io |
| potential_utf | 0.1.6 | Unicode-3.0 | crates.io |
| powerfmt | 0.2.0 | MIT OR Apache-2.0 | crates.io |
| ppv-lite86 | 0.2.21 | MIT OR Apache-2.0 | crates.io |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | crates.io |
| process-wrap | 10.0.0 | Apache-2.0 OR MIT | crates.io |
| psl-types | 2.0.11 | MIT/Apache-2.0 | crates.io |
| publicsuffix | 2.3.0 | MIT/Apache-2.0 | crates.io |
| quote | 1.0.47 | MIT OR Apache-2.0 | crates.io |
| r-efi | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | crates.io |
| r-efi | 6.0.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | crates.io |
| rand | 0.10.4 | MIT OR Apache-2.0 | crates.io |
| rand | 0.8.8 | MIT OR Apache-2.0 | crates.io |
| rand | 0.9.5 | MIT OR Apache-2.0 | crates.io |
| rand_chacha | 0.3.1 | MIT OR Apache-2.0 | crates.io |
| rand_chacha | 0.9.0 | MIT OR Apache-2.0 | crates.io |
| rand_core | 0.10.1 | MIT OR Apache-2.0 | crates.io |
| rand_core | 0.6.4 | MIT OR Apache-2.0 | crates.io |
| rand_core | 0.9.5 | MIT OR Apache-2.0 | crates.io |
| rayon | 1.12.0 | MIT OR Apache-2.0 | crates.io |
| rayon-core | 1.13.0 | MIT OR Apache-2.0 | crates.io |
| redox_syscall | 0.5.18 | MIT | crates.io |
| redox_users | 0.5.2 | MIT | crates.io |
| ref-cast | 1.0.27 | MIT OR Apache-2.0 | crates.io |
| ref-cast-impl | 1.0.27 | MIT OR Apache-2.0 | crates.io |
| referencing | 0.62.0 | MIT | crates.io |
| regex | 1.13.2 | MIT OR Apache-2.0 | crates.io |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 | crates.io |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 | crates.io |
| reqwest | 0.13.5 | MIT OR Apache-2.0 | crates.io |
| ring | 0.17.14 | Apache-2.0 AND ISC | crates.io |
| rmcp | 3.11.0 | Apache-2.0 | crates.io |
| rmcp-macros | 3.11.0 | Apache-2.0 | crates.io |
| rsqlite-vfs | 0.2.0 | MIT | crates.io |
| rusqlite | 0.43.0 | MIT | crates.io |
| rustc-hash | 2.1.3 | Apache-2.0 OR MIT | crates.io |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| rustix | 1.1.4 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| rustls | 0.23.46 | Apache-2.0 OR ISC OR MIT | crates.io |
| rustls-pki-types | 1.15.1 | MIT OR Apache-2.0 | crates.io |
| rustls-webpki | 0.103.16 | ISC | crates.io |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | crates.io |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 | crates.io |
| same-file | 1.0.6 | Unlicense/MIT | crates.io |
| schemars | 0.9.0 | MIT | crates.io |
| schemars | 1.2.3 | MIT | crates.io |
| schemars_derive | 1.2.3 | MIT | crates.io |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | crates.io |
| semver | 1.0.28 | MIT OR Apache-2.0 | crates.io |
| serde | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| serde_core | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| serde_derive | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| serde_derive_internals | 0.30.0 | MIT OR Apache-2.0 | crates.io |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | crates.io |
| serde_path_to_error | 0.1.20 | MIT OR Apache-2.0 | crates.io |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 | crates.io |
| serde_urlencoded | 0.7.1 | MIT/Apache-2.0 | crates.io |
| serde_with | 3.23.0 | MIT OR Apache-2.0 | crates.io |
| serde_with_macros | 3.23.0 | MIT OR Apache-2.0 | crates.io |
| serde_yaml | 0.9.34+deprecated | MIT OR Apache-2.0 | crates.io |
| sha1 | 0.10.7 | MIT OR Apache-2.0 | crates.io |
| sha1 | 0.11.0 | MIT OR Apache-2.0 | crates.io |
| sha2 | 0.10.9 | MIT OR Apache-2.0 | crates.io |
| sha2 | 0.11.1 | MIT OR Apache-2.0 | crates.io |
| sharded-slab | 0.1.7 | MIT | crates.io |
| shell-words | 1.1.1 | MIT/Apache-2.0 | crates.io |
| shellexpand | 3.1.2 | MIT/Apache-2.0 | crates.io |
| shlex | 2.0.1 | MIT OR Apache-2.0 | crates.io |
| signal-hook-registry | 1.4.8 | MIT OR Apache-2.0 | crates.io |
| simd-adler32 | 0.3.10 | MIT | crates.io |
| simd_cesu8 | 1.2.0 | Apache-2.0 OR MIT | crates.io |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 | crates.io |
| slab | 0.4.12 | MIT | crates.io |
| smallvec | 1.16.1 | MIT OR Apache-2.0 | crates.io |
| socket2 | 0.6.5 | MIT OR Apache-2.0 | crates.io |
| spin | 0.9.9 | MIT | crates.io |
| sqlite-wasm-rs | 0.6.3 | MIT | crates.io |
| sqlx | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sqlx-core | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sqlx-macros | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sqlx-macros-core | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sqlx-mysql | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sqlx-postgres | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sqlx-sqlite | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| sse-stream | 0.2.6 | MIT OR Apache-2.0 | crates.io |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 | crates.io |
| streaming-iterator | 0.1.9 | MIT OR Apache-2.0 | crates.io |
| stringprep | 0.1.5 | MIT/Apache-2.0 | crates.io |
| strsim | 0.11.1 | MIT | crates.io |
| strum | 0.28.0 | MIT | crates.io |
| strum_macros | 0.28.0 | MIT | crates.io |
| subtle | 2.6.1 | BSD-3-Clause | crates.io |
| symlink | 0.1.0 | MIT/Apache-2.0 | crates.io |
| syn | 2.0.119 | MIT OR Apache-2.0 | crates.io |
| syn | 3.0.10 | MIT OR Apache-2.0 | crates.io |
| sync_wrapper | 1.0.2 | Apache-2.0 | crates.io |
| synstructure | 0.13.2 | MIT | crates.io |
| sys-info | 0.9.1 | MIT | crates.io |
| system-configuration | 0.7.0 | MIT OR Apache-2.0 | crates.io |
| system-configuration-sys | 0.6.0 | MIT OR Apache-2.0 | crates.io |
| tempfile | 3.27.0 | MIT OR Apache-2.0 | crates.io |
| thiserror | 1.0.69 | MIT OR Apache-2.0 | crates.io |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | crates.io |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 | crates.io |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | crates.io |
| thread_local | 1.1.10 | MIT OR Apache-2.0 | crates.io |
| tiktoken-rs | 0.12.1 | MIT | crates.io |
| time | 0.3.55 | MIT OR Apache-2.0 | crates.io |
| time-core | 0.1.9 | MIT OR Apache-2.0 | crates.io |
| time-macros | 0.2.32 | MIT OR Apache-2.0 | crates.io |
| tinystr | 0.8.4 | Unicode-3.0 | crates.io |
| tinyvec | 1.13.3 | Zlib OR Apache-2.0 OR MIT | crates.io |
| tokio | 1.54.1 | MIT | crates.io |
| tokio-macros | 2.7.2 | MIT | crates.io |
| tokio-rustls | 0.26.6 | MIT OR Apache-2.0 | crates.io |
| tokio-stream | 0.1.19 | MIT | crates.io |
| tokio-tungstenite | 0.29.0 | MIT | crates.io |
| tokio-util | 0.7.20 | MIT | crates.io |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| tower | 0.5.3 | MIT | crates.io |
| tower-http | 0.6.11 | MIT | crates.io |
| tower-http | 0.7.1 | MIT | crates.io |
| tower-layer | 0.3.3 | MIT | crates.io |
| tower-service | 0.3.3 | MIT | crates.io |
| tracing | 0.1.44 | MIT | crates.io |
| tracing-appender | 0.2.5 | MIT | crates.io |
| tracing-attributes | 0.1.31 | MIT | crates.io |
| tracing-core | 0.1.36 | MIT | crates.io |
| tracing-futures | 0.2.5 | MIT | crates.io |
| tracing-serde | 0.2.0 | MIT | crates.io |
| tracing-subscriber | 0.3.23 | MIT | crates.io |
| tree-sitter | 0.27.3 | MIT | crates.io |
| tree-sitter-c | 0.24.2 | MIT | crates.io |
| tree-sitter-cpp | 0.23.4 | MIT | crates.io |
| tree-sitter-language | 0.1.9 | MIT | crates.io |
| tree-sitter-rust | 0.24.2 | MIT | crates.io |
| try-lock | 0.2.5 | MIT | crates.io |
| tungstenite | 0.29.0 | MIT OR Apache-2.0 | crates.io |
| typenum | 1.20.1 | MIT OR Apache-2.0 | crates.io |
| unicase | 2.9.0 | MIT OR Apache-2.0 | crates.io |
| unicode-bidi | 0.3.18 | MIT OR Apache-2.0 | crates.io |
| unicode-general-category | 1.1.0 | Apache-2.0 | crates.io |
| unicode-ident | 1.0.24 | (MIT OR Apache-2.0) AND Unicode-3.0 | crates.io |
| unicode-normalization | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 | crates.io |
| unicode-properties | 0.1.4 | MIT/Apache-2.0 | crates.io |
| unicode-segmentation | 1.13.3 | MIT OR Apache-2.0 | crates.io |
| unicode-xid | 0.2.6 | MIT OR Apache-2.0 | crates.io |
| unsafe-libyaml | 0.2.11 | MIT | crates.io |
| untrusted | 0.9.0 | ISC | crates.io |
| url | 2.5.9 | MIT OR Apache-2.0 | crates.io |
| urlencoding | 2.1.3 | MIT | crates.io |
| utf8_iter | 1.0.4 | Apache-2.0 OR MIT | crates.io |
| utf8parse | 0.2.2 | Apache-2.0 OR MIT | crates.io |
| uuid | 1.29.3 | Apache-2.0 OR MIT | crates.io |
| uuid-simd | 0.8.0 | MIT | crates.io |
| v_escape-base | 1.0.0 | MIT/Apache-2.0 | crates.io |
| v_htmlescape | 1.0.0 | MIT/Apache-2.0 | crates.io |
| valuable | 0.1.1 | MIT | crates.io |
| vcpkg | 0.2.15 | MIT/Apache-2.0 | crates.io |
| version_check | 0.9.5 | MIT/Apache-2.0 | crates.io |
| vsimd | 0.8.0 | MIT | crates.io |
| walkdir | 2.5.0 | Unlicense/MIT | crates.io |
| want | 0.3.1 | MIT | crates.io |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| wasip2 | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| wasm-bindgen | 0.2.128 | MIT OR Apache-2.0 | crates.io |
| wasm-bindgen-futures | 0.4.78 | MIT OR Apache-2.0 | crates.io |
| wasm-bindgen-macro | 0.2.128 | MIT OR Apache-2.0 | crates.io |
| wasm-bindgen-macro-support | 0.2.128 | MIT OR Apache-2.0 | crates.io |
| wasm-bindgen-shared | 0.2.128 | MIT OR Apache-2.0 | crates.io |
| wasm-streams | 0.5.0 | MIT OR Apache-2.0 | crates.io |
| web-sys | 0.3.105 | MIT OR Apache-2.0 | crates.io |
| webbrowser | 1.2.7 | MIT OR Apache-2.0 | crates.io |
| weezl | 0.1.12 | MIT OR Apache-2.0 | crates.io |
| which | 8.0.6 | MIT | crates.io |
| whoami | 2.1.3 | Apache-2.0 OR BSL-1.0 OR MIT | crates.io |
| winapi | 0.3.9 | MIT/Apache-2.0 | crates.io |
| winapi-i686-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | crates.io |
| winapi-util | 0.1.11 | Unlicense OR MIT | crates.io |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | crates.io |
| windows | 0.62.2 | MIT OR Apache-2.0 | crates.io |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 | crates.io |
| windows-core | 0.62.2 | MIT OR Apache-2.0 | crates.io |
| windows-future | 0.3.2 | MIT OR Apache-2.0 | crates.io |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 | crates.io |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 | crates.io |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | crates.io |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 | crates.io |
| windows-registry | 0.6.1 | MIT OR Apache-2.0 | crates.io |
| windows-result | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 | crates.io |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 | crates.io |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | crates.io |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 | crates.io |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| winnow | 1.0.5 | MIT | crates.io |
| wit-bindgen | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| writeable | 0.6.4 | Unicode-3.0 | crates.io |
| x11rb | 0.13.2 | MIT OR Apache-2.0 | crates.io |
| x11rb-protocol | 0.13.2 | MIT OR Apache-2.0 | crates.io |
| yoke | 0.8.3 | Unicode-3.0 | crates.io |
| yoke-derive | 0.8.2 | Unicode-3.0 | crates.io |
| zerocopy | 0.8.57 | BSD-2-Clause OR Apache-2.0 OR MIT | crates.io |
| zerocopy-derive | 0.8.57 | BSD-2-Clause OR Apache-2.0 OR MIT | crates.io |
| zerofrom | 0.1.8 | Unicode-3.0 | crates.io |
| zerofrom-derive | 0.1.7 | Unicode-3.0 | crates.io |
| zeroize | 1.9.0 | Apache-2.0 OR MIT | crates.io |
| zerotrie | 0.2.5 | Unicode-3.0 | crates.io |
| zerovec | 0.11.8 | Unicode-3.0 | crates.io |
| zerovec-derive | 0.11.6 | Unicode-3.0 | crates.io |
| zlib-rs | 0.6.8 | Zlib | crates.io |
| zmij | 1.0.23 | MIT | crates.io |
| zstd | 0.14.4 | BSD-3-Clause | crates.io |
| zstd-safe | 8.3.0 | BSD-3-Clause | crates.io |
| zstd-sys | 2.1.3+zstd.1.5.7 | BSD-3-Clause AND BSD-2-Clause | crates.io |
