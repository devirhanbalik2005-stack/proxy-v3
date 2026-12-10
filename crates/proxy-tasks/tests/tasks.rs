//! Tests of the task manager: full 15x15 transition matrix, evidence guards,
//! approvals, dependencies and projection rebuild.

use std::collections::{BTreeMap, VecDeque};

use proxy_store::Store;
use proxy_tasks::{
    ApprovalStatus, CheckStatus, Evidence, Principal, TaskError, TaskManager, TaskState,
    TransitionInput, ALL_STATES,
};

fn manager() -> (tempfile::TempDir, TaskManager) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("tasks.db")).expect("open store");
    (dir, TaskManager::new(store).expect("task manager"))
}

fn user() -> Principal {
    Principal::User("tester".into())
}

fn passed(check: &str) -> Evidence {
    Evidence {
        check: check.into(),
        status: CheckStatus::Passed,
        reference: format!("logs/{check}.txt"),
    }
}

/// Input that satisfies every evidence guard for `to`.
fn valid_input(to: TaskState) -> TransitionInput {
    match to {
        TaskState::Completed => TransitionInput {
            evidence: vec![passed("unit-tests")],
            ..Default::default()
        },
        TaskState::CompletedWithWarnings => TransitionInput {
            evidence: vec![passed("unit-tests")],
            warnings: vec!["slow test".into()],
            ..Default::default()
        },
        _ => TransitionInput {
            reason: "test".into(),
            ..Default::default()
        },
    }
}

/// Shortest path from CREATED to `target` through the transition table.
fn path_to(target: TaskState) -> Vec<TaskState> {
    let mut prev: BTreeMap<TaskState, TaskState> = BTreeMap::new();
    let mut queue = VecDeque::from([TaskState::Created]);
    while let Some(s) = queue.pop_front() {
        if s == target {
            break;
        }
        for &n in s.allowed_targets() {
            if n != TaskState::Created && !prev.contains_key(&n) {
                prev.insert(n, s);
                queue.push_back(n);
            }
        }
    }
    let mut path = vec![target];
    let mut cur = target;
    while cur != TaskState::Created {
        cur = *prev
            .get(&cur)
            .unwrap_or_else(|| panic!("{target} unreachable"));
        path.push(cur);
    }
    path.reverse();
    path
}

/// Performs one transition with valid input, granting an approval if needed.
fn step(m: &mut TaskManager, id: &str, to: TaskState) -> Result<proxy_tasks::Task, TaskError> {
    let mut input = valid_input(to);
    let from = m.get(id)?.state;
    if to == TaskState::Ready && from.can_transition_to(to) {
        let a = m.request_approval(id, "run", &Principal::System)?;
        m.decide(a.id, true, &user())?;
        input.approval_id = Some(a.id);
    }
    m.transition(id, to, input, &Principal::System)
}

fn drive(m: &mut TaskManager, id: &str, target: TaskState) {
    for s in path_to(target).into_iter().skip(1) {
        step(m, id, s).unwrap_or_else(|e| panic!("driving {id} to {s}: {e}"));
    }
    assert_eq!(m.get(id).expect("get").state, target);
}

#[test]
fn every_state_is_reachable_and_final_states_are_terminal() {
    for s in ALL_STATES {
        let _ = path_to(s);
        assert_eq!(s.is_final(), s.allowed_targets().is_empty(), "{s}");
        assert_eq!(TaskState::parse(s.as_str()), Some(s));
        assert!(
            !s.allowed_targets().contains(&TaskState::Created),
            "nothing returns to CREATED"
        );
    }
}

#[test]
fn full_transition_matrix_15x15() {
    let (_d, mut m) = manager();
    let mut checked = 0;
    for (i, from) in ALL_STATES.into_iter().enumerate() {
        for (j, to) in ALL_STATES.into_iter().enumerate() {
            let id = format!("t-{i}-{j}");
            m.create(&id, "matrix", None, &[], &user()).expect("create");
            drive(&mut m, &id, from);
            let result = step(&mut m, &id, to);
            if from.can_transition_to(to) {
                let t = result.unwrap_or_else(|e| panic!("{from} -> {to} should be allowed: {e}"));
                assert_eq!(t.state, to);
            } else {
                match result {
                    Err(TaskError::TransitionNotAllowed { from: f, to: t }) => {
                        assert_eq!((f, t), (from, to));
                    }
                    other => panic!("{from} -> {to} should be rejected, got {other:?}"),
                }
                assert_eq!(m.get(&id).expect("get").state, from, "state unchanged");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 225);
    assert!(m.store().verify_chain().is_ok());
    assert!(m.projection_matches_events().expect("rebuild"));
}

#[test]
fn not_verified_failed_and_blocked_never_reach_completed() {
    for from in [
        TaskState::NotVerified,
        TaskState::Failed,
        TaskState::Blocked,
        TaskState::NeedsReview,
    ] {
        for to in [TaskState::Completed, TaskState::CompletedWithWarnings] {
            assert!(!from.can_transition_to(to), "{from} -> {to}");
        }
    }
    // Only VALIDATING leads to a completed state.
    for from in ALL_STATES {
        if from != TaskState::Validating {
            assert!(!from.can_transition_to(TaskState::Completed), "{from}");
            assert!(
                !from.can_transition_to(TaskState::CompletedWithWarnings),
                "{from}"
            );
        }
    }
}

fn validating(m: &mut TaskManager, id: &str) {
    m.create(id, "evidence", None, &[], &user())
        .expect("create");
    drive(m, id, TaskState::Validating);
}

fn expect_guard(r: Result<proxy_tasks::Task, TaskError>) {
    assert!(matches!(r, Err(TaskError::GuardFailed { .. })), "{r:?}");
}

#[test]
fn completion_requires_passing_evidence() {
    let (_d, mut m) = manager();
    validating(&mut m, "e");
    let sys = Principal::System;
    let done = TaskState::Completed;
    expect_guard(m.transition("e", done, TransitionInput::default(), &sys));
    let blank = Evidence {
        check: " ".into(),
        status: CheckStatus::Passed,
        reference: "x".into(),
    };
    expect_guard(m.transition(
        "e",
        done,
        TransitionInput {
            evidence: vec![blank],
            ..Default::default()
        },
        &sys,
    ));
    let noref = Evidence {
        check: "build".into(),
        status: CheckStatus::Passed,
        reference: String::new(),
    };
    expect_guard(m.transition(
        "e",
        done,
        TransitionInput {
            evidence: vec![noref],
            ..Default::default()
        },
        &sys,
    ));
    for status in [
        CheckStatus::Failed,
        CheckStatus::NotExecuted,
        CheckStatus::NotSupported,
    ] {
        let ev = vec![
            passed("build"),
            Evidence {
                check: "tests".into(),
                status,
                reference: "r".into(),
            },
        ];
        expect_guard(m.transition(
            "e",
            done,
            TransitionInput {
                evidence: ev.clone(),
                ..Default::default()
            },
            &sys,
        ));
        expect_guard(m.transition(
            "e",
            TaskState::CompletedWithWarnings,
            TransitionInput {
                evidence: ev,
                warnings: vec!["w".into()],
                ..Default::default()
            },
            &sys,
        ));
    }
    // Warnings require COMPLETED_WITH_WARNINGS, and that state requires a warning.
    expect_guard(m.transition(
        "e",
        done,
        TransitionInput {
            evidence: vec![passed("b")],
            warnings: vec!["w".into()],
            ..Default::default()
        },
        &sys,
    ));
    expect_guard(m.transition(
        "e",
        TaskState::CompletedWithWarnings,
        TransitionInput {
            evidence: vec![passed("b")],
            warnings: vec![" ".into()],
            ..Default::default()
        },
        &sys,
    ));
    assert_eq!(m.get("e").expect("get").state, TaskState::Validating);
    // Unexecuted checks are fine for NOT_VERIFIED.
    let ev = vec![Evidence {
        check: "gui".into(),
        status: CheckStatus::NotExecuted,
        reference: "n/a".into(),
    }];
    let t = m
        .transition(
            "e",
            TaskState::NotVerified,
            TransitionInput {
                evidence: ev,
                ..Default::default()
            },
            &sys,
        )
        .expect("not verified");
    assert_eq!(t.state, TaskState::NotVerified);
    drive_from(&mut m, "e", &[TaskState::Validating, TaskState::Completed]);
    assert!(m.projection_matches_events().expect("rebuild"));
}

fn drive_from(m: &mut TaskManager, id: &str, steps: &[TaskState]) {
    for &s in steps {
        step(m, id, s).unwrap_or_else(|e| panic!("{id} -> {s}: {e}"));
    }
}

fn awaiting(m: &mut TaskManager, id: &str) {
    m.create(id, "approval", None, &[], &user())
        .expect("create");
    drive(m, id, TaskState::AwaitingApproval);
}

#[test]
fn agents_and_system_cannot_decide_approvals() {
    let (_d, mut m) = manager();
    awaiting(&mut m, "a");
    let a = m
        .request_approval("a", "write file", &Principal::Agent("coder".into()))
        .expect("request");
    for p in [
        Principal::Agent("coder".into()),
        Principal::Agent("user".into()),
        Principal::System,
    ] {
        assert!(matches!(
            m.decide(a.id, true, &p),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    assert_eq!(
        m.approval(a.id).expect("approval").status,
        ApprovalStatus::Pending
    );
    let d = m.decide(a.id, true, &user()).expect("decide");
    assert_eq!(d.status, ApprovalStatus::Granted);
    assert_eq!(d.decided_by.as_deref(), Some("user:tester"));
    // A decided approval cannot be decided again.
    assert!(matches!(
        m.decide(a.id, false, &user()),
        Err(TaskError::ApprovalState { .. })
    ));
}

#[test]
fn ready_requires_a_granted_approval_of_the_same_task_and_consumes_it() {
    let (_d, mut m) = manager();
    awaiting(&mut m, "a");
    awaiting(&mut m, "b");
    let sys = Principal::System;
    let to_ready = |aid: Option<i64>| TransitionInput {
        approval_id: aid,
        ..Default::default()
    };
    expect_guard(m.transition("a", TaskState::Ready, to_ready(None), &sys));
    assert!(matches!(
        m.transition("a", TaskState::Ready, to_ready(Some(999)), &sys),
        Err(TaskError::ApprovalNotFound(999))
    ));

    let pending = m.request_approval("a", "run", &sys).expect("request");
    assert!(matches!(
        m.transition("a", TaskState::Ready, to_ready(Some(pending.id)), &sys),
        Err(TaskError::ApprovalState { .. })
    ));
    let denied = m.request_approval("a", "run", &sys).expect("request");
    m.decide(denied.id, false, &user()).expect("deny");
    assert!(matches!(
        m.transition("a", TaskState::Ready, to_ready(Some(denied.id)), &sys),
        Err(TaskError::ApprovalState { .. })
    ));
    let other = m.request_approval("b", "run", &sys).expect("request");
    m.decide(other.id, true, &user()).expect("grant");
    expect_guard(m.transition("a", TaskState::Ready, to_ready(Some(other.id)), &sys));
    let cancelled = m.request_approval("a", "run", &sys).expect("request");
    m.decide(cancelled.id, true, &user()).expect("grant");
    m.cancel_approval(cancelled.id, &sys).expect("cancel");
    assert!(matches!(
        m.transition("a", TaskState::Ready, to_ready(Some(cancelled.id)), &sys),
        Err(TaskError::ApprovalState { .. })
    ));
    assert_eq!(m.get("a").expect("get").state, TaskState::AwaitingApproval);

    let good = m.request_approval("a", "run", &sys).expect("request");
    m.decide(good.id, true, &user()).expect("grant");
    let t = m
        .transition("a", TaskState::Ready, to_ready(Some(good.id)), &sys)
        .expect("ready");
    assert_eq!(t.state, TaskState::Ready);
    assert_eq!(
        m.approval(good.id).expect("approval").status,
        ApprovalStatus::Consumed
    );

    // A consumed approval cannot be reused after going back to AWAITING_APPROVAL.
    drive_from(
        &mut m,
        "a",
        &[
            TaskState::Blocked,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ],
    );
    assert!(matches!(
        m.transition("a", TaskState::Ready, to_ready(Some(good.id)), &sys),
        Err(TaskError::ApprovalState { .. })
    ));
    assert!(m.projection_matches_events().expect("rebuild"));
}

#[test]
fn every_way_into_ready_needs_an_approval() {
    let (_d, mut m) = manager();
    let sys = Principal::System;
    for (id, from) in [
        ("b", TaskState::Blocked),
        ("n", TaskState::NeedsReview),
        ("r", TaskState::RecoveryRequired),
        ("w", TaskState::AwaitingApproval),
    ] {
        m.create(id, "detour", None, &[], &user()).expect("create");
        drive(&mut m, id, from);
        expect_guard(m.transition(id, TaskState::Ready, TransitionInput::default(), &sys));
        assert_eq!(m.get(id).expect("get").state, from);
        let a = m.request_approval(id, "run", &sys).expect("request");
        m.decide(a.id, true, &user()).expect("grant");
        let input = TransitionInput {
            approval_id: Some(a.id),
            ..Default::default()
        };
        assert_eq!(
            m.transition(id, TaskState::Ready, input, &sys)
                .expect("ready")
                .state,
            TaskState::Ready
        );
    }
}

#[test]
fn approvals_cannot_be_requested_for_final_tasks() {
    let (_d, mut m) = manager();
    m.create("x", "final", None, &[], &user()).expect("create");
    drive(&mut m, "x", TaskState::Cancelled);
    expect_guard(
        m.request_approval("x", "run", &Principal::System)
            .map(|_| m.get("x").expect("get")),
    );
}

#[test]
fn running_requires_successful_dependencies() {
    let (_d, mut m) = manager();
    m.create("dep", "dependency", None, &[], &user())
        .expect("create");
    m.create("main", "main", None, &["dep"], &user())
        .expect("create");
    drive(&mut m, "main", TaskState::Ready);
    expect_guard(step(&mut m, "main", TaskState::Running));
    drive(&mut m, "dep", TaskState::NotVerified);
    expect_guard(step(&mut m, "main", TaskState::Running));
    drive_from(
        &mut m,
        "dep",
        &[TaskState::Validating, TaskState::Completed],
    );
    assert_eq!(
        step(&mut m, "main", TaskState::Running)
            .expect("running")
            .state,
        TaskState::Running
    );
}

#[test]
fn failed_dependency_blocks_running() {
    let (_d, mut m) = manager();
    m.create("dep", "dependency", None, &[], &user())
        .expect("create");
    m.create("main", "main", None, &["dep"], &user())
        .expect("create");
    drive(&mut m, "dep", TaskState::Failed);
    drive(&mut m, "main", TaskState::Ready);
    expect_guard(step(&mut m, "main", TaskState::Running));
}

#[test]
fn create_validates_ids_parents_and_dependencies() {
    let (_d, mut m) = manager();
    let u = user();
    assert!(matches!(
        m.create("", "x", None, &[], &u),
        Err(TaskError::InvalidId(_))
    ));
    assert!(matches!(
        m.create("a/b", "x", None, &[], &u),
        Err(TaskError::InvalidId(_))
    ));
    assert!(matches!(
        m.create("a b", "x", None, &[], &u),
        Err(TaskError::InvalidId(_))
    ));
    assert!(matches!(
        m.create(&"x".repeat(129), "x", None, &[], &u),
        Err(TaskError::InvalidId(_))
    ));
    assert!(matches!(
        m.create("self", "x", None, &["self"], &u),
        Err(TaskError::InvalidId(_))
    ));
    assert!(matches!(
        m.create("self", "x", Some("self"), &[], &u),
        Err(TaskError::InvalidId(_))
    ));
    assert!(matches!(
        m.create("a", "x", Some("missing"), &[], &u),
        Err(TaskError::NotFound(_))
    ));
    assert!(matches!(
        m.create("a", "x", None, &["missing"], &u),
        Err(TaskError::NotFound(_))
    ));
    m.create("p", "parent", None, &[], &u).expect("create");
    let c = m
        .create("c", "child", Some("p"), &["p", "p"], &u)
        .expect("create");
    assert_eq!(c.parent_id.as_deref(), Some("p"));
    assert_eq!(c.depends_on, vec!["p".to_owned()]);
    assert!(matches!(
        m.create("c", "again", None, &[], &u),
        Err(TaskError::Exists(_))
    ));
    assert!(matches!(m.get("nope"), Err(TaskError::NotFound(_))));
    assert_eq!(m.list().expect("list").len(), 2);
    // Failed creations left no events behind.
    assert_eq!(m.store().len().expect("len"), 2);
}

#[test]
fn projection_is_rebuilt_after_reopen_and_detects_drift() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tasks.db");
    {
        let mut m = TaskManager::new(Store::open(&path).expect("open")).expect("tm");
        m.create("a", "A", None, &[], &user()).expect("create");
        drive(&mut m, "a", TaskState::Completed);
        m.create("b", "B", None, &["a"], &user()).expect("create");
        drive(&mut m, "b", TaskState::AwaitingApproval);
        let ap = m
            .request_approval("b", "run", &Principal::System)
            .expect("request");
        m.decide(ap.id, false, &user()).expect("deny");
        assert!(m.projection_matches_events().expect("rebuild"));
    }
    let m = TaskManager::new(Store::open(&path).expect("reopen")).expect("tm");
    assert_eq!(m.get("a").expect("get").state, TaskState::Completed);
    assert_eq!(m.get("b").expect("get").state, TaskState::AwaitingApproval);
    assert!(m.projection_matches_events().expect("rebuild"));
    assert!(m.store().verify_chain().is_ok());
    // Manual drift of the projection is detected.
    m.store()
        .conn()
        .execute("UPDATE tasks SET state = 'COMPLETED' WHERE id = 'b'", [])
        .expect("tamper projection");
    assert!(!m.projection_matches_events().expect("rebuild"));
}

/// The transition table in docs/TASK_STATES.md is generated from
/// `allowed_targets`. Regenerate with `PROXY_REGEN_DOCS=1`.
#[test]
fn doc_table_matches_transition_table() {
    let mut table = String::from("| Von | Erlaubte Ziele | Endzustand |\n|---|---|---|\n");
    for s in ALL_STATES {
        let targets: Vec<&str> = s.allowed_targets().iter().map(|t| t.as_str()).collect();
        let targets = if targets.is_empty() {
            "–".to_owned()
        } else {
            targets.join(", ")
        };
        let fin = if s.is_final() { "ja" } else { "nein" };
        table.push_str(&format!("| {} | {} | {} |\n", s.as_str(), targets, fin));
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/TASK_STATES.md");
    let doc = std::fs::read_to_string(&path).expect("read docs/TASK_STATES.md");
    let (begin, end) = ("<!-- transitions:begin -->\n", "<!-- transitions:end -->");
    let start = doc.find(begin).expect("begin marker") + begin.len();
    let stop = doc.find(end).expect("end marker");
    if std::env::var_os("PROXY_REGEN_DOCS").is_some() {
        std::fs::write(&path, format!("{}{}{}", &doc[..start], table, &doc[stop..]))
            .expect("write doc");
        return;
    }
    assert_eq!(
        doc[start..stop].replace("\r\n", "\n"),
        table,
        "doc table is stale: run with PROXY_REGEN_DOCS=1"
    );
}

/// Brings a new task to READY with a fresh granted approval; returns the approval id.
fn bis_ready(m: &mut TaskManager, id: &str) -> i64 {
    let sys = Principal::System;
    m.create(id, "sandbox", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, valid_input(s), &sys)
            .expect("transition");
    }
    let a = m.request_approval(id, "run", &sys).expect("request");
    m.decide(a.id, true, &user()).expect("grant");
    m.transition(
        id,
        TaskState::Ready,
        TransitionInput {
            reason: "approved".into(),
            approval_id: Some(a.id),
            ..Default::default()
        },
        &sys,
    )
    .expect("ready");
    a.id
}

#[test]
fn sandbox_events_are_recorded_without_changing_the_projection() {
    let (_d, mut m) = manager();
    bis_ready(&mut m, "t1");
    let sys = Principal::System;
    let ev = m
        .record(
            "t1",
            "sandbox.angefordert",
            serde_json::json!({"job_id": "x"}),
            &sys,
        )
        .expect("record");
    assert_eq!(ev.kind, "sandbox.angefordert");
    assert!(ev.payload.contains("\"by\""));
    assert_eq!(m.get("t1").expect("task").state, TaskState::Ready);
    assert!(m.projection_matches_events().expect("rebuild"));
    // only sandbox.* and only objects
    for kind in [
        "task.transition",
        "approval.decided",
        "sandbox.",
        "sandbox.X",
        "sandbox.a b",
        "other",
    ] {
        assert!(
            m.record("t1", kind, serde_json::json!({}), &sys).is_err(),
            "{kind}"
        );
    }
    assert!(m
        .record("t1", "sandbox.x", serde_json::json!([1]), &sys)
        .is_err());
    assert!(m
        .record("nope", "sandbox.x", serde_json::json!({}), &sys)
        .is_err());
    // not on final tasks
    m.transition(
        "t1",
        TaskState::Cancelled,
        valid_input(TaskState::Cancelled),
        &sys,
    )
    .expect("cancel");
    assert!(m
        .record("t1", "sandbox.x", serde_json::json!({}), &sys)
        .is_err());
}

#[test]
fn policy_decisions_are_recorded_only_by_system() {
    let (_d, mut m) = manager();
    bis_ready(&mut m, "p1");
    let sys = Principal::System;
    let payload =
        || serde_json::json!({"action": {"tool": "write"}, "decision": {"effect": "deny"}});
    let ev = m
        .record_policy(Some("p1"), payload(), &sys)
        .expect("record");
    assert_eq!(ev.kind, "policy.decision");
    assert_eq!(ev.task_id.as_deref(), Some("p1"));
    assert!(ev.payload.contains("\"by\""));
    let ohne = m.record_policy(None, payload(), &sys).expect("ohne Task");
    assert_eq!(ohne.task_id, None);
    assert_eq!(m.get("p1").expect("task").state, TaskState::Ready);
    assert!(m.projection_matches_events().expect("rebuild"));
    // only the system, only objects, only existing tasks
    for p in [user(), Principal::Agent("coder".into())] {
        assert!(matches!(
            m.record_policy(Some("p1"), payload(), &p),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    assert!(m
        .record_policy(Some("p1"), serde_json::json!([1]), &sys)
        .is_err());
    assert!(m.record_policy(Some("nope"), payload(), &sys).is_err());
    m.store().verify_chain().expect("chain");
}

#[test]
fn goose_events_are_recorded_only_by_system() {
    let (_d, mut m) = manager();
    bis_ready(&mut m, "g1");
    let sys = Principal::System;
    let ev = m
        .record_goose(
            "g1",
            "goose.sitzung_angemeldet",
            serde_json::json!({"session_id": "s"}),
            &sys,
        )
        .expect("record");
    assert_eq!(ev.kind, "goose.sitzung_angemeldet");
    assert_eq!(ev.task_id.as_deref(), Some("g1"));
    assert!(m.projection_matches_events().expect("rebuild"));
    for kind in ["goose.", "sandbox.x", "policy.decision", "goose.X", "other"] {
        assert!(
            m.record_goose("g1", kind, serde_json::json!({}), &sys)
                .is_err(),
            "{kind}"
        );
    }
    assert!(matches!(
        m.record_goose("g1", "goose.x", serde_json::json!({}), &user()),
        Err(TaskError::NotAuthorized(_))
    ));
    assert!(m
        .record_goose("g1", "goose.x", serde_json::json!([]), &sys)
        .is_err());
    assert!(m
        .record_goose("nope", "goose.x", serde_json::json!({}), &sys)
        .is_err());
    m.store().verify_chain().expect("chain");
}

#[test]
fn ready_approval_is_only_the_latest_one() {
    let (_d, mut m) = manager();
    let sys = Principal::System;
    let first = bis_ready(&mut m, "t2");
    assert_eq!(m.ready_approval("t2").expect("lookup"), Some(first));
    // leave READY: no approval counts any more
    m.transition(
        "t2",
        TaskState::Blocked,
        valid_input(TaskState::Blocked),
        &sys,
    )
    .expect("blocked");
    assert_eq!(m.ready_approval("t2").expect("lookup"), None);
    // back to READY only with a new approval; the old one does not count
    let a = m
        .request_approval("t2", "run again", &sys)
        .expect("request");
    m.decide(a.id, true, &user()).expect("grant");
    m.transition(
        "t2",
        TaskState::Ready,
        TransitionInput {
            reason: "again".into(),
            approval_id: Some(a.id),
            ..Default::default()
        },
        &sys,
    )
    .expect("ready");
    assert_eq!(m.ready_approval("t2").expect("lookup"), Some(a.id));
    assert_ne!(a.id, first);
    m.transition(
        "t2",
        TaskState::Running,
        valid_input(TaskState::Running),
        &sys,
    )
    .expect("running");
    assert_eq!(m.ready_approval("t2").expect("lookup"), None);
}

#[test]
fn sandbox_events_only_by_system() {
    let (_d, mut m) = manager();
    bis_ready(&mut m, "s1");
    for p in [user(), Principal::Agent("coder".into())] {
        assert!(matches!(
            m.record("s1", "sandbox.angefordert", serde_json::json!({}), &p),
            Err(TaskError::NotAuthorized(_))
        ));
        assert!(matches!(
            m.atomic(|t| t.record_system("sandbox.anker", serde_json::json!({}), &p)),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    let n = m.store().len().expect("len");
    m.atomic(|t| {
        t.record_system(
            "sandbox.anker",
            serde_json::json!({"n": 1}),
            &Principal::System,
        )
    })
    .expect("system event");
    assert_eq!(m.store().len().expect("len"), n + 1);
    let last = m.store().events().expect("events").pop().expect("event");
    assert_eq!(last.task_id, None);
    assert!(m.projection_matches_events().expect("rebuild"));
}

#[test]
fn atomic_commits_everything_or_nothing() {
    let (_d, mut m) = manager();
    let sys = Principal::System;
    bis_ready(&mut m, "a1");
    let vorher = m.store().len().expect("len");
    // the second step fails: the event and the transition of the first step are rolled back
    let r = m.atomic(|t| {
        t.record(
            "a1",
            "sandbox.angefordert",
            serde_json::json!({"job_id": "j"}),
            &sys,
        )?;
        t.transition(
            "a1",
            TaskState::Running,
            valid_input(TaskState::Running),
            &sys,
        )?;
        t.transition("a1", TaskState::Ready, valid_input(TaskState::Ready), &sys)
    });
    assert!(r.is_err());
    assert_eq!(m.store().len().expect("len"), vorher);
    assert_eq!(m.get("a1").expect("task").state, TaskState::Ready);
    // both steps succeed together
    m.atomic(|t| {
        t.record(
            "a1",
            "sandbox.angefordert",
            serde_json::json!({"job_id": "j"}),
            &sys,
        )?;
        t.transition(
            "a1",
            TaskState::Running,
            valid_input(TaskState::Running),
            &sys,
        )
    })
    .expect("atomic");
    assert_eq!(m.get("a1").expect("task").state, TaskState::Running);
    assert_eq!(m.store().len().expect("len"), vorher + 2);
    assert!(m.projection_matches_events().expect("rebuild"));
    assert!(m.store().verify_chain().is_ok());
}

#[test]
fn approvals_consumed_without_transition_only_once_and_only_by_system() {
    let (_d, mut m) = manager();
    let sys = Principal::System;
    m.atomic(|t| t.create("sandbox-broker", "broker", &sys))
        .expect("create");
    let a = m
        .request_approval("sandbox-broker", "{\"art\":\"recover\"}", &sys)
        .expect("request");
    // not granted yet
    assert!(m
        .atomic(|t| t.consume_approval(a.id, "sandbox-broker", &sys))
        .is_err());
    m.decide(a.id, true, &user()).expect("grant");
    // wrong task, wrong principal
    m.create("other", "x", None, &[], &sys).expect("create");
    assert!(m
        .atomic(|t| t.consume_approval(a.id, "other", &sys))
        .is_err());
    assert!(matches!(
        m.atomic(|t| t.consume_approval(a.id, "sandbox-broker", &Principal::Agent("x".into()))),
        Err(TaskError::NotAuthorized(_))
    ));
    let c = m
        .atomic(|t| t.consume_approval(a.id, "sandbox-broker", &sys))
        .expect("consume");
    assert_eq!(c.status, ApprovalStatus::Consumed);
    assert!(m
        .atomic(|t| t.consume_approval(a.id, "sandbox-broker", &sys))
        .is_err());
    assert_eq!(
        m.get("sandbox-broker").expect("task").state,
        TaskState::Created
    );
    assert!(m.projection_matches_events().expect("rebuild"));
}
