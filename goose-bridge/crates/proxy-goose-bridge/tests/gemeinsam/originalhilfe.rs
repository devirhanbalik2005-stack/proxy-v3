//! Hilfen für die Tests der ursprünglichen Nachrichten (AP 4.K-e, `proxy_goose_bridge::originale`):
//! was das Modell nach einer Verdichtung sieht, und Nachrichten eines Zuges wie in `goose_zug`.

use std::path::Path;

use goose::conversation::message::Message;
use goose::session::SessionManager;
use proxy_goose_bridge::originale::Zugnachricht;
use proxy_goose_bridge::zug::{Zugart, EREIGNIS_ZUG};
use proxy_goose_bridge::Bridge;
use proxy_policy::fs::FakeFs;
use proxy_tasks::Principal;
use rmcp::model::Role;
use serde_json::{json, Value};

/// Alle Zeilen der Benutzerrolle in einer Anfrage, in ihrer Reihenfolge. Goose verbindet
/// aufeinanderfolgende Nachrichten mit einem Zeilenumbruch; eine einzeilige Nachricht ist deshalb
/// genau eine Zeile. In einer Schicht beginnt jede Datenzeile mit `| `, dort zählt sie nicht.
pub fn textzeilen(anfrage: &Value) -> Vec<String> {
    anfrage["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "user")
        .flat_map(|m| match &m["content"] {
            Value::String(t) => t.lines().map(str::to_owned).collect(),
            Value::Array(teile) => teile
                .iter()
                .filter_map(|t| t["text"].as_str())
                .flat_map(str::lines)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect()
}

/// Stellen der Zeilen, für die `f` gilt.
pub fn stellen(zeilen: &[String], f: impl Fn(&str) -> bool) -> Vec<usize> {
    (0..zeilen.len()).filter(|&i| f(&zeilen[i])).collect()
}

/// Das gespeicherte Gespräch einer Goose-Sitzung.
pub fn gespraech(goose_wurzel: &Path, session_id: &str) -> Vec<Message> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Laufzeit")
        .block_on(SessionManager::new(goose_wurzel.join("data")).get_session(session_id, true))
        .expect("Sitzung")
        .conversation
        .map(|c| c.messages().clone())
        .unwrap_or_default()
}

/// Was das Modell nach der letzten Zusammenfassung in der Benutzerrolle sieht: Text je Nachricht,
/// ohne Zugkontext von Goose und ohne Werkzeugantworten.
pub fn nach_zusammenfassung(nachrichten: &[Message]) -> Vec<String> {
    let ab = nachrichten
        .iter()
        .rposition(|m| m.is_compaction_summary() && m.is_agent_visible())
        .map_or(0, |i| i + 1);
    nachrichten[ab..]
        .iter()
        .filter(|m| {
            m.is_agent_visible()
                && m.role == Role::User
                && !m.is_turn_context()
                && !m.is_tool_response()
        })
        .map(Message::as_concat_text)
        .collect()
}

/// Beginn eines Zuges der Sitzung `s1` am Task `t1` wie in `goose_zug`: Nachricht mit ID und Notiz,
/// Ereignis `goose.zug` mit ihrem Hash.
pub fn begonnen(bridge: &Bridge<FakeFs>, art: Zugart, text: &str) -> (Zugnachricht, Message) {
    let (z, m) = Zugnachricht::neu(art, text);
    bridge
        .mit_ablage(|a| {
            a.tm()
                .record_goose(
                    "t1",
                    EREIGNIS_ZUG,
                    json!({ "phase": "beginn", "session_id": "s1", "zugart": art.als_str(),
                            "stufe": "S2", "nachricht": z.als_json() }),
                    &Principal::System,
                )
                .expect("record");
        })
        .expect("ablage");
    (z, m)
}
