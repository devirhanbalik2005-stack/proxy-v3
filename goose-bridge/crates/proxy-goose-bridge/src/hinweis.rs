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
//! Die Operation hat keinen eigenen Zustand: Sie leitet die Hinweise aus dem
//! Gespräch ab (Aufrufe der letzten Assistenten-Nachricht, deren Antwort die
//! Ablehnung von Goose ist) und greift nach ihrer eigenen Nachricht nicht
//! mehr. Sie entscheidet nichts: Gesperrt hat schon der Inspector.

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

use crate::abbildung::werkzeugregel;

/// Name der Operation.
pub const NAME: &str = "proxy_hinweise";
/// Anfang jeder Hinweis-Nachricht.
pub const PRAEFIX: &str = "[proxy policy]";

/// Spielt Hinweise zu abgelehnten Aufrufen ein (siehe Modul).
pub struct HinweisOperation;

/// Hinweise zu den abgelehnten Aufrufen seit der letzten Assistenten-Nachricht.
pub fn hinweise(nachrichten: &[Message]) -> Vec<String> {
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
    let mut ergebnis: Vec<String> = Vec::new();
    for antwort in nachrichten[start + 1..]
        .iter()
        .filter(|m| m.is_agent_visible())
        .flat_map(|m| &m.content)
        .filter_map(|c| match c {
            MessageContent::ToolResponse(a) => Some(a),
            _ => None,
        })
    {
        let abgelehnt = antwort.tool_result.as_ref().is_ok_and(|r| {
            r.is_error == Some(true)
                && r.content
                    .iter()
                    .any(|b| b.as_text().is_some_and(|t| t.text == DECLINED_RESPONSE))
        });
        if !abgelehnt {
            continue;
        }
        let Some((_, call)) = aufrufe.iter().find(|(id, _)| **id == antwort.id) else {
            continue;
        };
        if let Some(regel) = werkzeugregel(&call.name, call.arguments.as_ref()) {
            if !ergebnis.contains(&regel.hinweis) {
                ergebnis.push(regel.hinweis);
            }
        }
    }
    ergebnis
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
        let hinweise = hinweise(nachrichten);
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
}
