//! Auswahl des nächsten Schritts, Fortschritt und Text der Plan-Schicht.
//!
//! Alles hängt nur vom Plan und vom Stand der Schritte ab, den der Aufrufer aus dem Event Store
//! liest ([`Stand`]); es gibt keinen Zustand im Gespräch. In 4.I-a laufen Schritte nacheinander:
//! Ein laufender Schritt wird fortgesetzt, nie ein zweiter begonnen; ein gescheiterter Schritt
//! hält den Workflow an, bis ein Mensch entscheidet. Ein erledigter Schritt wird nie wieder
//! gewählt.

use std::collections::BTreeMap;

use crate::format::{Plan, Schritt};

/// Stand eines Schritts aus Sicht des Event Store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stand {
    /// Es gibt noch keinen Schritt-Task.
    Offen,
    /// Der Schritt-Task existiert und ist weder erfolgreich noch gescheitert abgeschlossen.
    Aktiv,
    /// Der Schritt-Task ist erfolgreich abgeschlossen (`COMPLETED`, `COMPLETED_WITH_WARNINGS`).
    Erledigt,
    /// Der Schritt-Task ist gescheitert oder nicht bestätigt (`FAILED`, `NOT_VERIFIED`,
    /// `CANCELLED`, …): ein Mensch entscheidet.
    Gescheitert,
}

/// Warum kein Schritt beginnen kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blockade {
    /// Der Schritt ist gescheitert.
    Gescheitert,
    /// Eine Abhängigkeit des Schritts ist nicht erledigt.
    AbhaengigkeitOffen,
}

/// Ergebnis von [`naechster`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auswahl<'a> {
    /// Alle Schritte sind erledigt.
    Fertig,
    /// Dieser Schritt läuft schon: fortsetzen, keine neue Ziehung.
    Fortsetzen(&'a Schritt),
    /// Dieser Schritt beginnt (erster offener Schritt in Planreihenfolge mit erledigten
    /// Abhängigkeiten).
    Beginnen(&'a Schritt),
    /// Kein Schritt kann beginnen.
    Blockiert {
        /// Betroffener Schritt.
        schritt: &'a Schritt,
        /// Grund.
        grund: Blockade,
    },
}

/// Fortschritt eines Plans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fortschritt {
    /// Erledigte Schritte.
    pub erledigt: u32,
    /// Alle Schritte.
    pub gesamt: u32,
    /// Nummer des aktuellen Schritts (laufend oder als nächster beginnend), ab 1.
    pub aktuell: Option<u32>,
}

/// Inhalt der Plan-Schicht für einen Schritt (die Bridge übergibt ihn als
/// `proxy_context::PlanSchritt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schrittanzeige {
    /// Nummer des Schritts, ab 1.
    pub nummer: u32,
    /// Anzahl der Schritte.
    pub gesamt: u32,
    /// Text (wird in der Schicht als Daten gekennzeichnet).
    pub text: String,
}

fn staende<'a>(plan: &'a Plan, stand: &impl Fn(&Schritt) -> Stand) -> BTreeMap<&'a str, Stand> {
    plan.schritte
        .iter()
        .map(|s| (s.id.as_str(), stand(s)))
        .collect()
}

/// Wählt den nächsten Schritt (deterministisch, nur aus Plan und Stand).
pub fn naechster<'a>(plan: &'a Plan, stand: impl Fn(&Schritt) -> Stand) -> Auswahl<'a> {
    let st = staende(plan, &stand);
    let von = |s: &Schritt| st.get(s.id.as_str()).copied().unwrap_or(Stand::Offen);
    if let Some(s) = plan.schritte.iter().find(|s| von(s) == Stand::Aktiv) {
        return Auswahl::Fortsetzen(s);
    }
    if let Some(s) = plan.schritte.iter().find(|s| von(s) == Stand::Gescheitert) {
        return Auswahl::Blockiert {
            schritt: s,
            grund: Blockade::Gescheitert,
        };
    }
    let erledigt = |id: &str| st.get(id).copied() == Some(Stand::Erledigt);
    let mut erster_offener = None;
    for s in &plan.schritte {
        if von(s) != Stand::Offen {
            continue;
        }
        if s.abhaengig_von.iter().all(|d| erledigt(d)) {
            return Auswahl::Beginnen(s);
        }
        erster_offener.get_or_insert(s);
    }
    match erster_offener {
        None => Auswahl::Fertig,
        Some(s) => Auswahl::Blockiert {
            schritt: s,
            grund: Blockade::AbhaengigkeitOffen,
        },
    }
}

/// AP 4.I-b (I-V12): alle Schritte, die jetzt beginnen können, in Planreihenfolge: Stand `Offen`
/// und alle Abhängigkeiten `Erledigt`. Leer, sobald ein Schritt `Gescheitert` ist (ein Mensch
/// entscheidet). Laufende Schritte gehören nicht dazu; wie viele gleichzeitig laufen, begrenzt
/// der Aufrufer (Grenze K des Plans, Slots).
pub fn bereite(plan: &Plan, stand: impl Fn(&Schritt) -> Stand) -> Vec<&Schritt> {
    let st = staende(plan, &stand);
    if st.values().any(|s| *s == Stand::Gescheitert) {
        return Vec::new();
    }
    let erledigt = |id: &str| st.get(id).copied() == Some(Stand::Erledigt);
    plan.schritte
        .iter()
        .filter(|s| st.get(s.id.as_str()).copied() == Some(Stand::Offen))
        .filter(|s| s.abhaengig_von.iter().all(|d| erledigt(d)))
        .collect()
}

/// Fortschritt: erledigte Schritte, Gesamtzahl, aktueller Schritt.
pub fn fortschritt(plan: &Plan, stand: impl Fn(&Schritt) -> Stand) -> Fortschritt {
    let st = staende(plan, &stand);
    let erledigt = st.values().filter(|s| **s == Stand::Erledigt).count();
    let aktuell = match naechster(plan, |s| {
        st.get(s.id.as_str()).copied().unwrap_or(Stand::Offen)
    }) {
        Auswahl::Fortsetzen(s) | Auswahl::Beginnen(s) => plan.nummer(&s.id),
        Auswahl::Blockiert { schritt, .. } => plan.nummer(&schritt.id),
        Auswahl::Fertig => None,
    };
    Fortschritt {
        erledigt: u32::try_from(erledigt).unwrap_or(u32::MAX),
        gesamt: plan.gesamt(),
        aktuell,
    }
}

/// Text der Plan-Schicht für den Schritt `id`: Titel, Beschreibung, Kriterien, erwartete Dateien,
/// Abhängigkeiten und die erledigten Schritte (nur Id und Titel). Beschriftungen englisch wie
/// alle Texte an das Modell; der Inhalt bleibt, wie ihn der Mensch freigegeben hat.
pub fn schicht(plan: &Plan, id: &str, stand: impl Fn(&Schritt) -> Stand) -> Option<Schrittanzeige> {
    schicht_mit(plan, id, stand, |_| None)
}

/// Wie [`schicht`]; `nachweis` gibt die Kurzform des Nachweises eines erledigten Schritts (etwa
/// den bestandenen Prüflauf), die hinter dessen Titel steht (AP 4.I, I-V6).
pub fn schicht_mit(
    plan: &Plan,
    id: &str,
    stand: impl Fn(&Schritt) -> Stand,
    nachweis: impl Fn(&Schritt) -> Option<String>,
) -> Option<Schrittanzeige> {
    let s = plan.schritt(id)?;
    let nummer = plan.nummer(id)?;
    let mut z = vec![format!("{} ({})", s.titel, s.id), s.beschreibung.clone()];
    if !s.kriterien.is_empty() {
        z.push("criteria:".into());
        z.extend(s.kriterien.iter().map(|k| format!("- {k}")));
    }
    if !s.dateien.is_empty() {
        z.push(format!("expected files: {}", s.dateien.join(", ")));
    }
    if !s.abhaengig_von.is_empty() {
        z.push(format!("depends on: {}", s.abhaengig_von.join(", ")));
    }
    let erledigt: Vec<&Schritt> = plan
        .schritte
        .iter()
        .filter(|x| x.id != s.id && stand(x) == Stand::Erledigt)
        .collect();
    if !erledigt.is_empty() {
        z.push("completed steps (do not repeat them):".into());
        z.extend(erledigt.iter().map(|x| match nachweis(x) {
            Some(n) => format!("- {}: {} ({n})", x.id, x.titel),
            None => format!("- {}: {}", x.id, x.titel),
        }));
    }
    Some(Schrittanzeige {
        nummer,
        gesamt: plan.gesamt(),
        text: z.join("\n"),
    })
}
