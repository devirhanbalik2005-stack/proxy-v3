//! MA-07: derselbe Aufruf mit demselben Fehler, immer wieder.
//!
//! In den Messungen K1, K2 und K2b wiederholte das Modell in 16 von 265 Verläufen einen gescheiterten
//! Aufruf mindestens dreimal unverändert, meist `edit` mit einem Text, der nicht in der Datei steht.
//! Jede Wiederholung kostet einen Modellaufruf und ändert nichts. [`WiederholungOperation`] (P-B) zählt
//! je Zug gleiche Aufrufe (Werkzeug und Argumente) mit gleichem Fehlertext:
//!
//! - ab [`HINWEIS_AB`]: Das Modell bekommt statt der gewohnten Hilfe eine andere Rückmeldung
//!   (`agent_only`), die einen anderen Weg nennt und das Ende ankündigt;
//! - bei [`ENDE_BEI`]: Der Zug endet mit einer Notiz an den Benutzer. Der Task bleibt, wie er ist
//!   (`RUNNING`): Das Modell hat nicht gesagt, dass es fertig ist, also prüft das Stop-Gate nichts, und
//!   ein Mensch entscheidet, ob es weitergeht.
//!
//! Eine gelungene Änderung einer Datei (`write`, `edit`) beginnt neu: Danach kann derselbe Aufruf
//! etwas anderes ergeben. Für Prüfläufe gelten weiter die Regeln von MA-02 ([`crate::ohne_lauf`]),
//! deren Antworten keine Werkzeugfehler sind.
//!
//! Wartet eine Datei auf die Zustimmung des Menschen (Schritt 6b, ADR-038), endet der Zug sofort: Ohne
//! seine Antwort käme das Modell nicht weiter oder suchte einen Umweg.
//!
//! Beides steht als [`EREIGNIS_WIEDERHOLT`] im Event Store des Task. Die Operation führt nichts aus,
//! erlaubt nichts und wiederholt keinen Aufruf. Im Zug steht sie an der Stelle von
//! [`hinweis::HinweisOperation`], unter deren Namen, und spielt in allen anderen Fällen deren
//! Hinweise ein: Nach der dritten gleichen Ablehnung hülfe derselbe Hinweis nicht mehr.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, last_effective_role, messages_since_kickoff, not_applicable, yielded_with, Emitter,
    GooseEffect, Operation, OperationResult,
};
use goose::conversation::message::{Message, MessageContent, ToolResponse};
use goose::conversation::{effective_role, Conversation, EffectiveRole};
use goose::session::Session;
use proxy_policy::fs::FsCheck;
use serde_json::json;

use crate::abbildung::schreibt;
use crate::hinweis;
use crate::stopgate::notiz;
use crate::textaufruf::PRAEFIX;
use crate::Bridge;

/// Ab so vielen gleichen Fehlern bekommt das Modell eine andere Rückmeldung.
pub const HINWEIS_AB: usize = 3;
/// Bei so vielen gleichen Fehlern endet der Zug.
pub const ENDE_BEI: usize = 5;
/// Ein gleicher Aufruf scheiterte wieder gleich: `werkzeug`, `pfad` (falls er einen nennt), `zahl`,
/// `fehler` (erste Zeile, gekürzt), `ende` (der Zug endet jetzt).
pub const EREIGNIS_WIEDERHOLT: &str = "goose.wiederholter_fehler";
/// Notiz an den Benutzer, wenn der Zug auf seine Zustimmung wartet.
const WARTET: &str =
    "Proxy: the model wants to change a file that needs your consent. The turn ends; \
nothing was changed there and the task stays open.";
/// Höchstens so viele Zeichen von Pfad und Fehler stehen im Ereignis.
const MAX_ZEICHEN: usize = 200;

/// Der häufigste gleiche Fehler, den die letzten Werkzeugantworten noch einmal brachten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wiederholung {
    pub werkzeug: String,
    pub pfad: Option<String>,
    pub fehler: String,
    /// So oft scheiterte dieser Aufruf in diesem Zug, seit zuletzt eine Datei geändert wurde.
    pub zahl: usize,
    /// Kennung des letzten dieser Aufrufe.
    pub aufruf: String,
}

/// Fehlertext einer Antwort; `None`: Der Aufruf gelang.
fn fehlertext(a: &ToolResponse) -> Option<String> {
    match &a.tool_result {
        Err(e) => Some(e.message.to_string()),
        Ok(r) if r.is_error == Some(true) => Some(
            r.content
                .iter()
                .filter_map(|b| b.as_text().map(|t| t.text.as_str()))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Ok(_) => None,
    }
}

/// Text aus Aufruf oder Fehler für Ereignis und Notiz: erste Zeile, ohne Steuerzeichen, gekürzt.
fn kurz(t: &str) -> String {
    t.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !proxy_plan::verbotenes_zeichen(*c))
        .take(MAX_ZEICHEN)
        .collect()
}

/// Was einen Aufruf ausmacht.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Aufruf {
    werkzeug: String,
    argumente: String,
    fehler: String,
}

/// Zählt die Nachrichten eines Zuges durch. Je Nachricht des Modells zählt ein Aufruf einmal: Fünf
/// gleiche Aufrufe auf einmal sind kein Festhängen. Ein Aufruf, den Goose nicht lesen konnte
/// (kaputte Argumente), zählt mit seiner Fehlermeldung.
pub fn wiederholung(nachrichten: &[Message]) -> Option<Wiederholung> {
    let mut offen = HashMap::new();
    let mut zahlen: HashMap<Aufruf, usize> = HashMap::new();
    let mut in_nachricht: HashSet<Aufruf> = HashSet::new();
    let mut letzte: Option<Wiederholung> = None;
    for m in nachrichten {
        if effective_role(m) == EffectiveRole::Assistant {
            in_nachricht.clear();
            letzte = None;
        }
        for c in &m.content {
            match c {
                MessageContent::ToolRequest(r) => {
                    let (werkzeug, argumente, pfad) = match &r.tool_call {
                        Ok(call) => (
                            call.name.to_string(),
                            // Die Reihenfolge der Argumente zählt nicht
                            json!(call.arguments.iter().flatten().collect::<BTreeMap<_, _>>())
                                .to_string(),
                            call.arguments
                                .as_ref()
                                .and_then(|a| a.get("path")?.as_str())
                                .map(kurz),
                        ),
                        Err(e) => ("?".to_owned(), e.message.to_string(), None),
                    };
                    offen.insert(r.id.as_str(), (werkzeug, argumente, pfad));
                }
                MessageContent::ToolResponse(a) => {
                    let Some((werkzeug, argumente, pfad)) = offen.remove(a.id.as_str()) else {
                        continue;
                    };
                    let Some(fehler) = fehlertext(a) else {
                        if schreibt(&werkzeug) {
                            zahlen.clear();
                            letzte = None;
                        }
                        continue;
                    };
                    let gleich = Aufruf {
                        werkzeug,
                        argumente,
                        fehler,
                    };
                    if !in_nachricht.insert(gleich.clone()) {
                        continue;
                    }
                    let zahl = zahlen.entry(gleich.clone()).or_default();
                    *zahl += 1;
                    if letzte.as_ref().is_none_or(|l| l.zahl < *zahl) {
                        letzte = Some(Wiederholung {
                            werkzeug: kurz(&gleich.werkzeug),
                            pfad,
                            fehler: kurz(&gleich.fehler),
                            zahl: *zahl,
                            aufruf: a.id.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    letzte
}

impl Wiederholung {
    /// Rückmeldung an das Modell.
    fn fuer_modell(&self) -> String {
        let anders = if self.werkzeug.ends_with("edit") {
            "Read the current lines with proxy_index__read and copy the exact text, or write the \
             whole file with write."
        } else {
            "Use other arguments or another tool from your tool list."
        };
        let noch = ENDE_BEI.saturating_sub(self.zahl);
        format!(
            "{PRAEFIX} You made the same {} call {} times and got the same error each time. The \
             same call will not give another result. {anders} If you cannot go on, finish with a \
             short answer that says what is done and what is still open. The turn ends if this \
             call fails {} the same way.",
            self.werkzeug,
            self.zahl,
            if noch == 1 {
                "once more".to_owned()
            } else {
                format!("{noch} more times")
            }
        )
    }

    /// Notiz an den Benutzer am Ende.
    fn fuer_benutzer(&self) -> String {
        format!(
            "Proxy: the model made the same {} call {} times and got the same error each time ({}). \
             The turn ends; the task stays open.",
            self.werkzeug, self.zahl, self.fehler
        )
    }
}

/// Die Operation einer Bridge (siehe Modul).
pub struct WiederholungOperation<F: FsCheck> {
    bridge: Bridge<F>,
}

impl<F: FsCheck> WiederholungOperation<F> {
    pub fn new(bridge: Bridge<F>) -> Self {
        WiederholungOperation { bridge }
    }
}

fn festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    w: &Wiederholung,
) -> Result<(), String> {
    let Some(sitzung) = bridge.innen.sitzung(session_id) else {
        return Ok(());
    };
    crate::kontext::aufzeichnen(
        bridge,
        &sitzung.task_id,
        EREIGNIS_WIEDERHOLT,
        &json!({
            "werkzeug": w.werkzeug,
            "pfad": w.pfad,
            "zahl": w.zahl,
            "fehler": w.fehler,
            "ende": w.zahl >= ENDE_BEI,
            "goose": { "session_id": session_id, "tool_request_id": w.aufruf },
        }),
    )
}

#[async_trait]
impl<F: FsCheck + Send + Sync + 'static> Operation<Session, GooseEffect>
    for WiederholungOperation<F>
{
    fn name(&self) -> &'static str {
        hinweis::NAME
    }

    async fn run(
        &self,
        session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        let nachrichten = messages_since_kickoff(conversation)?;
        // Nur direkt nach Werkzeugantworten, wie die Hinweise
        if last_effective_role(nachrichten)? != EffectiveRole::Tool {
            return not_applicable();
        }
        let abgelehnt: BTreeSet<String> = hinweis::nicht_ausgefuehrt(nachrichten)
            .iter()
            .filter(|n| !n.nicht_angeboten)
            .map(|n| n.id.to_owned())
            .collect();
        let gruende = tokio::task::spawn_blocking({
            let (bridge, id) = (self.bridge.clone(), session.id.clone());
            move || hinweis::gruende(&bridge, &id, &abgelehnt)
        })
        .await?
        // Ohne Event Store bleibt es bei der Antwort von Goose; gesperrt ist schon
        .unwrap_or_default();
        if gruende.iter().any(|g| g.freigabe) {
            return yielded_with([emit.message(notiz(WARTET.to_owned())).into()]);
        }
        let Some(w) = wiederholung(nachrichten).filter(|w| w.zahl >= HINWEIS_AB) else {
            let innen = &self.bridge.innen;
            let volle_pfade = !cfg!(windows)
                && innen
                    .sitzung(&session.id)
                    .is_some_and(|s| innen.zugriff(&s.task_id).is_some());
            let mut hinweise = hinweis::hinweise_mit(nachrichten, volle_pfade);
            hinweise.extend(hinweis::sperrhinweise(&gruende));
            return hinweis::einspielen(&hinweise, emit);
        };
        // Der Event Store blockiert: eigener Thread
        tokio::task::spawn_blocking({
            let (bridge, id, w) = (self.bridge.clone(), session.id.clone(), w.clone());
            move || festhalten(&bridge, &id, &w)
        })
        .await?
        .map_err(|e| anyhow!("repeated error not recorded: {e}"))?;
        if w.zahl >= ENDE_BEI {
            return yielded_with([emit.message(notiz(w.fuer_benutzer())).into()]);
        }
        let nachricht = Message::user().with_text(w.fuer_modell()).agent_only();
        applied([GooseEffect::from(emit.message(nachricht))])
    }
}
