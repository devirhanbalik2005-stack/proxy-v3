//! Diagnostics Manager des Proxy (AP 4.L, Minimalversion L-1 bis L-3).
//!
//! **Rein beobachtend.** Dieses Crate schreibt nur in eigene Dateien, nie in den Event Store. Es
//! startet keine Prozesse, öffnet keine Netzverbindung und enthält kein `unsafe`. Keine seiner
//! Funktionen gibt einen Wert zurück, von dem eine Entscheidung über eine Aufgabe abhängen könnte.
//! Fällt die Aufnahme aus, läuft die Aufgabe unverändert weiter; die Lücke steht im Bericht.
//!
//! - **Aufnahme** (L-1): [`Spur`] nimmt während des Laufs Einträge entgegen und schreibt jede Zeile
//!   sofort in eine eigene Datei je Prozess ([`schreiber`], Format in [`eintrag`]). Texte stehen dort
//!   nie, nur Kennungen, Größen, Hashes, Zeiten und Zahlen; Inhalte liegen getrennt und nur auf
//!   Wunsch ([`inhalte`]).
//! - **Auswertung** (L-2): liest Spur ([`lesen`]), Event Store ([`bestand`], nur lesend), Serverlog
//!   ([`serverlog`]) und Ressourcendaten ([`ressourcen`]) und führt sie zu einem Lauf je Aufgabe
//!   zusammen ([`abgleich`]). Daraus entstehen Befunde ([`befunde`]) und der Bericht ([`bericht`]).

pub mod abgleich;
pub mod auswertung;
pub mod befunde;
pub mod bericht;
pub mod bestand;
pub mod eintrag;
pub mod inhalte;
pub mod lesen;
pub mod ressourcen;
pub mod schreiber;
mod seite;
pub mod serverlog;
pub mod vorgang;
pub mod zeit;
pub mod zeiten;

pub use eintrag::{trace_id, Art, Eintrag, Kopf, Schluss, Status, Verweis, Wert, FELDER};
pub use schreiber::{Abschnitt, Einrichtung, Schritt, Spur};
