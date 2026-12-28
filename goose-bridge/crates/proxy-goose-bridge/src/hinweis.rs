//! G-5b, IK-5: hilfreiche Ablehnung.
//!
//! Lehnt ein Inspector einen Aufruf ab, schreibt Goose `9cb35ed` immer
//! denselben Text als Werkzeugantwort (`DECLINED_RESPONSE`, „The user has
//! declined to run this tool …“); der Grund des Inspectors erreicht das
//! Modell nicht. Für die Sperren aus [`crate::abbildung::werkzeugregel`] spielt
//! [`HinweisOperation`] (P-B, `TurnSettings::extra_operations`) deshalb nach
//! den Werkzeugantworten und vor der nächsten Inferenz eine Nachricht nur für
//! das Modell ein (`agent_only`), mit dem Hinweis, was stattdessen geht.
//!
//! AP 4.K-d, V2 (Messung K2): Zwei weitere Fälle bekommen einen Hinweis.
//! - Ein abgelehntes Dateiwerkzeug, dessen Pfad mit einem Schrägstrich beginnt (`/libs/…` statt
//!   `libs/…`, [`crate::abbildung::pfadhinweis`]). Der Hinweis nennt nur die Schreibweise, nicht den
//!   Grund der Richtlinie; für andere Ablehnungen der Richtlinie gibt es weiter keinen, außer für
//!   `tree` (AE-10, ADR-035, [`crate::abbildung::ordnerhinweis`]): Ein anderer Ordner kann helfen.
//! - Ein gesperrtes Werkzeug, das die Sitzung gar nicht anbietet: Goose antwortet dann selbst
//!   „Tool '…' was not available in this request“, noch vor den Inspectors.
//!
//! Schritt 6 (ADR-037): In einem eigenen Projekt sagt [`sperrhinweise`] dem Modell, welche Datei die
//! feste Sperre betrifft und dass es ohne sie weiterarbeiten soll.
//!
//! Die Operation hat keinen eigenen Zustand: Sie leitet die Hinweise aus dem
//! Gespräch ab (Aufrufe der letzten Assistenten-Nachricht, deren Antwort die
//! Ablehnung von Goose ist) und greift nach ihrer eigenen Nachricht nicht
//! mehr. Sie entscheidet nichts: Gesperrt hat schon der Inspector.

use std::collections::BTreeSet;

use anyhow::Result;
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, last_effective_role, messages_since_kickoff, not_applicable, Emitter, GooseEffect,
    Operation, OperationResult,
};
use goose::agents::tool_execution::DECLINED_RESPONSE;
use goose::conversation::message::{Message, MessageContent};
use goose::conversation::{effective_role, Conversation, EffectiveRole};
use goose::session::Session;
use proxy_policy::fs::FsCheck;
use rmcp::model::CallToolRequestParams;

use crate::abbildung::{
    ordnerhinweis, pfadhinweis, werkzeugregel, GRUND_LOESCHEN_AUSSERHALB, GRUND_LOESCHEN_OHNE_FRAGE,
};
use crate::startwirkung::{
    GRUND_AUSSERHALB, GRUND_SKRIPT, GRUND_STARTWIRKUNG, GRUND_VERSIONSVERWALTUNG,
};
use crate::{bereiche, Bridge};

/// Name der Operation.
pub const NAME: &str = "proxy_hinweise";
/// Anfang jeder Hinweis-Nachricht.
pub const PRAEFIX: &str = "[proxy policy]";

/// Antwort von Goose auf ein Werkzeug, das die Anfrage nicht anbot (Anfang und Ende um den Namen).
const NICHT_ANGEBOTEN: (&str, &str) = ("Tool '", "' was not available in this request");

/// War das Werkzeug in der Anfrage gar nicht angeboten?
fn nicht_angeboten(text: &str) -> bool {
    text.strip_prefix(NICHT_ANGEBOTEN.0)
        .is_some_and(|t| t.contains(NICHT_ANGEBOTEN.1))
}

/// Spielt Hinweise zu abgelehnten Aufrufen ein (siehe Modul).
pub struct HinweisOperation;

/// Ein Aufruf der letzten Assistenten-Nachricht, den Goose nicht ausgeführt hat.
pub(crate) struct Nichtausgefuehrt<'a> {
    pub(crate) id: &'a str,
    pub(crate) aufruf: &'a CallToolRequestParams,
    /// Das Werkzeug stand nicht in der Liste der Anfrage; sonst hat ein Inspector abgelehnt.
    pub(crate) nicht_angeboten: bool,
}

/// Die nicht ausgeführten Aufrufe seit der letzten Assistenten-Nachricht.
pub(crate) fn nicht_ausgefuehrt(nachrichten: &[Message]) -> Vec<Nichtausgefuehrt<'_>> {
    let Some(start) = nachrichten
        .iter()
        .rposition(|m| effective_role(m) == EffectiveRole::Assistant)
    else {
        return Vec::new();
    };
    let aufrufe: Vec<_> = nachrichten[start]
        .content
        .iter()
        .filter_map(|c| match c {
            MessageContent::ToolRequest(r) => r.tool_call.as_ref().ok().map(|call| (&r.id, call)),
            _ => None,
        })
        .collect();
    let mut aus = Vec::new();
    for antwort in nachrichten[start + 1..]
        .iter()
        .filter(|m| m.is_agent_visible())
        .flat_map(|m| &m.content)
        .filter_map(|c| match c {
            MessageContent::ToolResponse(a) => Some(a),
            _ => None,
        })
    {
        let Some(r) = antwort
            .tool_result
            .as_ref()
            .ok()
            .filter(|r| r.is_error == Some(true))
        else {
            continue;
        };
        let text = |f: fn(&str) -> bool| {
            r.content
                .iter()
                .any(|b| b.as_text().is_some_and(|t| f(&t.text)))
        };
        let fehlt = text(nicht_angeboten);
        if !fehlt && !text(|t| t == DECLINED_RESPONSE) {
            continue;
        }
        if let Some((id, aufruf)) = aufrufe.iter().find(|(id, _)| **id == antwort.id) {
            aus.push(Nichtausgefuehrt {
                id: id.as_str(),
                aufruf,
                nicht_angeboten: fehlt,
            });
        }
    }
    aus
}

/// Hinweise zu den abgelehnten Aufrufen seit der letzten Assistenten-Nachricht. Zum Pfad gibt es
/// keinen, wenn das Werkzeug gar nicht angeboten war (MA-01): ein anderer Pfad hülfe nicht.
pub fn hinweise(nachrichten: &[Message]) -> Vec<String> {
    hinweise_mit(nachrichten, false)
}

/// Wie [`hinweise`]. Darf das Modell volle Pfade nennen, die mit einem Schrägstrich beginnen
/// (`volle_pfade`, [`crate::bereiche`] unter Linux und macOS), dann lag es daran nicht.
pub(crate) fn hinweise_mit(nachrichten: &[Message], volle_pfade: bool) -> Vec<String> {
    let mut ergebnis: Vec<String> = Vec::new();
    for n in nicht_ausgefuehrt(nachrichten) {
        let call = n.aufruf;
        let hinweis = werkzeugregel(&call.name, call.arguments.as_ref())
            .map(|regel| regel.hinweis)
            .or_else(|| {
                (!n.nicht_angeboten)
                    .then(|| {
                        pfadhinweis(&call.name, call.arguments.as_ref())
                            .filter(|_| !volle_pfade)
                            .or_else(|| ordnerhinweis(&call.name).map(str::to_owned))
                    })
                    .flatten()
            });
        if let Some(h) = hinweis.filter(|h| !ergebnis.contains(h)) {
            ergebnis.push(h);
        }
    }
    ergebnis
}

/// Hinweis zu einem Grund der Sperre für eigene Projekte.
fn sperrhinweis(grund: &str) -> Option<&'static str> {
    Some(match grund {
        GRUND_VERSIONSVERWALTUNG => {
            "The folders .git, .svn and .hg are locked for every task, also for reading. Go on \
             without them."
        }
        GRUND_STARTWIRKUNG => {
            "This file is locked: build tools, editors, Git or Windows could start programs from \
             it. Another name or folder does not help. Go on without it and say in your final \
             answer what the user has to change there."
        }
        GRUND_SKRIPT => {
            "Existing scripts are locked. Go on without changing this file and say in your final \
             answer what the user has to change there."
        }
        GRUND_AUSSERHALB => "Write only inside the project folder.",
        GRUND_LOESCHEN_AUSSERHALB => {
            "proxy_files__delete takes one file inside the working directory, as a relative path."
        }
        GRUND_LOESCHEN_OHNE_FRAGE => {
            "This file is locked and cannot be deleted. Go on without deleting it and say in your \
             final answer that the user may delete it."
        }
        bereiche::GRUND_ZUGANGSDATEN => {
            "Files with passwords and keys are locked everywhere, also for reading. Go on without \
             them."
        }
        bereiche::GRUND_NUR_LESEN => {
            "Files there can be read but not changed. Write inside the project folder."
        }
        bereiche::GRUND_FREMD => {
            "Only the local drives of this computer can be read, with the full path. Go on without \
             this place."
        }
        bereiche::GRUND_ANZEIGE => {
            "This path is too long or has characters that cannot be shown to the user. Use a \
             simple name."
        }
        bereiche::GRUND_ABGELEHNT => {
            "The user declined writing there for this task. Do not try it again. Go on without it \
             and say in your final answer what is missing."
        }
        g if g == bereiche::GRUND_BEREICH || g.ends_with(bereiche::REGEL_GESPERRT) => {
            "This folder is locked, also for reading: it belongs to the proxy, to Windows, to \
             installed programs, or the user locked it. Go on without it."
        }
        _ => return None,
    })
}

/// Gründe, aus denen die Aufrufe `aufrufe` der letzten Assistenten-Nachricht in einem eigenen Projekt
/// nicht erlaubt waren, wie sie im Event Store stehen; der Effekt dazu. Außerhalb eigener Projekte
/// leer.
pub(crate) fn gruende<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    aufrufe: &BTreeSet<String>,
) -> Result<Vec<Grund>, String> {
    let Some(sitzung) = bridge
        .innen
        .sitzung(session_id)
        .filter(|s| !aufrufe.is_empty() && bridge.innen.im_projekt(&s.task_id))
    else {
        return Ok(Vec::new());
    };
    let mut aus = Vec::new();
    for (_, p) in crate::kontext::ereignisse(bridge, &sitzung.task_id, "policy.decision")? {
        let g = &p["goose"];
        if g["session_id"] != session_id
            || !g["tool_request_id"]
                .as_str()
                .is_some_and(|id| aufrufe.contains(id))
        {
            continue;
        }
        let d = &p["decision"];
        if let Some(text) = d["reason"].as_str().filter(|_| d["effect"] != "allow") {
            aus.push(Grund {
                text: text.to_owned(),
                freigabe: d["effect"] == "require_approval",
            });
        }
    }
    Ok(aus)
}

/// Warum ein Aufruf nicht erlaubt war.
pub(crate) struct Grund {
    pub(crate) text: String,
    /// Der Mensch entscheidet darüber ([`crate::bereiche`]).
    pub(crate) freigabe: bool,
}

/// Hinweise zu `gruende`, jeder einmal.
pub(crate) fn sperrhinweise(gruende: &[Grund]) -> Vec<String> {
    let mut aus: Vec<String> = Vec::new();
    for h in gruende.iter().filter_map(|g| sperrhinweis(&g.text)) {
        if !aus.iter().any(|a| a == h) {
            aus.push(h.to_owned());
        }
    }
    aus
}

/// Spielt `hinweise` als eine Nachricht nur für das Modell ein; ohne Hinweise geschieht nichts.
pub(crate) fn einspielen(
    hinweise: &[String],
    emit: &Emitter,
) -> Result<OperationResult<GooseEffect>> {
    if hinweise.is_empty() {
        return not_applicable();
    }
    let text = hinweise
        .iter()
        .map(|h| format!("{PRAEFIX} {h}"))
        .collect::<Vec<_>>()
        .join("\n");
    let nachricht = Message::user().with_text(text).agent_only();
    applied([GooseEffect::from(emit.message(nachricht))])
}

#[async_trait]
impl Operation<Session, GooseEffect> for HinweisOperation {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(
        &self,
        _session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        let nachrichten = messages_since_kickoff(conversation)?;
        // Nur direkt nach Werkzeugantworten; nach der eigenen Nachricht nicht mehr.
        if last_effective_role(nachrichten)? != EffectiveRole::Tool {
            return not_applicable();
        }
        einspielen(&hinweise(nachrichten), emit)
    }
}
