//! ADR-049: approval of the project shell (quota of commands) and of a takeover.

use proxy_store::Store;
use proxy_tasks::{
    ApprovalStatus, Principal, TaskError, TaskManager, TaskState, TransitionInput, MAX_SHELL_CALLS,
};
use serde_json::{json, Value};

const SYS: Principal = Principal::System;
const KONFIG: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn user() -> Principal {
    Principal::User("tester".into())
}

fn env() -> (tempfile::TempDir, TaskManager) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("t.db")).expect("store");
    let mut m = TaskManager::new(store).expect("tm");
    m.create("t1", "Task 1", None, &[], &user()).expect("t1");
    (dir, m)
}

fn go(m: &mut TaskManager, id: &str, to: TaskState, approval_id: Option<i64>) {
    let input = TransitionInput {
        reason: "t".into(),
        approval_id,
        ..Default::default()
    };
    m.transition(id, to, input, &SYS).expect("transition");
}

fn running(m: &mut TaskManager) {
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        go(m, "t1", s, None);
    }
    let a = m.request_approval("t1", "start", &SYS).expect("request");
    m.decide(a.id, true, &user()).expect("grant");
    go(m, "t1", TaskState::Ready, Some(a.id));
    go(m, "t1", TaskState::Running, None);
}

fn statement(calls: u32, valid_ms: i64) -> Value {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    json!({ "auftrag": "t1", "projekt": "E:\\p", "max_aufrufe": calls,
            "gueltig_bis_ms": now + valid_ms, "konfig_sha256": KONFIG })
}

fn child(m: &mut TaskManager, id: &str) {
    m.create(id, "command", Some("t1"), &[], &SYS)
        .expect("child");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        go(m, id, s, None);
    }
}

fn guarded<T: std::fmt::Debug>(r: Result<T, TaskError>, part: &str) {
    match r {
        Err(TaskError::GuardFailed { reason, .. }) => {
            assert!(reason.contains(part), "{part:?} missing in {reason}");
        }
        other => panic!("guard expected, got {other:?}"),
    }
}

#[test]
fn draws_until_the_quota_is_used() {
    let (_d, mut m) = env();
    running(&mut m);
    let a = m
        .present_shell("t1", &statement(2, 60_000), &SYS)
        .expect("present");
    child(&mut m, "c1");
    // pending: no draw
    assert!(matches!(
        m.draw_shell("c1", "x", &SYS),
        Err(TaskError::ApprovalState { .. })
    ));
    assert!(m.decide(a.id, true, &SYS).is_err());
    m.decide(a.id, true, &user()).expect("grant");
    assert!(m.draw_shell("c1", "x", &user()).is_err());
    let (t, d) = m.draw_shell("c1", "x", &SYS).expect("draw");
    assert_eq!((t.state, d.k, d.max_calls), (TaskState::Ready, 1, 2));
    assert_eq!(m.ready_approval("c1").expect("ready"), Some(a.id));
    assert_eq!(m.ready_shell_draw("c1").expect("ready"), Some(d));
    // neither of the other kinds of draw
    assert_eq!(m.ready_draw("c1").expect("no"), None);
    child(&mut m, "c2");
    m.draw_shell("c2", "x", &SYS).expect("draw");
    child(&mut m, "c3");
    guarded(m.draw_shell("c3", "x", &SYS), "all 2 commands");
    let g = m.shell_grant("t1").expect("grant").expect("some");
    assert_eq!((g.used, g.status), (2, ApprovalStatus::Granted));
    assert!(m.projection_matches_events().expect("rebuild"));
}

#[test]
fn a_draw_needs_a_fresh_child_of_a_running_task() {
    let (_d, mut m) = env();
    running(&mut m);
    let a = m
        .present_shell("t1", &statement(9, 60_000), &SYS)
        .expect("present");
    m.decide(a.id, true, &user()).expect("grant");
    // created by a user
    m.create("u1", "command", Some("t1"), &[], &user())
        .expect("u1");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        go(&mut m, "u1", s, None);
    }
    guarded(m.draw_shell("u1", "x", &SYS), "not a fresh task");
    child(&mut m, "c1");
    go(&mut m, "t1", TaskState::Blocked, None);
    guarded(m.draw_shell("c1", "x", &SYS), "not RUNNING");
}

#[test]
fn a_new_statement_replaces_the_old_approval() {
    let (_d, mut m) = env();
    running(&mut m);
    let a = m
        .present_shell("t1", &statement(9, 60_000), &SYS)
        .expect("present");
    m.decide(a.id, true, &user()).expect("grant");
    m.present_shell("t1", &statement(8, 60_000), &SYS)
        .expect("present again");
    child(&mut m, "c1");
    assert!(matches!(
        m.draw_shell("c1", "x", &SYS),
        Err(TaskError::ApprovalState { .. })
    ));
}

#[test]
fn an_expired_approval_draws_nothing() {
    let (_d, mut m) = env();
    running(&mut m);
    let a = m
        .present_shell("t1", &statement(9, 400), &SYS)
        .expect("present");
    m.decide(a.id, true, &user()).expect("grant");
    child(&mut m, "c1");
    std::thread::sleep(std::time::Duration::from_millis(500));
    guarded(m.draw_shell("c1", "x", &SYS), "expired");
}

#[test]
fn statements_have_limits_and_no_detour() {
    let (_d, mut m) = env();
    let day = 24 * 60 * 60 * 1000;
    for (s, part) in [
        (statement(0, 60_000), "max_aufrufe"),
        (statement(MAX_SHELL_CALLS + 1, 60_000), "max_aufrufe"),
        (statement(9, -1), "gueltig_bis_ms"),
        (statement(9, day + 60_000), "gueltig_bis_ms"),
    ] {
        guarded(m.present_shell("t1", &s, &SYS), part);
    }
    let mut s = statement(9, 60_000);
    s["auftrag"] = json!("t2");
    guarded(m.present_shell("t1", &s, &SYS), "must name this task");
    assert!(m
        .present_shell("t1", &statement(9, 60_000), &user())
        .is_err());
    guarded(m.request_approval("t1", "shell:x", &SYS), "present_shell");
    guarded(m.request_approval("t1", "uebernahme:x", &SYS), "takeover");
    // the approval starts nothing by itself
    let a = m
        .present_shell("t1", &statement(9, 60_000), &SYS)
        .expect("present");
    m.decide(a.id, true, &user()).expect("grant");
    guarded(
        m.atomic(|t| t.consume_approval(a.id, "t1", &SYS)),
        "project shell",
    );
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        go(&mut m, "t1", s, None);
    }
    let input = TransitionInput {
        reason: "t".into(),
        approval_id: Some(a.id),
        ..Default::default()
    };
    guarded(
        m.transition("t1", TaskState::Ready, input, &SYS),
        "project shell",
    );
}

#[test]
fn a_takeover_is_bound_to_names_and_contents() {
    let (_d, mut m) = env();
    let l = json!([{ "pfad": "CMakeLists.txt", "nachher": KONFIG }]);
    let a = m.request_takeover("t1", &l, &SYS).expect("request");
    assert_eq!(
        m.request_takeover("t1", &l, &SYS).expect("again").id,
        a.id,
        "asked once"
    );
    m.decide(a.id, true, &user()).expect("grant");
    let (list, a) = m.latest_takeover("t1").expect("latest").expect("some");
    assert_eq!((list, a.status), (l.clone(), ApprovalStatus::Granted));
    let other = json!([{ "pfad": "CMakeLists.txt", "nachher": "0" }]);
    assert_eq!(m.takeover("t1", &other).expect("other"), None);
    guarded(m.request_takeover("t1", &json!([]), &SYS), "list of files");
}
