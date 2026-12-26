//! AP 4.K-d, V3 (Messung K2) und MA-07: Werkzeugaufruf als Text.
//!
//! Manche Modelle schreiben am Ende eines Zuges einen Werkzeugaufruf in ihre Antwort, statt ihn zu
//! machen (`<function=tree> … </function> </tool_call>`). Goose sieht dann nur Text, der Zug endet
//! mitten in der Arbeit (K1: 8 Läufe, K2: 7, K2b in den Blöcken 1 und 2: 3). [`TextaufrufOperation`]
//! (P-B) erkennt das am Zugende vor dem Stop-Gate und bittet in einer Nachricht nur für das Modell
//! (`agent_only`) um einen echten Aufruf, höchstens [`MAX_BITTEN`]-mal je Zug; danach endet der Zug
//! wie sonst, und eine Notiz an den Benutzer sagt, dass der Aufruf nicht ausgeführt ist.
//!
//! Der Text wird **nicht** ausgeführt und nicht gedeutet: Was ein Werkzeug tut, geht nur über einen
//! echten Aufruf, den die Inspectors sehen. Sonst könnte auch Text aus einer Datei, den das Modell
//! nur wiedergibt, etwas auslösen.
//!
//! **Protokoll (MA-07).** Jeder Aufruf, der nur als Text dasteht, steht einmal je Nachricht als
//! [`EREIGNIS_TEXTAUFRUF`] im Event Store des Task, auch einer mitten in der Antwort. Dort kann er
//! eine Erklärung sein; deshalb gibt es dann keine Bitte an das Modell. Aus dem Ereignis nennt
//! [`crate::bericht`], was am Ende eines Schritts nicht ausgeführt wurde.

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use goose::agents::state_machine::{
    applied, ends_turn, last_effective_role, messages_since_kickoff, not_applicable, Emitter,
    GooseEffect, Operation, OperationResult,
};
use goose::conversation::message::Message;
use goose::conversation::{effective_role, Conversation, EffectiveRole};
use goose::session::Session;
use proxy_policy::fs::FsCheck;
use serde_json::{json, Value};

use crate::stopgate::notiz;
use crate::Bridge;

/// Name der Operation.
pub const NAME: &str = "proxy_textaufruf";
/// Anfang der Nachricht an das Modell.
pub const PRAEFIX: &str = "[proxy tools]";
/// Höchstens so viele Bitten je Zug.
pub const MAX_BITTEN: usize = 2;
/// Schlüssel der Notiz an den eigenen Nachrichten (Zähler).
pub const NOTIZ_BITTE: &str = "bitte";
/// Werkzeugaufrufe als Text in einer Nachricht des Modells, nicht ausgeführt: `nachricht` (Kennung),
/// `werkzeuge` (genannte Namen, gesäubert), `am_ende` (die Antwort endet damit), `zugende` (danach
/// kam kein echter Aufruf), `bitte` (die wievielte Bitte an das Modell folgte; `0`: keine).
pub const EREIGNIS_TEXTAUFRUF: &str = "goose.textaufruf";
/// So viele Namen je Nachricht stehen im Ereignis.
const MAX_NAMEN: usize = 8;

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

/// Name eines Werkzeugs aus dem Text des Modells: nur die Zeichen, die ein Name haben kann.
fn werkzeugname(roh: &str) -> String {
    let name: String = roh
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(64)
        .collect();
    if name.is_empty() {
        "?".to_owned()
    } else {
        name
    }
}

/// Werkzeuge, die die Antwort als Text aufruft: Aufrufe, die auf einer eigenen Zeile beginnen
/// (`<function=name>` oder `<tool_call>` mit JSON); `?`, wenn der Name nicht lesbar ist.
pub fn genannte_werkzeuge(antwort: &str) -> Vec<String> {
    let mut aus = Vec::new();
    let mut rest = antwort;
    while let Some(i) = rest.find('<') {
        let am_zeilenanfang = rest[..i]
            .chars()
            .rev()
            .chain(antwort[..antwort.len() - rest.len()].chars().rev())
            .take_while(|c| *c != '\n')
            .all(char::is_whitespace);
        let ab = &rest[i..];
        rest = &ab[1..];
        if !am_zeilenanfang || aus.len() == MAX_NAMEN {
            continue;
        }
        if let Some(n) = ab.strip_prefix("<function=") {
            aus.push(werkzeugname(n));
        } else if let Some(inhalt) = ab.strip_prefix("<tool_call>") {
            let inhalt = inhalt.trim_start();
            // Die Form mit `<function=` zählt an ihrer eigenen Stelle
            if inhalt.starts_with("<function=") {
                continue;
            }
            let ende = inhalt.find("</tool_call>").unwrap_or(inhalt.len());
            let name = serde_json::from_str::<Value>(inhalt[..ende].trim())
                .ok()
                .and_then(|v| v["name"].as_str().map(werkzeugname));
            aus.push(name.unwrap_or_else(|| "?".to_owned()));
        }
    }
    aus
}

/// Notiz an den Benutzer, wenn nach einem Aufruf als Text keine Bitte mehr folgt.
fn endhinweis(werkzeuge: &[String]) -> String {
    format!(
        "Proxy: the model ended with a tool call written as text ({}). It was NOT executed, and \
         nothing it would have done has happened.",
        werkzeuge.join(", ")
    )
}

/// Die Operation (siehe Modul). Gezählt wird an den eigenen Nachrichten des Zuges.
pub struct TextaufrufOperation<F: FsCheck> {
    bridge: Bridge<F>,
}

impl<F: FsCheck> TextaufrufOperation<F> {
    pub fn new(bridge: Bridge<F>) -> Self {
        TextaufrufOperation { bridge }
    }
}

/// Hält den Fund je Nachricht einmal fest; `false`: Er stand schon da. Dieselbe Nachricht ist es nur,
/// wenn seitdem kein Modellaufruf dazukam: Nicht jeder Server vergibt je Antwort eine eigene Kennung.
/// Ohne verknüpften Task gibt es kein Protokoll.
fn festhalten<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
    mut fund: Value,
) -> Result<bool, String> {
    let Some(sitzung) = bridge.innen.sitzung(session_id) else {
        return Ok(true);
    };
    let letzter_aufruf =
        crate::kontext::ereignisse(bridge, &sitzung.task_id, crate::modell::EREIGNIS_AUFRUF)?
            .last()
            .map(|(seq, _)| *seq);
    let schon = crate::kontext::ereignisse(bridge, &sitzung.task_id, EREIGNIS_TEXTAUFRUF)?
        .iter()
        .any(|(seq, p)| {
            letzter_aufruf.is_none_or(|l| *seq > l)
                && p["nachricht"] == fund["nachricht"]
                && p["goose"]["session_id"] == session_id
        });
    if schon {
        return Ok(false);
    }
    fund["goose"] = json!({ "session_id": session_id });
    crate::kontext::aufzeichnen(bridge, &sitzung.task_id, EREIGNIS_TEXTAUFRUF, &fund)?;
    Ok(true)
}

#[async_trait]
impl<F: FsCheck + Send + Sync + 'static> Operation<Session, GooseEffect>
    for TextaufrufOperation<F>
{
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(
        &self,
        session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<GooseEffect>> {
        let nachrichten = messages_since_kickoff(conversation)?;
        let zugende = ends_turn(nachrichten);
        if !zugende && last_effective_role(nachrichten)? != EffectiveRole::Tool {
            return not_applicable();
        }
        let Some(letzte) = nachrichten
            .iter()
            .rfind(|m| effective_role(m) == EffectiveRole::Assistant)
        else {
            return not_applicable();
        };
        let text = letzte.as_concat_text();
        let am_ende = zugende && endet_mit_textaufruf(&text);
        let mut werkzeuge = genannte_werkzeuge(&text);
        if werkzeuge.is_empty() {
            if !am_ende {
                return not_applicable();
            }
            werkzeuge.push("?".to_owned());
        }
        let bisher = nachrichten
            .iter()
            .filter(|m| m.metadata.operation_note(NAME, NOTIZ_BITTE).is_some())
            .count();
        let bitte = if am_ende && bisher < MAX_BITTEN {
            bisher + 1
        } else {
            0
        };
        let fund = json!({
            "nachricht": crate::kontext::kennung(letzte),
            "werkzeuge": werkzeuge,
            "am_ende": am_ende,
            "zugende": zugende,
            "bitte": bitte,
        });
        // Der Event Store blockiert: eigener Thread
        let neu = tokio::task::spawn_blocking({
            let bridge = self.bridge.clone();
            let id = session.id.clone();
            move || festhalten(&bridge, &id, fund)
        })
        .await?
        .map_err(|e| anyhow!("tool call written as text not recorded: {e}"))?;
        if bitte == 0 {
            if zugende && neu {
                emit.message(notiz(endhinweis(&werkzeuge)));
            }
            return not_applicable();
        }
        let mut nachricht = Message::user()
            .with_text(format!("{PRAEFIX} {BITTE}"))
            .agent_only();
        self.set_message_meta(&mut nachricht, NOTIZ_BITTE, json!(bitte));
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

    /// Genannte Werkzeuge: nur Aufrufe am Zeilenanfang, beide Schreibweisen, Namen gesäubert.
    #[test]
    fn nennt_die_werkzeuge() {
        for (t, erwartet) in [
            (
                "Let me look.\n\n<function=tree>\n<parameter=path>\nsrc\n</parameter>\n</function>",
                &["tree"][..],
            ),
            (
                "<tool_call>\n{\"name\": \"build\", \"arguments\": {}}\n</tool_call>\n\
                 <tool_call>\n<function=edit>\n</function>\n</tool_call>",
                &["build", "edit"],
            ),
            ("<tool_call>\n{kaputt\n</tool_call>", &["?"]),
            ("<tool_call>", &["?"]),
            ("  <function=wr\u{1b}[2Jite>", &["wr"]),
            ("<function=>\n</function>", &["?"]),
            (
                "<function=tree>\n</function>\nThis call was not needed.",
                &["tree"],
            ),
            ("The parser reads <function=name> from the text.", &[]),
            ("I replaced the tag `<tool_call>` in the template.", &[]),
            ("a < b und ä<c", &[]),
            ("", &[]),
        ] {
            assert_eq!(genannte_werkzeuge(t), erwartet, "{t:?}");
        }
        assert_eq!(
            genannte_werkzeuge(&"<function=x>\n".repeat(20)).len(),
            MAX_NAMEN
        );
    }
}
