//! Arbeitsplan des Proxy (AP 4.I, Plan `ap4/AP4_4I_PLAN.md`, I-V2, ADR-024).
//!
//! Ein Arbeitsplan zerlegt den Auftrag eines Workflow-Task in Schritte mit Abhängigkeiten. Das
//! Modell (im PLAN-Zug) oder ein Mensch schreibt ihn als JSON im Format 1; dieses Crate prüft
//! ihn ([`pruefen`]), bildet die kanonische Form und ihren SHA-256 ([`Plan::sha256`]), schreibt
//! eine neue Version fort ([`fortschreiben`]), wählt den nächsten Schritt ([`naechster`]) oder
//! alle bereiten Schritte ([`bereite`], AP 4.I-b),
//! vergleicht zwei Versionen ([`unterschied()`]) und baut den Text der Plan-Schicht ([`schicht`]).
//!
//! **Der Plan gewährt keine Rechte.** Er hat keine Felder für Befehle, Werkzeuge, Rechte, Modelle
//! oder Server; unbekannte Felder werden abgelehnt. Pfade in `dateien` sind nur Erwartungen und
//! werden lexikalisch geprüft (wie ADR-005), nie geöffnet. Richtlinie, Invarianten der Bridge,
//! Broker und Prüfplan gelten unverändert.
//!
//! **Reine Logik:** Das Crate liest keine Dateien, schreibt nicht in den Event Store und greift
//! nicht aufs Netz zu (Architekturtest). Aus `proxy-store` nutzt es nur
//! [`proxy_store::canonical_json`], damit der Hash dieselbe kanonische Form hat wie Ereignisse
//! und Prüfplan. Bindung und Freigabe im Event Store sind Sache von `proxy-tasks` (I-V3) und der
//! Bridge.
//!
//! Fehlertexte sind englisch, weil sie als Werkzeugantwort an das Modell gehen.

pub mod auswahl;
pub mod format;
pub mod pruefung;
pub mod unterschied;

pub use auswahl::{
    bereite, fortschritt, naechster, schicht, schicht_mit, Auswahl, Blockade, Fortschritt,
    Schrittanzeige, Stand,
};
pub use format::{schritt_task_id, Erledigt, Plan, Schritt};
pub use pruefung::{
    fortschreiben, ist_id, lesen, pfad_fehler, pruefen, text_fehler,
    verboten as verbotenes_zeichen, Belegung, Fehler, Fehlerliste,
};
pub use unterschied::{unterschied, Aenderung};

/// Version des Planformats.
pub const FORMAT: u64 = 1;
/// Höchstzahl der Schritte eines Plans.
pub const MAX_SCHRITTE: usize = 16;
/// Höchstlänge einer Schritt-Id (`[a-z0-9][a-z0-9-]*`).
pub const MAX_ID: usize = 16;
/// Höchstlänge von `ziel` in Zeichen.
pub const MAX_ZIEL: usize = 500;
/// Höchstlänge eines Titels in Zeichen.
pub const MAX_TITEL: usize = 120;
/// Höchstlänge einer Beschreibung in Zeichen.
pub const MAX_BESCHREIBUNG: usize = 2_000;
/// Höchstzahl der Kriterien je Schritt.
pub const MAX_KRITERIEN: usize = 8;
/// Höchstlänge eines Kriteriums in Zeichen.
pub const MAX_KRITERIUM: usize = 300;
/// Höchstzahl der Dateien je Schritt.
pub const MAX_DATEIEN: usize = 32;
/// Höchstlänge eines Pfads in Zeichen.
pub const MAX_PFAD: usize = 260;
/// Höchstlänge eines Rollennamens in Zeichen.
pub const MAX_ROLLE: usize = 64;
/// Höchstgröße eines Plans in Byte (kanonische Form).
pub const MAX_PLAN_BYTES: usize = 64 * 1024;
/// Höchstlänge einer Task-Id (wie `proxy-tasks`).
pub const MAX_TASK_ID: usize = 128;
/// Höchstzahl gemeldeter Fehler; weitere werden nur gezählt.
pub const MAX_FEHLER: usize = 32;
/// Präfix der Schritt-Tasks: `<workflow>.schritt-<id>`.
pub const SCHRITT_PRAEFIX: &str = "schritt-";
/// AP 4.I-b: höchster Wert des Planfelds `parallel` (Grenze K).
pub const MAX_PARALLEL: u32 = 4;
