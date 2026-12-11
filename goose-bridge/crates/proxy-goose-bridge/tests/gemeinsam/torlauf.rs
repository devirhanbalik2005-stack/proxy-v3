//! Stop-Gate in Tests ausführen (V-5, V-6): Zugende, Runde, Ausgang, Event Store des Task `t1`.

use goose::agents::state_machine::{
    ConversationEffect, Emitter, GooseEffect, Operation, OperationResult, RunStatus,
};
use goose::agents::AgentEvent;
use goose::conversation::message::{Message, MessageContent};
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_goose_bridge::pruefung::TOR_PRAEFIX;
use proxy_goose_bridge::stopgate::{StopGate, NAME, NOTIZ_ANGEHALTEN};
use proxy_policy::fs::FsCheck;
use proxy_sandbox::prueflauf;
use proxy_tasks::{Evidence, TaskState};
use serde_json::Value;

use super::pruefaufbau::Aufbau;

/// Ausgang einer Runde des Gate.
#[derive(Debug)]
pub enum Ausgang {
    /// Das Gate greift nicht.
    Nicht,
    /// Zug geht weiter: Nachricht an das Modell, Hinweis an den Benutzer.
    Weiter { text: String, hinweis: String },
    /// Zug endet mit dieser Notiz an den Benutzer.
    Ende(String),
}

pub fn notiz(m: &Message) -> String {
    m.content
        .iter()
        .filter_map(|c| match c {
            MessageContent::SystemNotification(n) => Some(n.msg.clone()),
            _ => None,
        })
        .collect()
}

pub fn zugende() -> Vec<Message> {
    vec![
        Message::user().with_text("Fix the build of the library"),
        Message::assistant().with_text("I fixed the code. Done."),
    ]
}

pub async fn runde_mit<F: FsCheck + Send + Sync + 'static>(
    a: &Aufbau<F>,
    nachrichten: Vec<Message>,
) -> Ausgang {
    let conv = Conversation::new_unvalidated(nachrichten);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
    let session = Session {
        id: a.sitzung.clone(),
        ..Session::default()
    };
    let r = StopGate::new(a.bridge.clone())
        .run(&session, &conv, &emit)
        .await
        .expect("run");
    let mut gesendet = Vec::new();
    while let Ok(e) = rx.try_recv() {
        if let AgentEvent::Message(m) = e {
            gesendet.push(m);
        }
    }
    let OperationResult::Applied(schritt) = r else {
        assert!(gesendet.is_empty());
        return Ausgang::Nicht;
    };
    let mut effekte = schritt.effects.into_iter();
    let Some(GooseEffect::Conversation(ConversationEffect::AppendMessage(m))) = effekte.next()
    else {
        panic!("eine Nachricht erwartet");
    };
    assert!(effekte.next().is_none(), "genau ein Effekt");
    // Der Benutzer sieht immer eine Notiz.
    assert_eq!(gesendet.len(), 1);
    let gezeigt = notiz(&gesendet[0]);
    assert!(gesendet[0].is_user_visible() && !gesendet[0].is_agent_visible());
    match schritt.status {
        RunStatus::Continuing => {
            // nur für das Modell, mit Notiz der Operation
            assert!(!m.is_user_visible() && m.is_agent_visible());
            assert!(m.metadata.operation_note(NAME, NOTIZ_ANGEHALTEN).is_some());
            Ausgang::Weiter {
                text: m.as_concat_text(),
                hinweis: gezeigt,
            }
        }
        RunStatus::Yielded => {
            assert_eq!(notiz(&m), gezeigt, "die Notiz bleibt im Gespräch");
            Ausgang::Ende(gezeigt)
        }
        RunStatus::Cancelled => panic!("unerwartet abgebrochen"),
    }
}

pub async fn runde<F: FsCheck + Send + Sync + 'static>(a: &Aufbau<F>) -> Ausgang {
    runde_mit(a, zugende()).await
}

pub fn weiter(x: Ausgang) -> String {
    match x {
        Ausgang::Weiter { text, hinweis } => {
            assert!(text.starts_with(TOR_PRAEFIX), "{text}");
            assert!(hinweis.contains("the turn continues"), "{hinweis}");
            text
        }
        x => panic!("Weiter erwartet: {x:?}"),
    }
}

pub fn ende(x: Ausgang) -> String {
    match x {
        Ausgang::Ende(t) => t,
        x => panic!("Ende erwartet: {x:?}"),
    }
}

pub fn ereignisse<F: FsCheck + Send + Sync + 'static>(a: &Aufbau<F>, art: &str) -> Vec<Value> {
    a.tm(|tm| {
        tm.store()
            .task_events("t1")
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == art)
            .map(|e| serde_json::from_str(&e.payload).expect("json"))
            .collect()
    })
}

pub fn zustand<F: FsCheck + Send + Sync + 'static>(a: &Aufbau<F>) -> TaskState {
    a.tm(|tm| tm.get("t1").expect("t1").state)
}

/// Nachweis des Übergangs nach `NOT_VERIFIED`.
pub fn nachweis_not_verified<F: FsCheck + Send + Sync + 'static>(a: &Aufbau<F>) -> Evidence {
    let p = a.tm(|tm| {
        tm.store()
            .task_events("t1")
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "task.transition")
            .map(|e| serde_json::from_str::<Value>(&e.payload).expect("json"))
            .rfind(|p| p["to"] == "NOT_VERIFIED")
            .expect("Übergang nach NOT_VERIFIED")
    });
    let mut v: Vec<Evidence> = serde_json::from_value(p["input"]["evidence"].clone()).expect("ev");
    assert_eq!(v.len(), 1);
    v.remove(0)
}

pub fn stand_von<F: FsCheck + Send + Sync + 'static>(a: &Aufbau<F>, kind: &str) -> String {
    a.tm(|tm| {
        prueflauf::kettenlaeufe(tm, "t1")
            .expect("laeufe")
            .into_iter()
            .find(|l| l.task.id == kind)
            .expect("Lauf")
            .dateistand
    })
}
