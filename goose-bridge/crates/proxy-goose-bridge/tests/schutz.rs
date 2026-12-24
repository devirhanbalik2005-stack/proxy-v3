//! AP 4.H, H-V5 (Plan `ap4/AP4_4H_PLAN.md`, IK-1d, D-H6): Schutz gegen wiederholte Verdichtung.
//! Drei Verdichtungen eines Task in Folge ohne neuen Nachweis (Dateistand oder Entscheidung des
//! Stop-Gate) beenden ihn mit `NOT_VERIFIED`, Grund `kontext_erschoepft`; der Zug endet. Zug mit
//! Skript-Server (**kein Modell**, keine Leistungsaussage) und Operation direkt.
//!
//! KF-5.1 drei Verdichtungen ohne Änderung: `NOT_VERIFIED` mit Nachweis; KF-5.2 der Zug endet, kein
//! weiterer Modellaufruf; KF-5.3 zwei: der Task läuft weiter; KF-5.4 der Dateistand ändert sich
//! zwischen den Verdichtungen: der Zähler beginnt neu; KF-5.5 Neustart der Bridge zwischen den
//! Verdichtungen: der Zähler bleibt; KF-5.6 Task schon final: keine weitere Transition.

mod gemeinsam;

use goose::agents::state_machine::{Emitter, GooseEffect, Operation, OperationResult};
use goose::conversation::message::{Message, MessageMetadata};
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_goose_bridge::kontext::{
    ohne_neuen_nachweis, KontextOperation, EREIGNIS_VERDICHTUNG, GRUND_ERSCHOEPFT,
    MAX_VERDICHTUNGEN_OHNE_NACHWEIS, NACHWEIS_KONTEXT,
};
use proxy_goose_bridge::pruefung::EREIGNIS_TOR;
use proxy_policy::fs::FakeFs;
use proxy_tasks::{Principal, TaskState, TransitionInput};
use serde_json::{json, Value};

use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, schreibaufruf, skript, text, ALIAS, UEBER,
    ZUSAMMENFASSUNG,
};
use gemeinsam::{aufbau, bridge_oeffnen};

fn bau_ueber() -> Chat {
    Chat {
        eingabe_tokens: UEBER,
        ..bauaufruf()
    }
}

fn zf(n: usize) -> Chat {
    text(&ZUSAMMENFASSUNG.replace("build passed", &format!("summary {n}")))
}

/// Zug mit der Folge `folge` (Plan freigegeben, Schreiben erlaubt); Ausgabe und Chat-Anfragen.
fn zug(folge: impl FnOnce(&Zugaufbau) -> Vec<Chat>) -> (Zugaufbau, Value, usize) {
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.plan_freigeben("t1", &a.proj);
    a.frueher_geaendert();
    a.schreiben_erlauben();
    server.skript.lock().expect("skript").folge = folge(&a).into();
    let (code, out, err) = a.zug_mit_broker("t1", &a.session, &pfad(&a.proj));
    assert_eq!(code, 0, "{err}\n{out}");
    let n = chat_anfragen(&server).len();
    (a, json_von(&out), n)
}

/// Folgenummern der Ereignisse `art`.
fn folgen(a: &Zugaufbau, art: &str) -> Vec<i64> {
    a.tm(|tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == art)
            .map(|e| e.seq)
            .collect()
    })
}

/// KF-5.1, KF-5.2: drei Verdichtungen, dazwischen nur Bauläufe (kein neuer Dateistand, keine
/// Entscheidung des Stop-Gate): der Task endet `NOT_VERIFIED` mit Nachweis, der Zug endet ohne
/// weiteren Modellaufruf. Im Ende nur Ereignis und die zwei Übergänge, keine Freigabe.
#[test]
fn kf_5_1_und_5_2_drei_verdichtungen_ohne_nachweis() {
    let _n = nacheinander();
    assert_eq!(MAX_VERDICHTUNGEN_OHNE_NACHWEIS, 3);
    let (a, e, anfragen) = zug(|_| {
        vec![
            bau_ueber(),
            zf(1),
            bau_ueber(),
            zf(2),
            bau_ueber(),
            zf(3),
            text("Done."),
        ]
    });
    // KF-5.2: „Done.“ wird nie angefragt
    assert_eq!(anfragen, 6);
    assert_eq!(e["modell_aufrufe"], 6, "{e}");
    assert_eq!(e["zustand"], "NOT_VERIFIED", "{e}");
    assert_eq!(e["abgeschlossen"], false);
    assert_eq!(e["stop_gate"]["ergebnis"], "NOT_VERIFIED", "{e}");
    assert_eq!(e["stop_gate"]["grund"], GRUND_ERSCHOEPFT, "{e}");
    assert!(
        e["notizen"]
            .as_array()
            .expect("notizen")
            .iter()
            .any(|n| n.as_str().unwrap_or_default().contains(GRUND_ERSCHOEPFT)),
        "{e}"
    );
    assert_eq!(a.zustand("t1"), TaskState::NotVerified);
    // KF-5.1: Nachweis mit den Folgenummern der drei Verdichtungen
    let v = folgen(&a, EREIGNIS_VERDICHTUNG);
    assert_eq!(v.len(), 3);
    let referenz = format!(
        "{EREIGNIS_VERDICHTUNG}:{}",
        v.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    );
    let nachweis = json!({ "check": NACHWEIS_KONTEXT, "status": "not_executed",
                           "reference": referenz });
    let tor = a.ereignisse(EREIGNIS_TOR);
    let ende = tor.last().expect("tor");
    assert_eq!(
        ende["nachweis"]["reference"], nachweis["reference"],
        "{ende}"
    );
    assert_eq!(ende["nachweis"]["check"], NACHWEIS_KONTEXT);
    let uebergaenge = a.ereignisse("task.transition");
    let letzte: Vec<(&str, &str)> = uebergaenge
        .iter()
        .rev()
        .take(2)
        .rev()
        .map(|t| {
            (
                t["from"].as_str().unwrap_or(""),
                t["to"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        letzte,
        [("RUNNING", "VALIDATING"), ("VALIDATING", "NOT_VERIFIED")]
    );
    let n = uebergaenge.last().expect("letzter");
    assert_eq!(
        n["input"]["evidence"][0]["reference"], nachweis["reference"],
        "{n}"
    );
    assert!(n["input"]["reason"]
        .as_str()
        .is_some_and(|r| r.starts_with("Context Engine: kontext_erschoepft")));
    // Nach der dritten Verdichtung nur noch Ende und Übergänge, danach das Ende des Zuges
    // (AP 4.J, J-V1: `goose.zug` mit `phase: ende`; kein weiterer Modellaufruf, kein Werkzeug)
    let ab = *v.last().expect("v3");
    let danach: Vec<(String, Value)> = a.tm(|tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|x| x.seq > ab)
            .map(|x| (x.kind.clone(), x.payload_value().expect("payload")))
            .collect()
    });
    let arten: Vec<&str> = danach.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        arten,
        [
            "goose.stop_gate",
            "task.transition",
            "task.transition",
            "goose.zug"
        ]
    );
    assert_eq!(danach[3].1["phase"], "ende", "{}", danach[3].1);
}

/// KF-5.3: zwei Verdichtungen ohne neuen Nachweis: der Task läuft weiter und schließt ab.
#[test]
fn kf_5_3_zwei_verdichtungen_laufen_weiter() {
    let _n = nacheinander();
    let (a, e, _) = zug(|_| {
        vec![
            bau_ueber(),
            zf(1),
            bau_ueber(),
            zf(2),
            text("The library builds. Done."),
        ]
    });
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(folgen(&a, EREIGNIS_VERDICHTUNG).len(), 2);
    assert!(a
        .ereignisse(EREIGNIS_TOR)
        .iter()
        .all(|t| t["grund"] != GRUND_ERSCHOEPFT));
}

/// KF-5.4: zwischen der ersten und zweiten Verdichtung schreibt das Modell eine Datei: drei
/// Verdichtungen, aber nur zwei in Folge ohne neuen Nachweis; der Task schließt ab.
#[test]
fn kf_5_4_neuer_dateistand_beginnt_neu() {
    let _n = nacheinander();
    let (a, e, _) = zug(|a| {
        vec![
            bau_ueber(),
            zf(1),
            schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                UEBER,
            ),
            zf(2),
            bau_ueber(),
            zf(3),
            text("The library builds. Done."),
        ]
    });
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    let v = a.ereignisse(EREIGNIS_VERDICHTUNG);
    assert_eq!(v.len(), 3);
    assert_ne!(v[0]["dateistand"], v[1]["dateistand"]);
    assert_eq!(v[1]["dateistand"], v[2]["dateistand"]);
}

/// Die Folge ohne neuen Nachweis: ein anderer Dateistand oder eine neue Entscheidung des Stop-Gate
/// beendet sie; die letzte Verdichtung zählt immer.
#[test]
fn folge_ohne_neuen_nachweis() {
    let v = |ds: &str, tor: Option<i64>| json!({ "dateistand": ds, "stop_gate": tor.map(|f| json!({ "folge": f, "ergebnis": "FAIL" })) });
    assert!(ohne_neuen_nachweis(&[]).is_empty());
    assert_eq!(ohne_neuen_nachweis(&[(1, v("a", None))]), [1]);
    let alle = [
        (1, v("a", None)),
        (2, v("b", None)),
        (3, v("b", None)),
        (4, v("b", Some(9))),
        (5, v("b", Some(9))),
        (6, v("b", Some(9))),
    ];
    assert_eq!(ohne_neuen_nachweis(&alle), [4, 5, 6]);
    assert_eq!(ohne_neuen_nachweis(&alle[..4]), [4]);
    assert_eq!(ohne_neuen_nachweis(&alle[..3]), [2, 3]);
}

fn zusammenfassung(id: &str) -> Message {
    Message::user()
        .with_id(id)
        .with_text(format!("# Conversation Summary\n\n## Task\n- {id}"))
        .with_metadata(MessageMetadata::agent_only().with_compaction_summary())
}

async fn laufen(op: &KontextOperation<FakeFs>, nachrichten: Vec<Message>) -> bool {
    let conv = Conversation::new_unvalidated(nachrichten);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
    let session = Session {
        id: "s1".to_owned(),
        ..Session::default()
    };
    let r: OperationResult<GooseEffect> = op.run(&session, &conv, &emit).await.expect("run");
    matches!(r, OperationResult::Applied(_))
}

fn zustand(bridge: &proxy_goose_bridge::Bridge<FakeFs>) -> (TaskState, usize) {
    bridge
        .mit_ablage(|a| {
            let tm = a.tm();
            let n = tm
                .store()
                .events()
                .expect("events")
                .iter()
                .filter(|e| e.kind == "task.transition")
                .count();
            (tm.get("t1").expect("t1").state, n)
        })
        .expect("ablage")
}

/// KF-5.5: zwei Verdichtungen, Neustart der Bridge, die dritte beendet den Task (Zähler im Event
/// Store). Eine vierte danach: keine weitere Transition, kein Fehler (das Ende selbst ist eine neue
/// Entscheidung des Stop-Gate, die Folge beginnt neu).
#[test]
fn kf_5_5_und_5_6_neustart_und_finaler_task() {
    let rt = laufzeit();
    let auf = aufbau(FakeFs::default());
    rt.block_on(async {
        let op = KontextOperation::new(auf.bridge.clone());
        assert!(!laufen(&op, vec![zusammenfassung("z1")]).await);
        assert!(!laufen(&op, vec![zusammenfassung("z2")]).await);
    });
    let (z, vorher) = zustand(&auf.bridge);
    assert_eq!(z, TaskState::Running);
    drop(auf.bridge);
    let bridge = bridge_oeffnen(auf.ordner.path(), FakeFs::default());
    bridge
        .sitzung_anmelden("s1", gemeinsam::sitzung("t1"))
        .expect("anmelden");
    rt.block_on(async {
        let op = KontextOperation::new(bridge.clone());
        // Der Zug endet (Hinweis an den Benutzer)
        assert!(laufen(&op, vec![zusammenfassung("z3")]).await);
    });
    let (z, nachher) = zustand(&bridge);
    assert_eq!(z, TaskState::NotVerified);
    assert_eq!(nachher, vorher + 2);
    rt.block_on(async {
        let op = KontextOperation::new(bridge.clone());
        assert!(!laufen(&op, vec![zusammenfassung("z4")]).await);
    });
    assert_eq!(zustand(&bridge), (TaskState::NotVerified, nachher));
}

/// KF-5.6: Der Task wurde nach zwei Verdichtungen von außen beendet (ein Mensch, ohne Ereignis des
/// Stop-Gate): die dritte Verdichtung ohne neuen Nachweis ändert nichts, kein Fehler.
#[test]
fn kf_5_6_task_schon_final() {
    let rt = laufzeit();
    let auf = aufbau(FakeFs::default());
    rt.block_on(async {
        let op = KontextOperation::new(auf.bridge.clone());
        assert!(!laufen(&op, vec![zusammenfassung("z1")]).await);
        assert!(!laufen(&op, vec![zusammenfassung("z2")]).await);
    });
    auf.bridge
        .mit_ablage(|a| {
            for s in [TaskState::Validating, TaskState::NotVerified] {
                a.tm()
                    .transition(
                        "t1",
                        s,
                        TransitionInput {
                            reason: "von außen beendet".into(),
                            ..Default::default()
                        },
                        &Principal::User("mensch".into()),
                    )
                    .expect("transition");
            }
        })
        .expect("ablage");
    let vorher = zustand(&auf.bridge);
    assert_eq!(vorher.0, TaskState::NotVerified);
    rt.block_on(async {
        let op = KontextOperation::new(auf.bridge.clone());
        assert!(!laufen(&op, vec![zusammenfassung("z3")]).await);
    });
    assert_eq!(zustand(&auf.bridge), vorher);
    let v = auf
        .bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .events()
                .expect("events")
                .iter()
                .filter(|e| e.kind == EREIGNIS_VERDICHTUNG || e.kind == EREIGNIS_TOR)
                .map(|e| e.kind.clone())
                .collect::<Vec<_>>()
        })
        .expect("ablage");
    assert_eq!(v, [EREIGNIS_VERDICHTUNG; 3]);
}
