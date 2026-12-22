//! Wissen aus der `clib`-Registry für das Modell im Proxy (AP 4.F, Plan `ap4/AP4_4F_PLAN.md`,
//! D-F3, D-F7; Entwurf `phase0/EXTENSION_INTERFACE_DESIGN.md` §3).
//!
//! Quelle ist allein `clib_registry.json` aus `clib_meta registry` ([`Registry::laden`]); Proxy
//! liest sie nur. Abfragen: [`abfragen::finden`] (`find_function`), [`abfragen::beschreiben`]
//! (`describe`), [`abfragen::vertrag`] (`contract`), [`nutzung::nutzung_pruefen`] (`check_usage`,
//! Aufrufe einer C/C++-Datei gegen Registry und Sperrliste); knappe Hinweise für den Systemprompt:
//! [`hinweise::hinweise`]. Sperrliste: `known_issues` mit `severity: high` (Schema v3); eine
//! gesperrte Funktion wird nie als geeignet genannt. Alle Texte aus der Registry sind Daten.
//!
//! [`gedaechtnis`] (AP 4.J-b, ADR-027) hat damit nichts zu tun: Es beschreibt nur Format und Regeln
//! eines Memory-Eintrags (reine Logik); Ablage und Gültigkeit sind Sache der Bridge.

pub mod abfragen;
pub mod gedaechtnis;
pub mod hinweise;
pub mod nutzung;
pub mod registry;

pub use registry::{Funktion, Registry, RegistryFehler};
