//! AP 4, step 6b (ADR-038): write access to one folder or file outside the project, granted by a
//! human for one task.

use proxy_store::Store;
use proxy_tasks::{
    write_access_sha256, ApprovalStatus, Occasion, Principal, TaskError, TaskManager, TaskState,
    TransitionInput, WriteAccess, MAX_WRITE_ACCESS_REQUESTS, WRITE_ACCESS_REQUESTED,
    WRITE_ACCESS_SUBJECT_PREFIX,
};

struct Env {
    dir: tempfile::TempDir,
    m: TaskManager,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("t.db")).expect("store");
    let mut m = TaskManager::new(store).expect("tm");
    m.create("t1", "Task 1", None, &[], &user()).expect("t1");
    m.create("t2", "Task 2", None, &[], &user()).expect("t2");
    Env { dir, m }
}

const SYS: Principal = Principal::System;

fn user() -> Principal {
    Principal::User("tester".into())
}

fn folder(path: &str) -> WriteAccess {
    WriteAccess {
        path: path.into(),
        folder: true,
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

/// Only the system asks, only a human decides; the same folder is asked for once.
#[test]
fn only_a_human_grants() {
    let mut e = env();
    let a = folder(r"E:\data");
    for by in [user(), Principal::Agent("coder".into())] {
        assert!(matches!(
            e.m.request_write_access("t1", &a, &Occasion::default(), &by),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    let r =
        e.m.request_write_access("t1", &a, &Occasion::default(), &SYS)
            .expect("request");
    assert_eq!(r.status, ApprovalStatus::Pending);
    assert_eq!(
        r.subject,
        format!(
            "{WRITE_ACCESS_SUBJECT_PREFIX}{}",
            write_access_sha256("t1", &a)
        )
    );
    for by in [SYS, Principal::Agent("coder".into())] {
        assert!(matches!(
            e.m.decide(r.id, true, &by),
            Err(TaskError::NotAuthorized(_))
        ));
    }
    e.m.decide(r.id, false, &user()).expect("no");
    let again =
        e.m.request_write_access("t1", &a, &Occasion::default(), &SYS)
            .expect("again");
    assert_eq!((again.id, again.status), (r.id, ApprovalStatus::Denied));
    let all = e.m.write_access("t1").expect("requests");
    assert_eq!(all.len(), 1);
    assert_eq!(
        (&all[0].access, all[0].status),
        (&a, ApprovalStatus::Denied)
    );
}

/// Another folder, a file with the same path and another task are different requests, and none of
/// them inherits a decision.
#[test]
fn a_grant_covers_one_folder_of_one_task() {
    let mut e = env();
    let a = folder(r"E:\data");
    let file = WriteAccess {
        folder: false,
        ..a.clone()
    };
    let r =
        e.m.request_write_access("t1", &a, &Occasion::default(), &SYS)
            .expect("request");
    e.m.decide(r.id, true, &user()).expect("yes");
    let other = [
        ("t1", folder(r"E:\data\sub")),
        ("t1", folder(r"E:\data2")),
        ("t1", file),
        ("t2", a.clone()),
    ];
    for (task, access) in &other {
        assert_ne!(
            write_access_sha256(task, access),
            write_access_sha256("t1", &a)
        );
        let n =
            e.m.request_write_access(task, access, &Occasion::default(), &SYS)
                .expect("other");
        assert_eq!(n.status, ApprovalStatus::Pending, "{task} {access:?}");
    }
    assert_eq!(e.m.write_access("t2").expect("t2").len(), 1);
    // the occasion is for the human only
    let later = Occasion {
        file: r"E:\data\b.txt".into(),
        step: "t1.schritt-s1".into(),
    };
    let same =
        e.m.request_write_access("t1", &a, &later, &SYS)
            .expect("same");
    assert_eq!(same.id, r.id);
    let granted: Vec<_> =
        e.m.write_access("t1")
            .expect("t1")
            .into_iter()
            .filter(|r| r.status == ApprovalStatus::Granted)
            .map(|r| r.access)
            .collect();
    assert_eq!(granted, [a]);
}

/// The approval starts no task, is not consumed and cannot be requested as an ordinary one.
#[test]
fn it_is_no_ordinary_approval() {
    let mut e = env();
    let r =
        e.m.request_write_access("t1", &folder("/data"), &Occasion::default(), &SYS)
            .expect("request");
    e.m.decide(r.id, true, &user()).expect("yes");
    for to in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        e.m.transition("t1", to, TransitionInput::default(), &SYS)
            .expect("transition");
    }
    let ready = TransitionInput {
        approval_id: Some(r.id),
        ..Default::default()
    };
    guarded(
        e.m.transition("t1", TaskState::Ready, ready, &SYS),
        "only grants write access",
    );
    guarded(
        e.m.atomic(|t| t.consume_approval(r.id, "t1", &SYS)),
        "grants write access",
    );
    guarded(
        e.m.request_approval("t1", &r.subject, &SYS),
        "request_write_access",
    );
    assert_eq!(
        e.m.approval(r.id).expect("approval").status,
        ApprovalStatus::Granted
    );
}

/// At most five folders per task; the known ones still come back.
#[test]
fn at_most_five() {
    let mut e = env();
    for n in 0..MAX_WRITE_ACCESS_REQUESTS {
        e.m.request_write_access("t1", &folder(&format!("/d{n}")), &Occasion::default(), &SYS)
            .expect("request");
    }
    guarded(
        e.m.request_write_access("t1", &folder("/more"), &Occasion::default(), &SYS),
        "already asked",
    );
    e.m.request_write_access("t1", &folder("/d0"), &Occasion::default(), &SYS)
        .expect("known folder");
    e.m.request_write_access("t2", &folder("/more"), &Occasion::default(), &SYS)
        .expect("other task");
}

/// Unusable paths, finished tasks and forged entries give no access.
#[test]
fn nothing_else_gives_access() {
    let mut e = env();
    for path in ["", "/a\nb", &"x".repeat(1_025)] {
        guarded(
            e.m.request_write_access("t1", &folder(path), &Occasion::default(), &SYS),
            "plain path",
        );
    }
    let cancel = TransitionInput {
        reason: "x".into(),
        ..Default::default()
    };
    e.m.transition("t2", TaskState::Cancelled, cancel, &user())
        .expect("cancel");
    guarded(
        e.m.request_write_access("t2", &folder("/d"), &Occasion::default(), &SYS),
        "final state",
    );
    let a = folder("/d");
    let r =
        e.m.request_write_access("t1", &a, &Occasion::default(), &SYS)
            .expect("request");
    e.m.decide(r.id, true, &user()).expect("yes");
    // the granted hash with another path
    let mut store = Store::open(&e.dir.path().join("t.db")).expect("store");
    let sha = write_access_sha256("t1", &a);
    store
        .append(proxy_store::NewEvent::new(
            Some("t1"),
            WRITE_ACCESS_REQUESTED,
            serde_json::json!({ "sha256": sha, "path": "/", "folder": true, "by": "system" }),
        ))
        .expect("append");
    drop(store);
    guarded(e.m.write_access("t1"), "malformed");
}
