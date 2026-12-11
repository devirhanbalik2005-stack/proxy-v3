//! AP 4.E-a, V-5: Stop-Gate (P-B) mit Diagnosen, Kontingent als Rundengrenze und IK-2.
//!
//! Modelltests ohne Modell: Das Gespräch endet jeweils mit einer Antwort des Assistenten ohne
//! Werkzeugaufruf (Zugende). Zwischen den Runden ändert der Test die Dateien wie das Modell. Die
//! Compiler-Ausgaben sind **aufgezeichnete K1-Folgen** (`daten/k1_folgen.json`, Messlauf 4.D-6):
//! Die Quelle `src/a.c` trägt eine Marke `K1 <ausgabe>`, und das nachgebaute `cc1` des Testbrokers
//! liefert dann genau diese Ausgabe mit Exit-Code 1. Gleiche Dateien ergeben so dieselbe Ausgabe
//! wie bei GCC.

mod gemeinsam;

use std::collections::HashMap;

use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, gelesen, kinder, rezept, s, schreiben, Aufbau,
};
use goose::agents::state_machine::{
    ConversationEffect, Emitter, GooseEffect, Operation, OperationResult, RunStatus,
};
use goose::agents::AgentEvent;
use goose::conversation::message::{Message, MessageContent};
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_goose_bridge::pruefung::{
    KeinBroker, EREIGNIS_LAGE, EREIGNIS_TOR, MAX_OHNE_ZIEHUNG, STILLSTAND_LAEUFE, TOR_PRAEFIX,
    TOR_WERKZEUG,
};
use proxy_goose_bridge::stopgate::{StopGate, NAME, NOTIZ_ANGEHALTEN};
use proxy_policy::fs::FakeFs;
use proxy_sandbox::prueflauf::{self, Fristen};
use proxy_sandbox::testbroker::{gcc_modell, TestBroker};
use proxy_tasks::{CheckStatus, Evidence, TaskState, MAX_CHECK_RUNS};
use rmcp::model::CallToolRequestParams;
use serde_json::{json, Value};

// ---------------------------------------------------------------------------------------------
// Aufgezeichnete K1-Folgen

fn k1() -> Value {
    serde_json::from_str(include_str!("daten/k1_folgen.json")).expect("k1_folgen.json")
}

/// Die Ausgaben der Folge `lauf`, in der Reihenfolge der Bauläufe (`None`: Bau ohne Fehler).
fn folge(lauf: &str) -> Vec<Option<String>> {
    let d = k1();
    d["folgen"][lauf]
        .as_array()
        .expect("Folge")
        .iter()
        .map(|k| k.as_str().map(str::to_owned))
        .collect()
}

/// Testbroker, dessen `cc1` für eine Quelle mit Marke `K1 <ausgabe>` die aufgezeichnete Ausgabe
/// liefert (Exit-Code 1); sonst das GCC-Modell.
fn k1_broker(a: &Aufbau) -> TestBroker {
    let d = k1();
    let ausgaben: HashMap<String, String> = d["ausgaben"]
        .as_object()
        .expect("ausgaben")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("Text").to_owned()))
        .collect();
    let mut b = a.broker();
    b.simulator = Some(Box::new(move |auftrag, dateien| {
        if auftrag.programm.as_str() == "cc1" {
            let quelle = auftrag
                .argv
                .iter()
                .find(|x| x.ends_with(".c"))
                .and_then(|q| dateien.get(q.as_str()))
                .map(|q| String::from_utf8_lossy(q).into_owned())
                .unwrap_or_default();
            if let Some(text) = quelle
                .lines()
                .find_map(|z| z.strip_prefix("/* K1 "))
                .and_then(|r| r.strip_suffix(" */"))
                .and_then(|k| ausgaben.get(k))
            {
                return (1, text.clone().into_bytes());
            }
        }
        gcc_modell(auftrag, dateien)
    }));
    b
}

/// Das Modell ändert `src/a.c`: Versuch `n`, mit der Ausgabe `k1` des Compilers (oder fehlerfrei).
fn aendern(a: &Aufbau, n: usize, k1: Option<&str>) {
    let marke = k1.map(|k| format!("/* K1 {k} */\n")).unwrap_or_default();
    schreiben(
        &a.proj,
        "src/a.c",
        &format!("#include \"a.h\"\n/* Versuch {n} */\n{marke}int a(void){{return 1;}}\n"),
    );
}

// ---------------------------------------------------------------------------------------------
// Stop-Gate ausführen

/// Ausgang einer Runde des Gate.
#[derive(Debug)]
enum Ausgang {
    /// Das Gate greift nicht.
    Nicht,
    /// Zug geht weiter: Nachricht an das Modell, Hinweis an den Benutzer.
    Weiter { text: String, hinweis: String },
    /// Zug endet mit dieser Notiz an den Benutzer.
    Ende(String),
}

fn notiz(m: &Message) -> String {
    m.content
        .iter()
        .filter_map(|c| match c {
            MessageContent::SystemNotification(n) => Some(n.msg.clone()),
            _ => None,
        })
        .collect()
}

fn zugende() -> Vec<Message> {
    vec![
        Message::user().with_text("Fix the build of the library"),
        Message::assistant().with_text("I fixed the code. Done."),
    ]
}

async fn runde_mit(a: &Aufbau, nachrichten: Vec<Message>) -> Ausgang {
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

async fn runde(a: &Aufbau) -> Ausgang {
    runde_mit(a, zugende()).await
}

fn weiter(x: Ausgang) -> String {
    match x {
        Ausgang::Weiter { text, hinweis } => {
            assert!(text.starts_with(TOR_PRAEFIX), "{text}");
            assert!(hinweis.contains("the turn continues"), "{hinweis}");
            text
        }
        x => panic!("Weiter erwartet: {x:?}"),
    }
}

fn ende(x: Ausgang) -> String {
    match x {
        Ausgang::Ende(t) => t,
        x => panic!("Ende erwartet: {x:?}"),
    }
}

fn ereignisse(a: &Aufbau, art: &str) -> Vec<Value> {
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

fn zustand(a: &Aufbau) -> TaskState {
    a.tm(|tm| tm.get("t1").expect("t1").state)
}

/// Nachweis des Übergangs nach `NOT_VERIFIED`.
fn nachweis_not_verified(a: &Aufbau) -> Evidence {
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

fn stand_von(a: &Aufbau, kind: &str) -> String {
    a.tm(|tm| {
        prueflauf::kettenlaeufe(tm, "t1")
            .expect("laeufe")
            .into_iter()
            .find(|l| l.task.id == kind)
            .expect("Lauf")
            .dateistand
    })
}

/// Aufbau mit Plan (`max` Läufe, freigegeben) und angemeldetem Prüfdienst mit K1-Broker.
fn mit_plan(name: &str, max: u32) -> (Aufbau, proxy_goose_bridge::pruefung::Pruefung) {
    let a = aufbau(name, |_| FakeFs::default());
    let b = k1_broker(&a);
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), max, true);
    let p = a.pruefung(b);
    (a, p)
}

// ---------------------------------------------------------------------------------------------
// Tests

#[tokio::test]
async fn greift_nur_am_zugende_eines_task_mit_pruefplan() {
    // ohne Prüfplan: nicht zuständig, nichts im Event Store
    let a = aufbau("gate-ohne-plan", |_| FakeFs::default());
    let _p = a.pruefung(a.broker());
    assert!(matches!(runde(&a).await, Ausgang::Nicht));
    assert!(ereignisse(&a, EREIGNIS_TOR).is_empty());

    // mit Plan, aber kein Zugende (Werkzeugaufruf offen): nicht zuständig
    let (a, _p) = mit_plan("gate-kein-zugende", 8);
    let mut n = zugende();
    n[1] = Message::assistant()
        .with_tool_request("r1", Ok(CallToolRequestParams::new("proxy_verify__build")));
    assert!(matches!(runde_mit(&a, n).await, Ausgang::Nicht));
    assert!(kinder(&a).is_empty());

    // Sitzung ohne Task: nicht zuständig
    let fremd = Aufbau {
        sitzung: s("gibt-es-nicht"),
        ..a
    };
    assert!(matches!(runde(&fremd).await, Ausgang::Nicht));
}

#[tokio::test]
async fn k1_a03_3_fehler_dann_pass_mit_nachweis_und_abschluss() {
    let (a, _p) = mit_plan("gate-a03", 8);
    let f = folge("A03-3");
    assert_eq!(f.len(), 3);

    aendern(&a, 1, f[0].as_deref());
    let t1 = weiter(runde(&a).await);
    assert!(t1.contains("The task cannot end yet: the build of the current files failed."));
    assert!(
        t1.contains("FAIL: recipe 'lib' did not build (check run 1 of 8)"),
        "{t1}"
    );
    assert!(
        t1.contains("implicit declaration of function ‘memset’"),
        "{t1}"
    );
    assert!(t1.contains("7 check runs left"), "{t1}");

    aendern(&a, 2, f[1].as_deref());
    let t2 = weiter(runde(&a).await);
    assert!(t2.contains("check run 2 of 8"), "{t2}");
    assert!(t2.contains("CLLIB_TEST_ENTRY"), "{t2}");
    assert!(
        !t2.contains("Status report"),
        "neue Fehler: keine Lagemeldung"
    );

    aendern(&a, 3, f[2].as_deref());
    let t3 = ende(runde(&a).await);
    assert!(t3.starts_with("Proxy check passed"), "{t3}");
    let pass = ereignisse(&a, EREIGNIS_TOR);
    let pass = pass.last().expect("Ereignis");
    assert_eq!(pass["ergebnis"], "PASS");
    let nachweis = format!("t1.pruef-3:{}", stand_von(&a, "t1.pruef-3"));
    assert_eq!(pass["nachweise"], json!([nachweis]));
    assert_eq!(pass["goose"]["session_id"], json!(a.sitzung));
    // Das Gate las die Dateien gegen die Richtlinie (je Runde, je Datei).
    let gelesen = gelesen(&a, TOR_WERKZEUG);
    assert_eq!(gelesen.len(), 3 * 3, "{gelesen:?}");
    assert!(gelesen.iter().all(|(_, e)| e == "allow"));

    // Unveränderte Dateien: PASS ohne neuen Lauf; der Task bleibt RUNNING.
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 3);
    assert_eq!(zustand(&a), TaskState::Running);
    // Mit dem Nachweis kann der Task abschließen (F-E4); danach greift das Gate nicht mehr.
    abschliessen(&a, &nachweis).expect("Abschluss mit Nachweis");
    assert!(matches!(runde(&a).await, Ausgang::Nicht));
}

#[tokio::test]
async fn k1_e01_3_gleiche_fehler_lagemeldung_dann_not_verified() {
    let (a, _p) = mit_plan("gate-e01", 8);
    let f = folge("E01-3");
    // Aufzeichnung: viermal dieselbe Ausgabe trotz Änderungen
    assert!(f[..4].iter().all(|x| x == &f[0] && x.is_some()));
    // die Aufzeichnung reicht für Lagemeldung und den Lauf danach
    const { assert!(STILLSTAND_LAEUFE < 4) };

    for n in 1..STILLSTAND_LAEUFE {
        aendern(&a, n, f[n - 1].as_deref());
        let t = weiter(runde(&a).await);
        assert!(
            t.contains("no previous prototype for ‘Clib_MinSize’"),
            "{t}"
        );
        assert!(!t.contains("Status report"), "{t}");
    }
    aendern(&a, STILLSTAND_LAEUFE, f[STILLSTAND_LAEUFE - 1].as_deref());
    let t = weiter(runde(&a).await);
    assert!(
        t.starts_with(&format!(
            "{TOR_PRAEFIX} Status report: the same errors came back in {STILLSTAND_LAEUFE} \
             builds in a row."
        )),
        "{t}"
    );
    assert!(t.contains("the task ends as NOT VERIFIED"), "{t}");
    assert!(
        t.contains("no previous prototype for ‘Clib_MinSize’"),
        "{t}"
    );
    let lage = ereignisse(&a, EREIGNIS_LAGE);
    assert_eq!(lage.len(), 1);
    assert_eq!(lage[0]["anlass"], "stillstand");
    assert_eq!(lage[0]["laeufe"], json!(STILLSTAND_LAEUFE));
    assert_eq!(lage[0]["kind"], format!("t1.pruef-{STILLSTAND_LAEUFE}"));

    // Nächster Lauf mit denselben Fehlern: Ende mit NOT_VERIFIED und Nachweis.
    let n = STILLSTAND_LAEUFE + 1;
    aendern(&a, n, f[n - 1].as_deref());
    let t = ende(runde(&a).await);
    assert!(t.contains("the task ends as NOT VERIFIED"), "{t}");
    assert!(t.contains("also after the status report"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    let kind = format!("t1.pruef-{n}");
    assert_eq!(
        nachweis_not_verified(&a),
        Evidence {
            check: s("pruefplan"),
            status: CheckStatus::Failed,
            reference: format!("{kind}:{}", stand_von(&a, &kind)),
        }
    );
    assert_eq!(kinder(&a).len(), n);
    let tor = ereignisse(&a, EREIGNIS_TOR);
    assert_eq!(tor.last().expect("Ereignis")["ergebnis"], "NOT_VERIFIED");
    // Danach greift das Gate nicht mehr (Task nicht RUNNING).
    assert!(matches!(runde(&a).await, Ausgang::Nicht));
}

#[tokio::test]
async fn k1_b03_3_neue_fehler_beenden_die_folge_und_rundengrenze_meldet_sich() {
    let (a, _p) = mit_plan("gate-b03", MAX_CHECK_RUNS);
    let f = folge("B03-3");
    assert_eq!(f.len(), 7);
    assert_eq!(MAX_CHECK_RUNS, 8);
    let mut texte = Vec::new();
    for (i, k) in f.iter().enumerate() {
        aendern(&a, i + 1, k.as_deref());
        texte.push(weiter(runde(&a).await));
    }
    let gemeldet: Vec<usize> = texte
        .iter()
        .enumerate()
        .filter(|(_, t)| t.contains("Status report"))
        .map(|(i, _)| i + 1)
        .collect();
    // Lauf 3: dreimal dieselben Fehler. Lauf 7: nur noch ein Lauf übrig.
    assert_eq!(gemeldet, [3, 7], "{texte:#?}");
    assert!(texte[2].contains("the same errors came back in 3 builds in a row"));
    assert!(texte[6].contains("only one check run is left (8 approved)"));
    // Lauf 4 brachte andere Fehler (fehlende Datei): die Folge begann neu, kein Ende.
    assert!(
        texte[3].contains("No such file or directory"),
        "{}",
        texte[3]
    );
    let lage = ereignisse(&a, EREIGNIS_LAGE);
    let anlass: Vec<&str> = lage.iter().filter_map(|l| l["anlass"].as_str()).collect();
    assert_eq!(anlass, ["stillstand", "rundengrenze"]);
    assert_eq!(zustand(&a), TaskState::Running);

    // Letzter Lauf: behoben, PASS.
    aendern(&a, 8, None);
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 8);
}

#[tokio::test]
async fn kontingent_verbraucht_endet_not_verified() {
    let (a, _p) = mit_plan("gate-kontingent", 2);
    aendern(&a, 1, Some("E01-3/1"));
    let t = weiter(runde(&a).await);
    assert!(t.contains("only one check run is left (2 approved)"), "{t}");
    aendern(&a, 2, Some("A03-3/1"));
    let t = ende(runde(&a).await);
    assert!(
        t.contains("all 2 approved check runs are used and the last build failed"),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::Failed);
    assert_eq!(kinder(&a).len(), 2);
}

#[tokio::test]
async fn unveraenderte_dateien_ziehen_nicht_und_enden_nach_der_grenze() {
    let (a, _p) = mit_plan("gate-unveraendert", 8);
    aendern(&a, 1, Some("A03-3/1"));
    weiter(runde(&a).await);
    assert_eq!(kinder(&a).len(), 1);
    for i in 1..=MAX_OHNE_ZIEHUNG {
        let t = weiter(runde(&a).await);
        assert!(
            t.contains("are unchanged since check run 1 of 8, which failed"),
            "{t}"
        );
        assert!(t.contains("No check run was used."), "{t}");
        assert!(
            t.contains("implicit declaration of function ‘memset’"),
            "{t}"
        );
        assert_eq!(
            t.contains("the next time either"),
            i == MAX_OHNE_ZIEHUNG,
            "{t}"
        );
    }
    let t = ende(runde(&a).await);
    assert!(
        t.contains(&format!(
            "the turn was held {} times in a row without a new build",
            MAX_OHNE_ZIEHUNG + 1
        )),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::NotExecuted);
    assert_eq!(kinder(&a).len(), 1, "kein weiterer Lauf");
}

#[tokio::test]
async fn eine_ziehung_des_gate_setzt_die_grenze_ohne_ziehung_zurueck() {
    let (a, _p) = mit_plan("gate-zaehler", 8);
    aendern(&a, 1, Some("A03-3/1"));
    weiter(runde(&a).await);
    weiter(runde(&a).await); // unverändert: 1 ohne Ziehung
    aendern(&a, 2, Some("A03-3/2"));
    weiter(runde(&a).await); // gezogen: Zähler beginnt neu
    for _ in 0..MAX_OHNE_ZIEHUNG {
        weiter(runde(&a).await);
    }
    assert!(ende(runde(&a).await).contains("without a new build"));
}

#[tokio::test]
async fn ohne_freigabe_oder_broker_endet_not_verified() {
    // Plan vorgelegt, aber nicht freigegeben
    let a = aufbau("gate-ohne-freigabe", |_| FakeFs::default());
    let b = k1_broker(&a);
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c"]), 8, false);
    let _p = a.pruefung(b);
    let t = ende(runde(&a).await);
    assert!(t.contains("no usable check plan"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::NotExecuted);
    assert!(kinder(&a).is_empty());

    // Linux und macOS (D-E4): kein Broker
    let a = aufbau("gate-ohne-broker", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c"]), 8, true);
    let _p = a
        .bridge
        .pruefung(Box::new(KeinBroker::plattform()), Fristen::default());
    let t = ende(runde(&a).await);
    assert!(t.contains("no build is possible"), "{t}");
    assert!(t.contains(&KeinBroker::plattform().0), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert!(kinder(&a).is_empty());

    // Prüfdienst nicht eingerichtet: das Gate prüft trotzdem (fail closed)
    let a = aufbau("gate-ohne-dienst", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c"]), 8, true);
    let t = ende(runde(&a).await);
    assert!(
        t.contains("verification is not set up for this session"),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
}

#[tokio::test]
async fn richtlinie_beim_einlesen_haelt_ohne_ziehung_an() {
    let (a, _p) = {
        let a = aufbau("gate-richtlinie", |_| FakeFs::default());
        let b = k1_broker(&a);
        let proj = a.proj.clone();
        a.plan(&b, &proj, rezept(&["src/*.c", "geheim/*.h"]), 8, true);
        let p = a.pruefung(b);
        (a, p)
    };
    schreiben(&a.proj, "geheim/schluessel.h", "#define K 1\n");
    let t = weiter(runde(&a).await);
    assert!(
        t.contains(
            "the files of recipe 'lib' cannot be built (reading geheim/schluessel.h is not allowed"
        ),
        "{t}"
    );
    assert!(t.contains("No check run was used."), "{t}");
    assert!(gelesen(&a, TOR_WERKZEUG).contains(&(s("geheim/schluessel.h"), s("deny"))));
    assert!(kinder(&a).is_empty());
}

#[tokio::test]
async fn plan_fuer_anderen_arbeitsordner_endet_not_verified() {
    let a = aufbau("gate-ordner", |_| FakeFs::default());
    let b = k1_broker(&a);
    let anderer = a.proj.join("unter");
    a.plan(&b, &anderer, rezept(&["src/*.c"]), 8, true);
    let _p = a.pruefung(b);
    let t = ende(runde(&a).await);
    assert!(t.contains("another working directory"), "{t}");
    assert!(kinder(&a).is_empty());
}

#[tokio::test]
async fn stillstand_ueber_das_werkzeug_build_endet_am_zugende() {
    let (a, _p) = mit_plan("gate-werkzeug", 8);
    let c = client().await;
    let mut antworten = Vec::new();
    for n in 1..=STILLSTAND_LAEUFE + 1 {
        aendern(&a, n, Some("E01-3/1"));
        antworten.push(bauen(&c, Some(&a.sitzung), json!({})).await);
    }
    assert!(antworten
        .iter()
        .all(|r| !r.fehler && r.text.contains("FAIL")));
    let gemeldet: Vec<usize> = antworten
        .iter()
        .enumerate()
        .filter(|(_, r)| r.text.starts_with(&format!("{TOR_PRAEFIX} Status report")))
        .map(|(i, _)| i + 1)
        .collect();
    assert_eq!(gemeldet, [STILLSTAND_LAEUFE]);
    let letzte = &antworten[STILLSTAND_LAEUFE].text;
    assert!(letzte.contains("no further builds"), "{letzte}");
    assert_eq!(
        ereignisse(&a, EREIGNIS_LAGE)[0]["goose"]["werkzeug"],
        "proxy_verify__build"
    );

    // Weitere Aufrufe ziehen nicht mehr, auch mit geänderten Dateien.
    aendern(&a, 9, None);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text.contains("came back after the status report"),
        "{}",
        r.text
    );
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    assert_eq!(kinder(&a).len(), STILLSTAND_LAEUFE + 1);

    // Am Zugende beendet das Gate den Task, Nachweis: der letzte gescheiterte Lauf.
    let t = ende(runde(&a).await);
    assert!(t.contains("also after the status report"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(kinder(&a).len(), STILLSTAND_LAEUFE + 1);
    let kind = format!("t1.pruef-{}", STILLSTAND_LAEUFE + 1);
    assert_eq!(
        nachweis_not_verified(&a),
        Evidence {
            check: s("pruefplan"),
            status: CheckStatus::Failed,
            reference: format!("{kind}:{}", stand_von(&a, &kind)),
        }
    );
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn lagemeldung_zur_rundengrenze_ist_keine_zum_stillstand() {
    let (a, _p) = mit_plan("gate-meldungen", 4);
    aendern(&a, 1, Some("A03-3/1"));
    weiter(runde(&a).await);
    aendern(&a, 2, Some("E01-3/1"));
    weiter(runde(&a).await);
    aendern(&a, 3, Some("E01-3/1"));
    let t = weiter(runde(&a).await);
    assert!(t.contains("only one check run is left (4 approved)"), "{t}");
    // Lauf 4 über das Werkzeug: dritter Lauf mit denselben Fehlern, erst jetzt die Lagemeldung
    // zum Stillstand (die zur Rundengrenze zählt nicht).
    aendern(&a, 4, Some("E01-3/1"));
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.text
            .contains("Status report: the same errors came back in 3 builds in a row"),
        "{}",
        r.text
    );
    assert!(!r.text.contains("no further builds"), "{}", r.text);
    c.cancel().await.expect("schliessen");
}
