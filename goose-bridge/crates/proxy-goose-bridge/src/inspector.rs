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
//! - `Allow` hebt die Entscheidung anderer Goose-Inspectors nicht auf; sie
//!   können nur strenger entscheiden.
//! - AP 4.I-b, I-V11 (S-A): In einer Strang-Sitzung (Arbeitskopie, [`crate::strang`])
//!   entscheidet die Richtlinie über den abgebildeten Pfad im Hauptordner; ein Pfad
//!   außerhalb der eigenen Kopie oder ein physischer Befund (Link, Abzweigung,
//!   Schreibweise, harter Verweis) wird ohne Regelprüfung abgelehnt. Der physische
//!   Pfad steht als `goose.strang_pfad` in der Entscheidung.

use std::sync::Arc;

use async_trait::async_trait;
use goose::config::GooseMode;
use goose::conversation::message::{Message, ToolRequest};
use goose::tool_inspection::{InspectionAction, InspectionResult, ToolInspector};
use proxy_policy::fs::FsCheck;
use proxy_policy::{decision_payload, Action, Category, Decision, Effect};
use proxy_tasks::Principal;
use serde_json::{json, Value};

use crate::abbildung::{planen, Plan, Sitzung};
use crate::Innen;

/// Name des Inspectors in Goose.
pub const NAME: &str = "proxy_policy";

/// Der Inspector. Erzeugt über [`crate::Bridge::inspector`].
pub struct PolicyInspector<F: FsCheck> {
    pub(crate) innen: Arc<Innen<F>>,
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
    fn urteilen(&self, session_id: &str, anfrage: &ToolRequest) -> Urteil {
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
        let aktionen = match planen(name, argumente, &sitzung, Some(zustand)) {
            Plan::Aktionen(aktionen) => aktionen,
            Plan::Gesperrt(grund) => {
                drop(ablage);
                return self.gesperrt(Some(&sitzung), name, &grund, goose(name));
            }
        };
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
            let entscheidung = self.innen.engine.evaluate(aktion);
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
        Ok(tool_requests
            .iter()
            .map(|anfrage| {
                let beginn = std::time::Instant::now();
                let urteil = self.urteilen(session_id, anfrage);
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
