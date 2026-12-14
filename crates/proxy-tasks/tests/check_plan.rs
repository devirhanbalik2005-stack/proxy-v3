//! AP 4.E-1: approval per check plan (specification 4.E-1, guards W-1 to W-7, attack cases A-1
//! to A-7, A-9 to A-11 and A-14; A-8, A-12 and A-13 are tested in `proxy-sandbox`).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_store::{Clock, Store};
use proxy_tasks::{
    check_plan_sha256, ApprovalStatus, CheckStatus, Evidence, Principal, TaskError, TaskManager,
    TaskState, TransitionInput, CHECK_PLAN_EVIDENCE, FILE_STATE_EVIDENCE,
    MAX_CHECK_PLAN_VALIDITY_MS, RECIPE_EVIDENCE,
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
