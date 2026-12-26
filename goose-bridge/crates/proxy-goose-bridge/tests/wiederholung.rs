//! MA-07: derselbe Aufruf mit demselben Fehler ([`proxy_goose_bridge::wiederholung`]). Ohne Modell:
//! erst die Zählung an Gesprächen, dann ein ganzer Zug mit Goose und Skript-Server.

mod gemeinsam;

use gemeinsam::pruefaufbau::schreiben;
use gemeinsam::schichthilfe;
use gemeinsam::skriptserver::Chat;
use gemeinsam::torlauf::notiz;
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::{aufbau, Aufbau};
use goose::agents::state_machine::{
    ConversationEffect, Emitter, GooseEffect, Operation, OperationResult, RunStatus,
};
use goose::agents::tool_execution::DECLINED_RESPONSE;
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_goose_bridge::aenderungen::EREIGNIS_GEAENDERT;
use proxy_goose_bridge::hinweis;
use proxy_goose_bridge::textaufruf::PRAEFIX;
use proxy_goose_bridge::wiederholung::{
    wiederholung, WiederholungOperation, ENDE_BEI, EREIGNIS_WIEDERHOLT, HINWEIS_AB,
};
use proxy_policy::fs::FakeFs;
use proxy_tasks::TaskState;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock, ErrorCode, ErrorData};
use serde_json::{json, Map, Value};

const FEHLER: &str = "No match found for the specified text.\nFirst lines of the file: ...";

/// Aufruf und Antwort als zwei Nachrichten.
fn runde(id: usize, name: &str, args: Value, antwort: Result<&str, &str>) -> [Message; 2] {
    let id = format!("r{id}");
    let args: Map<String, Value> = serde_json::from_value(args).expect("Objekt");
    let r = match antwort {
        Ok(t) => CallToolResult::success(vec![ContentBlock::text(t)]),
        Err(t) => CallToolResult::error(vec![ContentBlock::text(t)]),
    };
    [
        Message::assistant().with_tool_request(
            id.as_str(),
            Ok(CallToolRequestParams::new(name.to_owned()).with_arguments(args)),
        ),
        Message::user().with_tool_response(id.as_str(), Ok(r)),
    ]
}

fn edit(id: usize) -> [Message; 2] {
    let args = json!({ "path": "src/a.c", "before": "int x", "after": "int y" });
    runde(id, "edit", args, Err(FEHLER))
}

fn auftrag() -> Vec<Message> {
    vec![Message::user().with_text("Auftrag")]
}

fn zahl(n: &[Message]) -> usize {
    wiederholung(n).map_or(0, |w| w.zahl)
}

async fn lauf(a: &Aufbau, nachrichten: &[Message]) -> Option<(RunStatus, Message)> {
    let conv = Conversation::new_unvalidated(nachrichten.to_vec());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
    let session = Session {
        id: "s1".into(),
        ..Session::default()
    };
    let r = WiederholungOperation::new(a.bridge.clone())
        .run(&session, &conv, &emit)
        .await
        .expect("run");
    let OperationResult::Applied(r) = r else {
        return None;
    };
    match r.effects.into_iter().next() {
        Some(GooseEffect::Conversation(ConversationEffect::AppendMessage(m))) => {
            Some((r.status, m))
        }
        _ => panic!("AppendMessage erwartet"),
    }
}

fn ereignisse(a: &Aufbau) -> Vec<Value> {
    a.bridge
        .mit_ablage(|x| {
            x.tm()
                .store()
                .task_events("t1")
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == EREIGNIS_WIEDERHOLT)
                .map(|e| e.payload_value().expect("payload"))
                .collect()
        })
        .expect("ablage")
}

/// K1 F02-1 (fünfmal dasselbe `edit`): ab dem dritten Mal eine andere Rückmeldung, beim fünften endet
/// der Zug sichtbar; der Task bleibt offen.
#[tokio::test]
async fn gleiches_edit_endet_nach_fuenf_mal() {
    let a = aufbau(FakeFs::default());
    let mut n = auftrag();
    for i in 1..=ENDE_BEI {
        n.extend(edit(i));
        let r = lauf(&a, &n).await;
        if i < HINWEIS_AB {
            assert!(r.is_none(), "{i}: {r:?}");
            continue;
        }
        let (status, m) = r.expect("Rückmeldung");
        if i < ENDE_BEI {
            assert_eq!(status, RunStatus::Continuing);
            assert!(m.is_agent_visible() && !m.is_user_visible());
            let t = m.as_concat_text();
            assert!(t.starts_with(PRAEFIX), "{t}");
            assert!(t.contains(&format!("the same edit call {i} times")), "{t}");
            assert!(t.contains("proxy_index__read"), "{t}");
            let noch = if i + 1 == ENDE_BEI {
                "once more"
            } else {
                "2 more times"
            };
            assert!(
                t.contains(&format!("if this call fails {noch} the same way")),
                "{t}"
            );
            n.push(m);
        } else {
            assert_eq!(status, RunStatus::Yielded);
            assert!(m.is_user_visible() && !m.is_agent_visible());
            assert_eq!(
                notiz(&m),
                "Proxy: the model made the same edit call 5 times and got the same error each time \
                 (No match found for the specified text.). The turn ends; the task stays open."
            );
        }
    }
    let e = ereignisse(&a);
    let enden: Vec<&Value> = e.iter().map(|e| &e["ende"]).collect();
    assert_eq!(enden, [&json!(false), &json!(false), &json!(true)]);
    assert_eq!(
        e[2],
        json!({ "werkzeug": "edit", "pfad": "src/a.c", "zahl": 5, "ende": true,
                "fehler": "No match found for the specified text.",
                "goose": { "session_id": "s1", "tool_request_id": "r5" }, "by": { "type": "system" } })
    );
    let z = a.bridge.mit_ablage(|x| x.tm().get("t1").expect("t1").state);
    assert_eq!(z, Some(TaskState::Running));
}

/// Eine gelungene Änderung beginnt neu, eine gescheiterte und ein gelungenes Lesen nicht.
#[test]
fn nur_eine_gelungene_aenderung_beginnt_neu() {
    let schreiben = |id, r| runde(id, "write", json!({ "path": "src/b.c", "content": "x" }), r);
    let mut n = auftrag();
    n.extend(edit(1));
    n.extend(edit(2));
    n.extend(runde(3, "tree", json!({ "path": "." }), Ok("src/")));
    assert_eq!(zahl(&n), 0, "die letzte Antwort war kein Fehler");
    n.extend(schreiben(4, Err("disk full")));
    n.extend(edit(5));
    assert_eq!(zahl(&n), 3);
    n.extend(schreiben(6, Ok("Wrote")));
    n.extend(edit(7));
    assert_eq!(zahl(&n), 1);
}

/// Gleich heißt: Werkzeug, Argumente und Fehler. Die Reihenfolge der Argumente zählt nicht.
#[test]
fn was_gleich_heisst() {
    let mut n = auftrag();
    n.extend(runde(
        1,
        "edit",
        json!({ "path": "a", "before": "b" }),
        Err("x"),
    ));
    n.extend(runde(
        2,
        "edit",
        json!({ "before": "b", "path": "a" }),
        Err("x"),
    ));
    assert_eq!(zahl(&n), 2);
    for (i, (name, args, fehler)) in [
        ("edit", json!({ "path": "a", "before": "c" }), "x"),
        ("edit", json!({ "path": "a", "before": "b" }), "y"),
        ("write", json!({ "path": "a", "before": "b" }), "x"),
    ]
    .into_iter()
    .enumerate()
    {
        n.extend(runde(10 + i, name, args, Err(fehler)));
        assert_eq!(zahl(&n), 1, "{name} {fehler}");
    }
    // auch abwechselnd: A B A B A
    n.extend(runde(
        20,
        "edit",
        json!({ "path": "a", "before": "b" }),
        Err("x"),
    ));
    assert_eq!(zahl(&n), 3);
    // ein neuer Auftrag des Menschen beginnt neu
    n.push(Message::assistant().with_text("Offen."));
    n.push(Message::user().with_text("Weiter"));
    n.extend(runde(
        21,
        "edit",
        json!({ "path": "a", "before": "b" }),
        Err("x"),
    ));
    let ab = n.len() - 3;
    assert_eq!(zahl(&n[ab..]), 1);
}

/// Mehrere gleiche Aufrufe in einer Nachricht zählen einmal; nicht lesbare Aufrufe zählen mit ihrer
/// Fehlermeldung.
#[test]
fn je_nachricht_einmal_und_kaputte_argumente() {
    let kaputt = || ErrorData::new(ErrorCode::INVALID_PARAMS, "invalid JSON", None);
    let mut n = auftrag();
    for r in 0..3 {
        let mut anfrage = Message::assistant();
        let mut antwort = Message::user();
        for i in 0..4 {
            let id = format!("k{r}-{i}");
            anfrage = anfrage.with_tool_request(id.as_str(), Err(kaputt()));
            antwort = antwort.with_tool_response(id.as_str(), Err(kaputt()));
        }
        n.extend([anfrage, antwort]);
        assert_eq!(zahl(&n), r + 1);
    }
    let w = wiederholung(&n).expect("gezählt");
    assert_eq!(
        (w.werkzeug.as_str(), w.fehler.as_str()),
        ("?", "invalid JSON")
    );
}

/// Ein gesperrtes Werkzeug: zweimal der gewohnte Hinweis, danach die andere Rückmeldung.
#[tokio::test]
async fn abgelehnte_aufrufe_zuerst_mit_hinweis() {
    let a = aufbau(FakeFs::default());
    let mut n = auftrag();
    for i in 1..=HINWEIS_AB {
        n.extend(runde(
            i,
            "shell",
            json!({ "command": "ls" }),
            Err(DECLINED_RESPONSE),
        ));
        let (_, m) = lauf(&a, &n).await.expect("Nachricht");
        let t = m.as_concat_text();
        if i < HINWEIS_AB {
            assert!(t.starts_with(hinweis::PRAEFIX), "{t}");
        } else {
            assert!(t.starts_with(PRAEFIX) && t.contains("another tool"), "{t}");
        }
        n.push(m);
    }
}

/// Ein ganzer Zug mit Goose: fünf gleiche Fehler von `edit`, der Zug endet mit einer Notiz, das
/// Modell wird kein sechstes Mal gefragt. Vorher geänderte Dateien stehen als nicht geprüft im
/// Ergebnis und im Event Store.
#[test]
fn ganzer_zug_endet_sichtbar() {
    let _n = nacheinander();
    let (_rt, server, a) = schichthilfe::aufbau();
    let mut r = std::fs::read_to_string(&a.regeln).expect("regeln");
    r.push_str(
        "\n[[rule]]\nid = \"werkzeug-edit\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"edit\"]\n",
    );
    std::fs::write(&a.regeln, r).expect("regeln");
    schreiben(&a.proj, "src/c.c", "int c(void){return 3;}\n");
    let ruf = |name: &str, args: Value| Chat {
        werkzeug: Some((name.to_owned(), args)),
        ..Chat::default()
    };
    let mut folge = vec![ruf(
        "write",
        json!({ "path": "src/d.c", "content": "int d(void){return 4;}\n" }),
    )];
    folge.extend((0..7).map(|_| {
        ruf(
            "edit",
            json!({ "path": "src/c.c", "before": "gibt es nicht", "after": "x" }),
        )
    }));
    let (e, anfragen) = schichthilfe::zug(&a, &server, folge, None, false);
    assert_eq!(anfragen.len(), 1 + ENDE_BEI, "{e:#}");
    let letzte = anfragen.last().expect("Anfrage").to_string();
    assert!(letzte.contains("fails once more the same way"), "{letzte}");
    let notizen: Vec<&str> = e["notizen"]
        .as_array()
        .expect("notizen")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        notizen
            .iter()
            .any(|n| n.contains("the same edit call 5 times")),
        "{notizen:?}"
    );
    assert!(
        notizen.contains(
            &"Proxy: this task has no check plan; changed, NOT built and NOT tested: src/d.c."
        ),
        "{notizen:?}"
    );
    assert_eq!(e["nicht_geprueft"], json!(["src/d.c"]));
    assert_eq!(e["zustand"], "RUNNING");
    assert_eq!(a.ereignisse(EREIGNIS_WIEDERHOLT).len(), 3);
    assert_eq!(a.ereignisse(EREIGNIS_GEAENDERT).len(), 1);
}
