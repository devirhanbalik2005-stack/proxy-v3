//! ADR-043: Programmstarts mit eigener Zählung (`max_starts` im Prüfplan). Sie verbrauchen keine
//! Prüfläufe und keine Freigabe, folgen sonst denselben Wächtern und sind nie ein Nachweis.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_plan::Plan;
use proxy_store::{Clock, Store};
use proxy_tasks::{
    check_plan_sha256, ApprovalStatus, CheckDraw, CheckStatus, Evidence, Principal, TaskError,
    TaskManager, TaskState, TransitionInput, CHECK_PLAN_EVIDENCE, FILE_STATE_EVIDENCE,
    MAX_CHECK_RUNS, MAX_PROGRAM_STARTS, RECIPE_EVIDENCE, STEP_EVIDENCE, WORK_PLAN_EVIDENCE,
};
use serde_json::{json, Value};

const T0: i64 = 1_765_400_000_000;
const STUNDE: i64 = 60 * 60 * 1000;
const D1: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";

struct Uhr(Arc<AtomicI64>);

impl Clock for Uhr {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Umgebung {
    _dir: tempfile::TempDir,
    m: TaskManager,
    zeit: Arc<AtomicI64>,
}

fn umgebung() -> Umgebung {
    let dir = tempfile::tempdir().expect("tempdir");
    let zeit = Arc::new(AtomicI64::new(T0));
    let store = Store::open_with_clock(&dir.path().join("t.db"), Box::new(Uhr(zeit.clone())))
        .expect("store");
    Umgebung {
        _dir: dir,
        m: TaskManager::new(store).expect("tm"),
        zeit,
    }
}

fn sys() -> Principal {
    Principal::System
}

fn user() -> Principal {
    Principal::User("tester".into())
}

fn mit(evidence: Vec<Evidence>) -> TransitionInput {
    TransitionInput {
        reason: "x".into(),
        evidence,
        ..Default::default()
    }
}

fn ev(check: &str, reference: &str) -> Evidence {
    Evidence {
        check: check.into(),
        status: CheckStatus::Passed,
        reference: reference.into(),
    }
}

/// Workflow `wf` mit freigegebenem Arbeitsplan aus `n` unabhängigen Schritten, bis RUNNING.
/// Ergebnis: Freigabe des Arbeitsplans.
fn workflow(m: &mut TaskManager, wf: &str, n: u32) -> i64 {
    m.create(wf, "Workflow", None, &[], &user())
        .expect("create");
    for s in [TaskState::Analyzing, TaskState::Planning] {
        m.transition(wf, s, mit(vec![]), &sys()).expect("schritt");
    }
    let schritte: Vec<Value> = (1..=n)
        .map(|i| {
            json!({ "id": format!("s{i}"), "titel": "Schritt", "beschreibung": "tun",
                    "abhaengig_von": [], "rolle": "entwickler" })
        })
        .collect();
    let p: Plan = proxy_plan::pruefen(
        &json!({ "format": 1, "task": wf, "ziel": "Ziel", "parallel": 2, "schritte": schritte }),
        wf,
        &BTreeSet::from(["entwickler".to_owned()]),
    )
    .expect("plan");
    let a = m
        .present_work_plan(wf, &p.sha256(), &p.to_value(), &sys())
        .expect("arbeitsplan");
    m.decide(a.id, true, &user()).expect("freigeben");
    m.draw_workflow_start(wf, a.id, "Start", &sys())
        .expect("start");
    m.transition(wf, TaskState::Running, mit(vec![]), &sys())
        .expect("running");
    a.id
}

fn schritt(m: &mut TaskManager, wf: &str, id: &str, aid: i64) -> String {
    let t = format!("{wf}.schritt-{id}");
    kind(m, wf, &t);
    m.draw_step(&t, aid, "Schritt", &sys()).expect("ziehung");
    t
}

/// Kind-Task des Systems bis AWAITING_APPROVAL.
fn kind(m: &mut TaskManager, parent: &str, id: &str) {
    m.create(id, "Kind", Some(parent), &[], &sys())
        .expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, mit(vec![]), &sys()).expect("schritt");
    }
}

/// Prüfplan mit Testschritt; `starts` steht nur dann im Plan, wenn es angegeben ist.
fn plan(laeufe: u32, starts: Option<Value>) -> Value {
    let mut p = json!({ "version": 2, "projekt": "clib",
        "rezepte": [{ "name": "lib" }, { "name": "tests", "test": { "wandzeit_s": 60 } }],
        "max_laeufe": laeufe, "gueltig_bis_ms": T0 + 4 * STUNDE });
    if let Some(n) = starts {
        p["max_starts"] = n;
    }
    p
}

fn vorlegen(m: &mut TaskManager, wf: &str, p: &Value) -> Result<i64, TaskError> {
    m.present_check_plan(wf, &check_plan_sha256(p), p, &sys())
        .map(|a| a.id)
}

fn frei(m: &mut TaskManager, wf: &str, laeufe: u32, starts: Option<u32>) -> i64 {
    let a = vorlegen(m, wf, &plan(laeufe, starts.map(|n| json!(n)))).expect("vorlegen");
    m.decide(a, true, &user()).expect("freigeben");
    a
}

/// Zieht für einen neuen Prüf-Task `<wf>.pruef-<n>` und bricht ihn danach ab.
fn ziehen(
    m: &mut TaskManager,
    n: u32,
    aid: i64,
    schritt: Option<&str>,
    start: bool,
) -> Result<CheckDraw, TaskError> {
    let id = format!("wf.pruef-{n}");
    kind(m, "wf", &id);
    let d = if start {
        m.draw_program_start(&id, aid, schritt, "Start", &sys())
    } else {
        m.draw_check_run_for(&id, aid, schritt, "Pruefung", &sys())
    }
    .map(|(t, d)| {
        assert_eq!((t.state, d.start), (TaskState::Ready, start));
        assert_eq!(m.ready_draw(&id).expect("lesen"), Some(d.clone()));
        d
    });
    m.transition(&id, TaskState::Cancelled, mit(vec![]), &sys())
        .expect("abbrechen");
    d
}

fn guard<T: std::fmt::Debug>(r: Result<T, TaskError>, teil: &str) {
    match r {
        Err(TaskError::GuardFailed { reason, .. }) => {
            assert!(reason.contains(teil), "{reason:?} enthaelt nicht {teil:?}")
        }
        other => panic!("GuardFailed mit {teil:?} erwartet: {other:?}"),
    }
}

/// Starts und Prüfläufe zählen getrennt, je Schritt höchstens 8 von jeder Art; aufgebrauchte Starts
/// lassen die Freigabe gültig.
#[test]
fn starts_zaehlen_getrennt_von_den_prueflaeufen() {
    assert_eq!(MAX_PROGRAM_STARTS, MAX_CHECK_RUNS);
    let mut u = umgebung();
    let m = &mut u.m;
    let wa = workflow(m, "wf", 2);
    let aid = frei(m, "wf", 16, Some(16));
    let cp = m.check_plan("wf").expect("lesen").expect("plan");
    assert_eq!((cp.max_runs, cp.max_starts), (16, 16));
    let (s1, s2) = (schritt(m, "wf", "s1", wa), schritt(m, "wf", "s2", wa));

    guard(ziehen(m, 90, aid, None, true), "must name the step");
    guard(
        ziehen(m, 91, aid, Some("wf.pruef-90"), true),
        "is not a step task",
    );
    let d = ziehen(m, 1, aid, Some(&s1), false).expect("pruefung");
    assert_eq!((d.k, d.max_runs, d.step_k), (1, 16, Some(1)));
    for n in 1..=8 {
        let d = ziehen(m, 1 + n, aid, Some(&s1), true).expect("start");
        assert_eq!((d.k, d.max_runs, d.step_k), (n, 16, Some(n)));
        assert_eq!(d.remaining(), 8 - n);
    }
    guard(
        ziehen(m, 92, aid, Some(&s1), true),
        "all 8 program starts of step wf.schritt-s1",
    );
    // die Prüfläufe desselben Schritts sind unberührt
    let d = ziehen(m, 10, aid, Some(&s1), false).expect("pruefung");
    assert_eq!((d.k, d.step_k, d.remaining()), (2, Some(2), 6));
    // der andere Schritt hat seine eigenen Starts; mit dem letzten ist nur diese Art verbraucht
    for n in 1..=8 {
        ziehen(m, 10 + n, aid, Some(&s2), true).expect("start");
    }
    guard(
        ziehen(m, 93, aid, Some(&s2), true),
        &format!("all 16 program starts of approval {aid} are used"),
    );
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Granted);
    assert_eq!(m.program_starts(aid, None).expect("zahl"), 16);
    for s in [&s1, &s2] {
        assert_eq!(m.program_starts(aid, Some(s)).expect("zahl"), 8);
    }
    assert_eq!(m.step_check_runs(aid, &s1).expect("zahl"), 2);
    assert_eq!(m.step_check_runs(aid, &s2).expect("zahl"), 0);
    ziehen(m, 20, aid, Some(&s2), false).expect("pruefung");
    assert!(m.projection_matches_events().expect("proj"));
}

/// Ohne `max_starts` gibt es keinen Start, und sind die Prüfläufe verbraucht, auch mit nicht mehr.
#[test]
fn start_nur_mit_max_starts_und_gueltiger_freigabe() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf", 1);
    let aid = frei(m, "wf", 2, None);
    let cp = m.check_plan("wf").expect("lesen").expect("plan");
    assert_eq!(cp.max_starts, 0);
    guard(ziehen(m, 1, aid, None, true), "all 0 program starts");
    ziehen(m, 2, aid, None, false).expect("pruefung wie bisher");

    let aid = frei(m, "wf", 1, Some(3));
    ziehen(m, 3, aid, None, true).expect("start");
    // Zeit abgelaufen: kein Start (W-5)
    u.zeit.store(T0 + 5 * STUNDE, Ordering::SeqCst);
    assert!(ziehen(m, 4, aid, None, true).is_err());
    u.zeit.store(T0, Ordering::SeqCst);
    ziehen(m, 5, aid, None, false).expect("letzte Pruefung");
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Consumed);
    assert!(ziehen(m, 6, aid, None, true).is_err());
    assert_eq!(m.program_starts(aid, None).expect("zahl"), 1);
    assert!(m.projection_matches_events().expect("proj"));
}

/// Nur das System zieht einen Start (W-1); ein geänderter Plan trägt ihn nicht mehr (W-3).
#[test]
fn start_mit_denselben_waechtern() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf", 1);
    let aid = frei(m, "wf", 2, Some(2));
    kind(m, "wf", "wf.pruef-1");
    for wer in [user(), Principal::Agent("goose".into())] {
        let r = m.draw_program_start("wf.pruef-1", aid, None, "Start", &wer);
        assert!(matches!(r, Err(TaskError::NotAuthorized { .. })), "{r:?}");
    }
    vorlegen(m, "wf", &plan(2, Some(json!(1)))).expect("anderer Plan");
    let r = m.draw_program_start("wf.pruef-1", aid, None, "Start", &sys());
    assert!(matches!(r, Err(TaskError::GuardFailed { .. })), "{r:?}");
    assert_eq!(m.program_starts(aid, None).expect("zahl"), 0);
}

/// `max_starts` hat dieselben Grenzen wie `max_laeufe` und braucht einen Testschritt.
#[test]
fn grenzen_von_max_starts() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf", 2);
    for n in [json!(0), json!(17), json!(-1), json!("8"), Value::Null] {
        guard(
            vorlegen(m, "wf", &plan(8, Some(n))),
            "max_starts must be 1..16",
        );
    }
    let mut ohne_test = plan(8, Some(json!(1)));
    ohne_test["rezepte"] = json!([{ "name": "lib" }]);
    guard(vorlegen(m, "wf", &ohne_test), "needs a recipe with a test");
    vorlegen(m, "wf", &plan(8, Some(json!(16)))).expect("genau die Grenze");
}

/// Auch mit vollständigen Angaben belegt ein Start weder einen Prüflauf noch einen Schritt oder den
/// ganzen Auftrag.
#[test]
fn start_ist_nie_nachweis() {
    let mut u = umgebung();
    let m = &mut u.m;
    let wa = workflow(m, "wf", 1);
    let aid = frei(m, "wf", 4, Some(4));
    let s1 = schritt(m, "wf", "s1", wa);
    m.transition(&s1, TaskState::Running, mit(vec![]), &sys())
        .expect("running");
    let sha = m.check_plan("wf").expect("lesen").expect("plan").sha256;
    for (id, start) in [("wf.pruef-1", true), ("wf.pruef-2", false)] {
        kind(m, "wf", id);
        if start {
            m.draw_program_start(id, aid, Some(&s1), "Start", &sys())
        } else {
            m.draw_check_run_for(id, aid, Some(&s1), "Pruefung", &sys())
        }
        .expect("ziehung");
        for (s, e) in [
            (TaskState::Running, vec![]),
            (TaskState::Validating, vec![]),
            (
                TaskState::Completed,
                vec![
                    ev("build", "kette"),
                    ev(FILE_STATE_EVIDENCE, D1),
                    ev(RECIPE_EVIDENCE, "lib"),
                ],
            ),
        ] {
            m.transition(id, s, mit(e), &sys()).expect("prueflauf");
        }
        let nachweis = format!("{id}:{D1}");
        assert_eq!(
            m.check_run_passed("wf", &sha, "lib", &nachweis)
                .expect("lesen"),
            !start
        );
        if start {
            m.transition(&s1, TaskState::Validating, mit(vec![]), &sys())
                .expect("validating");
            let schritt = m.transition(
                &s1,
                TaskState::Completed,
                mit(vec![ev(STEP_EVIDENCE, id)]),
                &sys(),
            );
            assert!(schritt.is_err(), "{schritt:?}");
        } else {
            m.transition(
                &s1,
                TaskState::Completed,
                mit(vec![ev(STEP_EVIDENCE, id)]),
                &sys(),
            )
            .expect("mit einem Prueflauf");
        }
    }
    m.transition("wf", TaskState::Validating, mit(vec![]), &sys())
        .expect("validating");
    let plan = m.work_plan("wf").expect("lesen").expect("plan").sha256;
    // Der Start belegt nicht einmal `lib`; mit dem Prüflauf fehlt nur noch das andere Rezept.
    for (lauf, fehlt) in [("wf.pruef-1", "lib"), ("wf.pruef-2", "tests")] {
        let r = m.transition(
            "wf",
            TaskState::Completed,
            mit(vec![
                ev(WORK_PLAN_EVIDENCE, &plan),
                ev(CHECK_PLAN_EVIDENCE, &format!("{lauf}:{D1}")),
            ]),
            &sys(),
        );
        guard(r, &format!("no passed check run of recipe {fehlt} "));
    }
}
