//! Routing nach Stufe (AP 4.G, D-G7): Regel zuerst (Rolle → Stufe), nur ohne Regel die Antwort
//! eines Entscheiders (lokaler `DecisionProvider` auf dem S1-Server), sonst die Standardstufe.
//! Die Stufe führt über die Routing-Tabelle zu Profil und Server.
//!
//! Die Antwort des Entscheiders ist Text eines Modells und damit Daten: Sie gilt nur, wenn sie
//! genau eine der angebotenen Stufen nennt; sonst gilt die Standardstufe und der Grund wird
//! genannt (RM-5). Sie löst nie etwas anderes aus als die Wahl einer Stufe.

use crate::profil::{Profile, Stufe};
use crate::server::Server;

/// Höchstens so viele Zeichen einer ungültigen Antwort erscheinen im Grund.
const ANTWORT_AUSZUG: usize = 64;

/// Woher eine Wahl kommt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Herkunft {
    /// Regel `routing.rollen` der Profildatei.
    Regel,
    /// Gültige Antwort des Entscheiders.
    Entscheider,
    /// Standardstufe, mit Grund.
    Standard(String),
}

impl Herkunft {
    pub fn als_str(&self) -> &'static str {
        match self {
            Herkunft::Regel => "rule",
            Herkunft::Entscheider => "decider",
            Herkunft::Standard(_) => "default",
        }
    }
}

/// Ergebnis des Routings: Stufe, Profil und Server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wahl {
    pub stufe: Stufe,
    pub profil: String,
    pub server: String,
    pub herkunft: Herkunft,
}

/// Was der Entscheider geliefert hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Antwort<'a> {
    /// Nicht gefragt (kein S1-Server) oder nicht nötig.
    Keine,
    /// Gewählte Option (z. B. `"S2"`).
    Wahl(&'a str),
    /// Fehler oder Zeitüberschreitung.
    Fehler(&'a str),
}

fn auszug(t: &str) -> String {
    let mut a: String = t.chars().take(ANTWORT_AUSZUG).collect();
    if t.chars().count() > ANTWORT_AUSZUG {
        a.push('…');
    }
    a
}

impl Profile {
    /// Regel für `rolle`, falls die Profildatei eine nennt.
    pub fn regel(&self, rolle: &str) -> Option<Stufe> {
        self.routing().rollen.get(rolle).copied()
    }

    /// Stufen, zwischen denen ein Entscheider wählen darf: alle gerouteten, aufsteigend.
    pub fn optionen(&self) -> Vec<Stufe> {
        self.routing().stufen.keys().copied().collect()
    }

    /// Profil und Server für `stufe`, wenn die Routing-Tabelle sie routet.
    pub fn ziel(&self, stufe: Stufe) -> Option<(&str, &Server)> {
        let name = self.routing().stufen.get(&stufe)?;
        let server = self.profil(name)?.server_fuer(stufe)?;
        Some((name.as_str(), server))
    }

    /// Der Server, auf dem der Entscheider läuft (S1), wenn S1 geroutet ist.
    pub fn entscheider(&self) -> Option<(&str, &Server)> {
        self.ziel(Stufe::S1)
    }

    /// Wählt Stufe, Profil und Server für eine Aufgabe der Rolle `rolle`. Die Regel geht vor; die
    /// Antwort des Entscheiders zählt nur ohne Regel. `Err` nur, wenn die Standardstufe kein Ziel
    /// hat, was [`Profile::aus_toml`] ausschließt.
    pub fn waehlen(&self, rolle: &str, antwort: Antwort<'_>) -> Result<Wahl, String> {
        if let Some(stufe) = self.regel(rolle) {
            if let Some(w) = self.wahl(stufe, Herkunft::Regel) {
                return Ok(w);
            }
        }
        let grund = match antwort {
            Antwort::Wahl(a) => match Stufe::lesen(a.trim()) {
                Ok(st) if self.optionen().contains(&st) => {
                    if let Some(w) = self.wahl(st, Herkunft::Entscheider) {
                        return Ok(w);
                    }
                    format!("decider chose {}, which has no server", st.als_str())
                }
                _ => format!(
                    "decider answered {:?}, not one of {}",
                    auszug(a),
                    self.optionen()
                        .iter()
                        .map(|s| s.als_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
            Antwort::Fehler(e) => format!("decider failed: {}", auszug(e)),
            Antwort::Keine => format!("no rule for role {:?} and no decider answer", auszug(rolle)),
        };
        let st = self.routing().standard_stufe;
        self.wahl(st, Herkunft::Standard(grund)).ok_or_else(|| {
            format!(
                "default stage {} has no profile with a server",
                st.als_str()
            )
        })
    }

    fn wahl(&self, stufe: Stufe, herkunft: Herkunft) -> Option<Wahl> {
        let (profil, server) = self.ziel(stufe)?;
        Some(Wahl {
            stufe,
            profil: profil.to_owned(),
            server: server.name.clone(),
            herkunft,
        })
    }
}
