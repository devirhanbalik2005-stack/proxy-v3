use proxy_cli::run;

fn call(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

fn json(out: &str) -> serde_json::Value {
    serde_json::from_str(out).unwrap_or_else(|e| panic!("kein JSON ({e}): {out}"))
}

fn fehler(args: &[&str]) {
    let (code, out, err) = call(args);
    assert_eq!(code, 1, "{args:?}: {out}");
    assert!(out.is_empty(), "{args:?}: stdout {out}");
    assert!(!err.is_empty(), "{args:?}: keine Meldung");
}

fn tm(db: &std::path::Path) -> TaskManager {
    TaskManager::new(Store::open(db).expect("open")).expect("tm")
}

fn u() -> Principal {
    Principal::User("u".into())
}

#[test]
fn t3_approve() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("a.db");
    {
        let mut m = tm(&db);
        m.create("t", "T", None, &[], &u()).expect("create");
        m.transition("t", TaskState::Analyzing, TransitionInput::default(), &u()).expect("a");
        m.transition("t", TaskState::Planning, TransitionInput::default(), &u()).expect("p");
        m.transition("t", TaskState::AwaitingApproval, TransitionInput::default(), &u()).expect("w");
    }
    let p = db.to_string_lossy().into_owned();
    let (code, out, _) = call(&["tasks", "approve", "--db", &p, "--id", "t", "--subject", "nein", "--user", "anna", "--decision", "deny"]);
    assert_eq!(code, 0, "{out}");
    let v = json(&out);
    assert_eq!(v["status"], "DENIED");
    let abgelehnt = v["approval_id"].as_i64().expect("id");
    let (code, out, err) = call(&["tasks", "approve", "--db", &p, "--id", "t", "--subject", "Plan ok", "--user", "anna"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let v = json(&out);
    assert_eq!(v["status"], "GRANTED");
    assert_eq!(v["task_id"], "t");
    assert_eq!(v["subject"], "Plan ok");
    let aid = v["approval_id"].as_i64().expect("id");
    assert_ne!(aid, abgelehnt);
    {
        let m = tm(&db);
        let a = m.approval(aid).expect("approval");
        assert!(a.decided_by.is_some());
        assert_eq!(a.task_id, "t");
    }
    fehler(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "READY", "--user", "anna", "--approval", &abgelehnt.to_string()]);
    let (code, out, _) = call(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "READY", "--user", "anna", "--approval", &aid.to_string()]);
    assert_eq!(code, 0, "{out}");
    fehler(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "READY", "--user", "anna", "--approval", &aid.to_string()]);
    fehler(&["tasks", "approve", "--db", &p, "--id", "t", "--subject", "x", "--user", "anna", "--decision", "vielleicht"]);
    fehler(&["tasks", "approve", "--db", &p, "--id", "fehlt", "--subject", "x", "--user", "anna"]);
    fehler(&["tasks", "approve", "--db", &p, "--id", "t", "--user", "anna"]);
    fehler(&["tasks", "approve", "--db", &p, "--id", "t", "--subject", "x"]);
    let neu = dir.path().join("neu.db");
    fehler(&["tasks", "approve", "--db", &neu.to_string_lossy(), "--id", "t", "--subject", "x", "--user", "anna"]);
    assert!(!neu.exists());
}
