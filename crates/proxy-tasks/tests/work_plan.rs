//! AP 4.I, I-V3: approval per work plan (specification `ap4/AP4_4I_SPEZIFIKATION_ARBEITSPLAN.md`,
//! guards V-1 to V-6, S-1 to S-4, Z-1 to Z-10, AB-1, AB-2; attack cases A-I1 to A-I15).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use proxy_plan::{Belegung, Plan};
use proxy_store::{Clock, Store};
use proxy_tasks::{
    check_plan_sha256, ApprovalStatus, CheckStatus, Evidence, Principal, TaskError, TaskManager,
    TaskState, TransitionInput, CHECK_PLAN_EVIDENCE, FILE_STATE_EVIDENCE, MAX_CHECK_RUNS,
    MAX_CHECK_RUNS_TOTAL, RECIPE_EVIDENCE, STEP_EVIDENCE, WORK_PLAN_EVIDENCE,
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

fn ev(check: &str, reference: &str) -> Evidence {
    Evidence {
        check: check.into(),
        status: CheckStatus::Passed,
        reference: reference.into(),
    }
}

fn mit(evidence: Vec<Evidence>) -> TransitionInput {
    TransitionInput {
        evidence,
        ..ein("PASS")
    }
}

fn rollen() -> BTreeSet<String> {
    ["entwickler".to_owned()].into()
}

fn schritt(id: &str, deps: &[&str]) -> Value {
    json!({ "id": id, "titel": format!("Schritt {id}"), "beschreibung": "tun",
            "abhaengig_von": deps, "rolle": "entwickler" })
}

/// Geprüfte Einreichung für den Workflow `wf`.
fn einreichung(wf: &str, schritte: Vec<Value>) -> Plan {
    proxy_plan::pruefen(
        &json!({ "format": 1, "task": wf, "ziel": "Ziel", "schritte": schritte }),
        wf,
        &rollen(),
    )
    .expect("plan")
}

/// Workflow-Task bis PLANNING.
fn workflow(m: &mut TaskManager, wf: &str) {
    m.create(wf, "Workflow", None, &[], &user())
        .expect("create");
    for s in [TaskState::Analyzing, TaskState::Planning] {
        m.transition(wf, s, ein("x"), &sys()).expect("schritt");
    }
}

fn vorlegen(m: &mut TaskManager, wf: &str, p: &Plan) -> Result<proxy_tasks::Approval, TaskError> {
    m.present_work_plan(wf, &p.sha256(), &p.to_value(), &sys())
}

/// Plan vorlegen und freigeben; Workflow bis RUNNING.
fn gestartet(m: &mut TaskManager, wf: &str, p: &Plan) -> i64 {
    let a = vorlegen(m, wf, p).expect("vorlegen");
    assert_eq!(a.subject, format!("arbeitsplan:{}", p.sha256()));
    assert_eq!(m.get(wf).expect("wf").state, TaskState::AwaitingApproval);
    m.decide(a.id, true, &user()).expect("freigeben");
    let (t, d) = m
        .draw_workflow_start(wf, a.id, "Start", &sys())
        .expect("start");
    assert_eq!(
        (t.state, d.k, d.step.as_deref()),
        (TaskState::Ready, 0, None)
    );
    m.transition(wf, TaskState::Running, ein("run"), &sys())
        .expect("running");
    a.id
}

/// Prüfplan am Workflow vorlegen und freigeben.
fn pruefplan(m: &mut TaskManager, wf: &str) -> i64 {
    let p = json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
                    "max_laeufe": 8, "gueltig_bis_ms": T0 + 4 * STUNDE });
    let a = m
        .present_check_plan(wf, &check_plan_sha256(&p), &p, &sys())
        .expect("pruefplan");
    m.decide(a.id, true, &user()).expect("freigeben");
    a.id
}

/// Kind-Task bis AWAITING_APPROVAL.
fn kind(m: &mut TaskManager, parent: &str, id: &str, deps: &[&str], by: &Principal) {
    m.create(id, "Kind", Some(parent), deps, by)
        .expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, ein("x"), &sys()).expect("schritt");
    }
}

/// Bestandener Prüflauf `<wf>.pruef-<n>` aus dem Prüfplan des Workflow.
fn prueflauf(m: &mut TaskManager, wf: &str, n: u32, pruef_aid: i64) -> String {
    let id = format!("{wf}.pruef-{n}");
    kind(m, wf, &id, &[], &sys());
    m.draw_check_run(&id, pruef_aid, "Pruefung", &sys())
        .expect("ziehung");
    m.transition(&id, TaskState::Running, ein("kette"), &sys())
        .expect("running");
    m.transition(&id, TaskState::Validating, ein("ok"), &sys())
        .expect("validating");
    m.transition(
        &id,
        TaskState::Completed,
        mit(vec![
            ev("build", "kette:abc"),
            ev(FILE_STATE_EVIDENCE, D1),
            ev(RECIPE_EVIDENCE, "lib"),
        ]),
        &sys(),
    )
    .expect("pruef-task abgeschlossen");
    id
}

/// Schritt-Task anlegen und ziehen (bis READY).
fn schritt_ziehen(m: &mut TaskManager, wf: &str, id: &str, deps: &[&str], aid: i64) -> String {
    let t = format!("{wf}.schritt-{id}");
    let deps: Vec<String> = deps.iter().map(|d| format!("{wf}.schritt-{d}")).collect();
    let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
    kind(m, wf, &t, &deps, &sys());
    let (task, _) = m.draw_step(&t, aid, "Schritt", &sys()).expect("ziehung");
    assert_eq!(task.state, TaskState::Ready);
    t
}

/// Schritt laufen lassen und mit einem Prüflauf danach abschließen.
fn schritt_erledigen(m: &mut TaskManager, wf: &str, t: &str, n: u32, pruef_aid: i64) {
    m.transition(t, TaskState::Running, ein("zug"), &sys())
        .expect("running");
    let p = prueflauf(m, wf, n, pruef_aid);
    m.transition(t, TaskState::Validating, ein("gate"), &sys())
        .expect("validating");
    m.transition(
        t,
        TaskState::Completed,
        mit(vec![ev(STEP_EVIDENCE, &p)]),
        &sys(),
    )
    .expect("schritt abgeschlossen");
}

fn workflow_abschliessen(
    m: &mut TaskManager,
    wf: &str,
    sha: &str,
    pruef: &str,
) -> Result<proxy_tasks::Task, TaskError> {
    if m.get(wf)?.state == TaskState::Running {
        m.transition(wf, TaskState::Validating, ein("alle schritte"), &sys())?;
    }
    m.transition(
        wf,
        TaskState::Completed,
        mit(vec![
            ev(WORK_PLAN_EVIDENCE, sha),
            ev(CHECK_PLAN_EVIDENCE, &format!("{pruef}:{D1}")),
        ]),
        &sys(),
    )
}

fn guard<T: std::fmt::Debug>(r: Result<T, TaskError>, teil: &str) {
    match r {
        Err(TaskError::GuardFailed { reason, .. }) => {
            assert!(reason.contains(teil), "{reason:?} enthaelt nicht {teil:?}")
        }
        other => panic!("GuardFailed mit {teil:?} erwartet: {other:?}"),
    }
}

fn nicht_berechtigt<T: std::fmt::Debug>(r: Result<T, TaskError>) {
    assert!(matches!(r, Err(TaskError::NotAuthorized(_))), "{r:?}");
}

fn zwei_schritte(wf: &str) -> Plan {
    einreichung(wf, vec![schritt("s1", &[]), schritt("s2", &["s1"])])
}

/// Positiver Ablauf: Vorlegen, Freigabe, Start, zwei Schritte nacheinander, Abschluss.
#[test]
fn ganzer_ablauf_mit_einer_freigabe() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let p = zwei_schritte("wf");
    let aid = gestartet(m, "wf", &p);
    let wp = m.work_plan("wf").expect("lesen").expect("plan");
    assert_eq!(
        (wp.sha256.as_str(), wp.version, wp.approval_id),
        (p.sha256().as_str(), 1, aid)
    );
    // die Freigabe bleibt für die Schritte erteilt
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Granted);
    // READY über eine Ziehung trägt keinen Sandbox-Lauf
    assert_eq!(m.ready_approval("wf").expect("ra"), None);

    let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
    assert_eq!(m.ready_approval(&s1).expect("ra"), None);
    let d = m.plan_draw(&s1).expect("lesen").expect("ziehung");
    assert_eq!(
        (d.k, d.step.as_deref(), d.workflow.as_str()),
        (1, Some("s1"), "wf")
    );
    schritt_erledigen(m, "wf", &s1, 1, pa);
    let s2 = schritt_ziehen(m, "wf", "s2", &["s1"], aid);
    assert_eq!(m.plan_draw(&s2).expect("lesen").expect("ziehung").k, 2);
    schritt_erledigen(m, "wf", &s2, 2, pa);

    let t = workflow_abschliessen(m, "wf", &p.sha256(), "wf.pruef-2").expect("abschluss");
    assert_eq!(t.state, TaskState::Completed);
    assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Consumed);
    assert!(m.projection_matches_events().expect("proj"));
}

/// Planänderung nach Schritt 1: Freigabe zurückziehen, laufenden Schritt abbrechen, neue Version
/// mit erledigtem Schritt 1 und neuem Schritt, neue Freigabe.
#[test]
fn planaenderung_mit_neuer_freigabe() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let v1 = zwei_schritte("wf");
    let a1 = gestartet(m, "wf", &v1);
    let s1 = schritt_ziehen(m, "wf", "s1", &[], a1);
    schritt_erledigen(m, "wf", &s1, 1, pa);
    let s2 = schritt_ziehen(m, "wf", "s2", &["s1"], a1);
    m.transition(&s2, TaskState::Running, ein("zug"), &sys())
        .expect("running");

    m.cancel_approval(a1, &sys()).expect("zurueckziehen");
    m.transition(&s2, TaskState::Cancelled, ein("planaenderung"), &sys())
        .expect("abbrechen");
    m.transition("wf", TaskState::Blocked, ein("planaenderung"), &sys())
        .expect("blocked");
    m.transition("wf", TaskState::Planning, ein("neu planen"), &sys())
        .expect("planning");

    let neu = einreichung(
        "wf",
        vec![
            schritt("s1", &[]),
            schritt("s2b", &["s1"]),
            schritt("s3", &["s2b"]),
        ],
    );
    let vorstand = BTreeMap::from([
        ("s1".to_owned(), Belegung::Erledigt),
        ("s2".to_owned(), Belegung::Verbraucht),
    ]);
    let v2 = proxy_plan::fortschreiben(neu, &v1, &vorstand).expect("v2");
    let a2 = gestartet(m, "wf", &v2);
    assert_ne!(a1, a2);
    assert_eq!(m.work_plan("wf").expect("l").expect("p").version, 2);
    // die alte Freigabe trägt keine Ziehung mehr
    kind(m, "wf", "wf.schritt-s2b", &["wf.schritt-s1"], &sys());
    assert!(matches!(
        m.draw_step("wf.schritt-s2b", a1, "x", &sys()),
        Err(TaskError::ApprovalState { .. }) | Err(TaskError::GuardFailed { .. })
    ));
    let (t, d) = m
        .draw_step("wf.schritt-s2b", a2, "x", &sys())
        .expect("ziehung v2");
    assert_eq!((t.state, d.k), (TaskState::Ready, 1));
    schritt_erledigen(m, "wf", "wf.schritt-s2b", 2, pa);
    let s3 = schritt_ziehen(m, "wf", "s3", &["s2b"], a2);
    schritt_erledigen(m, "wf", &s3, 3, pa);
    // Abschluss nur mit dem Hash der gültigen Version
    guard(
        workflow_abschliessen(m, "wf", &v1.sha256(), "wf.pruef-3"),
        "needs evidence `arbeitsplan`",
    );
    workflow_abschliessen(m, "wf", &v2.sha256(), "wf.pruef-3").expect("abschluss");
    assert_eq!(m.approval(a2).expect("a").status, ApprovalStatus::Consumed);
    assert!(m.projection_matches_events().expect("proj"));
}

#[test]
fn a_i1_nur_das_system_legt_vor_und_zieht() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let p = zwei_schritte("wf");
    for by in [agent(), user()] {
        nicht_berechtigt(m.present_work_plan("wf", &p.sha256(), &p.to_value(), &by));
    }
    let a = vorlegen(m, "wf", &p).expect("vorlegen");
    m.decide(a.id, true, &user()).expect("freigeben");
    for by in [agent(), user()] {
        nicht_berechtigt(m.draw_workflow_start("wf", a.id, "x", &by));
    }
    m.draw_workflow_start("wf", a.id, "x", &sys())
        .expect("start");
    m.transition("wf", TaskState::Running, ein("run"), &sys())
        .expect("running");
    kind(m, "wf", "wf.schritt-s1", &[], &sys());
    for by in [agent(), user()] {
        nicht_berechtigt(m.draw_step("wf.schritt-s1", a.id, "x", &by));
    }
}

#[test]
fn a_i2_nur_menschen_entscheiden() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let a = vorlegen(m, "wf", &zwei_schritte("wf")).expect("vorlegen");
    for by in [agent(), sys()] {
        assert!(matches!(
            m.decide(a.id, true, &by),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    assert_eq!(m.approval(a.id).expect("a").status, ApprovalStatus::Pending);
}

#[test]
fn a_i3_hash_task_form_inhalt_und_zustand() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    workflow(m, "anderer");
    let p = zwei_schritte("wf");
    guard(
        m.present_work_plan("wf", &"0".repeat(64), &p.to_value(), &sys()),
        "hash does not match",
    );
    let fremd = zwei_schritte("anderer");
    guard(
        m.present_work_plan("wf", &fremd.sha256(), &fremd.to_value(), &sys()),
        "invalid work plan",
    );
    // Einreichungsform statt vollständiger gespeicherter Form
    let kurz =
        json!({ "format": 1, "task": "wf", "ziel": "Ziel", "schritte": [schritt("s1", &[])] });
    guard(
        m.present_work_plan("wf", &p.sha256(), &kurz, &sys()),
        "invalid work plan",
    );
    // gültiger Plan, eine leere Liste weggelassen: gleicher Hash, aber nicht die vollständige Form
    let mut ohne = p.to_value();
    ohne["schritte"][0]
        .as_object_mut()
        .expect("schritt")
        .remove("abhaengig_von");
    guard(
        m.present_work_plan("wf", &p.sha256(), &ohne, &sys()),
        "complete canonical form",
    );
    // ungültiger Inhalt
    let mut leer = p.to_value();
    leer["schritte"] = json!([]);
    guard(
        m.present_work_plan("wf", &p.sha256(), &leer, &sys()),
        "invalid work plan",
    );
    // nicht in PLANNING; Kind-Task
    m.create("neu", "x", None, &[], &user()).expect("create");
    let pn = zwei_schritte("neu");
    guard(vorlegen(m, "neu", &pn), "presented in PLANNING");
    m.create("kind", "x", Some("wf"), &[], &user())
        .expect("create");
    for s in [TaskState::Analyzing, TaskState::Planning] {
        m.transition("kind", s, ein("x"), &sys()).expect("s");
    }
    guard(vorlegen(m, "kind", &zwei_schritte("kind")), "top-level");
    // gültig
    vorlegen(m, "wf", &p).expect("vorlegen");
}

#[test]
fn a_i4_und_a_i5_versionen_und_offene_freigaben() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let v1 = zwei_schritte("wf");
    // A-I4: der erste Plan eines Task ist Version 1
    let mut zwei = v1.clone();
    zwei.version = 2;
    zwei.vorgaenger = Some("e".repeat(64));
    guard(vorlegen(m, "wf", &zwei), "version 1");
    let a1 = vorlegen(m, "wf", &v1).expect("v1");
    m.transition("wf", TaskState::Planning, ein("zurueck"), &sys())
        .expect("planning");
    let v2 = proxy_plan::fortschreiben(zwei_schritte("wf"), &v1, &BTreeMap::new()).expect("v2");
    // A-I5: alte Freigabe noch offen
    guard(vorlegen(m, "wf", &v2), "still pending or granted");
    m.decide(a1.id, true, &user()).expect("freigeben");
    guard(vorlegen(m, "wf", &v2), "still pending or granted");
    m.cancel_approval(a1.id, &sys()).expect("zurueckziehen");
    // A-I4: zweite Version 1, übersprungene Version, falscher Vorgänger
    guard(
        vorlegen(m, "wf", &zwei_schritte("wf")),
        "version 2 with predecessor",
    );
    let v3 = proxy_plan::fortschreiben(zwei_schritte("wf"), &v2, &BTreeMap::new()).expect("v3");
    guard(vorlegen(m, "wf", &v3), "version 2 with predecessor");
    let mut falsch = v2.clone();
    falsch.vorgaenger = Some("e".repeat(64));
    guard(vorlegen(m, "wf", &falsch), "version 2 with predecessor");
    let a2 = vorlegen(m, "wf", &v2).expect("v2");
    // nach Ablehnung ist eine Folgeversion erlaubt
    m.decide(a2.id, false, &user()).expect("ablehnen");
    m.transition("wf", TaskState::Planning, ein("abgelehnt"), &sys())
        .expect("planning");
    vorlegen(m, "wf", &v3).expect("v3 nach ablehnung");
}

#[test]
fn a_i6_offene_und_gefaelschte_schritte() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let v1 = zwei_schritte("wf");
    let a1 = gestartet(m, "wf", &v1);
    let s1 = schritt_ziehen(m, "wf", "s1", &[], a1);
    schritt_erledigen(m, "wf", &s1, 1, pa);
    let s2 = schritt_ziehen(m, "wf", "s2", &["s1"], a1);
    m.cancel_approval(a1, &sys()).expect("zurueckziehen");
    m.transition("wf", TaskState::Blocked, ein("x"), &sys())
        .expect("blocked");
    m.transition("wf", TaskState::Planning, ein("x"), &sys())
        .expect("planning");
    let erledigt = BTreeMap::from([("s1".to_owned(), Belegung::Erledigt)]);
    // s2 offen (READY)
    let v2 = proxy_plan::fortschreiben(
        einreichung("wf", vec![schritt("s1", &[]), schritt("s4", &["s1"])]),
        &v1,
        &erledigt,
    )
    .expect("v2");
    guard(vorlegen(m, "wf", &v2), "still open");
    m.transition(&s2, TaskState::Cancelled, ein("x"), &sys())
        .expect("cancel");
    // erledigter Schritt ohne Vermerk
    let ohne = proxy_plan::fortschreiben(
        einreichung("wf", vec![schritt("s1", &[]), schritt("s4", &["s1"])]),
        &v1,
        &BTreeMap::new(),
    )
    .expect("ohne vermerk");
    guard(
        vorlegen(m, "wf", &ohne),
        "must stay in the plan, marked as done",
    );
    // gefälschter Vermerk: s4 als erledigt, ohne Task
    let mut fake = v2.clone();
    fake.schritte[1].erledigt = Some(proxy_plan::Erledigt {
        task: "wf.schritt-s4".into(),
        inhalt_sha256: fake.schritte[1].inhalt_sha256(),
    });
    guard(vorlegen(m, "wf", &fake), "did not complete");
    // abgebrochene Id ohne Vermerk wieder verwendet
    let mut wieder = v2.clone();
    wieder.schritte[1].id = "s2".into();
    guard(vorlegen(m, "wf", &wieder), "already used by task");
    vorlegen(m, "wf", &v2).expect("gueltig");
}

#[test]
fn a_i7_freigabe_einer_aelteren_version() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let v1 = zwei_schritte("wf");
    let a1 = vorlegen(m, "wf", &v1).expect("v1");
    m.decide(a1.id, false, &user()).expect("ablehnen");
    m.transition("wf", TaskState::Planning, ein("x"), &sys())
        .expect("planning");
    let v2 = proxy_plan::fortschreiben(zwei_schritte("wf"), &v1, &BTreeMap::new()).expect("v2");
    let a2 = vorlegen(m, "wf", &v2).expect("v2");
    m.decide(a2.id, true, &user()).expect("freigeben");
    guard(
        m.draw_workflow_start("wf", a1.id, "x", &sys()),
        "the latest work plan needs",
    );
    m.draw_workflow_start("wf", a2.id, "x", &sys())
        .expect("start");
}

#[test]
fn a_i8_keine_zweite_ziehung() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let p = zwei_schritte("wf");
    let aid = gestartet(m, "wf", &p);
    // S-4: zweiter Start mit derselben Freigabe (Projektion zurückgesetzt)
    m.store()
        .conn()
        .execute(
            "UPDATE tasks SET state = 'AWAITING_APPROVAL' WHERE id = 'wf'",
            [],
        )
        .expect("manipulieren");
    guard(
        m.draw_workflow_start("wf", aid, "x", &sys()),
        "already started",
    );
    m.store()
        .conn()
        .execute("UPDATE tasks SET state = 'RUNNING' WHERE id = 'wf'", [])
        .expect("zuruecksetzen");
    let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
    assert!(matches!(
        m.draw_step(&s1, aid, "x", &sys()),
        Err(TaskError::TransitionNotAllowed { .. })
    ));
    // Z-2/Z-9: Projektion zurück auf AWAITING_APPROVAL, die Ereignisse zeigen die Ziehung
    m.store()
        .conn()
        .execute(
            "UPDATE tasks SET state = 'AWAITING_APPROVAL' WHERE id = 'wf.schritt-s1'",
            [],
        )
        .expect("manipulieren");
    guard(m.draw_step(&s1, aid, "x", &sys()), "not a fresh step task");
    m.store()
        .conn()
        .execute(
            "UPDATE tasks SET state = 'READY' WHERE id = 'wf.schritt-s1'",
            [],
        )
        .expect("zuruecksetzen");
    schritt_erledigen(m, "wf", &s1, 1, pa);
    // ein erledigter Schritt bekommt keinen zweiten Task
    assert!(m
        .create("wf.schritt-s1", "x", Some("wf"), &[], &sys())
        .is_err());
}

#[test]
fn a_i9_eltern_name_abhaengigkeiten_und_ersteller() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    workflow(m, "w2");
    let aid = gestartet(m, "wf", &zwei_schritte("wf"));
    // fremder Eltern-Task
    kind(m, "w2", "w2.schritt-s1", &[], &sys());
    guard(
        m.draw_step("w2.schritt-s1", aid, "x", &sys()),
        "no work plan",
    );
    // falscher Name, Schritt nicht im Plan
    kind(m, "wf", "wf.s1", &[], &sys());
    guard(m.draw_step("wf.s1", aid, "x", &sys()), "schritt-<id>");
    kind(m, "wf", "wf.schritt-zz", &[], &sys());
    guard(
        m.draw_step("wf.schritt-zz", aid, "x", &sys()),
        "not in work plan",
    );
    // falsche Abhängigkeiten
    kind(m, "wf", "wf.schritt-s2", &[], &sys());
    guard(
        m.draw_step("wf.schritt-s2", aid, "x", &sys()),
        "the plan says",
    );
    // vom Benutzer angelegt
    kind(m, "wf", "wf.schritt-s1", &[], &user());
    guard(
        m.draw_step("wf.schritt-s1", aid, "x", &sys()),
        "not a fresh step task",
    );
}

#[test]
fn a_i10_nur_ein_aktiver_schritt() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let p = einreichung("wf", vec![schritt("a", &[]), schritt("b", &[])]);
    let aid = gestartet(m, "wf", &p);
    let a = schritt_ziehen(m, "wf", "a", &[], aid);
    kind(m, "wf", "wf.schritt-b", &[], &sys());
    guard(
        m.draw_step("wf.schritt-b", aid, "x", &sys()),
        "one step at a time",
    );
    schritt_erledigen(m, "wf", &a, 1, pa);
    m.draw_step("wf.schritt-b", aid, "x", &sys())
        .expect("nach a");
}

#[test]
fn a_i11_freigaben_nur_ueber_ziehungen() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let p = zwei_schritte("wf");
    let a = vorlegen(m, "wf", &p).expect("vorlegen");
    m.decide(a.id, true, &user()).expect("freigeben");
    // Arbeitsplan-Freigabe über transition oder consume_approval
    guard(
        m.transition(
            "wf",
            TaskState::Ready,
            TransitionInput {
                approval_id: Some(a.id),
                ..ein("x")
            },
            &user(),
        ),
        "only drawn",
    );
    guard(
        m.atomic(|t| t.consume_approval(a.id, "wf", &sys())),
        "work-plan approval",
    );
    // gewöhnliche Freigabe für den Workflow mit Plan
    let g = m.request_approval("wf", "lauf:wf", &sys()).expect("req");
    m.decide(g.id, true, &user()).expect("decide");
    guard(
        m.transition(
            "wf",
            TaskState::Ready,
            TransitionInput {
                approval_id: Some(g.id),
                ..ein("x")
            },
            &user(),
        ),
        "has a work plan",
    );
    // Freigabe mit Gegenstand arbeitsplan: nur über das Vorlegen
    guard(
        m.request_approval("wf", &format!("arbeitsplan:{}", p.sha256()), &sys()),
        "present_work_plan",
    );
    // gewöhnliche Freigabe für einen Schritt-Task
    m.draw_workflow_start("wf", a.id, "x", &sys())
        .expect("start");
    m.transition("wf", TaskState::Running, ein("run"), &sys())
        .expect("running");
    kind(m, "wf", "wf.schritt-s1", &[], &sys());
    let g = m
        .request_approval("wf.schritt-s1", "lauf:s1", &sys())
        .expect("req");
    m.decide(g.id, true, &user()).expect("decide");
    guard(
        m.transition(
            "wf.schritt-s1",
            TaskState::Ready,
            TransitionInput {
                approval_id: Some(g.id),
                ..ein("x")
            },
            &user(),
        ),
        "is a step task",
    );
}

#[test]
fn a_i12_nach_zurueckziehen_und_abschluss() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let p = einreichung("wf", vec![schritt("s1", &[])]);
    let aid = gestartet(m, "wf", &p);
    kind(m, "wf", "wf.schritt-s1", &[], &sys());
    m.cancel_approval(aid, &user()).expect("zurueckziehen");
    assert!(matches!(
        m.draw_step("wf.schritt-s1", aid, "x", &sys()),
        Err(TaskError::ApprovalState { .. })
    ));
    // neuer Workflow: Ziehung nach Abschluss
    workflow(m, "w2");
    let pa2 = pruefplan(m, "w2");
    let p2 = einreichung("w2", vec![schritt("s1", &[])]);
    let a2 = gestartet(m, "w2", &p2);
    let s = schritt_ziehen(m, "w2", "s1", &[], a2);
    schritt_erledigen(m, "w2", &s, 1, pa2);
    workflow_abschliessen(m, "w2", &p2.sha256(), "w2.pruef-1").expect("abschluss");
    kind(m, "w2", "w2.schritt-s9", &[], &sys());
    assert!(m.draw_step("w2.schritt-s9", a2, "x", &sys()).is_err());
    let _ = pa;
}

#[test]
fn a_i13_schrittabschluss_nur_mit_pruefung_nach_beginn() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    workflow(m, "w2");
    let pa = pruefplan(m, "wf");
    let aid = gestartet(m, "wf", &zwei_schritte("wf"));
    let vorher = prueflauf(m, "wf", 1, pa);
    let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
    m.transition(&s1, TaskState::Running, ein("zug"), &sys())
        .expect("running");
    m.transition(&s1, TaskState::Validating, ein("gate"), &sys())
        .expect("validating");
    // ohne Nachweis schritt
    guard(
        m.transition(
            &s1,
            TaskState::Completed,
            mit(vec![ev("build", "x")]),
            &sys(),
        ),
        "needs evidence `schritt`",
    );
    // Prüflauf vor Schrittbeginn
    guard(
        m.transition(
            &s1,
            TaskState::Completed,
            mit(vec![ev(STEP_EVIDENCE, &vorher)]),
            &sys(),
        ),
        "drawn after the step started",
    );
    // Prüf-Task eines anderen Workflow
    m.transition("w2", TaskState::AwaitingApproval, ein("x"), &sys())
        .expect("aw");
    let g = m.request_approval("w2", "lauf:w2", &sys()).expect("req");
    m.decide(g.id, true, &user()).expect("d");
    m.transition(
        "w2",
        TaskState::Ready,
        TransitionInput {
            approval_id: Some(g.id),
            ..ein("x")
        },
        &user(),
    )
    .expect("ready");
    m.transition("w2", TaskState::Running, ein("x"), &sys())
        .expect("running");
    let pa2 = pruefplan(m, "w2");
    let fremd = prueflauf(m, "w2", 1, pa2);
    guard(
        m.transition(
            &s1,
            TaskState::Completed,
            mit(vec![ev(STEP_EVIDENCE, &fremd)]),
            &sys(),
        ),
        "drawn after the step started",
    );
    // offener Prüf-Task (gezogen, nicht abgeschlossen)
    kind(m, "wf", "wf.pruef-2", &[], &sys());
    m.draw_check_run("wf.pruef-2", pa, "x", &sys())
        .expect("ziehung");
    guard(
        m.transition(
            &s1,
            TaskState::Completed,
            mit(vec![ev(STEP_EVIDENCE, "wf.pruef-2")]),
            &sys(),
        ),
        "drawn after the step started",
    );
    let danach = prueflauf(m, "wf", 3, pa);
    m.transition(
        &s1,
        TaskState::Completed,
        mit(vec![ev(STEP_EVIDENCE, &danach)]),
        &sys(),
    )
    .expect("abschluss");
}

#[test]
fn a_i14_workflow_abschluss_nur_mit_allen_schritten() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let p = zwei_schritte("wf");
    let aid = gestartet(m, "wf", &p);
    let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
    schritt_erledigen(m, "wf", &s1, 1, pa);
    // s2 fehlt
    guard(
        workflow_abschliessen(m, "wf", &p.sha256(), "wf.pruef-1"),
        "step s2",
    );
    // der Workflow steht jetzt in VALIDATING; zurück zu RUNNING für den nächsten Schritt
    m.transition("wf", TaskState::Running, ein("weiter"), &sys())
        .expect("running");
    // s2 offen (läuft noch)
    let s2 = schritt_ziehen(m, "wf", "s2", &["s1"], aid);
    m.transition(&s2, TaskState::Running, ein("zug"), &sys())
        .expect("running");
    guard(
        workflow_abschliessen(m, "wf", &p.sha256(), "wf.pruef-1"),
        "step s2",
    );
    m.transition("wf", TaskState::Running, ein("weiter"), &sys())
        .expect("running");
    // s2 gescheitert
    m.transition(&s2, TaskState::Failed, ein("fehler"), &sys())
        .expect("failed");
    guard(
        workflow_abschliessen(m, "wf", &p.sha256(), "wf.pruef-1"),
        "step s2",
    );
    // nach Zurückziehen
    m.cancel_approval(aid, &user()).expect("zurueckziehen");
    assert!(matches!(
        workflow_abschliessen(m, "wf", &p.sha256(), "wf.pruef-1"),
        Err(TaskError::ApprovalState { .. })
    ));
}

#[test]
fn a_i15_manipulierte_projektion() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let aid = gestartet(m, "wf", &zwei_schritte("wf"));
    m.cancel_approval(aid, &user()).expect("zurueckziehen");
    m.store()
        .conn()
        .execute(
            "UPDATE approvals SET status = 'GRANTED' WHERE id = ?1",
            [aid],
        )
        .expect("manipulieren");
    assert!(!m.projection_matches_events().expect("proj"));
    kind(m, "wf", "wf.schritt-s1", &[], &sys());
    let r = m.draw_step("wf.schritt-s1", aid, "x", &sys());
    assert!(
        matches!(r, Err(TaskError::ApprovalState { ref status, .. }) if status.contains("events")),
        "{r:?}"
    );
}

#[test]
fn s2_freigabe_eines_anderen_workflow() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    workflow(m, "w2");
    vorlegen(m, "wf", &zwei_schritte("wf")).expect("wf");
    let b = vorlegen(m, "w2", &zwei_schritte("w2")).expect("w2");
    m.decide(b.id, true, &user()).expect("freigeben");
    guard(
        m.draw_workflow_start("wf", b.id, "x", &sys()),
        "belongs to task w2",
    );
}

#[test]
fn z7_schritt_nur_bei_laufendem_workflow() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let a = vorlegen(m, "wf", &zwei_schritte("wf")).expect("vorlegen");
    m.decide(a.id, true, &user()).expect("freigeben");
    m.draw_workflow_start("wf", a.id, "x", &sys())
        .expect("start");
    kind(m, "wf", "wf.schritt-s1", &[], &sys());
    guard(
        m.draw_step("wf.schritt-s1", a.id, "x", &sys()),
        "not RUNNING",
    );
}

/// AP 4.I-b, I-V12, KI-12.2 (Z-8', S-C): Mit `parallel` 2 laufen zwei gezogene Schritte
/// gleichzeitig, die dritte Ziehung wird abgelehnt, bis einer abgeschlossen ist. K kommt aus dem
/// zuletzt vorgelegten Plan; ohne Feld gilt Z-8 wörtlich (`a_i10_nur_ein_aktiver_schritt`).
#[test]
fn ki_12_2_z8_strich_hoechstens_k_aktive_schritte() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let pa = pruefplan(m, "wf");
    let p = proxy_plan::pruefen(
        &json!({ "format": 1, "task": "wf", "ziel": "Ziel", "parallel": 2,
                 "schritte": [schritt("a", &[]), schritt("b", &[]), schritt("c", &[])] }),
        "wf",
        &rollen(),
    )
    .expect("plan");
    assert_eq!(p.k(), 2);
    let aid = gestartet(m, "wf", &p);
    let a = schritt_ziehen(m, "wf", "a", &[], aid);
    let b = schritt_ziehen(m, "wf", "b", &[], aid);
    kind(m, "wf", "wf.schritt-c", &[], &sys());
    guard(
        m.draw_step("wf.schritt-c", aid, "x", &sys()),
        "at most 2 at a time",
    );
    // Laufend zählt genauso wie gezogen
    m.transition(&b, TaskState::Running, ein("zug"), &sys())
        .expect("running");
    guard(
        m.draw_step("wf.schritt-c", aid, "x", &sys()),
        "2 step tasks are still active",
    );
    schritt_erledigen(m, "wf", &a, 1, pa);
    let (t, d) = m
        .draw_step("wf.schritt-c", aid, "x", &sys())
        .expect("nach a");
    assert_eq!((t.state, d.k), (TaskState::Ready, 3));
    assert!(m.projection_matches_events().expect("projektion"));
}

// --- AP 4.K-d, V5 (D-V1): Prüfläufe je Schritt ------------------------------------------------

/// Prüfplan mit `max` Läufen für `wf` vorlegen.
fn pruefplan_mit(m: &mut TaskManager, wf: &str, max: u32) -> Result<i64, TaskError> {
    let p = json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
                    "max_laeufe": max, "gueltig_bis_ms": T0 + 4 * STUNDE });
    m.present_check_plan(wf, &check_plan_sha256(&p), &p, &sys())
        .map(|a| a.id)
}

/// Prüf-Task `<wf>.pruef-<n>` anlegen und für `schritt` ziehen; danach abbrechen, damit der nächste
/// folgen kann.
fn ziehen_fuer(
    m: &mut TaskManager,
    wf: &str,
    n: u32,
    aid: i64,
    schritt: Option<&str>,
) -> Result<proxy_tasks::CheckDraw, TaskError> {
    let id = format!("{wf}.pruef-{n}");
    kind(m, wf, &id, &[], &sys());
    let d = m
        .draw_check_run_for(&id, aid, schritt, "Pruefung", &sys())
        .map(|(_, d)| d);
    m.transition(&id, TaskState::Cancelled, ein("test"), &sys())
        .expect("abbrechen");
    d
}

/// Die Grenze je Freigabe: 8 ohne Arbeitsplan und bei einem Schritt, sonst 8 je Schritt, höchstens
/// 32. Mehr legt auch das System nicht vor.
#[test]
fn v5_grenze_je_freigabe_folgt_dem_arbeitsplan() {
    assert_eq!((MAX_CHECK_RUNS, MAX_CHECK_RUNS_TOTAL), (8, 32));
    for (n, soll) in [(0, 8), (1, 8), (2, 16), (4, 32), (6, 32)] {
        let mut u = umgebung();
        let m = &mut u.m;
        workflow(m, "wf");
        if n > 0 {
            let schritte = (1..=n).map(|i| schritt(&format!("s{i}"), &[])).collect();
            vorlegen(m, "wf", &einreichung("wf", schritte)).expect("arbeitsplan");
        }
        assert_eq!(m.check_run_limit("wf").expect("grenze"), soll, "{n}");
        guard(pruefplan_mit(m, "wf", 0), "max_laeufe must be 1..");
        guard(
            pruefplan_mit(m, "wf", soll + 1),
            &format!("max_laeufe must be 1..{soll} (8 per step"),
        );
        let aid = pruefplan_mit(m, "wf", soll).expect("genau die Grenze");
        // der Mensch sieht die Gesamtzahl in dem Plan, den er freigibt
        let cp = m.check_plan("wf").expect("lesen").expect("plan");
        assert_eq!((cp.max_runs, &cp.plan["max_laeufe"]), (soll, &json!(soll)));
        assert_eq!(m.approval(aid).expect("a").status, ApprovalStatus::Pending);
    }
}

/// W-9: Ein Schritt bekommt höchstens 8 Läufe, auch wenn die Freigabe mehr hat; der andere Schritt
/// hat danach noch seine eigenen, und mit dem letzten Lauf ist die Freigabe verbraucht. Ohne Angabe
/// des Schritts, für den Workflow selbst, einen Prüf-Task oder den Schritt eines anderen Workflow
/// wird nichts gezogen.
#[test]
fn v5_w9_hoechstens_acht_laeufe_je_schritt() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wx");
    let ax = gestartet(m, "wx", &zwei_schritte("wx"));
    let fremd = schritt_ziehen(m, "wx", "s1", &[], ax);

    workflow(m, "wf");
    let p = proxy_plan::pruefen(
        &json!({ "format": 1, "task": "wf", "ziel": "Ziel", "parallel": 2,
                 "schritte": [schritt("a", &[]), schritt("b", &[])] }),
        "wf",
        &rollen(),
    )
    .expect("plan");
    let aid = gestartet(m, "wf", &p);
    let pa = pruefplan_mit(m, "wf", 16).expect("pruefplan");
    m.decide(pa, true, &user()).expect("freigeben");
    let a = schritt_ziehen(m, "wf", "a", &[], aid);
    let b = schritt_ziehen(m, "wf", "b", &[], aid);

    guard(ziehen_fuer(m, "wf", 90, pa, None), "must name the step");
    for (n, t) in [
        (91, "wf"),
        (92, "wf.pruef-90"),
        (93, "wf.schritt-c"),
        (94, fremd.as_str()),
    ] {
        guard(
            ziehen_fuer(m, "wf", n, pa, Some(t)),
            "is not a step task of wf",
        );
    }
    assert_eq!(m.step_check_runs(pa, &a).expect("zahl"), 0);

    for n in 1..=8 {
        let d = ziehen_fuer(m, "wf", n, pa, Some(&a)).expect("ziehung");
        assert_eq!((d.k, d.max_runs, d.step_k), (n, 16, Some(n)));
        assert_eq!(d.remaining(), 8 - n);
    }
    guard(
        ziehen_fuer(m, "wf", 95, pa, Some(&a)),
        "all 8 check runs of step wf.schritt-a",
    );
    assert_eq!(m.approval(pa).expect("a").status, ApprovalStatus::Granted);

    for n in 1..=8 {
        let d = ziehen_fuer(m, "wf", 8 + n, pa, Some(&b)).expect("ziehung");
        assert_eq!((d.k, d.step_k), (8 + n, Some(n)));
    }
    assert_eq!(m.step_check_runs(pa, &a).expect("zahl"), 8);
    assert_eq!(m.step_check_runs(pa, &b).expect("zahl"), 8);
    assert_eq!(m.approval(pa).expect("a").status, ApprovalStatus::Consumed);
    assert!(ziehen_fuer(m, "wf", 17, pa, Some(&b)).is_err());
    assert!(m.projection_matches_events().expect("proj"));
}

/// Mit höchstens 8 Läufen bleibt alles wie bisher: Die Angabe des Schritts ist frei, gezählt wird
/// über alle Schritte zusammen.
#[test]
fn v5_kleine_freigabe_wie_bisher() {
    let mut u = umgebung();
    let m = &mut u.m;
    workflow(m, "wf");
    let aid = gestartet(m, "wf", &zwei_schritte("wf"));
    let pa = pruefplan_mit(m, "wf", 2).expect("pruefplan");
    m.decide(pa, true, &user()).expect("freigeben");
    let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
    let d = ziehen_fuer(m, "wf", 1, pa, None).expect("ohne Schritt");
    assert_eq!((d.k, d.step_k, d.remaining()), (1, None, 1));
    let d = ziehen_fuer(m, "wf", 2, pa, Some(&s1)).expect("mit Schritt");
    assert_eq!((d.k, d.step_k, d.remaining()), (2, Some(1), 0));
    assert_eq!(m.approval(pa).expect("a").status, ApprovalStatus::Consumed);
}
