//! AP 4.J-a, J-V2 (Plan `ap4/AP4_4J_PLAN.md`, D-J3, D-J10; ADR-026): Wiederaufnahme-Befund.
//!
//! Setzt ein Aufruf einen Task in seiner Sitzung fort (ein laufender Schritt, ein Strang), stellt
//! [`befund`] aus dem Event Store und der Goose-Sitzung fest, was der letzte Zug hinterlassen hat.
//! Nur lesend; der Befund ändert keinen Zustand und keine Freigabe.
//!
//! - **Letzter Zug** ([`crate::zug::letzter_zug`], J-V1): unterbrochen (Beginn ohne Ende) oder
//!   regulär beendet mit Ausgang.
//! - **Offene Werkzeugaufrufe** (nur nach einer Unterbrechung): Aufrufe in der Goose-Sitzung ohne
//!   Antwort. Goose `9cb35ed` blendet sie für das Modell aus (`fix_conversation`), das Modell
//!   weiß also nicht, dass es sie verlangt hat. Ob ein Aufruf ausgeführt wurde, ist offen, wenn die
//!   Richtlinie ihn erlaubt hat; ohne Entscheidung oder abgelehnt wurde er nicht ausgeführt (der
//!   Inspector entscheidet vor jeder Ausführung). Genannt werden Werkzeug, Pfad aus der
//!   Entscheidung der Richtlinie (nie Argumente) und die Entscheidung. Berücksichtigt werden
//!   Aufrufe, die die Richtlinie nach dem Beginn des unterbrochenen Zuges entschieden hat, und
//!   unentschiedene Aufrufe der letzten Assistenten-Nachricht.
//! - **Dateien** ([`crate::kontext::geaenderte_dateien`]): die Dateien, die der Task geschrieben
//!   hat, mit SHA-256 (jede Datei vorher mit der Richtlinie geprüft wie ein lesendes Werkzeug,
//!   Werkzeug [`WERKZEUG`] in der Entscheidung, keine Links). Verglichen mit dem Stand am Ende des
//!   letzten regulär beendeten Zuges (`goose.zug`, `phase: ende`, Feld `dateien`): Eine
//!   Abweichung ist [`Herkunft::Unterbrochen`],
//!   wenn der unterbrochene Zug die Datei nach diesem Ende schreiben durfte, sonst
//!   [`Herkunft::Aussen`] (außerhalb des Proxy geändert). Eine Datei, deren Lesen die Richtlinie
//!   verbietet (auch ein Link an ihrer Stelle), wird dem Modell nie genannt; ändert sich ihr
//!   Zustand, steht die Abweichung nur im Ereignis ([`Abweichung::fuer_modell`]). Es wird nichts
//!   zurückgesetzt (D-J3) und nichts gesperrt (D-J10); abgeschlossen wird weiter nur nach
//!   bestandenem Stop-Gate.
//! - **Stop-Gate:** die letzte Entscheidung des Task.
//!
//! Ereignis [`EREIGNIS`] (Sitzung, letzter Zug, offene Aufrufe, Dateien mit Zustand, Abweichungen,
//! Stop-Gate; nie Inhalte), nur wenn es etwas zu melden gibt ([`Befund::zu_melden`]).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use goose::conversation::message::MessageContent;
use goose::session::SessionManager;
use proxy_policy::fs::FsCheck;
use rmcp::model::Role;
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::kontext::{arbeitsordner, ereignisse, geaenderte_dateien_als};
use crate::pruefung::EREIGNIS_TOR;
use crate::zug::{letzter_zug, Ausgang, Zugstand, EREIGNIS_ZUG};
use crate::Bridge;

/// Ereignis am Task: ein Wiederaufnahme-Befund.
pub const EREIGNIS: &str = "goose.wiederaufnahme";
/// Werkzeug der Leseentscheidungen für den Stand der Dateien am Ende eines Zuges und im Befund.
pub const WERKZEUG: &str = "proxy_wiederaufnahme";

/// Was die Richtlinie zu einem offenen Werkzeugaufruf entschieden hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entscheidung {
    /// Erlaubt: vielleicht ausgeführt, vielleicht nicht.
    Erlaubt,
    /// Abgelehnt: nicht ausgeführt.
    Abgelehnt,
    /// Keine Entscheidung: nicht ausgeführt.
    Keine,
}

impl Entscheidung {
    /// Name im Ereignis.
    pub fn als_str(self) -> &'static str {
        match self {
            Entscheidung::Erlaubt => "erlaubt",
            Entscheidung::Abgelehnt => "abgelehnt",
            Entscheidung::Keine => "keine",
        }
    }
}

/// Ein Werkzeugaufruf ohne Antwort in der Goose-Sitzung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffenerAufruf {
    /// Name des Werkzeugs.
    pub werkzeug: String,
    /// Pfad relativ zum Arbeitsordner aus der Entscheidung der Richtlinie (nur Datei-Aktionen).
    pub pfad: Option<String>,
    /// Entscheidung der Richtlinie.
    pub entscheidung: Entscheidung,
}

/// Woher eine Abweichung vom Stand am Ende des letzten Zuges kommt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Herkunft {
    /// Der unterbrochene Zug durfte die Datei schreiben.
    Unterbrochen,
    /// Außerhalb des Proxy geändert.
    Aussen,
}

impl Herkunft {
    /// Name im Ereignis.
    pub fn als_str(self) -> &'static str {
        match self {
            Herkunft::Unterbrochen => "unterbrochener_zug",
            Herkunft::Aussen => "aussen",
        }
    }
}

/// Eine Datei, deren Zustand vom Stand am Ende des letzten Zuges abweicht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abweichung {
    /// Pfad relativ zum Arbeitsordner.
    pub pfad: String,
    /// Zustand am Ende des letzten Zuges (ohne: dort nicht geschrieben).
    pub vorher: Option<String>,
    /// Zustand jetzt (`<sha256>`, `fehlt`, …).
    pub jetzt: String,
    /// Herkunft.
    pub herkunft: Herkunft,
}

impl Abweichung {
    /// Darf dem Modell genannt werden: weder vorher noch jetzt verbietet die Richtlinie das Lesen
    /// (eine solche Datei wird dem Modell nie genannt, 4.H; im Ereignis steht sie trotzdem).
    pub fn fuer_modell(&self) -> bool {
        self.jetzt != VERWEIGERT && self.vorher.as_deref() != Some(VERWEIGERT)
    }
}

/// Zustand einer Datei, deren Lesen die Richtlinie verbietet (auch ein Link: Invariante).
const VERWEIGERT: &str = "verweigert";

/// Befund für die Fortsetzung eines Task in einer Sitzung (siehe Modul).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Befund {
    /// Der letzte Zug der Sitzung (ohne: es gab noch keinen).
    pub letzter_zug: Option<Zugstand>,
    /// Werkzeugaufrufe ohne Antwort (nur nach einer Unterbrechung).
    pub offene_aufrufe: Vec<OffenerAufruf>,
    /// Geschriebene Dateien mit Zustand (verweigerte nicht genannt), Pfad relativ.
    pub dateien: Vec<(String, String)>,
    /// Abweichungen vom Stand am Ende des letzten regulär beendeten Zuges.
    pub abweichungen: Vec<Abweichung>,
    /// Letzte Entscheidung des Stop-Gate des Task (`PASS`, `FAIL`, …).
    pub tor: Option<String>,
}

impl Befund {
    /// Der letzte Zug wurde unterbrochen.
    pub fn unterbrochen(&self) -> bool {
        self.letzter_zug
            .as_ref()
            .is_some_and(Zugstand::unterbrochen)
    }

    /// Ausgang des letzten Zuges (ohne: keiner oder unterbrochen).
    pub fn ausgang(&self) -> Option<Ausgang> {
        self.letzter_zug.as_ref().and_then(|z| z.ausgang)
    }

    /// Es gibt etwas zu melden: Unterbrechung, Abweichung, oder der letzte Zug endete ohne
    /// bestandenes Gate.
    pub fn zu_melden(&self) -> bool {
        self.unterbrochen()
            || !self.abweichungen.is_empty()
            || matches!(
                self.ausgang(),
                Some(Ausgang::GateFail | Ausgang::OhneGate | Ausgang::Grenze | Ausgang::Fehler)
            )
    }

    /// Ereignis ohne Inhalte.
    pub fn als_json(&self, session_id: &str) -> Value {
        json!({
            "session_id": session_id,
            "unterbrochen": self.unterbrochen(),
            "zug_beginn": self.letzter_zug.as_ref().map(|z| z.beginn),
            "ausgang": self.ausgang().map(Ausgang::als_str),
            "offene_aufrufe": self.offene_aufrufe.iter().map(|a| json!({
                "werkzeug": a.werkzeug, "pfad": a.pfad, "entscheidung": a.entscheidung.als_str(),
            })).collect::<Vec<_>>(),
            "dateien": self.dateien.iter().map(|(p, z)| json!({ "pfad": p, "zustand": z }))
                .collect::<Vec<_>>(),
            "abweichungen": self.abweichungen.iter().map(|a| json!({
                "pfad": a.pfad, "vorher": a.vorher, "jetzt": a.jetzt,
                "herkunft": a.herkunft.als_str(),
            })).collect::<Vec<_>>(),
            "tor": self.tor,
        })
    }
}

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// J-V2: Befund für die Sitzung `session_id` des Task `sitzung.task_id` (siehe Modul). Ohne
/// früheren Zug der Sitzung ein leerer Befund (ohne Lesen von Dateien).
pub async fn befund<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    goose_wurzel: &Path,
    session_id: &str,
    sitzung: &Sitzung,
) -> Result<Befund, String> {
    let task = sitzung.task_id.as_str();
    let letzter = bridge
        .mit_ablage(|a| letzter_zug(a.tm(), task, session_id))
        .ok_or("event store not available")??;
    let Some(letzter) = letzter else {
        return Ok(Befund::default());
    };
    let ao = arbeitsordner(sitzung)?;
    let relativ = |p: &str| ao.aufloesen(p).map(|m| m.relativ).unwrap_or(p.to_owned());

    // Stand am Ende des letzten regulär beendeten Zuges dieser Sitzung
    let enden: Vec<(i64, Value)> = ereignisse(bridge, task, EREIGNIS_ZUG)?
        .into_iter()
        .filter(|(_, p)| p["phase"] == "ende" && p["session_id"].as_str() == Some(session_id))
        .collect();
    let basis = enden.last();
    let vorher: Option<BTreeMap<String, String>> = basis.map(|(_, p)| {
        p["dateien"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|d| {
                        Some((
                            d["pfad"].as_str()?.to_owned(),
                            d["zustand"].as_str()?.to_owned(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    let basis_folge = basis.map(|(f, _)| *f).unwrap_or(0);

    // Entscheidungen der Richtlinie des Task
    let entscheidungen = ereignisse(bridge, task, "policy.decision")?;
    let nach_basis_geschrieben: HashSet<String> = if letzter.unterbrochen() {
        entscheidungen
            .iter()
            .filter(|(f, p)| {
                *f > basis_folge
                    && p["action"]["category"] == "write"
                    && p["decision"]["effect"] == "allow"
            })
            .filter_map(|(_, p)| p["action"]["path"].as_str().map(&relativ))
            .collect()
    } else {
        HashSet::new()
    };

    // Dateien jetzt
    let jetzt = geaenderte_dateien_als(bridge, session_id, sitzung, WERKZEUG)?;
    let mut dateien = Vec::new();
    let mut abweichungen = Vec::new();
    for d in &jetzt.liste {
        let z = d.zustand.als_str().to_owned();
        // verweigert: dem Modell nie genannt, als Abweichung nur im Ereignis
        if d.zustand.fuer_modell().is_some() {
            dateien.push((d.pfad.clone(), z.clone()));
        }
        let Some(vorher) = &vorher else { continue };
        let alt = vorher.get(&d.pfad).cloned();
        if alt.as_deref() == Some(z.as_str()) {
            continue;
        }
        let herkunft = if nach_basis_geschrieben.contains(&d.pfad) {
            Herkunft::Unterbrochen
        } else {
            Herkunft::Aussen
        };
        abweichungen.push(Abweichung {
            pfad: d.pfad.clone(),
            vorher: alt,
            jetzt: z,
            herkunft,
        });
    }

    // Offene Werkzeugaufrufe (nur nach einer Unterbrechung)
    let mut offene_aufrufe = Vec::new();
    if letzter.unterbrochen() {
        let sm = SessionManager::new(goose_wurzel.join("data"));
        let s = sm
            .get_session(session_id, true)
            .await
            .map_err(|e| format!("Goose session {session_id}: {e}"))?;
        let nachrichten = s
            .conversation
            .map(|c| c.messages().clone())
            .unwrap_or_default();
        let beantwortet: HashSet<&str> = nachrichten
            .iter()
            .flat_map(|m| m.content.iter())
            .filter_map(|c| match c {
                MessageContent::ToolResponse(r) => Some(r.id.as_str()),
                _ => None,
            })
            .collect();
        let letzte_assistent = nachrichten.iter().rposition(|m| m.role == Role::Assistant);
        for (i, m) in nachrichten.iter().enumerate() {
            for c in &m.content {
                let MessageContent::ToolRequest(r) = c else {
                    continue;
                };
                if beantwortet.contains(r.id.as_str()) {
                    continue;
                }
                let zu_ihm: Vec<&(i64, Value)> = entscheidungen
                    .iter()
                    .filter(|(_, p)| p["goose"]["tool_request_id"].as_str() == Some(&r.id))
                    .collect();
                let werkzeug = r
                    .tool_call
                    .as_ref()
                    .map(|p| p.name.to_string())
                    .unwrap_or_else(|_| "(invalid call)".to_owned());
                if zu_ihm.is_empty() {
                    if Some(i) == letzte_assistent {
                        offene_aufrufe.push(OffenerAufruf {
                            werkzeug,
                            pfad: None,
                            entscheidung: Entscheidung::Keine,
                        });
                    }
                    continue;
                }
                if zu_ihm.iter().all(|(f, _)| *f <= letzter.beginn) {
                    continue; // aus einem früheren Zug, schon gemeldet
                }
                let erlaubt = zu_ihm
                    .iter()
                    .all(|(_, p)| p["decision"]["effect"] == "allow");
                let pfad = zu_ihm
                    .iter()
                    .find_map(|(_, p)| p["action"]["path"].as_str())
                    .map(&relativ);
                offene_aufrufe.push(OffenerAufruf {
                    werkzeug,
                    pfad,
                    entscheidung: if erlaubt {
                        Entscheidung::Erlaubt
                    } else {
                        Entscheidung::Abgelehnt
                    },
                });
            }
        }
    }

    let tor = ereignisse(bridge, task, EREIGNIS_TOR)?
        .pop()
        .and_then(|(_, p)| p["ergebnis"].as_str().map(str::to_owned));
    Ok(Befund {
        letzter_zug: Some(letzter),
        offene_aufrufe,
        dateien,
        abweichungen,
        tor,
    })
}

/// [`befund`] und, wenn es etwas zu melden gibt, das Ereignis [`EREIGNIS`] am Task.
pub async fn festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    goose_wurzel: &Path,
    session_id: &str,
    sitzung: &Sitzung,
) -> Result<Befund, String> {
    let b = befund(bridge, goose_wurzel, session_id, sitzung).await?;
    if b.zu_melden() {
        bridge.protokoll(&sitzung.task_id)(EREIGNIS, b.als_json(session_id)).map_err(fehler)?;
    }
    Ok(b)
}
