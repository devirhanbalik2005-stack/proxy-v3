//! AP 4.K-a (F-K3, ADR-028): start of a task without a check plan (attack cases AK-8, AK-9 and
//! AK-14; the commands are tested in `proxy-goose-bridge`).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_store::{Clock, Store};
use proxy_tasks::{
    check_plan_sha256, ApprovalStatus, CheckStatus, Evidence, Principal, TaskError, TaskManager,
    TaskState, TransitionInput, CHECK_PLAN_EVIDENCE, FILE_STATE_EVIDENCE, RECIPE_EVIDENCE,
    UNCHECKED_SUBJECT_PREFIX, WORK_PLAN_EVIDENCE,
};
use serde_json::json;

const T0: i64 = 1_766_400_000_000;
const SHA: &str = "abababababababababababababababababababababababababababababababab";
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
}

fn umgebung() -> Umgebung {
    let dir = tempfile::tempdir().expect("tempdir");
    let zeit = Arc::new(AtomicI64::new(T0));
    let store =
        Store::open_with_clock(&dir.path().join("t.db"), Box::new(Uhr(zeit))).expect("store");
    Umgebung {
        _dir: dir,
        m: TaskManager::new(store).expect("tm"),
    }
}

fn sys() -> Principal {
    Principal::System
}

fn user() -> Principal {
    Principal::User("tester".into())
}

fn agent() -> Principal {
    Principal::Agent("goose".into())
}

fn ein(reason: &str) -> TransitionInput {
    TransitionInput {
        reason: reason.into(),
        ..Default::default()
    }
}

fn mit(evidence: Vec<Evidence>) -> TransitionInput {
    TransitionInput {
        evidence,
        ..ein("fertig")
    }
}

fn mit_freigabe(id: i64) -> TransitionInput {
    TransitionInput {
        approval_id: Some(id),
        ..ein("frei")
    }
}

fn ev(check: &str, reference: &str) -> Evidence {
    Evidence {
        check: check.into(),
        status: CheckStatus::Passed,
        reference: reference.into(),
    }
}

fn wartend(m: &mut TaskManager, id: &str, parent: Option<&str>) {
    m.create(id, "Aufgabe", parent, &[], &user())
        .expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, ein("x"), &sys()).expect("schritt");
    }
}

fn anfordern(
    m: &mut TaskManager,
    id: &str,
    sha: &str,
    by: &Principal,
) -> Result<proxy_tasks::Approval, TaskError> {
    m.atomic(|t| t.request_unchecked_start(id, sha, by))
}

/// Aufgabe ohne Prüfplan bis RUNNING.
fn ungeprueft(m: &mut TaskManager, id: &str) -> i64 {
    wartend(m, id, None);
    let a = anfordern(m, id, SHA, &sys()).expect("anfordern");
    assert_eq!(a.subject, format!("{UNCHECKED_SUBJECT_PREFIX}{SHA}"));
    assert_eq!(a.status, ApprovalStatus::Pending);
    m.decide(a.id, true, &user()).expect("freigeben");
    m.transition(id, TaskState::Ready, mit_freigabe(a.id), &sys())
        .expect("ready");
    m.transition(id, TaskState::Running, ein("run"), &sys())
        .expect("running");
    a.id
}

fn guard<T: std::fmt::Debug>(r: Result<T, TaskError>, teil: &str) {
    match r {
        Err(TaskError::GuardFailed { reason, .. }) => {
            assert!(reason.contains(teil), "{reason:?} enthaelt nicht {teil:?}")
        }
        other => panic!("GuardFailed mit {teil:?} erwartet: {other:?}"),
    }
}

/// AK-8: Kein Nachweis bringt eine ungeprüfte Aufgabe nach `COMPLETED`; ihr Ende ist
/// `NOT_VERIFIED`, `FAILED` oder `CANCELLED`.
#[test]
fn ak_8_ungeprueft_nie_abgeschlossen() {
    let mut u = umgebung();
    let m = &mut u.m;
    let aid = ungeprueft(m, "h");
    let s = m.unchecked_start("h").expect("lesen").expect("ungeprueft");
    assert_eq!((s.approval_id, s.assignment_sha256.as_str()), (aid, SHA));
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Consumed);
    m.transition("h", TaskState::Validating, ein("pruefen"), &sys())
        .expect("v");
    // ein bestandener Prüf-Task einer anderen Aufgabe
    let nachweise = [
        vec![ev("unit-tests", "log")],
        vec![ev(CHECK_PLAN_EVIDENCE, &format!("c1:{D1}"))],
        vec![ev(WORK_PLAN_EVIDENCE, SHA)],
        vec![
            ev(FILE_STATE_EVIDENCE, D1),
            ev(RECIPE_EVIDENCE, "lib"),
            ev(CHECK_PLAN_EVIDENCE, &format!("h:{D1}")),
        ],
    ];
    for n in nachweise {
        for ziel in [TaskState::Completed, TaskState::CompletedWithWarnings] {
            for by in [sys(), user(), agent()] {
                let eingabe = TransitionInput {
                    warnings: if ziel == TaskState::Completed {
                        Vec::new()
                    } else {
                        vec!["ungeprueft".into()]
                    },
                    ..mit(n.clone())
                };
                guard(
                    m.transition("h", ziel, eingabe, &by),
                    "started without a check plan",
                );
            }
        }
    }
    assert_eq!(m.get("h").expect("h").state, TaskState::Validating);
    m.transition("h", TaskState::NotVerified, ein("ungeprueft"), &sys())
        .expect("ende");
    assert!(m.projection_matches_events().expect("proj"));
}

/// AK-8 (Gegenstück, F-E4): ein später vorgelegter, freigegebener und bestandener Prüfplan erlaubt
/// den Abschluss; ein nur vorgelegter nicht.
#[test]
fn ak_8_spaeterer_pruefplan_erlaubt_abschluss() {
    let mut u = umgebung();
    let m = &mut u.m;
    ungeprueft(m, "h");
    let p = json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
                    "max_laeufe": 2, "gueltig_bis_ms": T0 + 3_600_000 });
    let a = m
        .present_check_plan("h", &check_plan_sha256(&p), &p, &sys())
        .expect("plan");
    m.transition("h", TaskState::Validating, ein("pruefen"), &sys())
        .expect("v");
    guard(
        m.transition(
            "h",
            TaskState::Completed,
            mit(vec![ev("unit-tests", "log")]),
            &sys(),
        ),
        "no passed check run",
    );
    m.transition("h", TaskState::Running, ein("weiter"), &sys())
        .expect("r");
    m.decide(a.id, true, &user()).expect("frei");
    wartend_pruef(m, "h", "c1");
    m.draw_check_run("c1", a.id, "Pruefung", &sys())
        .expect("ziehen");
    m.transition("c1", TaskState::Running, ein("k"), &sys())
        .expect("r");
    m.transition("c1", TaskState::Validating, ein("k"), &sys())
        .expect("v");
    m.transition(
        "c1",
        TaskState::Completed,
        mit(vec![
            ev(FILE_STATE_EVIDENCE, D1),
            ev(RECIPE_EVIDENCE, "lib"),
        ]),
        &sys(),
    )
    .expect("c");
    m.transition("h", TaskState::Validating, ein("pruefen"), &sys())
        .expect("v");
    m.transition(
        "h",
        TaskState::Completed,
        mit(vec![ev(CHECK_PLAN_EVIDENCE, &format!("c1:{D1}"))]),
        &sys(),
    )
    .expect("Pruefplan bestanden");
}

fn wartend_pruef(m: &mut TaskManager, parent: &str, id: &str) {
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

/// AK-9: nur für eine oberste Aufgabe in `AWAITING_APPROVAL` ohne Arbeits- und Prüfplan, nur mit
/// einem SHA-256; abgelehnt schreibt nichts.
#[test]
fn ak_9_nur_fuer_aufgaben_ohne_plan() {
    let mut u = umgebung();
    let m = &mut u.m;
    // Kind-Aufgabe
    ungeprueft(m, "h");
    wartend(m, "k", Some("h"));
    guard(anfordern(m, "k", SHA, &sys()), "child task");
    // Prüfplan vorgelegt
    wartend(m, "p", None);
    let p = json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
                    "max_laeufe": 2, "gueltig_bis_ms": T0 + 3_600_000 });
    m.present_check_plan("p", &check_plan_sha256(&p), &p, &sys())
        .expect("plan");
    guard(anfordern(m, "p", SHA, &sys()), "has a check plan");
    // Zustand und Hash
    m.create("n", "neu", None, &[], &user()).expect("create");
    guard(anfordern(m, "n", SHA, &sys()), "is CREATED");
    wartend(m, "w", None);
    let vorher = m.store().events().expect("e").len();
    let gross = SHA.to_uppercase();
    for h in ["", "abab", gross.as_str(), &SHA[1..]] {
        guard(anfordern(m, "w", h, &sys()), "64 lowercase hex");
    }
    assert_eq!(m.store().events().expect("e").len(), vorher);
    anfordern(m, "w", SHA, &sys()).expect("gueltig");
}

/// AK-9: eine erteilte Freigabe startet nicht mehr, sobald ein Arbeits- oder Prüfplan vorliegt.
#[test]
fn ak_9_plan_nach_der_freigabe() {
    let mut u = umgebung();
    let m = &mut u.m;
    wartend(m, "h", None);
    let a = anfordern(m, "h", SHA, &sys()).expect("anfordern");
    m.decide(a.id, true, &user()).expect("frei");
    let p = json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
                    "max_laeufe": 2, "gueltig_bis_ms": T0 + 3_600_000 });
    m.present_check_plan("h", &check_plan_sha256(&p), &p, &sys())
        .expect("plan");
    guard(
        m.transition("h", TaskState::Ready, mit_freigabe(a.id), &sys()),
        "has a check plan",
    );
    assert_eq!(m.approval(a.id).expect("a").status, ApprovalStatus::Granted);
    assert_eq!(m.get("h").expect("h").state, TaskState::AwaitingApproval);

    wartend(m, "w", None);
    let a = anfordern(m, "w", SHA, &sys()).expect("anfordern");
    m.decide(a.id, true, &user()).expect("frei");
    m.transition("w", TaskState::Planning, ein("doch planen"), &sys())
        .expect("zurueck");
    let plan = proxy_plan::pruefen(
        &json!({ "format": 1, "task": "w", "ziel": "Ziel", "schritte": [
            { "id": "s1", "titel": "S", "beschreibung": "tun", "abhaengig_von": [],
              "rolle": "entwickler" }] }),
        "w",
        &["entwickler".to_owned()].into(),
    )
    .expect("plan");
    m.present_work_plan("w", &plan.sha256(), &plan.to_value(), &sys())
        .expect("arbeitsplan");
    assert_eq!(m.get("w").expect("w").state, TaskState::AwaitingApproval);
    guard(
        m.transition("w", TaskState::Ready, mit_freigabe(a.id), &sys()),
        "work plan",
    );
    guard(anfordern(m, "w", SHA, &sys()), "has a work plan");
}

/// AK-14: Anfordern darf nur das System, entscheiden nur ein Mensch; die allgemeinen Wege kennen
/// den Gegenstand nicht.
#[test]
fn ak_14_nur_ueber_system_und_mensch() {
    let mut u = umgebung();
    let m = &mut u.m;
    wartend(m, "h", None);
    for by in [agent(), user()] {
        assert!(matches!(
            anfordern(m, "h", SHA, &by),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    for by in [agent(), user(), sys()] {
        guard(
            m.request_approval("h", &format!("{UNCHECKED_SUBJECT_PREFIX}{SHA}"), &by),
            "request_unchecked_start",
        );
    }
    let a = anfordern(m, "h", SHA, &sys()).expect("anfordern");
    for by in [agent(), sys()] {
        assert!(matches!(
            m.decide(a.id, true, &by),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    // ohne Entscheidung kein Start
    assert!(matches!(
        m.transition("h", TaskState::Ready, mit_freigabe(a.id), &sys()),
        Err(TaskError::ApprovalState { .. })
    ));
    m.decide(a.id, true, &user()).expect("Mensch");
    // die Freigabe startet nur ihre Aufgabe und wird nicht als Aktion verbraucht
    guard(
        m.atomic(|t| t.consume_approval(a.id, "h", &sys())),
        "starts a task without a check plan",
    );
    wartend(m, "x", None);
    guard(
        m.transition("x", TaskState::Ready, mit_freigabe(a.id), &sys()),
        "belongs to task h",
    );
    m.transition("h", TaskState::Ready, mit_freigabe(a.id), &sys())
        .expect("Start");
}

/// Eine Aufgabe mit gewöhnlicher Freigabe bleibt wie bisher (keine Sperre des Abschlusses).
#[test]
fn gewoehnliche_aufgabe_unveraendert() {
    let mut u = umgebung();
    let m = &mut u.m;
    wartend(m, "h", None);
    let a = m.request_approval("h", "lauf", &sys()).expect("req");
    m.decide(a.id, true, &user()).expect("frei");
    m.transition("h", TaskState::Ready, mit_freigabe(a.id), &sys())
        .expect("ready");
    m.transition("h", TaskState::Running, ein("k"), &sys())
        .expect("r");
    m.transition("h", TaskState::Validating, ein("k"), &sys())
        .expect("v");
    assert_eq!(m.unchecked_start("h").expect("lesen"), None);
    m.transition(
        "h",
        TaskState::Completed,
        mit(vec![ev("unit-tests", "log")]),
        &sys(),
    )
    .expect("fertig");
}
