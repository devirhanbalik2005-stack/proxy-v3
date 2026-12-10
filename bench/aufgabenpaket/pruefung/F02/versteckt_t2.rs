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
fn t2_transition() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("t.db");
    {
        let mut m = tm(&db);
        m.create("t", "T", None, &[], &u()).expect("create");
    }
    let p = db.to_string_lossy().into_owned();
    let (code, out, err) = call(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "ANALYZING", "--user", "anna", "--reason", "los"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert_eq!(json(&out)["state"], "ANALYZING");
    {
        let m = tm(&db);
        let ev = m.store().task_events("t").expect("events");
        let letzte = ev.last().expect("event").payload_value().expect("payload");
        assert_eq!(letzte["input"]["reason"], "los");
        assert_eq!(letzte["by"]["name"], "anna");
    }
    let (code, _, err) = call(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "COMPLETED", "--user", "anna"]);
    assert_eq!(code, 1);
    assert!(err.contains("not allowed"), "{err}");
    fehler(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "FOO", "--user", "anna"]);
    fehler(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "PLANNING"]);
    fehler(&["tasks", "transition", "--db", &p, "--id", "x", "--to", "PLANNING", "--user", "anna"]);
    fehler(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "PLANNING", "--user", "anna", "--approval", "eins"]);
    let neu = dir.path().join("neu.db");
    fehler(&["tasks", "transition", "--db", &neu.to_string_lossy(), "--id", "t", "--to", "PLANNING", "--user", "anna"]);
    assert!(!neu.exists());
    assert_eq!(tm(&db).get("t").expect("t").state, TaskState::Analyzing);

    let aid = {
        let mut m = tm(&db);
        m.transition("t", TaskState::Planning, TransitionInput::default(), &u()).expect("planning");
        m.transition("t", TaskState::AwaitingApproval, TransitionInput::default(), &u()).expect("awaiting");
        let a = m.request_approval("t", "plan", &u()).expect("request");
        m.decide(a.id, true, &u()).expect("decide");
        a.id
    };
    fehler(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "READY", "--user", "anna"]);
    let (code, out, _) = call(&["tasks", "transition", "--db", &p, "--id", "t", "--to", "READY", "--user", "anna", "--approval", &aid.to_string()]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(json(&out)["state"], "READY");
    assert!(tm(&db).projection_matches_events().expect("projektion"));
}
