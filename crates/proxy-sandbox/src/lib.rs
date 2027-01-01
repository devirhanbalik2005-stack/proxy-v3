//! Proxy-Sandbox: Rust-Seite des Sandbox-Brokers (AP 3, Paket 3).
//!
//! - [`protokoll`]: psb/3-Nachrichten, streng geprüft (unbekannte Felder,
//!   falsche Typen, Grenzen werden abgelehnt).
//! - [`client`]: psb/3-Client über einen austauschbaren Transport.
//! - [`journal`]: Zeilen des Broker-Journals und ihre Hash-Kette.
//! - [`abgleich`]: Anker im Event Store, Abgleich nach Neustart, gebundene Freigaben (S3-1).
//! - [`ablage`]: Event Store fuer das Harness oeffnen (R-2): Rechte von Ordner und Datei,
//!   Sperre `harness.lock` (ein Harness-Prozess je Event Store).
//! - [`harness`]: Kopplung an den Aufgabenzustand (proxy-tasks).
//! - [`gcc`]: GCC-Einzelschritt-Controller (ADR-015): jeder Compiler-, Assembler- und
//!   Linker-Aufruf als eigener Broker-Auftrag in einer Kette.
//! - [`pruefplan`]: Prüfplan der Freigabe je Prüfplan (AP 4.E-1, ADR-019): Format, Prüfung ohne
//!   Dateisystem, kanonische Form mit SHA-256, Auswahl der Dateien eines Rezepts, Dateistand.
//! - [`prueflauf`]: ein Prüflauf aus dem freigegebenen Prüfplan (AP 4.E-a): Prüf-Task anlegen,
//!   ziehen, GCC-Kette, Nachweis für den Abschluss des Haupt-Task (F-E4).
//! - [`pruefling`]: Ablage des Prüflings für Testschritte (AP 4.E-b, F-B1): Datei mit
//!   Hash-Bindung, Garantien eines Testlaufs.
//! - [`diagnose`]: Diagnosen aus der Ausgabe von GCC, `as` und `ld` für das Modell (AP 4.E).
//! - [`rustmeldung`]: Meldungen von `rustc` im JSON-Format (T-1a, ADR-045).
//! - [`rustprojekt`]: Rust-Rezept, Auswertung der `Cargo.toml` und die Aufrufe von `rustc`
//!   (T-1b, ADR-047).
//! - [`rustpaket`]: vorab gebaute fremde Pakete, geprüft gegen den Hash im Prüfplan (T-1b).
//! - [`rustkette`]: ein Rust-Rezept als eine Kette über den Broker (T-1b).
//! - [`garantien`]: Garantietabelle (B-2, ADR-016): je Backend, Protokoll- und Broker-Version
//!   `ENFORCED` mit CI-Beleg oder `NOT_SUPPORTED` mit Grund; Gate vor jedem Lauf (fail closed).
//! - `launcher` (nur Windows): startet den Broker als Kindprozess (PE-1),
//!   prüft die Pipe-Identität und koppelt die Lebensdauer per Job-Objekt.
//!
//! Unsicherer Code ist ausschließlich im Modul `win` gekapselt (PE-4, ADR-006).
#![forbid(unsafe_op_in_unsafe_fn)]

pub mod abgleich;
pub mod ablage;
pub mod arbeitskopie;
pub mod client;
pub mod diagnose;
pub mod garantien;
pub mod gcc;
pub mod harness;
pub mod journal;
pub mod projektkopie;
pub mod protokoll;
pub mod prueflauf;
pub mod pruefling;
pub mod pruefplan;
pub mod rustkette;
pub mod rustmeldung;
pub mod rustpaket;
pub mod rustprojekt;
pub mod rustregeln;
pub mod shelllauf;

/// Modell des Brokers, nur fuer Tests (auch der Goose-Bridge ueber das Feature `testbroker`,
/// ausschliesslich als dev-dependency).
#[cfg(any(test, feature = "testbroker"))]
#[doc(hidden)]
pub mod testbroker;

#[cfg(windows)]
pub mod launcher;
#[cfg(windows)]
mod win;
