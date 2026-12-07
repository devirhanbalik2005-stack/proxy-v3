//! Proxy-Sandbox: Rust-Seite des Sandbox-Brokers (AP 3, Paket 3).
//!
//! - [`protokoll`]: psb/1-Nachrichten, streng geprüft (unbekannte Felder,
//!   falsche Typen, Grenzen werden abgelehnt).
//! - [`client`]: psb/1-Client über einen austauschbaren Transport.
//! - [`harness`]: Kopplung an den Aufgabenzustand (proxy-tasks).
//! - `launcher` (nur Windows): startet den Broker als Kindprozess (PE-1),
//!   prüft die Pipe-Identität und koppelt die Lebensdauer per Job-Objekt.
//!
//! Unsicherer Code ist ausschließlich im Modul `win` gekapselt (PE-4, ADR-006).
#![forbid(unsafe_op_in_unsafe_fn)]

pub mod client;
pub mod harness;
pub mod protokoll;

#[cfg(windows)]
pub mod launcher;
#[cfg(windows)]
mod win;
