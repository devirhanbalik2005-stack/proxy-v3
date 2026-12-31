//! `proxy-policy` als erster `ToolInspector` in Goose (P-A).
//!
//! Regeln des Inspectors (ADR-018):
//! - Für **jeden** Werkzeugaufruf gibt es genau ein Ergebnis. Goose übergeht
//!   einen Inspector, der einen Fehler meldet, und entscheidet dann ohne ihn;
//!   deshalb meldet dieser Inspector nie einen Fehler, sondern lehnt ab.
//! - Erlaubt (`Allow`) wird nur, was die Policy erlaubt **und** als
//!   `policy.decision` im Event Store steht. Alles andere ist `Deny`.
//! - `require_approval` der Policy wird `Deny`: Freigaben laufen über den
//!   Proxy (proxy-tasks), nicht über eine Rückfrage in Goose.
//! - Verlangt eine Datei die Zustimmung des Menschen (Schritt 6b, ADR-038, [`crate::bereiche`]), legt
//!   der Inspector die Anfrage am Auftrag an und lehnt den Aufruf ab. Der Zug endet danach
//!   ([`crate::wiederholung`]).
//! - `Allow` hebt die Entscheidung anderer Goose-Inspectors nicht auf; sie
//!   können nur strenger entscheiden.
//! - AP 4.I-b, I-V11 (S-A): In einer Strang-Sitzung (Arbeitskopie, [`crate::strang`])
//!   entscheidet die Richtlinie über den abgebildeten Pfad im Hauptordner; ein Pfad
//!   außerhalb der eigenen Kopie oder ein physischer Befund (Link, Abzweigung,
//!   Schreibweise, harter Verweis) wird ohne Regelprüfung abgelehnt. Der physische
//!   Pfad steht als `goose.strang_pfad` in der Entscheidung.
//! - AE-10 (ADR-035): Ein erlaubtes `tree` wird abgelehnt, wenn es einen gesperrten Eintrag weiter
//!   unten zeigen würde ([`crate::baum`]). Die Entscheidung über diesen Eintrag steht mit seinem
//!   Pfad im Event Store, der Grund im Ergebnis nennt ihn nicht.

use std::sync::Arc;

use async_trait::async_trait;
use goose::config::GooseMode;
use goose::conversation::message::{Message, ToolRequest};
use goose::tool_inspection::{InspectionAction, InspectionResult, ToolInspector};
use proxy_policy::fs::FsCheck;
use proxy_policy::{decision_payload, Action, Category, Decision, Effect};
use proxy_tasks::Principal;
use serde_json::{json, Map, Value};

use crate::abbildung::{ist_tree, liest_aussen, planen, schreibt, Plan, Sitzung};
use crate::baum::{Befund, MAX_EINTRAEGE};
use crate::Innen;

/// Name des Inspectors in Goose.
pub const NAME: &str = "proxy_policy";

/// Grund, wenn `tree` einen gesperrten Eintrag zeigen würde; der Name steht nur im Event Store.
pub const GRUND_GESPERRTER_EINTRAG: &str = "tree would list an entry that the policy blocks";

/// Der Inspector. Erzeugt über [`crate::Bridge::inspector`].
pub struct PolicyInspector<F: FsCheck> {
    pub(crate) innen: Arc<Innen<F>>,
}

fn zu_gross() -> String {
    format!("tree would list more than {MAX_EINTRAEGE} entries, too many to check")
}

/// Entscheidung über einen Werkzeugaufruf.
struct Urteil {
    erlaubt: bool,
    grund: String,
}

impl Urteil {
    fn nein(grund: impl Into<String>) -> Self {
        Urteil {
            erlaubt: false,
            grund: grund.into(),
        }
    }
}

impl<F: FsCheck + Send + Sync + 'static> PolicyInspector<F> {
    /// Entscheidet über einen Aufruf und hält jede Entscheidung fest.
    /// `mit_schreiben`: Ein anderer Aufruf derselben Nachricht schreibt Dateien.
    fn urteilen(
        &self,
        session_id: &str,
        anfrage: &ToolRequest,
        mit_schreiben: bool,
        shell_mit_anderen: bool,
    ) -> Urteil {
        let goose = |werkzeug: &str| {
            json!({
                "session_id": session_id,
                "tool_request_id": anfrage.id,
                "werkzeug": werkzeug,
            })
        };
        let sitzung = self.innen.sitzung(session_id);
        let (name, argumente) = match &anfrage.tool_call {
            Ok(aufruf) => (aufruf.name.as_ref(), aufruf.arguments.as_ref()),
            Err(_) => {
                return self.gesperrt(
                    sitzung.as_ref(),
                    "-",
                    "fehlerhafter Werkzeugaufruf",
                    goose("-"),
                )
            }
        };
        let Some(sitzung) = sitzung else {
            return self.gesperrt(
                None,
                name,
                "Sitzung ist keinem Task zugeordnet",
                goose(name),
            );
        };
        // ADR-049: Neben einem Kommando läuft kein anderes Werkzeug, auch kein zweites Kommando
        if shell_mit_anderen {
            return self.gesperrt(
                Some(&sitzung),
                name,
                crate::shell::GRUND_ALLEIN,
                goose(name),
            );
        }
        if name == crate::shell::WERKZEUG_VOLL
            && !self.innen.strangpfade(&sitzung).is_some_and(|p| p.shell)
        {
            return self.gesperrt(
                Some(&sitzung),
                name,
                crate::shell::GRUND_OHNE_KOPIE,
                goose(name),
            );
        }
        let mut ablage = match self.innen.ablage.lock() {
            Ok(ablage) => ablage,
            Err(_) => return Urteil::nein("Event Store nicht verfügbar"),
        };
        let zustand = match ablage.tm().get(&sitzung.task_id) {
            Ok(task) => task.state.as_str(),
            Err(e) => {
                drop(ablage);
                return self.gesperrt(None, name, &format!("Task nicht lesbar: {e}"), goose(name));
            }
        };
        let mut aktionen = match planen(name, argumente, &sitzung, Some(zustand)) {
            Plan::Aktionen(aktionen) => aktionen,
            Plan::Gesperrt(grund) => {
                drop(ablage);
                return self.gesperrt(Some(&sitzung), name, &grund, goose(name));
            }
        };
        if liest_aussen(name) {
            let roh = argumente.and_then(|a| a.get("path")?.as_str());
            if let Some((_, p)) = roh.and_then(|r| self.innen.aussen(&sitzung, r)) {
                for a in aktionen.iter_mut().filter(|a| a.category == Category::Read) {
                    a.path = Some(p.absolut.clone());
                }
            }
        }
        let aktionen = match self.innen.aktionen_abbilden(&sitzung, aktionen) {
            Ok(a) => a,
            Err(grund) => {
                drop(ablage);
                return self.gesperrt(Some(&sitzung), name, &grund, goose(name));
            }
        };
        let mut gesamt = Effect::Allow;
        let mut gruende = Vec::new();
        for (aktion, physisch) in &aktionen {
            let mut entscheidung = self.innen.entscheiden(aktion, physisch.as_deref());
            if name == crate::dateien::LOESCHEN_VOLL
                && entscheidung.effect == Effect::RequireApproval
            {
                // ADR-041: Gelöscht wird nur, was das Modell ohne Rückfrage ändern darf
                entscheidung = Decision {
                    effect: Effect::Deny,
                    matched_rules: Vec::new(),
                    reason: crate::abbildung::GRUND_LOESCHEN_OHNE_FRAGE.to_owned(),
                };
            }
            let mut payload = decision_payload(aktion, &entscheidung);
            payload["goose"] = crate::mit_strang_pfad(&goose(name), physisch.as_deref());
            if let Err(e) =
                ablage
                    .tm()
                    .record_policy(Some(&sitzung.task_id), payload, &Principal::System)
            {
                return Urteil::nein(format!("Entscheidung nicht festgehalten: {e}"));
            }
            gesamt = gesamt.max(entscheidung.effect);
            gruende.push(entscheidung.reason);
        }
        if gesamt == Effect::Allow && ist_tree(name) {
            // Der Durchlauf kann dauern: solange bleibt der Event Store frei.
            drop(ablage);
            if let Some(nein) = self.baum_urteil(
                &sitzung,
                name,
                argumente,
                &aktionen,
                mit_schreiben,
                goose(name),
            ) {
                return nein;
            }
        } else if gesamt == Effect::RequireApproval {
            // Erst wenn sonst nichts gegen den Aufruf spricht, lohnt sich die Frage an den Menschen
            if let Some(z) = self.innen.zugriff(&sitzung.task_id) {
                for (aktion, _) in &aktionen {
                    if let Err(e) = z.anfragen(ablage.tm(), aktion, &goose(name)) {
                        gruende.push(e);
                    }
                }
            }
        }
        let grund = gruende.join("; ");
        match gesamt {
            Effect::Allow => Urteil {
                erlaubt: true,
                grund,
            },
            Effect::RequireApproval => {
                Urteil::nein(format!("Freigabe nötig, nur über den Proxy: {grund}"))
            }
            Effect::Deny => Urteil::nein(grund),
        }
    }

    /// AE-10: Ablehnung, wenn ein erlaubtes `tree` einen gesperrten Eintrag zeigen würde.
    fn baum_urteil(
        &self,
        sitzung: &Sitzung,
        name: &str,
        argumente: Option<&Map<String, Value>>,
        aktionen: &[(Action, Option<String>)],
        mit_schreiben: bool,
        goose: Value,
    ) -> Option<Urteil> {
        let (aktion, physisch) = aktionen
            .iter()
            .find(|(a, _)| a.category == Category::Read)?;
        match self.innen.baum.pruefen_mit(
            &self.innen.schutz(aktion),
            aktion,
            physisch.as_deref(),
            argumente,
            mit_schreiben,
        )? {
            Befund::ZuGross => Some(self.gesperrt(Some(sitzung), name, &zu_gross(), goose)),
            Befund::Gesperrt(g) => {
                let festgehalten = match self.innen.ablage.lock() {
                    Ok(mut ablage) => crate::entscheidung_festhalten(
                        ablage.tm(),
                        &sitzung.task_id,
                        &g.aktion,
                        &g.entscheidung,
                        &crate::mit_strang_pfad(&goose, physisch.as_deref()),
                        &g.rel,
                    ),
                    Err(_) => Err("event store not available".to_owned()),
                };
                Some(Urteil::nein(match festgehalten {
                    Ok(()) => GRUND_GESPERRTER_EINTRAG.to_owned(),
                    Err(e) => format!("{GRUND_GESPERRTER_EINTRAG}; {e}"),
                }))
            }
        }
    }

    /// Lehnt ohne Regelprüfung ab und hält das fest (Task nur, wenn bekannt).
    fn gesperrt(&self, sitzung: Option<&Sitzung>, name: &str, grund: &str, goose: Value) -> Urteil {
        let aktion = Action {
            tool: Some(name.to_owned()),
            task_id: sitzung.map(|s| s.task_id.clone()),
            ..Action::new(
                Principal::Agent(sitzung.map_or_else(|| "goose".to_owned(), |s| s.rolle.clone())),
                Category::Mcp,
            )
        };
        let entscheidung = Decision {
            effect: Effect::Deny,
            matched_rules: Vec::new(),
            reason: grund.to_owned(),
        };
        let mut payload = decision_payload(&aktion, &entscheidung);
        payload["goose"] = goose;
        if let Ok(mut ablage) = self.innen.ablage.lock() {
            let task = sitzung.map(|s| s.task_id.as_str());
            // Gibt es den Task nicht (mehr), steht die Ablehnung ohne Task im Store.
            if ablage
                .tm()
                .record_policy(task, payload.clone(), &Principal::System)
                .is_err()
            {
                let _ = ablage.tm().record_policy(None, payload, &Principal::System);
            }
        }
        Urteil::nein(grund)
    }
}

#[async_trait]
impl<F: FsCheck + Send + Sync + 'static> ToolInspector for PolicyInspector<F> {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn inspect(
        &self,
        session_id: &str,
        tool_requests: &[ToolRequest],
        _messages: &[Message],
        _goose_mode: GooseMode,
    ) -> anyhow::Result<Vec<InspectionResult>> {
        let mit_schreiben = tool_requests
            .iter()
            .any(|a| a.tool_call.as_ref().is_ok_and(|c| schreibt(&c.name)));
        let shell_mit_anderen = tool_requests.len() > 1
            && tool_requests.iter().any(|a| {
                a.tool_call
                    .as_ref()
                    .is_ok_and(|c| c.name == crate::shell::WERKZEUG_VOLL)
            });
        Ok(tool_requests
            .iter()
            .map(|anfrage| {
                let beginn = std::time::Instant::now();
                let urteil = self.urteilen(session_id, anfrage, mit_schreiben, shell_mit_anderen);
                // AP 4.L: nur Dauer und Ausgang; das Urteil steht schon fest
                crate::spur::entscheidung(beginn, anfrage, urteil.erlaubt);
                InspectionResult {
                    tool_request_id: anfrage.id.clone(),
                    action: if urteil.erlaubt {
                        InspectionAction::Allow
                    } else {
                        InspectionAction::Deny
                    },
                    reason: urteil.grund,
                    confidence: 1.0,
                    inspector_name: NAME.to_owned(),
                    finding_id: None,
                }
            })
            .collect())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
