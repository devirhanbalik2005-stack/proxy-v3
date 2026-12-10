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
