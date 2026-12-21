//! Unterschied zwischen zwei Versionen eines Plans (für die Anzeige vor der Freigabe).

use std::fmt;

use crate::format::{Plan, Schritt};

/// Eine Änderung von `alt` nach `neu`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aenderung {
    /// `ziel` geändert.
    Ziel,
    /// AP 4.I-b: Grenze K (`parallel`) geändert: alt, neu (ohne Feld 1).
    Parallel(u32, u32),
    /// Schritt neu.
    Hinzugefuegt(String),
    /// Schritt entfernt.
    Entfernt(String),
    /// Schritt geändert; Felder in fester Reihenfolge (`position` = andere Stelle im Plan).
    Geaendert(String, Vec<&'static str>),
    /// Erledigter Schritt unverändert übernommen.
    Uebernommen(String),
}

impl fmt::Display for Aenderung {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Aenderung::Ziel => f.write_str("~ Ziel geändert"),
            Aenderung::Parallel(a, b) => write!(f, "~ parallel geändert: {a} -> {b}"),
            Aenderung::Hinzugefuegt(id) => write!(f, "+ {id} hinzugefügt"),
            Aenderung::Entfernt(id) => write!(f, "- {id} entfernt"),
            Aenderung::Geaendert(id, felder) => write!(f, "~ {id} geändert: {}", felder.join(", ")),
            Aenderung::Uebernommen(id) => write!(f, "= {id} erledigt, unverändert übernommen"),
        }
    }
}

fn felder(a: &Schritt, b: &Schritt, pa: usize, pb: usize) -> Vec<&'static str> {
    let mut f = Vec::new();
    if pa != pb {
        f.push("position");
    }
    if a.titel != b.titel {
        f.push("titel");
    }
    if a.beschreibung != b.beschreibung {
        f.push("beschreibung");
    }
    if a.abhaengig_von != b.abhaengig_von {
        f.push("abhaengig_von");
    }
    if a.dateien != b.dateien {
        f.push("dateien");
    }
    if a.kriterien != b.kriterien {
        f.push("kriterien");
    }
    if a.rolle != b.rolle {
        f.push("rolle");
    }
    f
}

/// Änderungen von `alt` nach `neu`: Ziel, Grenze K, dann die Schritte von `neu` in Planreihenfolge
/// (übernommen, geändert, hinzugefügt), dann die entfernten Schritte von `alt`. Unveränderte,
/// nicht erledigte Schritte erscheinen nicht.
pub fn unterschied(alt: &Plan, neu: &Plan) -> Vec<Aenderung> {
    let mut aus = Vec::new();
    if alt.ziel != neu.ziel {
        aus.push(Aenderung::Ziel);
    }
    if alt.k() != neu.k() {
        aus.push(Aenderung::Parallel(alt.k(), neu.k()));
    }
    for (pb, b) in neu.schritte.iter().enumerate() {
        match alt.schritte.iter().position(|a| a.id == b.id) {
            None => aus.push(Aenderung::Hinzugefuegt(b.id.clone())),
            Some(pa) => {
                let f = felder(&alt.schritte[pa], b, pa, pb);
                if b.erledigt.is_some() && f.iter().all(|x| *x == "position") {
                    aus.push(Aenderung::Uebernommen(b.id.clone()));
                } else if !f.is_empty() {
                    aus.push(Aenderung::Geaendert(b.id.clone(), f));
                }
            }
        }
    }
    for a in &alt.schritte {
        if neu.schritt(&a.id).is_none() {
            aus.push(Aenderung::Entfernt(a.id.clone()));
        }
    }
    aus
}
