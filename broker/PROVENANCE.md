# Herkunft des Sandbox-Kerns

Der Kern in `src/sb_kern.c` stammt aus dem AK2a-Prüfprogramm `sandbox_poc.c`,
Version V5 vom 03.12.2026. Er wurde nicht neu geschrieben. Das Original liegt
nur lokal auf dem Entwicklungsrechner (Laufwerk E:) und bleibt dort
unverändert. Ins Repository kommt es nicht, weil es feste lokale Pfade, den
Profilnamen mit der zugehörigen SID und die ACL-Struktur der Testumgebung
enthält. Dieses Repository ist öffentlich.

## Original

| Datei | Zeilen | SHA-256 |
|---|---|---|
| `sandbox_poc.c` (V5) | 1.850 | `33f8c49b39d0fb5c6c6e2715ae134654d444e0a52b13c26d9bb5c992f8be473c` |
| `probe.c` (V5) | – | `8f8ee11931f5691b0001374866d1aca1684564436d373bad1582442a8b266111` |
| `hello.c` (V5) | – | `5701b54e99c13eb0b7fa89a35a91396de997b6f524f0071bdb82130921eb412d` |
| `fehler_klein.c` (V5) | – | `c73d8e170d71e1ead37d6fe03e24fcfdfd885d1c120acf0dc8db6f52bb1ac54b` |

Zur Prüfung auf dem Entwicklungsrechner:
`Get-FileHash -Algorithm SHA256 <Datei>` muss den Wert oben ergeben.

## Zuordnung der Funktionen

| PoC-Funktion (Zeile) | Kern | Änderung in Paket 1 |
|---|---|---|
| `Log` (135) | `Log` (static) | schreibt über einen Rückruf im Kontext statt auf stdout und in eine Datei |
| `A` (153) | `A` (static) | keine |
| `Pfad` (184) | `Pfad` (static) | keine |
| `ArgAn` (204) | `sb_arg_an`, `sb_programm_an` | Paket 1: Prüfung `len >= n`. Paket 2 (B-3): neue Kodierung nach den Regeln von CommandLineToArgvW; `"` und Backslash-Folgen werden kodiert statt abgelehnt; Programmpfad mit eigenen Regeln |
| `IstErhoeht` (219) | `sb_ist_erhoeht` | keine |
| `SidAbleiten` (262) | `sb_sid_ableiten` | erwartete SID ist ein Parameter statt einer Konstante; SID liegt im Kontext |
| `ProfilRegistriert` (293) | `sb_profil_registriert` | fragt mit der abgeleiteten SID statt mit der festen erwarteten SID; Ordner liegt im Kontext |
| `UmgebungsWerteErmitteln` (334) | `sb_umgebungswerte_ermitteln` | Containername aus dem Kontext; setzt bei Fehlern beide Werte zurück |
| `JobErzeugen` (506) | `sb_job_erzeugen` | erhält den Windows-Fehlercode beim Abbruch (vorher durch `CloseHandle` überschrieben) |
| `UmgebungBauen` (552) | `sb_umgebung_bauen` | Toolchain und Ordner aus dem Kontext; unbekannter Modus wird abgelehnt |
| `LeserThread` (489) | `LeserThread` (static) | keine |
| `ImContainerStarten` (602) | `ImContainerStarten` (static) | Befehlszeile und Umgebungsblock je Aufruf auf dem Heap statt `static` bzw. Stack (B-2); ein Aufräumpfad für alle Fehler |
| `EingabeNul` (699) | `EingabeNul` (static) | keine |
| `Ausfuehren` (710) | `sb_lauf_starten`, `sb_lauf_warten`, `sb_lauf_abbrechen`, `sb_ausfuehren` | Paket 1: meldet zusätzlich `TotalKernelTime`. Paket 2 (B-5): Warten über den Job-Completion-Port mit Gegenprüfung alle 250 ms; Abbruch von außen; Wartemodus `SB_WARTEN_HAUPTPROZESS` entspricht dem PoC |
| `AuftragGrundwerte` (843) | `sb_auftrag_grundwerte` | Arbeitsordner als Parameter |

## Nicht übernommen

| PoC-Teil | Grund |
|---|---|
| `ProfilAnlegen`, `ProfilEntfernen`, `JaEingabe` | Setup-Schritte mit Rückfrage; der Broker legt keine Profile an und ändert keine ACLs (B-9) |
| `Bericht`, `Urteil`, Ergebnisordner unter `%TEMP%` | Ergebnisse gehen künftig als Ereignisse in den Event Store (B-10) |
| T0–T11, `DiagnoseStart`, `D3Sonde`, `wmain` | Prüfprogramm; T0–T11 laufen künftig über den Broker (M7) |
| feste Werte für Pfade, Containername und SID | kommen aus der lokalen Konfiguration, `sb_konfig` (Paket 2) |

## Prüfregel

Jede spätere Änderung am Kern nennt im Commit die betroffene PoC-Funktion
oder die Lücke (B-n, SB-n), die sie behebt.

# Herkunft von Jansson (AP 3, Paket 3, PE-3)

Der Broker liest psb/1-Nachrichten mit Jansson statt mit einem eigenen JSON-Parser (Freigabe PE-3).
Begründung der Auswahl: `docs/DECISIONS.md`, ADR-011.

| Angabe | Wert |
|---|---|
| Version | 2.15.1 (Juli 2026) |
| Quelle | https://github.com/akheron/jansson/releases/tag/v2.15.1 |
| Archiv | `jansson-2.15.1.tar.gz`, SHA-256 `0c7114dc0b2d22a670724a1f95922029d7077c19dbf79a584cb8084d2f267f2f` |
| Signatur | `jansson-2.15.1.tar.gz.asc`: gültige Signatur von „Petri Lehtinen <petri@digip.org>“, Schlüssel `B5D6 953E 6D50 59ED 7ADA 0F2F D365 7D24 D058 434C` (RSA 4096, seit 2014). Schlüssel von keyserver.ubuntu.com; das Vertrauen in den Schlüssel selbst ist nicht über ein Web of Trust bestätigt. |
| Lizenz | MIT (`third_party/jansson/LICENSE`); `lookup3.h` gemeinfrei (Bob Jenkins) |

## Übernommen und weggelassen

Unverändert übernommen sind nur die Dateien zum Bauen der Bibliothek (Tabelle unten). Weggelassen:

| Teil | Grund |
|---|---|
| `src/dtoa.c` | eigene Lizenz (David M. Gay); wird mit `USE_DTOA=OFF` ohnehin nicht gebaut. psb/1 kennt keine Gleitkommazahlen. |
| `cmake/CodeCoverage.cmake`, `cmake/FindSphinx.cmake` | eigene Lizenzen; nur für Abdeckung und Dokumentation, beide abgeschaltet |
| `test/`, `doc/`, `examples/`, `android/`, `scripts/`, Autotools-Dateien | nicht für den Bau nötig |

Eingestellt in `broker/CMakeLists.txt`: `USE_DTOA=OFF`, `JANSSON_WITHOUT_TESTS=ON`,
`JANSSON_EXAMPLES=OFF`, `JANSSON_BUILD_DOCS=OFF`, `JANSSON_INSTALL=OFF`, statische Bibliothek.
Verwendet: `json_loadb` mit `JSON_REJECT_DUPLICATES` (ohne `JSON_ALLOW_NUL`, ohne
`JSON_DECODE_ANY`), `json_dumpb`/`json_dumps` mit `JSON_COMPACT | JSON_ENSURE_ASCII`.

## Dateien

| Datei unter `broker/third_party/jansson` | SHA-256 (gleich dem Archiv) |
|---|---|
| `CHANGES` | `d407d7001872a267bd8d850edd8c8334252314405db48ef23b5e06e70ea17dc2` |
| `CMakeLists.txt` | `3ebeb927c86407a7c176f0cc8ada0e3fce4118c62025506a5967e69fe7ba3585` |
| `LICENSE` | `150d90904cd8de73609bb177b42edd3867b07b4b7b786dbba319f30de39fcda2` |
| `README.rst` | `86c63b4b0fc68c972ff063575aa554ed4575005246d3eeb6cda37a98c282e0c7` |
| `cmake/CheckFunctionKeywords.cmake` | `4685280e78c3d46a555442d0fd2c202c91d5c252cb1f433da3a11218268e3940` |
| `cmake/janssonConfig.cmake.in` | `6444ee7ac4ec12dd1cd1f6f7c696e0ebf951aa8d5b0c2d0fbac1ecc4f5071a3b` |
| `cmake/jansson_config.h.cmake` | `09b067267bd216b875bb1236e5ea8f6c873dafa1d955cc60cba35fa6582c5f37` |
| `cmake/jansson_private_config.h.cmake` | `3ecdfa368e6595065d2719abd55207a29a7db69a9546c6bdc55da7f80b5e9f4d` |
| `jansson.pc.in` | `cf42a530d8318162f266b987230d72315f7c1bc05a7aba1462f21e2017cbe711` |
| `src/dump.c` | `17b8a5e99279ed4ec5549e2f592005d25835c060b6da617458f4edeeb5c89858` |
| `src/error.c` | `bdb1ee94b946d5197ef3fead575cdca407ccbfb19e741ca7f463efede3a612ae` |
| `src/hashtable.c` | `8774983707ab6a41dc91868f75ec3330e85cc4fd49f11d0168a647a1608e3935` |
| `src/hashtable.h` | `a9c0af2f2fb7c71b8d07e447c92f92163eb5b4a8a78615b563d6d8fe800d37d1` |
| `src/hashtable_seed.c` | `b05b0bf166cc853f167916df64e37238b50c0fd1d3dd6fc31343e43f79e7f2ea` |
| `src/jansson.def` | `107233fb520ea7311f0d0d4c81114dad19b1fe07ffd1bc1162fbcaea21577a1b` |
| `src/jansson.h` | `899dc9038f70430e7c5fc6d76cfc85bd0bd7dab04e600ef8be882e097838c627` |
| `src/jansson_private.h` | `4b96ac6f90fb8fadd2acafbba6a87ac78639e53887fd6a57d4ae50a0233abe0a` |
| `src/load.c` | `1b07a3467e5ddea6e798a5eb481cbd8efa49a033201922aae2ef125bc67b3c7b` |
| `src/lookup3.h` | `e5d5de94a79f7e3173410b6146bc6e5615c8b9b955091c2bdd367b8d11c910ac` |
| `src/memory.c` | `8491373da9294fc5bd86f1bb3d2e8393d2a6ea3282ce3d6832726f643d035a09` |
| `src/pack_unpack.c` | `a08df72d435af2815e928c7a2c7f21f90a28d3d7c70a1a6a6f20d7693a616537` |
| `src/strbuffer.c` | `c7b37475f5af2b908cb6236a3384bad5ab96a809e8926bd237d8d4c17ff5dff8` |
| `src/strbuffer.h` | `18d0141ab1af1560e1aaa2f94fdfc45f8d76d6bb15a917fe7e6a43b6cf280f26` |
| `src/strconv.c` | `822ed3175330524546f1604c52873f738ce24806403b2c1a0b43b827514d9bf2` |
| `src/utf.c` | `a281664866713de4c8199e03fd34b69a9ff4388a65c4e17af42d0d0463fb4851` |
| `src/utf.h` | `44a1a900615093d3ac7d6e14db42ee03e89bc7a2521369dae9b68a16614ee0ec` |
| `src/value.c` | `f123895e32181f805df0ca182910d05e4552dc51533194e681ed1879f40b11c5` |
| `src/version.c` | `d7b8a2d504bc00fe354e4d4ac83cbcbe0b08f8c32583f837b6f39f9f25eb40b7` |

Prüfung: `sha256sum` jeder Datei gegen diese Tabelle; ein Update ersetzt den Ordner vollständig
und trägt Version, Archiv-Hash, Signatur und die neue Tabelle hier ein.
