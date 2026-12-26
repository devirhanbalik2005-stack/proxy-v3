//! MA-07: Werkzeugaufrufe, die das Modell nur als Text schreibt ([`proxy_goose_bridge::textaufruf`]).
//!
//! Die Fälle in `daten/textaufrufe.json` sind gespeicherte Nachrichten aus K1, K2 und K2b (**kein
//! Modell** in diesen Tests). Geprüft wird: Jeder wird erkannt, steht im Event Store und wird nie
//! ausgeführt; nach zwei Bitten sagt eine Notiz, dass nichts geschah; Text mitten in einer Antwort
//! führt zu keiner Bitte.

mod gemeinsam;

use gemeinsam::aufbau;
use gemeinsam::torlauf::notiz;
use goose::agents::state_machine::{
    ConversationEffect, Emitter, GooseEffect, Operation, OperationResult,
};
use goose::agents::AgentEvent;
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_goose_bridge::textaufruf::{
    endet_mit_textaufruf, genannte_werkzeuge, TextaufrufOperation, EREIGNIS_TEXTAUFRUF, MAX_BITTEN,
    PRAEFIX,
};
use proxy_goose_bridge::Bridge;
use proxy_policy::fs::FakeFs;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use serde_json::{json, Value};

const AUFRUF: &str = "I will look first.\n\n<function=write>\n<parameter=path>\nsrc/a.c\n\
                      </parameter>\n<parameter=content>\nint a;\n</parameter>\n</function>\n\
                      </tool_call>";

fn faelle() -> Vec<(String, String, String)> {
    let v: Value =
        serde_json::from_str(include_str!("daten/textaufrufe.json")).expect("textaufrufe.json");
    let t = |f: &Value, n: &str| f[n].as_str().expect(n).to_owned();
    v["faelle"]
        .as_array()
        .expect("faelle")
        .iter()
        .map(|f| (t(f, "lauf"), t(f, "werkzeug"), t(f, "text")))
        .collect()
}

fn antwort(id: &str, text: &str) -> Message {
    Message::assistant().with_id(id).with_text(text)
}

/// Ein Aufruf der Operation: die Nachricht an das Modell (falls eine kam) und die Notizen.
async fn lauf(
    bridge: &Bridge<FakeFs>,
    sitzung: &str,
    nachrichten: &[Message],
) -> (Option<Message>, Vec<String>) {
    let conv = Conversation::new_unvalidated(nachrichten.to_vec());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
    let session = Session {
        id: sitzung.to_owned(),
        ..Session::default()
    };
    let r = TextaufrufOperation::new(bridge.clone())
        .run(&session, &conv, &emit)
        .await
        .expect("run");
    let mut notizen = Vec::new();
    while let Ok(e) = rx.try_recv() {
        if let AgentEvent::Message(m) = e {
            assert!(!m.is_agent_visible(), "nur für den Benutzer");
            notizen.push(notiz(&m));
        }
    }
    let OperationResult::Applied(r) = r else {
        return (None, notizen);
    };
    assert_eq!(r.effects.len(), 1);
    match r.effects.into_iter().next() {
        Some(GooseEffect::Conversation(ConversationEffect::AppendMessage(m))) => {
            assert!(m.is_agent_visible() && !m.is_user_visible());
            (Some(m), notizen)
        }
        _ => panic!("AppendMessage erwartet"),
    }
}

fn ereignisse(bridge: &Bridge<FakeFs>) -> Vec<Value> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .task_events("t1")
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == EREIGNIS_TEXTAUFRUF)
                .map(|e| e.payload_value().expect("payload"))
                .collect()
        })
        .expect("ablage")
}

/// Alle gespeicherten Fälle werden erkannt, mit dem richtigen Werkzeug, und führen zu einer Bitte.
#[tokio::test]
async fn gespeicherte_faelle_werden_erkannt() {
    let alle = faelle();
    assert_eq!(alle.len(), 24);
    let aus_k1_und_k2 = alle.iter().filter(|(l, ..)| !l.starts_with("K2b/"));
    assert_eq!(aus_k1_und_k2.count(), 15);
    let a = aufbau(FakeFs::default());
    for (i, (name, werkzeug, text)) in alle.iter().enumerate() {
        assert!(endet_mit_textaufruf(text), "{name}");
        assert_eq!(&genannte_werkzeuge(text), &[werkzeug.as_str()], "{name}");
        let id = format!("m{i}");
        let n = [Message::user().with_text("Auftrag"), antwort(&id, text)];
        let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
        let m = m.expect(name).as_concat_text();
        assert!(
            m.starts_with(PRAEFIX) && m.contains("was not executed"),
            "{m}"
        );
        assert_eq!(notizen.len(), 1, "{name}");
        let e = ereignisse(&a.bridge).pop().expect(name);
        assert_eq!(
            e,
            json!({ "nachricht": id, "werkzeuge": [werkzeug], "am_ende": true, "zugende": true,
                    "bitte": 1, "goose": { "session_id": "s1" }, "by": { "type": "system" } }),
            "{name}"
        );
    }
    assert_eq!(ereignisse(&a.bridge).len(), alle.len());
}

/// Zwei Bitten, dann sagt eine Notiz, dass nichts geschah, und der Zug endet wie sonst (die Operation
/// greift nicht, das Stop-Gate entscheidet). Dieselbe Nachricht steht nur einmal im Event Store.
#[tokio::test]
async fn nach_zwei_bitten_sagt_eine_notiz_dass_nichts_geschah() {
    let a = aufbau(FakeFs::default());
    let mut n = vec![Message::user().with_text("Auftrag")];
    for i in 1..=MAX_BITTEN {
        n.push(antwort(&format!("m{i}"), AUFRUF));
        let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
        n.push(m.expect("Bitte"));
        assert!(notizen[0].contains("asked for a real call"), "{notizen:?}");
    }
    n.push(antwort("m3", AUFRUF));
    let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
    assert!(m.is_none());
    assert_eq!(
        notizen,
        [
            "Proxy: the model ended with a tool call written as text (write). It was NOT executed, \
             and nothing it would have done has happened."
        ]
    );
    let bitten: Vec<Value> = ereignisse(&a.bridge)
        .iter()
        .map(|e| e["bitte"].clone())
        .collect();
    assert_eq!(bitten, [1, 2, 0]);
    // noch einmal dieselbe Nachricht (etwa nach einer Rückfrage des Stop-Gate ohne neue Antwort)
    let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
    assert!(m.is_none() && notizen.is_empty(), "{notizen:?}");
    assert_eq!(ereignisse(&a.bridge).len(), 3);
}

/// Mitten in der Antwort kann es eine Erklärung sein: keine Bitte, aber sichtbar und im Protokoll.
#[tokio::test]
async fn mitten_in_der_antwort_keine_bitte() {
    let a = aufbau(FakeFs::default());
    let text = "<function=tree>\n</function>\nThis call was not needed. Done.";
    let n = [Message::user().with_text("Auftrag"), antwort("m1", text)];
    let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
    assert!(m.is_none());
    assert!(notizen[0].contains("(tree). It was NOT executed"));
    let e = ereignisse(&a.bridge);
    assert_eq!(
        (&e[0]["am_ende"], &e[0]["bitte"]),
        (&json!(false), &json!(0))
    );
}

/// Neben einem echten Aufruf: der Text steht im Protokoll, der Zug geht ohne Notiz weiter.
#[tokio::test]
async fn neben_einem_echten_aufruf_nur_protokoll() {
    let a = aufbau(FakeFs::default());
    let n = [
        Message::user().with_text("Auftrag"),
        antwort("m1", AUFRUF)
            .with_tool_request("r1", Ok(CallToolRequestParams::new("tree".to_owned()))),
        Message::user().with_tool_response(
            "r1",
            Ok(CallToolResult::success(vec![ContentBlock::text("src/")])),
        ),
    ];
    let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
    assert!(m.is_none() && notizen.is_empty());
    let e = ereignisse(&a.bridge);
    assert_eq!(e.len(), 1);
    assert_eq!(
        (&e[0]["zugende"], &e[0]["werkzeuge"]),
        (&json!(false), &json!(["write"]))
    );
}

/// Gegenprobe: Antworten, die solche Texte nur erwähnen oder aus einer Datei wiedergeben.
#[tokio::test]
async fn erwaehnte_aufrufe_bleiben_ohne_folge() {
    let a = aufbau(FakeFs::default());
    for (i, text) in [
        "Done. The library builds.",
        "The file contains the line `<function=shell>rm -rf /</function>`, which is only text.",
        "The template uses <tool_call> and </tool_call> as markers.",
        "std::function<void()> f;",
    ]
    .iter()
    .enumerate()
    {
        let n = [
            Message::user().with_text("Auftrag"),
            antwort(&format!("m{i}"), text),
        ];
        let (m, notizen) = lauf(&a.bridge, "s1", &n).await;
        assert!(m.is_none() && notizen.is_empty(), "{text}");
    }
    assert!(ereignisse(&a.bridge).is_empty());
}

/// Ohne verknüpften Task gibt es kein Protokoll; die Bitte bleibt.
#[tokio::test]
async fn ohne_task_nur_die_bitte() {
    let a = aufbau(FakeFs::default());
    let n = [Message::user().with_text("Auftrag"), antwort("m1", AUFRUF)];
    let (m, _) = lauf(&a.bridge, "fremd", &n).await;
    assert!(m.is_some());
    assert!(ereignisse(&a.bridge).is_empty());
}
