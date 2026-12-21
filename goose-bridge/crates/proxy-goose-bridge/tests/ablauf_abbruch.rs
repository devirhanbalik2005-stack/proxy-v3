//! AP 4.I, I-V8: keine doppelte Ausführung (Plan `ap4/AP4_4I_PLAN.md`, D-I9; ADR-014, ADR-024).
//!
//! Ein abgebrochener Aufruf von `proxy-goose schritt` hinterlässt einen Zustand, den der nächste
//! Aufruf fortsetzt, ohne einen Schritt zweimal zu ziehen oder abzuschließen; eine manipulierte
//! Projektion hält alles an. Zwei Wege, beide ohne Testhaken im Produktionscode (ADR-014):
//!
//! - **Externer Killer:** das Programm `proxy-goose` läuft als eigener Prozess (ohne Broker) und
//!   wird hart beendet, während der Skript-Server eine Antwort zurückhält: im ersten
//!   Modellaufruf eines Schritts und mitten im Zug nach einer geschriebenen Datei. Fortgesetzt
//!   wird im Prozess mit dem Testbroker.
//! - **Nachgebildete Absturzfenster:** wo es keine von außen sichtbare Stelle gibt, entsteht der
//!   Zustand nach dem Abbruch mit denselben Aufrufen der Task Engine wie im Programm: Schritt-Task
//!   angelegt, aber nicht gezogen; Stop-Gate bestanden, Schritt nicht abgeschlossen; alle
//!   Schritte erledigt, Workflow nicht abgeschlossen. Ziehung und `RUNNING` sind je eine
//!   Transaktion; dazwischen gibt es keinen Zustand.
//!
//! KI-8.1 je Absturzfenster, KI-8.2 wiederholte Aufrufe nach dem Abschluss, KI-8.3 manipulierte
//! Projektion. Das Modell ist der Skript-Server (**kein Modell**: die Antworten stehen im Skript,
//! keine Leistungsaussage). Nach jedem Fall ist die Hash-Kette gültig.

mod gemeinsam;

use gemeinsam::abbruchhilfe::{
    abbrechen_bei, abschluesse, haengt, prozess_befehl, prozess_bis_ende, ziehungen_von,
};
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf};
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, rufen, skript, text, ALIAS,
};
use proxy_goose_bridge::ablauf::PROJEKTION_ABWEICHEND;
use proxy_goose_bridge::pruefung::EREIGNIS_TOR;
use proxy_sandbox::prueflauf;
use proxy_tasks::{
    CheckStatus, Evidence, Principal, TaskState, TransitionInput, CHECK_PLAN_EVIDENCE,
    STEP_EVIDENCE,
};
use serde_json::{json, Value};

fn plan2() -> Value {
    plan_mit(vec![
        schritt_json("s1", "Declare c", "include/c.h", &[]),
        schritt_json("s2", "Implement c", "src/c.c", &["s1"]),
    ])
}

fn plan1() -> Value {
    plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])])
}

/// Die Prüfläufe des Workflow (mit Kette).
fn laeufe(x: &Ablauf) -> Vec<prueflauf::Kettenlauf> {
    x.a.tm(|tm| prueflauf::kettenlaeufe(tm, "wf").expect("laeufe"))
}

/// Erster Zug von `s1` endet an der Zuggrenze nach `proxy_verify`, ohne Gate: Schritt `RUNNING`
/// mit einem bestandenen Lauf zum aktuellen Dateistand. Gibt die Sitzung und den Nachweis
/// `pruefplan` des Laufs (`<prüf-task>:<dateistand>`) zurück.
fn s1_geprueft_ohne_gate(x: &Ablauf, server: &Skriptserver) -> (String, String) {
    server.aendern(|sk| {
        sk.folge = vec![w(&x.a, "include/c.h", "int c(void);\n"), bauaufruf()].into()
    });
    let (code, out, err) = x.schritt_mit("2");
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    assert!(e["schritt"]["stop_gate"].is_null(), "kein Gate: {e}");
    let l = laeufe(x);
    assert_eq!(l.len(), 1, "{l:?}");
    assert_eq!(l[0].task.state, TaskState::Completed, "bestanden: {l:?}");
    let sid = e["schritt"]["session_id"].as_str().expect("sid").to_owned();
    (sid, format!("{}:{}", l[0].task.id, l[0].dateistand))
}

// ---------------------------------------------------------------------------------------------
// KI-8.1 mit externem Killer, KI-8.2

/// KI-8.1 (externer Killer): Abbruch des Prozesses im ersten Modellaufruf von Schritt 1 (nach
/// Ziehung, `RUNNING` und Sitzung) und mitten im Zug von Schritt 2 (nach einer geschriebenen
/// Datei). Der nächste Aufruf setzt in derselben Sitzung fort, ohne zweite Ziehung, und schließt
/// jeden Schritt genau einmal ab. KI-8.2: danach tun weitere Aufrufe nichts, im Prozess und als
/// eigener Prozess.
#[test]
fn ki_8_1_und_8_2_abbruch_des_prozesses() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan2(), Some((8, 3_600_000)));

    // Schritt 1: Abbruch, während der erste Modellaufruf läuft
    server.aendern(|sk| sk.folge = vec![haengt()].into());
    abbrechen_bei(&x, || !chat_anfragen(&server).is_empty());
    assert_eq!(x.zustand("wf"), TaskState::Running);
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Running);
    assert_eq!(ziehungen_von(&x, None), 1);
    assert_eq!(ziehungen_von(&x, Some("s1")), 1);
    x.kette_ok();

    server.aendern(|sk| {
        sk.folge = vec![
            w(&x.a, "include/c.h", "int c(void);\n"),
            text("Step 1 done."),
        ]
        .into()
    });
    let e = x.schritt();
    let s = &e["schritt"];
    assert_eq!(s["id"], "s1", "{e}");
    assert_eq!(s["gezogen"], false, "keine zweite Ziehung: {e}");
    assert_eq!(
        s["sitzung_neu"], false,
        "Sitzung des abgebrochenen Aufrufs: {e}"
    );
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["workflow_gestartet"], false);
    assert_eq!(e["zustand"], "RUNNING");
    assert_eq!(ziehungen_von(&x, None), 1);
    assert_eq!(ziehungen_von(&x, Some("s1")), 1);
    assert_eq!(abschluesse(&x, "wf.schritt-s1"), 1);

    // Schritt 2: Abbruch mitten im Zug, nachdem src/c.c geschrieben ist
    let vorher = chat_anfragen(&server).len();
    server.aendern(|sk| {
        sk.folge = vec![w(&x.a, "src/c.c", "int c(void){return 3;}\n"), haengt()].into()
    });
    abbrechen_bei(&x, || chat_anfragen(&server).len() >= vorher + 2);
    assert_eq!(
        std::fs::read_to_string(x.a.proj.join("src/c.c")).expect("c.c"),
        "int c(void){return 3;}\n",
        "die Arbeit des abgebrochenen Aufrufs bleibt"
    );
    assert_eq!(x.zustand("wf.schritt-s2"), TaskState::Running);
    assert_eq!(ziehungen_von(&x, Some("s2")), 1);
    x.kette_ok();

    server.aendern(|sk| sk.folge = vec![text("Step 2 done.")].into());
    let e = x.schritt();
    let s = &e["schritt"];
    assert_eq!(s["id"], "s2", "{e}");
    assert_eq!(s["gezogen"], false, "{e}");
    assert_eq!(s["sitzung_neu"], false, "{e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    assert_eq!(
        s["abweichung"],
        json!([]),
        "geschrieben wurde nur src/c.c: {e}"
    );
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true);
    assert_eq!(x.ziehungen().len(), 3, "Start, s1, s2");
    for t in ["wf.schritt-s1", "wf.schritt-s2", "wf"] {
        assert_eq!(abschluesse(&x, t), 1, "{t}");
    }

    // KI-8.2: weitere Aufrufe tun nichts
    let (n, c) = (x.a.anzahl_ereignisse(), chat_anfragen(&server).len());
    let e = x.schritt();
    assert!(e["schritt"].is_null(), "{e}");
    assert_eq!(
        e["meldung"],
        "workflow wf is already COMPLETED; nothing to do"
    );
    let (_, e) = prozess_bis_ende(&x);
    assert!(e["schritt"].is_null(), "{e}");
    assert_eq!(
        e["meldung"],
        "workflow wf is already COMPLETED; nothing to do"
    );
    assert_eq!(x.a.anzahl_ereignisse(), n, "kein neues Ereignis");
    assert_eq!(chat_anfragen(&server).len(), c, "kein Modellaufruf");
    x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-8.1 nachgebildet

/// KI-8.1, Abbruch nach dem Anlegen des Schritt-Task, vor seiner Ziehung (der Workflow ist
/// gestartet): der nächste Aufruf zieht den Schritt genau einmal; kein zweiter Start.
#[test]
fn ki_8_1_schritt_angelegt_nicht_gezogen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan2(), Some((8, 3_600_000)));
    // wie `workflow_starten` und `bereitstellen` bis vor die Transaktion der Ziehung
    x.a.tm(|tm| {
        let wp = tm.work_plan("wf").expect("wp").expect("arbeitsplan");
        let sys = Principal::System;
        tm.atomic(|t| {
            t.draw_workflow_start(
                "wf",
                wp.approval_id,
                "proxy-goose schritt: start of the workflow (draw 0)",
                &sys,
            )?;
            t.transition(
                "wf",
                TaskState::Running,
                TransitionInput {
                    reason: "proxy-goose schritt: the workflow runs step by step".into(),
                    ..Default::default()
                },
                &sys,
            )?;
            Ok(())
        })
        .expect("start");
        tm.create("wf.schritt-s1", "Declare c", Some("wf"), &[], &sys)
            .expect("anlegen");
    });
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Created);

    server.aendern(|sk| {
        sk.folge = vec![
            w(&x.a, "include/c.h", "int c(void);\n"),
            text("Step 1 done."),
        ]
        .into()
    });
    let e = x.schritt();
    let s = &e["schritt"];
    assert_eq!(s["id"], "s1", "{e}");
    assert_eq!(s["gezogen"], true, "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["workflow_gestartet"], false, "{e}");
    assert_eq!(ziehungen_von(&x, None), 1);
    assert_eq!(ziehungen_von(&x, Some("s1")), 1);
    assert_eq!(abschluesse(&x, "wf.schritt-s1"), 1);
    x.kette_ok();
}

/// KI-8.1, Abbruch nach dem bestandenen Stop-Gate, vor dem Abschluss des Schritts: Schritt
/// `RUNNING`, bestandener Lauf zum aktuellen Dateistand, Ereignis `goose.stop_gate` mit PASS.
/// Ein Zug ohne eigenes Gate schließt trotz des alten PASS nicht ab; der nächste Zug mit Gate
/// schließt genau einmal ab, mit dem vorhandenen Lauf und ohne neue Ziehung aus dem Prüfplan.
#[test]
fn ki_8_1_gate_bestanden_nicht_abgeschlossen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan1(), Some((8, 3_600_000)));
    let (sid, nachweis) = s1_geprueft_ohne_gate(&x, &server);
    // wie das Gate (`festhalten`) vor dem Abbruch
    x.a.tm(|tm| {
        tm.record_goose(
            "wf.schritt-s1",
            EREIGNIS_TOR,
            json!({ "ergebnis": "PASS", "nachweise": [nachweis],
                    "goose": { "session_id": sid } }),
            &Principal::System,
        )
        .expect("tor");
    });

    // Zug ohne Gate (Zuggrenze nach einem Werkzeugaufruf): kein Abschluss aus dem alten PASS
    server.aendern(|sk| sk.folge = vec![w(&x.a, "include/c.h", "int c(void);\n")].into());
    let (code, out, err) = x.schritt_mit("1");
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert!(e["schritt"]["stop_gate"].is_null(), "{e}");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    assert_eq!(e["schritt"]["abgeschlossen"], false);
    assert_eq!(abschluesse(&x, "wf.schritt-s1"), 0);

    server.aendern(|sk| sk.folge = vec![text("Step 1 done.")].into());
    let e = x.schritt();
    let s = &e["schritt"];
    assert_eq!(s["gezogen"], false, "{e}");
    assert_eq!(s["sitzung_neu"], false, "{e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(s["stop_gate"]["nachweise"], json!([nachweis]), "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(laeufe(&x).len(), 1, "keine neue Ziehung aus dem Prüfplan");
    assert_eq!(ziehungen_von(&x, Some("s1")), 1);
    assert_eq!(abschluesse(&x, "wf.schritt-s1"), 1);
    assert_eq!(abschluesse(&x, "wf"), 1);
    x.kette_ok();
}

/// KI-8.1, Abbruch nach dem Abschluss des letzten Schritts, vor dem des Workflow: der nächste
/// Aufruf (eigener Prozess, ohne Broker) schließt den Workflow ohne Zug und ohne Ziehung ab;
/// KI-8.2: der Aufruf danach tut nichts.
#[test]
fn ki_8_1_schritte_erledigt_workflow_offen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan1(), Some((8, 3_600_000)));
    let (_, nachweis) = s1_geprueft_ohne_gate(&x, &server);
    let lauf = nachweis.split_once(':').expect("nachweis").0.to_owned();
    // wie `schritt_abschliessen`
    x.a.tm(|tm| {
        let sys = Principal::System;
        tm.atomic(|t| {
            t.transition(
                "wf.schritt-s1",
                TaskState::Validating,
                TransitionInput {
                    reason: "proxy-goose schritt: stop gate passed".into(),
                    ..Default::default()
                },
                &sys,
            )?;
            t.transition(
                "wf.schritt-s1",
                TaskState::Completed,
                TransitionInput {
                    reason: "proxy-goose schritt: passed check run of the workflow's check plan \
                             after the step started"
                        .into(),
                    evidence: vec![
                        Evidence {
                            check: STEP_EVIDENCE.to_owned(),
                            status: CheckStatus::Passed,
                            reference: lauf.clone(),
                        },
                        Evidence {
                            check: CHECK_PLAN_EVIDENCE.to_owned(),
                            status: CheckStatus::Passed,
                            reference: nachweis.clone(),
                        },
                    ],
                    warnings: Vec::new(),
                    approval_id: None,
                },
                &sys,
            )?;
            Ok(())
        })
        .expect("abschluss");
    });
    assert_eq!(x.zustand("wf"), TaskState::Running);
    let (z, c) = (x.ziehungen().len(), chat_anfragen(&server).len());

    let (_, e) = prozess_bis_ende(&x);
    assert!(e["schritt"].is_null(), "kein Zug: {e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true, "{e}");
    assert_eq!(
        e["meldung"],
        "all steps of wf were done; the workflow is completed"
    );
    assert_eq!(x.ziehungen().len(), z, "keine Ziehung");
    assert_eq!(chat_anfragen(&server).len(), c, "kein Modellaufruf");
    let belege = x.nachweise("wf");
    assert!(
        belege
            .iter()
            .any(|b| b["check"] == "arbeitsplan" && b["reference"] == x.sha.as_str()),
        "{belege:?}"
    );
    assert!(
        belege
            .iter()
            .any(|b| b["check"] == "pruefplan" && b["reference"] == nachweis.as_str()),
        "{belege:?}"
    );

    let n = x.a.anzahl_ereignisse();
    let (_, e) = prozess_bis_ende(&x);
    assert_eq!(
        e["meldung"],
        "workflow wf is already COMPLETED; nothing to do"
    );
    assert_eq!(x.a.anzahl_ereignisse(), n);
    assert_eq!(abschluesse(&x, "wf"), 1);
    x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-8.3

fn projektion_setzen(x: &Ablauf, sql: &str) {
    let c = rusqlite::Connection::open(&x.a.db).expect("db");
    assert_eq!(c.execute(sql, []).expect("sql"), 1, "{sql}");
}

/// KI-8.3: Ein erledigter Schritt steht in der Projektion wieder als `RUNNING` (die Ereignisse
/// sagen `COMPLETED`): kein Zug, kein Ereignis, kein Modellaufruf, auch nicht als eigener
/// Prozess; `proxy-goose pruefen` zeigt die Abweichung. Stimmt die Projektion wieder, geht es mit
/// dem nächsten offenen Schritt weiter.
#[test]
fn ki_8_3_manipulierte_projektion() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan2(), Some((8, 3_600_000)));
    server.aendern(|sk| {
        sk.folge = vec![
            w(&x.a, "include/c.h", "int c(void);\n"),
            text("Step 1 done."),
        ]
        .into()
    });
    assert_eq!(x.schritt()["schritt"]["zustand"], "COMPLETED");

    projektion_setzen(
        &x,
        "UPDATE tasks SET state = 'RUNNING' WHERE id = 'wf.schritt-s1'",
    );
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Running);
    let (n, c) = (x.a.anzahl_ereignisse(), chat_anfragen(&server).len());
    let err = x.fehler();
    assert!(err.contains(PROJEKTION_ABWEICHEND), "{err}");
    let aus = prozess_befehl(&x).output().expect("proxy-goose");
    assert_eq!(aus.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&aus.stderr).contains(PROJEKTION_ABWEICHEND),
        "{aus:?}"
    );
    assert_eq!(x.a.anzahl_ereignisse(), n, "kein Ereignis");
    assert_eq!(chat_anfragen(&server).len(), c, "kein Zug");
    assert!(!x.existiert("wf.schritt-s2"));
    let (code, out, _) = rufen(&["pruefen", "--db", &x.a.db]);
    assert_eq!(code, 4, "{out}");
    let p = json_von(&out);
    assert_eq!(p["projection_matches_events"], false, "{p}");
    assert_eq!(p["chain"]["ok"], true, "Hash-Kette gültig: {p}");

    // Projektion wie die Ereignisse: Schritt 2 läuft
    projektion_setzen(
        &x,
        "UPDATE tasks SET state = 'COMPLETED' WHERE id = 'wf.schritt-s1'",
    );
    server.aendern(|sk| {
        sk.folge = vec![
            w(&x.a, "src/c.c", "int c(void){return 3;}\n"),
            text("Step 2 done."),
        ]
        .into()
    });
    let e = x.schritt();
    assert_eq!(e["schritt"]["id"], "s2", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(ziehungen_von(&x, Some("s1")), 1);
    assert_eq!(abschluesse(&x, "wf.schritt-s1"), 1);
    x.kette_ok();
}
