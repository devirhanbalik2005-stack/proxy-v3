//! AP 4.E-1: approval per check plan (specification 4.E-1, guards W-1 to W-7, attack cases A-1
//! to A-7, A-9 to A-11 and A-14; A-8, A-12 and A-13 are tested in `proxy-sandbox`).
//!
//! AP 4.E-b: test draws (guards WT-1 to WT-6, attack cases B-2 to B-4 and B-14).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_store::{Clock, Store};
use proxy_tasks::{
    check_plan_sha256, ApprovalStatus, CheckStatus, Evidence, Principal, TaskError, TaskManager,
    TaskState, TransitionInput, CHECK_PLAN_EVIDENCE, FILE_STATE_EVIDENCE,
    MAX_CHECK_PLAN_VALIDITY_MS, PROGRAM_STORED_EVENT, RECIPE_EVIDENCE, TEST_EVIDENCE,
};
use serde_json::{json, Value};

const T0: i64 = 1_765_400_000_000;
const STUNDE: i64 = 60 * 60 * 1000;
const SHA2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const D1: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";
const D2: &str = "d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2";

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

fn ein(reason: &str) -> TransitionInput {
    TransitionInput {
        reason: reason.into(),
        ..Default::default()
    }
}

fn plan(max: u32, bis: i64) -> Value {
    json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
            "max_laeufe": max, "gueltig_bis_ms": bis })
}

/// Haupt-Task bis RUNNING (normale Freigabe).
fn haupt(m: &mut TaskManager, id: &str) {
    m.create(id, "Haupt", None, &[], &user()).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, ein("x"), &user()).expect("schritt");
    }
    let a = m.request_approval(id, "lauf:haupt", &sys()).expect("req");
    m.decide(a.id, true, &user()).expect("decide");
    m.transition(
        id,
        TaskState::Ready,
        TransitionInput {
            approval_id: Some(a.id),
            ..ein("ready")
        },
        &user(),
    )
    .expect("ready");
    m.transition(id, TaskState::Running, ein("run"), &sys())
        .expect("running");
}

/// Prüfplan vorlegen und freigeben.
/// Plan mit seinem kanonischen Hash vorlegen.
fn vorlegen(
    m: &mut TaskManager,
    parent: &str,
    p: &Value,
) -> Result<proxy_tasks::Approval, TaskError> {
    m.present_check_plan(parent, &check_plan_sha256(p), p, &sys())
}

fn plan_frei(m: &mut TaskManager, parent: &str, max: u32) -> i64 {
    let p = plan(max, T0 + 4 * STUNDE);
    let a = vorlegen(m, parent, &p).expect("vorlegen");
    assert_eq!(a.subject, format!("pruefplan:{}", check_plan_sha256(&p)));
    assert_eq!(a.status, ApprovalStatus::Pending);
    m.decide(a.id, true, &user()).expect("freigeben");
    a.id
}

/// Prüf-Task bis AWAITING_APPROVAL (vom System).
fn pruef_task(m: &mut TaskManager, parent: &str, id: &str) {
    m.create(id, "Pruefung", Some(parent), &[], &sys())
        .expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, ein("x"), &sys()).expect("schritt");
    }
}

fn ziehen(m: &mut TaskManager, child: &str, aid: i64) -> Result<proxy_tasks::CheckDraw, TaskError> {
    m.draw_check_run(child, aid, "Pruefung", &sys())
        .map(|(t, d)| {
            assert_eq!(t.state, TaskState::Ready);
            d
        })
}

fn guard(r: Result<proxy_tasks::CheckDraw, TaskError>, teil: &str) {
    match r {
        Err(TaskError::GuardFailed { reason, .. }) => {
            assert!(reason.contains(teil), "{reason:?} enthaelt nicht {teil:?}")
        }
        other => panic!("GuardFailed mit {teil:?} erwartet: {other:?}"),
    }
}

fn ev(check: &str, reference: &str) -> Evidence {
    Evidence {
        check: check.into(),
        status: CheckStatus::Passed,
        reference: reference.into(),
    }
}

/// Prüf-Task nach der Ziehung mit PASS abschließen.
fn bestanden(m: &mut TaskManager, child: &str, dateistand: &str, rezept: &str) {
    m.transition(child, TaskState::Running, ein("kette"), &sys())
        .expect("running");
    m.transition(child, TaskState::Validating, ein("kette ok"), &sys())
        .expect("validating");
    m.transition(
        child,
        TaskState::Completed,
        TransitionInput {
            evidence: vec![
                ev("build", "kette:abc"),
                ev(FILE_STATE_EVIDENCE, dateistand),
                ev(RECIPE_EVIDENCE, rezept),
            ],
            ..ein("PASS")
        },
        &sys(),
    )
    .expect("completed");
}

#[test]
fn ziehungen_bis_zum_kontingent_dann_verbraucht() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    for k in 1..=8_u32 {
        let c = format!("c{k}");
        pruef_task(m, "h", &c);
        let d = ziehen(m, &c, aid).expect("ziehung");
        assert_eq!((d.k, d.max_runs, d.approval_id), (k, 8, aid));
        assert_eq!(d.parent_id, "h");
        assert_eq!(d.plan_sha256, check_plan_sha256(&plan(8, T0 + 4 * STUNDE)));
        assert_eq!(m.ready_approval(&c).expect("ra"), Some(aid));
        assert_eq!(m.ready_draw(&c).expect("rd"), Some(d));
        let status = m.approval(aid).expect("a").status;
        let erwartet = if k < 8 {
            ApprovalStatus::Granted
        } else {
            ApprovalStatus::Consumed
        };
        assert_eq!(status, erwartet, "nach Ziehung {k}");
    }
    // A-1: neunte Ziehung
    pruef_task(m, "h", "c9");
    let r = ziehen(m, "c9", aid);
    assert!(
        matches!(r, Err(TaskError::ApprovalState { ref status, .. }) if status == "CONSUMED"),
        "{r:?}"
    );
    assert_eq!(m.get("c9").expect("c9").state, TaskState::AwaitingApproval);
    assert!(m.projection_matches_events().expect("proj"));
    // Haupt-Task bleibt RUNNING; normale Läufe brauchen weiter eine eigene Freigabe
    assert_eq!(m.ready_draw("h").expect("rd"), None);
}

/// A-14: Projektion manipuliert (Freigabe wieder GRANTED); die Ziehung zählt aus den Ereignissen.
#[test]
fn a14_manipulierte_projektion_setzt_den_zaehler_nicht_zurueck() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 2);
    for c in ["c1", "c2"] {
        pruef_task(m, "h", c);
        ziehen(m, c, aid).expect("ziehung");
    }
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Consumed);
    m.store()
        .conn()
        .execute(
            "UPDATE approvals SET status = 'GRANTED' WHERE id = ?1",
            [aid],
        )
        .expect("manipulieren");
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Granted);
    assert!(!m.projection_matches_events().expect("proj"));
    pruef_task(m, "h", "c3");
    let r = ziehen(m, "c3", aid);
    assert!(
        matches!(r, Err(TaskError::ApprovalState { ref status, .. }) if status.contains("events")),
        "{r:?}"
    );
    assert_eq!(m.get("c3").expect("c3").state, TaskState::AwaitingApproval);
}

#[test]
fn w4_zaehlt_ziehungen_aus_den_ereignissen() {
    // Kontingent 3, eine Ziehung, Projektion auf GRANTED: Zähler aus Ereignissen = 1
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 3);
    pruef_task(m, "h", "c1");
    ziehen(m, "c1", aid).expect("1");
    pruef_task(m, "h", "c2");
    assert_eq!(ziehen(m, "c2", aid).expect("2").k, 2);
    pruef_task(m, "h", "c3");
    assert_eq!(ziehen(m, "c3", aid).expect("3").k, 3);
    pruef_task(m, "h", "c4");
    assert!(ziehen(m, "c4", aid).is_err());
}

#[test]
fn a2_nur_kinder_des_freigabe_tasks_ziehen() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    haupt(m, "anderer");
    let aid = plan_frei(m, "h", 8);
    pruef_task(m, "anderer", "fremd");
    guard(ziehen(m, "fremd", aid), "belongs to task h");
    // Task ohne Eltern
    m.create("waise", "x", None, &[], &sys()).expect("c");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("waise", s, ein("x"), &sys()).expect("s");
    }
    guard(ziehen(m, "waise", aid), "has no parent");
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Granted);
}

#[test]
fn a3_plan_nach_der_freigabe_geaendert() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid1 = plan_frei(m, "h", 8);
    pruef_task(m, "h", "c1");
    ziehen(m, "c1", aid1).expect("vorher gueltig");
    // neuer Plan: alte Freigabe passt nicht mehr, neue ist noch nicht erteilt
    let neu = plan(8, T0 + STUNDE);
    let a2 = vorlegen(m, "h", &neu).expect("neuer plan");
    assert_eq!(
        m.check_plan("h").expect("cp").expect("plan").sha256,
        check_plan_sha256(&neu)
    );
    pruef_task(m, "h", "c2");
    guard(ziehen(m, "c2", aid1), "the latest plan is");
    let r = ziehen(m, "c2", a2.id);
    assert!(
        matches!(r, Err(TaskError::ApprovalState { ref status, .. }) if status == "PENDING"),
        "{r:?}"
    );
    m.decide(a2.id, true, &user()).expect("freigeben");
    assert_eq!(ziehen(m, "c2", a2.id).expect("neu").k, 1);
}

#[test]
fn a4_ziehung_nach_ablauf() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    pruef_task(m, "h", "c1");
    u.zeit.store(T0 + 4 * STUNDE - 1, Ordering::SeqCst);
    ziehen(m, "c1", aid).expect("1 ms vorher");
    pruef_task(m, "h", "c2");
    u.zeit.store(T0 + 4 * STUNDE, Ordering::SeqCst);
    guard(ziehen(m, "c2", aid), "expired");
}

#[test]
fn a5_agenten_und_benutzer_ziehen_nicht() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    pruef_task(m, "h", "c1");
    for p in [Principal::Agent("coder".into()), user()] {
        let r = m.draw_check_run("c1", aid, "x", &p);
        assert!(matches!(r, Err(TaskError::NotAuthorized(_))), "{r:?}");
    }
    assert_eq!(m.get("c1").expect("c1").state, TaskState::AwaitingApproval);
}

#[test]
fn a6_ziehung_nach_zurueckziehen() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    pruef_task(m, "h", "c1");
    ziehen(m, "c1", aid).expect("1");
    m.cancel_approval(aid, &user()).expect("zurueckziehen");
    pruef_task(m, "h", "c2");
    let r = ziehen(m, "c2", aid);
    assert!(
        matches!(r, Err(TaskError::ApprovalState { ref status, .. }) if status == "CANCELLED"),
        "{r:?}"
    );
}

#[test]
fn a7_haupt_task_nicht_running_oder_validating() {
    let mut u = umgebung();
    let m = &mut u.m;
    // VALIDATING erlaubt
    haupt(m, "v");
    let av = plan_frei(m, "v", 8);
    m.transition("v", TaskState::Validating, ein("pruefen"), &sys())
        .expect("validating");
    pruef_task(m, "v", "cv");
    ziehen(m, "cv", av).expect("VALIDATING erlaubt");
    // BLOCKED und FAILED
    for (h, ziel) in [("b", TaskState::Blocked), ("f", TaskState::Failed)] {
        haupt(m, h);
        let aid = plan_frei(m, h, 8);
        pruef_task(m, h, &format!("c{h}"));
        m.transition(h, ziel, ein("x"), &sys()).expect("ziel");
        guard(
            ziehen(m, &format!("c{h}"), aid),
            "not RUNNING or VALIDATING",
        );
    }
    // COMPLETED (mit PASS der ersten Ziehung)
    bestanden(m, "cv", D1, "lib");
    m.transition(
        "v",
        TaskState::Completed,
        TransitionInput {
            evidence: vec![ev(CHECK_PLAN_EVIDENCE, &format!("cv:{D1}"))],
            ..ein("fertig")
        },
        &sys(),
    )
    .expect("completed");
    // Ein Kind eines abgeschlossenen Task anzulegen bleibt möglich; ziehen nicht
    assert_eq!(m.approval(av).expect("a").status, ApprovalStatus::Granted);
    pruef_task(m, "v", "cv2");
    guard(ziehen(m, "cv2", av), "not RUNNING or VALIDATING");
}

#[test]
fn w7_nur_frische_pruef_tasks_des_systems() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    // vom Agenten angelegt
    m.create(
        "agent",
        "x",
        Some("h"),
        &[],
        &Principal::Agent("coder".into()),
    )
    .expect("c");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("agent", s, ein("x"), &sys()).expect("s");
    }
    guard(ziehen(m, "agent", aid), "not a fresh check task");
    // Umweg über PLANNING
    pruef_task(m, "h", "umweg");
    m.transition("umweg", TaskState::Planning, ein("x"), &sys())
        .expect("p");
    m.transition("umweg", TaskState::AwaitingApproval, ein("x"), &sys())
        .expect("aa");
    guard(ziehen(m, "umweg", aid), "not a fresh check task");
    // gleich lang, aber über BLOCKED statt ANALYZING
    m.create("blockiert", "x", Some("h"), &[], &sys())
        .expect("c");
    for s in [
        TaskState::Blocked,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("blockiert", s, ein("x"), &sys()).expect("s");
    }
    guard(ziehen(m, "blockiert", aid), "not a fresh check task");
    // mit Abhängigkeit
    m.create("dep", "x", Some("h"), &["h"], &sys()).expect("c");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("dep", s, ein("x"), &sys()).expect("s");
    }
    guard(ziehen(m, "dep", aid), "no dependencies");
    // zweite Ziehung desselben Prüf-Task (READY -> BLOCKED -> PLANNING -> AWAITING_APPROVAL)
    pruef_task(m, "h", "zweimal");
    ziehen(m, "zweimal", aid).expect("erste");
    for s in [
        TaskState::Blocked,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("zweimal", s, ein("x"), &sys()).expect("s");
    }
    guard(ziehen(m, "zweimal", aid), "not a fresh check task");
    // nicht in AWAITING_APPROVAL
    m.create("neu", "x", Some("h"), &[], &sys()).expect("c");
    let r = ziehen(m, "neu", aid);
    assert!(
        matches!(r, Err(TaskError::TransitionNotAllowed { .. })),
        "{r:?}"
    );
    assert!(m.projection_matches_events().expect("proj"));
}

/// A-9: Prüfplan-Freigabe direkt für READY des Haupt-Task; dazu `consume_approval` und
/// `request_approval` mit dem Präfix.
#[test]
fn a9_pruefplan_freigabe_nicht_fuer_den_eigenen_task() {
    let mut u = umgebung();
    let m = &mut u.m;
    m.create("h", "Haupt", None, &[], &user()).expect("c");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("h", s, ein("x"), &user()).expect("s");
    }
    let aid = plan_frei(m, "h", 8);
    let r = m.transition(
        "h",
        TaskState::Ready,
        TransitionInput {
            approval_id: Some(aid),
            ..ein("ready")
        },
        &user(),
    );
    assert!(
        matches!(r, Err(TaskError::GuardFailed { ref reason, .. }) if reason.contains("check-plan approval")),
        "{r:?}"
    );
    let r = m.atomic(|t| t.consume_approval(aid, "h", &sys()));
    assert!(matches!(r, Err(TaskError::GuardFailed { .. })), "{r:?}");
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Granted);
    let r = m.request_approval("h", &format!("pruefplan:{SHA2}"), &sys());
    assert!(
        matches!(r, Err(TaskError::GuardFailed { ref reason, .. }) if reason.contains("present_check_plan")),
        "{r:?}"
    );
}

/// A-10: normale Freigabe des Haupt-Task als Prüfplan-Freigabe ziehen.
#[test]
fn a10_normale_freigabe_ist_keine_pruefplan_freigabe() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    plan_frei(m, "h", 8);
    let normal = m.request_approval("h", "lauf:x", &sys()).expect("req");
    m.decide(normal.id, true, &user()).expect("decide");
    pruef_task(m, "h", "c1");
    guard(ziehen(m, "c1", normal.id), "not a check-plan approval");
}

/// A-11: Abschluss des Haupt-Task nur mit PASS zum angegebenen Dateistand des letzten Plans.
#[test]
fn a11_abschluss_nur_mit_pass_zum_dateistand() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    pruef_task(m, "h", "c1");
    ziehen(m, "c1", aid).expect("z");
    bestanden(m, "c1", D1, "lib");
    m.transition("h", TaskState::Validating, ein("pruefen"), &sys())
        .expect("v");
    let abschluss = |m: &mut TaskManager, evidence: Vec<Evidence>| {
        m.transition(
            "h",
            TaskState::Completed,
            TransitionInput {
                evidence,
                ..ein("fertig")
            },
            &sys(),
        )
    };
    let abgelehnt = |r: Result<proxy_tasks::Task, TaskError>| {
        assert!(
            matches!(r, Err(TaskError::GuardFailed { ref reason, .. }) if reason.contains("no passed check run")),
            "{r:?}"
        )
    };
    // ohne Prüfplan-Nachweis
    abgelehnt(abschluss(m, vec![ev("unit-tests", "log")]));
    // älterer oder anderer Dateistand
    abgelehnt(abschluss(
        m,
        vec![ev(CHECK_PLAN_EVIDENCE, &format!("c1:{D2}"))],
    ));
    // unbekannter Prüf-Task, kaputte Referenz
    abgelehnt(abschluss(
        m,
        vec![ev(CHECK_PLAN_EVIDENCE, &format!("cx:{D1}"))],
    ));
    abgelehnt(abschluss(m, vec![ev(CHECK_PLAN_EVIDENCE, "c1")]));
    // Prüf-Task gescheitert
    pruef_task(m, "h", "c2");
    ziehen(m, "c2", aid).expect("z");
    m.transition("c2", TaskState::Running, ein("k"), &sys())
        .expect("r");
    m.transition("c2", TaskState::Failed, ein("Fehler"), &sys())
        .expect("f");
    abgelehnt(abschluss(
        m,
        vec![ev(CHECK_PLAN_EVIDENCE, &format!("c2:{D1}"))],
    ));
    // anderes Rezept
    pruef_task(m, "h", "c3");
    ziehen(m, "c3", aid).expect("z");
    bestanden(m, "c3", D1, "test");
    abgelehnt(abschluss(
        m,
        vec![ev(CHECK_PLAN_EVIDENCE, &format!("c3:{D1}"))],
    ));
    // PASS eines anderen Haupt-Task
    haupt(m, "h2");
    let a2 = plan_frei(m, "h2", 8);
    pruef_task(m, "h2", "f1");
    ziehen(m, "f1", a2).expect("z");
    bestanden(m, "f1", D1, "lib");
    abgelehnt(abschluss(
        m,
        vec![ev(CHECK_PLAN_EVIDENCE, &format!("f1:{D1}"))],
    ));
    // gültig
    abschluss(m, vec![ev(CHECK_PLAN_EVIDENCE, &format!("c1:{D1}"))]).expect("PASS zum Dateistand");
    assert_eq!(m.get("h").expect("h").state, TaskState::Completed);
    assert!(m.projection_matches_events().expect("proj"));
}

/// A-11: nach einem neuen Plan zählt ein PASS des alten Plans nicht mehr.
#[test]
fn a11_pass_eines_alten_plans_reicht_nicht() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_frei(m, "h", 8);
    pruef_task(m, "h", "c1");
    ziehen(m, "c1", aid).expect("z");
    bestanden(m, "c1", D1, "lib");
    vorlegen(m, "h", &plan(8, T0 + STUNDE)).expect("neuer plan");
    m.transition("h", TaskState::Validating, ein("pruefen"), &sys())
        .expect("v");
    let r = m.transition(
        "h",
        TaskState::Completed,
        TransitionInput {
            evidence: vec![ev(CHECK_PLAN_EVIDENCE, &format!("c1:{D1}"))],
            ..ein("fertig")
        },
        &sys(),
    );
    assert!(matches!(r, Err(TaskError::GuardFailed { .. })), "{r:?}");
    // Ohne Prüfplan bleibt der Abschluss wie bisher (nur Nachweise)
    haupt(m, "ohne");
    m.transition("ohne", TaskState::Validating, ein("v"), &sys())
        .expect("v");
    m.transition(
        "ohne",
        TaskState::Completed,
        TransitionInput {
            evidence: vec![ev("unit-tests", "log")],
            ..ein("fertig")
        },
        &sys(),
    )
    .expect("ohne Plan");
}

#[test]
fn vorlegen_prueft_kontingent_gueltigkeit_und_hash() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let ok = plan(8, T0 + STUNDE);
    for p in [Principal::Agent("coder".into()), user()] {
        let r = m.present_check_plan("h", &check_plan_sha256(&ok), &ok, &p);
        assert!(matches!(r, Err(TaskError::NotAuthorized(_))), "{r:?}");
    }
    let falsch = |m: &mut TaskManager, sha: &str, p: Value| {
        let r = m.present_check_plan("h", sha, &p, &sys());
        assert!(
            matches!(r, Err(TaskError::GuardFailed { .. })),
            "{sha} {p}: {r:?}"
        );
    };
    let ok_sha = check_plan_sha256(&ok);
    falsch(m, &ok_sha.to_uppercase(), ok.clone());
    falsch(m, &ok_sha[..63], ok.clone());
    // richtige Form, aber Hash eines anderen Plans
    falsch(m, &check_plan_sha256(&plan(7, T0 + STUNDE)), ok.clone());
    falsch(m, SHA2, ok.clone());
    for p in [
        plan(0, T0 + STUNDE),
        plan(9, T0 + STUNDE),
        plan(8, T0),
        plan(8, T0 + MAX_CHECK_PLAN_VALIDITY_MS + 1),
    ] {
        falsch(m, &check_plan_sha256(&p), p.clone());
    }
    for p in [
        json!({ "max_laeufe": 8, "gueltig_bis_ms": T0 + STUNDE, "rezepte": [] }),
        json!({ "max_laeufe": 8, "gueltig_bis_ms": T0 + STUNDE,
                "rezepte": [{ "name": "a" }, { "name": "a" }] }),
    ] {
        falsch(m, &check_plan_sha256(&p), p.clone());
    }
    let p24 = plan(8, T0 + MAX_CHECK_PLAN_VALIDITY_MS);
    let a = vorlegen(m, "h", &p24).expect("genau 24 Stunden");
    let cp = m.check_plan("h").expect("cp").expect("plan");
    assert_eq!(
        (cp.sha256.as_str(), cp.max_runs, cp.valid_until_ms),
        (
            check_plan_sha256(&p24).as_str(),
            8,
            T0 + MAX_CHECK_PLAN_VALIDITY_MS
        )
    );
    assert_eq!(cp.plan, p24);
    assert_eq!(cp.plan["projekt"], "clib");
    let kinds: Vec<String> = m
        .store()
        .task_events("h")
        .expect("ev")
        .into_iter()
        .map(|e| e.kind)
        .rev()
        .take(2)
        .collect();
    assert_eq!(kinds, ["approval.requested", "pruefplan.vorgelegt"]);
    assert_eq!(a.task_id, "h");
    // Version 1 führt nichts aus: kein Feld im Ereignis
    let vorgelegt = |m: &TaskManager| -> Value {
        let e = m
            .store()
            .task_events("h")
            .expect("ev")
            .into_iter()
            .rev()
            .find(|e| e.kind == "pruefplan.vorgelegt")
            .expect("vorgelegt");
        serde_json::from_str(&e.payload).expect("json")
    };
    assert!(vorgelegt(m).get("fuehrt_programme_aus").is_none());
    // AP 4.E-b: Testschritt nur in Version 2, das Ereignis nennt die Rezepte mit Testschritt
    let mut mit_test = plan(8, T0 + STUNDE);
    mit_test["rezepte"] = json!([{ "name": "lib" },
                                 { "name": "tests", "test": { "wandzeit_s": 60 } }]);
    falsch(m, &check_plan_sha256(&mit_test), mit_test.clone());
    mit_test["version"] = json!(2);
    vorlegen(m, "h", &mit_test).expect("Version 2 mit Testschritt");
    assert_eq!(vorgelegt(m)["fuehrt_programme_aus"], json!(["tests"]));
    // abgeschlossener Task
    m.transition("h", TaskState::Failed, ein("x"), &sys())
        .expect("f");
    let r = vorlegen(m, "h", &ok);
    assert!(matches!(r, Err(TaskError::GuardFailed { .. })), "{r:?}");
    assert!(m.projection_matches_events().expect("proj"));
}

// --- AP 4.E-b: Testlauf aus der Ziehung des Prüf-Task --------------------------------------

/// Plan der Version 2: Rezept `tests` mit Testschritt, Rezept `lib` ohne.
fn plan_mit_test(max: u32, bis: i64) -> Value {
    json!({ "version": 2, "projekt": "clib",
            "rezepte": [{ "name": "lib" }, { "name": "tests", "test": { "wandzeit_s": 60 } }],
            "max_laeufe": max, "gueltig_bis_ms": bis })
}

fn plan_mit_test_frei(m: &mut TaskManager, parent: &str, max: u32) -> i64 {
    let p = plan_mit_test(max, T0 + 4 * STUNDE);
    let a = vorlegen(m, parent, &p).expect("vorlegen v2");
    m.decide(a.id, true, &user()).expect("freigeben");
    a.id
}

/// Prüf-Task gezogen, Kette bestanden: `VALIDATING`.
fn kette_bestanden(m: &mut TaskManager, parent: &str, child: &str, aid: i64) {
    pruef_task(m, parent, child);
    ziehen(m, child, aid).expect("Ziehung");
    m.transition(child, TaskState::Running, ein("kette"), &sys())
        .expect("running");
    m.transition(child, TaskState::Validating, ein("kette ok"), &sys())
        .expect("validating");
}

/// Hält fest, dass der Prüfling von `rezept` aus der Ziehung `k` des Prüf-Task `child` abgelegt
/// wurde (wie der Harness, WT-3/WT-5).
fn abgelegt(m: &mut TaskManager, child: &str, rezept: &str, k: u32, hash: &str) {
    let parent = m.get(child).expect("child").parent_id.expect("parent");
    let sha = m
        .check_plan(&parent)
        .expect("plan")
        .expect("vorgelegt")
        .sha256;
    m.record(
        child,
        PROGRAM_STORED_EVENT,
        json!({ "pruefplan_sha256": sha, "k": k, "rezept": rezept, "programm": "t.exe",
                "sha256": hash, "groesse": 3 }),
        &sys(),
    )
    .expect("abgelegt");
}

/// `k` der Prüfplan-Ziehung des Prüf-Task `child`.
fn ziehung_k(m: &TaskManager, child: &str) -> u32 {
    let ev = m.store().task_events(child).expect("ev");
    let e = ev
        .iter()
        .find(|e| e.kind == "approval.drawn")
        .expect("gezogen");
    let p: Value = serde_json::from_str(&e.payload).expect("json");
    u32::try_from(p["k"].as_u64().expect("k")).expect("u32")
}

/// Ablage wie der Harness: Rezept `tests` aus der eigenen Ziehung von `child`.
fn tests_abgelegt(m: &mut TaskManager, child: &str) {
    let k = ziehung_k(m, child);
    abgelegt(m, child, "tests", k, H);
}

const H: &str = "8f434346648f6b96df89dda901c5176b10a6d83961dd3c1ac88b59b2dc327aa4";

fn test_ziehen(
    m: &mut TaskManager,
    test: &str,
    rezept: &str,
) -> Result<proxy_tasks::TestDraw, TaskError> {
    m.draw_test_run(test, rezept, "Testlauf", &sys())
        .map(|(t, d)| {
            assert_eq!(t.state, TaskState::Ready);
            d
        })
}

fn test_guard(r: Result<proxy_tasks::TestDraw, TaskError>, teil: &str) {
    match r {
        Err(TaskError::GuardFailed { reason, .. }) => {
            assert!(reason.contains(teil), "{reason:?} enthaelt nicht {teil:?}")
        }
        other => panic!("GuardFailed mit {teil:?} erwartet: {other:?}"),
    }
}

/// Test-Task bis `COMPLETED` (bestanden) oder `FAILED`.
fn test_laeuft(m: &mut TaskManager, test: &str, bestanden: bool) {
    m.transition(test, TaskState::Running, ein("start"), &sys())
        .expect("running");
    m.transition(test, TaskState::Validating, ein("ende"), &sys())
        .expect("validating");
    if bestanden {
        m.transition(
            test,
            TaskState::Completed,
            TransitionInput {
                evidence: vec![ev(TEST_EVIDENCE, "exit 0")],
                ..ein("Test PASS")
            },
            &sys(),
        )
        .expect("completed");
    } else {
        m.transition(test, TaskState::Failed, ein("Test FAIL"), &sys())
            .expect("failed");
    }
}

/// AP 4.K-a (ADR-028), AP 4.K-d (V4) und MA-03 (ADR-033): Testschritte gibt es ab Version 2, bisher
/// bis Version 5; das Ereignis nennt sie in jeder davon, und der Abschluss verlangt den Testlauf wie
/// bei Version 2.
#[test]
fn testschritt_ab_version_2() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    for (version, gut) in [
        (1, false),
        (2, true),
        (3, true),
        (4, true),
        (5, true),
        (6, false),
    ] {
        let mut p = plan_mit_test(2, T0 + 4 * STUNDE);
        p["version"] = json!(version);
        let r = vorlegen(m, "h", &p);
        if gut {
            r.expect("vorlegen");
        } else {
            let e = r.expect_err("abgelehnt").to_string();
            assert!(e.contains("version 2 to 5"), "{e}");
        }
    }
    let genannt: Vec<Value> = m
        .store()
        .task_events("h")
        .expect("ev")
        .into_iter()
        .filter(|e| e.kind == "pruefplan.vorgelegt")
        .map(|e| e.payload_value().expect("json")["fuehrt_programme_aus"].clone())
        .collect();
    assert_eq!(genannt, vec![json!(["tests"]); 4]);
    let mut p = plan_mit_test(2, T0 + 4 * STUNDE);
    p["version"] = json!(3);
    let a = vorlegen(m, "h", &p).expect("v3");
    m.decide(a.id, true, &user()).expect("freigeben");
    kette_bestanden(m, "h", "c1", a.id);
    let r = m.transition("c1", TaskState::Completed, ein("fertig"), &sys());
    assert!(r.is_err(), "ohne Testlauf kein Abschluss: {r:?}");
}

#[test]
fn wt_testlauf_aus_der_ziehung_ohne_kontingent() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_mit_test_frei(m, "h", 2);
    kette_bestanden(m, "h", "c1", aid);
    pruef_task(m, "c1", "c1.test");
    // WT-1: nur das System
    for p in [Principal::Agent("coder".into()), user()] {
        let r = m.draw_test_run("c1.test", "tests", "x", &p);
        assert!(matches!(r, Err(TaskError::NotAuthorized(_))), "{r:?}");
    }
    // WT-3 / B-2: Rezept ohne Testschritt
    test_guard(test_ziehen(m, "c1.test", "lib"), "no test step");
    test_guard(test_ziehen(m, "c1.test", "gibt-es-nicht"), "no test step");
    // WT-3/WT-5: nur mit festgehaltener Ablage dieses Rezepts aus dieser Ziehung
    test_guard(test_ziehen(m, "c1.test", "tests"), "no stored program");
    abgelegt(m, "c1", "tests", 2, H);
    test_guard(test_ziehen(m, "c1.test", "tests"), "no stored program");
    abgelegt(m, "c1", "lib", 1, H);
    test_guard(test_ziehen(m, "c1.test", "tests"), "no stored program");
    abgelegt(m, "c1", "tests", 1, "kein-hash");
    test_guard(test_ziehen(m, "c1.test", "tests"), "no stored program");
    abgelegt(m, "c1", "tests", 1, H);
    let d = test_ziehen(m, "c1.test", "tests").expect("Testziehung");
    assert_eq!(d.program_sha256, H);
    assert_eq!(
        (
            d.approval_id,
            d.check_task.as_str(),
            d.main_task.as_str(),
            d.k
        ),
        (aid, "c1", "h", 1)
    );
    assert_eq!(d.recipe, "tests");
    // READY über die Testziehung, nicht über eine Prüfplan-Ziehung
    assert_eq!(m.ready_test_draw("c1.test").expect("rd"), Some(d.clone()));
    assert_eq!(m.ready_draw("c1.test").expect("rd"), None);
    assert_eq!(m.ready_approval("c1.test").expect("ra"), Some(aid));
    assert_eq!(m.ready_test_draw("c1").expect("rd"), None);
    // kein Kontingent verbraucht: zweite Ziehung möglich, danach verbraucht
    kette_bestanden(m, "h", "c2", aid);
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Consumed);
    // WT-6: auch nach der letzten Ziehung (verbraucht) darf ihr Testlauf laufen
    pruef_task(m, "c2", "c2.test");
    tests_abgelegt(m, "c2");
    test_ziehen(m, "c2.test", "tests").expect("Test der letzten Ziehung");
    // B-3 / WT-4: zweiter Testlauf derselben Ziehung
    pruef_task(m, "c1", "c1.test2");
    test_guard(
        test_ziehen(m, "c1.test2", "tests"),
        "already has its test run",
    );
    assert!(m.projection_matches_events().expect("proj"));
}

#[test]
fn wt2_kein_testlauf_ohne_bestandene_kette_oder_ziehung() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_mit_test_frei(m, "h", 8);
    // B-4: Kette gescheitert
    pruef_task(m, "h", "c1");
    ziehen(m, "c1", aid).expect("z");
    m.transition("c1", TaskState::Running, ein("k"), &sys())
        .expect("r");
    m.transition("c1", TaskState::Failed, ein("Fehler"), &sys())
        .expect("f");
    pruef_task(m, "c1", "c1.test");
    test_guard(test_ziehen(m, "c1.test", "tests"), "not VALIDATING");
    // Kette läuft noch
    pruef_task(m, "h", "c2");
    ziehen(m, "c2", aid).expect("z");
    m.transition("c2", TaskState::Running, ein("k"), &sys())
        .expect("r");
    pruef_task(m, "c2", "c2.test");
    test_guard(test_ziehen(m, "c2.test", "tests"), "not VALIDATING");
    // Eltern-Task ohne Ziehung (der Haupt-Task selbst oder ein normaler Kind-Task)
    pruef_task(m, "h", "h.test");
    test_guard(test_ziehen(m, "h.test", "tests"), "not a drawn check task");
    // Test-Task nicht frisch (vom Agenten angelegt)
    kette_bestanden(m, "h", "c3", aid);
    m.create(
        "c3.test",
        "Test",
        Some("c3"),
        &[],
        &Principal::Agent("coder".into()),
    )
    .expect("create");
    for z in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition("c3.test", z, ein("x"), &sys()).expect("z");
    }
    test_guard(test_ziehen(m, "c3.test", "tests"), "not a fresh check task");
    // eine Prüfplan-Ziehung für den Test-Task geht auch nicht (Freigabe gehört dem Haupt-Task)
    pruef_task(m, "c3", "c3.test2");
    guard(ziehen(m, "c3.test2", aid), "not to the parent");
    assert!(m.projection_matches_events().expect("proj"));
}

#[test]
fn wt6_freigabe_plan_und_haupt_task_beim_testlauf() {
    let mut u = umgebung();
    haupt(&mut u.m, "h");
    let aid = plan_mit_test_frei(&mut u.m, "h", 8);
    kette_bestanden(&mut u.m, "h", "c1", aid);
    pruef_task(&mut u.m, "c1", "c1.test");
    // Plan nach der Ziehung neu vorgelegt (WT-3)
    let neu = plan_mit_test(7, T0 + 4 * STUNDE);
    vorlegen(&mut u.m, "h", &neu).expect("neu");
    test_guard(
        test_ziehen(&mut u.m, "c1.test", "tests"),
        "changed since the draw",
    );

    let mut u = umgebung();
    haupt(&mut u.m, "h");
    let aid = plan_mit_test_frei(&mut u.m, "h", 8);
    kette_bestanden(&mut u.m, "h", "c1", aid);
    pruef_task(&mut u.m, "c1", "c1.test");
    tests_abgelegt(&mut u.m, "c1");
    // abgelaufen
    u.zeit.store(T0 + 4 * STUNDE, Ordering::SeqCst);
    test_guard(test_ziehen(&mut u.m, "c1.test", "tests"), "expired");
    u.zeit.store(T0, Ordering::SeqCst);
    // zurückgezogen
    u.m.cancel_approval(aid, &user()).expect("zurueckziehen");
    let r = test_ziehen(&mut u.m, "c1.test", "tests");
    assert!(matches!(r, Err(TaskError::ApprovalState { .. })), "{r:?}");

    let mut u = umgebung();
    haupt(&mut u.m, "h");
    let aid = plan_mit_test_frei(&mut u.m, "h", 8);
    kette_bestanden(&mut u.m, "h", "c1", aid);
    pruef_task(&mut u.m, "c1", "c1.test");
    tests_abgelegt(&mut u.m, "c1");
    u.m.transition("h", TaskState::Blocked, ein("halt"), &sys())
        .expect("blockiert");
    test_guard(
        test_ziehen(&mut u.m, "c1.test", "tests"),
        "not RUNNING or VALIDATING",
    );
}

/// B-14: Ein Rezept mit Testschritt schließt nur mit bestandenem Testlauf derselben Ziehung ab.
#[test]
fn b14_abschluss_braucht_den_bestandenen_testlauf() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let aid = plan_mit_test_frei(m, "h", 8);
    let pass = |m: &mut TaskManager, child: &str, rezept: &str, test: Option<&str>| {
        let mut evidence = vec![
            ev("build", "kette"),
            ev(FILE_STATE_EVIDENCE, D1),
            ev(RECIPE_EVIDENCE, rezept),
        ];
        if let Some(t) = test {
            evidence.push(ev(TEST_EVIDENCE, t));
        }
        m.transition(
            child,
            TaskState::Completed,
            TransitionInput {
                evidence,
                ..ein("PASS")
            },
            &sys(),
        )
        .expect("completed");
    };
    // lib (ohne Testschritt) wie bisher
    kette_bestanden(m, "h", "c-lib", aid);
    pass(m, "c-lib", "lib", None);
    let geprueft = |m: &TaskManager, child: &str, rezept: &str| {
        let sha = check_plan_sha256(&plan_mit_test(8, T0 + 4 * STUNDE));
        m.check_run_passed("h", &sha, rezept, &format!("{child}:{D1}"))
            .expect("check")
    };
    assert!(geprueft(m, "c-lib", "lib"));
    // tests ohne Testlauf
    kette_bestanden(m, "h", "c1", aid);
    pass(m, "c1", "tests", None);
    assert!(!geprueft(m, "c1", "tests"), "ohne Test-Nachweis");
    // tests mit gescheitertem Testlauf
    kette_bestanden(m, "h", "c2", aid);
    pruef_task(m, "c2", "c2.test");
    tests_abgelegt(m, "c2");
    test_ziehen(m, "c2.test", "tests").expect("tz");
    test_laeuft(m, "c2.test", false);
    pass(m, "c2", "tests", Some("c2.test"));
    assert!(!geprueft(m, "c2", "tests"), "Test gescheitert");
    // Nachweis nennt den Testlauf einer anderen Ziehung
    kette_bestanden(m, "h", "c3", aid);
    pruef_task(m, "c3", "c3.test");
    tests_abgelegt(m, "c3");
    test_ziehen(m, "c3.test", "tests").expect("tz");
    test_laeuft(m, "c3.test", true);
    kette_bestanden(m, "h", "c4", aid);
    pass(m, "c4", "tests", Some("c3.test"));
    assert!(!geprueft(m, "c4", "tests"), "fremder Testlauf");
    // richtig: eigener bestandener Testlauf
    pass(m, "c3", "tests", Some("c3.test"));
    assert!(geprueft(m, "c3", "tests"));
    // Abschluss des Haupt-Task braucht beide Rezepte
    m.transition("h", TaskState::Validating, ein("pruefen"), &sys())
        .expect("v");
    let abschluss = |m: &mut TaskManager, refs: &[&str]| {
        m.transition(
            "h",
            TaskState::Completed,
            TransitionInput {
                evidence: refs
                    .iter()
                    .map(|r| ev(CHECK_PLAN_EVIDENCE, &format!("{r}:{D1}")))
                    .collect(),
                ..ein("fertig")
            },
            &sys(),
        )
    };
    for refs in [
        vec!["c-lib"],
        vec!["c-lib", "c1"],
        vec!["c-lib", "c2"],
        vec!["c-lib", "c4"],
    ] {
        let r = abschluss(m, &refs);
        assert!(
            matches!(r, Err(TaskError::GuardFailed { .. })),
            "{refs:?}: {r:?}"
        );
    }
    abschluss(m, &["c-lib", "c3"]).expect("Abschluss mit Testlauf");
    assert!(m.projection_matches_events().expect("proj"));
}

/// B-14: Der Testlauf zählt nur für das Rezept, für das er gezogen wurde, auch wenn der Plan
/// mehrere Rezepte mit Testschritt hat.
#[test]
fn b14_testlauf_zaehlt_nur_fuer_sein_rezept() {
    let mut u = umgebung();
    let m = &mut u.m;
    haupt(m, "h");
    let plan = json!({ "version": 2, "projekt": "clib",
        "rezepte": [{ "name": "t1", "test": { "wandzeit_s": 60 } },
                    { "name": "t2", "test": { "wandzeit_s": 60 } }],
        "max_laeufe": 8, "gueltig_bis_ms": T0 + 4 * STUNDE });
    let a = vorlegen(m, "h", &plan).expect("vorlegen");
    m.decide(a.id, true, &user()).expect("freigeben");
    kette_bestanden(m, "h", "c1", a.id);
    pruef_task(m, "c1", "c1.test");
    let k = ziehung_k(m, "c1");
    abgelegt(m, "c1", "t1", k, H);
    test_ziehen(m, "c1.test", "t1").expect("tz");
    test_laeuft(m, "c1.test", true);
    // Prüf-Task meldet ein anderes Rezept als das des Testlaufs
    m.transition(
        "c1",
        TaskState::Completed,
        TransitionInput {
            evidence: vec![
                ev("build", "kette"),
                ev(FILE_STATE_EVIDENCE, D1),
                ev(RECIPE_EVIDENCE, "t2"),
                ev(TEST_EVIDENCE, "c1.test"),
            ],
            ..ein("PASS")
        },
        &sys(),
    )
    .expect("completed");
    let sha = check_plan_sha256(&plan);
    for r in ["t1", "t2"] {
        assert!(
            !m.check_run_passed("h", &sha, r, &format!("c1:{D1}"))
                .expect("check"),
            "{r}"
        );
    }
}
