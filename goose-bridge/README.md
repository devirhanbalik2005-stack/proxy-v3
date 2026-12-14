# Goose-Bridge (AP 4.C, ADR-018)

Eigener Cargo-Workspace neben dem Kern-Workspace, mit eigener `Cargo.lock`,
`deny.toml` und `THIRD_PARTY_NOTICES.md`. Er bindet Goose an Policy, Sandbox
und Event Store des Proxy an.

Goose liegt nicht im Repository. `goose-holen` holt den festen Upstream-Stand
(`9cb35ed`, nur `crates/` und die Workspace-Dateien) nach `upstream/goose`,
wendet `patches/P-A.patch` und `patches/P-B.patch` an und prüft den
entstandenen Baum. `upstream/` ist von Git ignoriert.

## Bauen (aus dem Repository-Wurzelordner)

```
cargo run --locked --manifest-path goose-bridge/holen/Cargo.toml
cd goose-bridge
cargo test --workspace --locked
```

Gebraucht werden nur die Toolchain aus `rust-toolchain.toml` (1.95.0) und
`git`. Netz braucht nur der erste Schritt (github.com). Liegt
`upstream/goose` schon vor, prüft `goose-holen` den Stand nur (ohne Netz);
`-- --pruefen` ruft nie ab. Weicht der Stand ab, bricht es ab und löscht
nichts: dann `goose-bridge/upstream/goose` selbst entfernen und erneut holen.

## Patches

| Patch | Änderung in Goose | Goose-Tests |
|---|---|---|
| P-A | `StateMachineServicesConfig::extra_inspectors`: zusätzliche `ToolInspector` vor den Goose-eigenen | `extra_inspectors_run_first`, `embedder_inspectors::*` |
| P-B | `TurnSettings::extra_operations`: zusätzliche Operationen vor den zugbeendenden (Stop-Hook, Abbruch, Zuggrenze) | `embedder_operations::*` |

Ein neuer Upstream-Stand oder eine Änderung an einem Patch ändert `commit`
bzw. `baum` in `holen/src/main.rs` im selben Commit.

Goose-Tests der Patches (wie in der CI, Linux):

```
cargo test --locked --manifest-path goose-bridge/upstream/goose/Cargo.toml -p goose --lib -- extra_inspectors_run_first embedder_
```

## Befehlszeile `proxy-goose` (G-5)

```
proxy-goose starten --db <events.db> --task <id> --rolle <name> --arbeitsordner <ordner>
                    [--projekt <name>] [--kontext <tokens>]
proxy-goose sitzungen --db <events.db>
proxy-goose abmelden --db <events.db> --session <id>
proxy-goose pruefen --db <events.db>
proxy-goose umgebung --db <events.db> [--kontext <tokens>]
```

`starten` legt eine Goose-Sitzung im Goose-Ordner `<Ordner von events.db>/goose`
an und verknüpft sie mit dem Task. Vor dem Start setzt `proxy-goose` die
Umgebung für Goose (`umgebung` zeigt sie): eigener Goose-Ordner
(`GOOSE_PATH_ROOT`, Konfiguration und Sitzungen des Benutzers bleiben außen
vor), Ausgabegrenze `GOOSE_MAX_TOOL_RESPONSE_SIZE` aus der Kontextgröße
(IK-1a, Standard 32.768 Token → 12.288 Zeichen), kein Schlüsselbund; andere
`GOOSE_*`-Variablen werden entfernt. Ein Zug mit einem Modell läuft noch nicht:
Modell und Kontextgröße kommen aus den Profilen (4.G).

## Erweiterung `proxy_verify` (AP 4.E-a, V-4)

Eingebaute Goose-Erweiterung im Prozess der Bridge (kein Prozess, kein Port)
mit dem Werkzeug `build` (für das Modell `proxy_verify__build`). Es baut ein
Rezept aus dem freigegebenen Prüfplan des Task über den Broker (Übersetzen und
Linken, nichts wird ausgeführt) und antwortet mit PASS oder FAIL und den
Diagnosen des Compilers. Jeder Aufruf ist eine Ziehung aus dem Kontingent der
Prüfplan-Freigabe (ADR-019). Eingerichtet wird sie mit `Bridge::pruefung`;
`pruefung::erweiterung()` ist die Konfiguration für eine Goose-Sitzung. Ohne
Broker (Linux, macOS) meldet `build` „nicht verfügbar“. Wie `proxy-goose` den
Broker unter Windows startet, ist noch offen (Rücksprache, ADR-019); das E2E
`tests/e2e_verify.rs` startet ihn über den Launcher (V-6).

AP 4.E-b: Hat das Rezept im freigegebenen Plan (Version 2) einen Testschritt,
läuft das gebaute Programm danach einmal im Container (Allowlist-Eintrag
`programm.pruefling`, abgelegt über `Verbindung::ablage` und an den SHA-256
der Kette gebunden). PASS heißt dann gebaut und Testprogramm mit Ende
`normal` und Exit 0; bei FAIL bekommt das Modell Ende, Exit-Code und die
letzten 40 Zeilen der Testausgabe, jede mit `| ` als Daten markiert. Ohne
Ablage wird ein Rezept mit Testschritt ohne Ziehung abgelehnt.

## Stop-Gate (AP 4.E-a, V-5)

`stopgate::StopGate` ist eine P-B-Operation (`Bridge::operationen`, nach den
Hinweisen, vor dem Stop-Hook von Goose). Will das Modell einen Zug beenden und
hat der Task einen vorgelegten Prüfplan, endet der Zug nur mit einem
bestandenen Prüflauf je Rezept zu den aktuellen Dateien; sonst baut das Gate
selbst (eine Ziehung) und gibt bei FAIL die Diagnosen an das Modell zurück.
Dieselben Fehler in 3 Läufen in Folge oder nur noch ein Lauf übrig: erst eine
Lagemeldung, danach endet der Task mit `NOT_VERIFIED`. Ohne Freigabe, ohne
Broker oder ohne Prüfdienst endet er ebenfalls mit `NOT_VERIFIED`. Dateien,
die seit einem Fehlschlag mit Compiler-Diagnosen unverändert sind, baut das
Gate nicht neu; ebenso nach einem Test, der von selbst mit Exit ≠ 0 endete
(AP 4.E-b). Gleiche Testfehler zählen für die Lagemeldung wie gleiche
Compiler-Fehler (Fingerabdruck ohne Zeilennummern). Die Entscheidungen stehen als `goose.stop_gate` und
`goose.lagemeldung` im Event Store.

## Erweiterungen `proxy_index` und `proxy_knowledge` (AP 4.F, ADR-021)

Zwei eingebaute Goose-Erweiterungen im Prozess der Bridge, eingerichtet mit
`Bridge::lesewerkzeuge(registry, kontext_tokens)`; `lesewerkzeuge::erweiterung_index()`
und `erweiterung_wissen()` sind die Konfigurationen für eine Goose-Sitzung.

- `proxy_index` (Logik in `crates/proxy-index`): `read` (Datei mit Zeilennummern,
  höchstens 200 Zeilen je Aufruf), `search` (fester Text, optional `ignore_case`
  und `extension`), für C und C++ mit tree-sitter `symbols` (Datei, Ordner oder
  Name), `includes` (eingebunden und einbindend) und `callers` (Aufrufstellen).
- `proxy_knowledge` (Logik in `crates/proxy-knowledge`): `find_function`,
  `describe`, `contract` über `clib_registry.json` und `check_usage` (Aufrufe
  einer C/C++-Datei gegen Registry und Sperrliste). Ohne Registry antwortet es
  `NOT_SUPPORTED`. Die Hinweise der Registry gehen als Anweisung der Erweiterung
  in den Systemprompt.

Der Inspector prüft jeden Aufruf als `mcp` und als `read` mit dem aufgelösten
Pfad; das Werkzeug prüft Datei oder Bereich und jeden Eintrag darunter noch
einmal und hält jede Ablehnung im Event Store fest (mehr als 50: Abbruch).
Antworten bleiben unter der Ausgabegrenze (IK-1a). Windows-E2E mit echten
Pfaden (Junction, 8.3-Kurzname, Schreibweise, Laufwerk, UNC):
`tests/lesewerkzeuge_windows.rs`, nur mit `--ignored`, eigener Schritt im CI-Job
`goose-bridge (windows-2025)`.

## E2E unter Windows (AP 4.E-a, V-6)

`tests/e2e_verify.rs` läuft nur unter Windows und nur mit `--ignored` (CI-Job
`gcc einzelschritte`, Variablen `PSB_GCC_BROKER`, `PSB_VERIFY_KONFIG`): echter
Broker und GCC im AppContainer, `build` mit FAIL und PASS, Stop-Gate mit
Nachweis und Abschluss, Stillstand mit Lagemeldung und `NOT_VERIFIED`. Das
Gate wird dort als Goose-Operation direkt aufgerufen, noch ohne Modell.
