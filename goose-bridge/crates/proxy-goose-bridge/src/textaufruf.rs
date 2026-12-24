//! AP 4.K-d, V3 (Messung K2): Werkzeugaufruf als Text.
//!
//! Manche Modelle schreiben am Ende eines Zuges einen Werkzeugaufruf in ihre Antwort, statt ihn zu
//! machen (`<function=tree> … </function> </tool_call>`). Goose sieht dann nur Text, der Zug endet
//! mitten in der Arbeit (K2: 7 Läufe). [`TextaufrufOperation`] (P-B) erkennt das am Zugende vor dem
//! Stop-Gate und bittet in einer Nachricht nur für das Modell (`agent_only`) um einen echten Aufruf,
//! höchstens [`MAX_BITTEN`]-mal je Zug; danach endet der Zug wie sonst.
//!
//! Der Text wird **nicht** ausgeführt und nicht gedeutet: Was ein Werkzeug tut, geht nur über einen
//! echten Aufruf, den die Inspectors sehen. Sonst könnte auch Text aus einer Datei, den das Modell
//! nur wiedergibt, etwas auslösen.

use anyhow::Result;
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, ends_turn, messages_since_kickoff, not_applicable, Emitter, GooseEffect, Operation,
    OperationResult,
};
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::session::Session;

use crate::stopgate::notiz;

/// Name der Operation.
pub const NAME: &str = "proxy_textaufruf";
/// Anfang der Nachricht an das Modell.
pub const PRAEFIX: &str = "[proxy tools]";
/// Höchstens so viele Bitten je Zug.
pub const MAX_BITTEN: usize = 2;
/// Schlüssel der Notiz an den eigenen Nachrichten (Zähler).
pub const NOTIZ_BITTE: &str = "bitte";

const BITTE: &str = "Your last message contains a tool call written as text. It was not executed. \
Call the tool again as a real tool call. If you do not need the tool and are done, finish with a \
short answer without the text of a tool call.";
const HINWEIS: &str = "Proxy: the model wrote a tool call as text. It was not executed; the model \
is asked for a real call.";

/// Endet die Antwort mit einem Werkzeugaufruf als Text? Erkannt wird das Ende des Aufrufs
/// (`</tool_call>`, `</function>`) als letztes oder ein Aufruf, der auf einer eigenen Zeile beginnt
/// und nicht geschlossen ist (abgeschnitten).
pub fn endet_mit_textaufruf(antwort: &str) -> bool {
    let t = antwort.trim_end();
    let t = t.strip_suffix("```").map_or(t, str::trim_end);
    if t.ends_with("</tool_call>") || t.ends_with("</function>") {
        return true;
    }
    [
        ("<tool_call>", "</tool_call>"),
        ("<function=", "</function>"),
    ]
    .iter()
    .any(|(auf, zu)| {
        t.rfind(auf).is_some_and(|i| {
            let zeile = t[..i].rsplit_once('\n').map_or(&t[..i], |(_, z)| z);
            zeile.trim().is_empty() && !t[i..].contains(zu)
        })
    })
}

/// Die Operation (siehe Modul). Ohne eigenen Zustand: gezählt wird an den eigenen Nachrichten des
/// Zuges.
pub struct TextaufrufOperation;

#[async_trait]
impl Operation<Session, GooseEffect> for TextaufrufOperation {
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
        if !ends_turn(nachrichten)
            || !nachrichten
                .last()
                .is_some_and(|m| endet_mit_textaufruf(&m.as_concat_text()))
        {
            return not_applicable();
        }
        let bisher = nachrichten
            .iter()
            .filter(|m| m.metadata.operation_note(NAME, NOTIZ_BITTE).is_some())
            .count();
        if bisher >= MAX_BITTEN {
            return not_applicable();
        }
        let mut nachricht = Message::user()
            .with_text(format!("{PRAEFIX} {BITTE}"))
            .agent_only();
        self.set_message_meta(&mut nachricht, NOTIZ_BITTE, serde_json::json!(bisher + 1));
        emit.message(notiz(HINWEIS.to_owned()));
        applied([nachricht.into()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erkennt_aufrufe_am_ende() {
        for t in [
            // wie in der Messung K2
            "Let me look.\n\n<function=tree>\n<parameter=path>\nlibs/core\n</parameter>\n\
             </function>\n</tool_call>",
            "<tool_call>\n{\"name\": \"build\", \"arguments\": {}}\n</tool_call>\n",
            "```\n<function=build>\n</function>\n```",
            // abgeschnitten
            "I will build now.\n<function=proxy_verify__build>\n<parameter=recipe>",
            "<tool_call>",
        ] {
            assert!(endet_mit_textaufruf(t), "{t:?}");
        }
    }

    /// Gegenprobe: normale Antworten, auch mit solchem Text in der Mitte oder im Satz.
    #[test]
    fn laesst_normale_antworten_in_ruhe() {
        for t in [
            "",
            "Done. The library builds.",
            "<function=tree>\n</function>\nThis call was not needed. Done.",
            "The parser reads <function=name> from the text.",
            "I replaced the tag `<tool_call>` in the template.",
            "std::function<void()> f;",
        ] {
            assert!(!endet_mit_textaufruf(t), "{t:?}");
        }
    }
}
