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
fn t1_create() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("neu.db");
    let p = db.to_string_lossy().into_owned();
    let (code, out, err) = call(&["tasks", "create", "--db", &p, "--id", "t1", "--title", "Erste", "--user", "anna"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let v = json(&out);
    assert_eq!(v["id"], "t1");
    assert_eq!(v["title"], "Erste");
    assert_eq!(v["state"], "CREATED");
    assert_eq!(v["parent_id"], serde_json::Value::Null);
    assert_eq!(v["depends_on"], serde_json::json!([]));
    let (code, out, _) = call(&[
        "tasks", "create", "--db", &p, "--id", "t2", "--title", "Zweite", "--user", "anna", "--parent", "t1",
        "--depends", "t1",
    ]);
    assert_eq!(code, 0, "{out}");
    let v = json(&out);
    assert_eq!(v["parent_id"], "t1");
    assert_eq!(v["depends_on"], serde_json::json!(["t1"]));
    assert_eq!(
        call(&["tasks", "create", "--db", &p, "--id", "t3", "--title", "D", "--user", "anna", "--depends", "t1,t2"]).0,
        0
    );
    fehler(&["tasks", "create", "--db", &p, "--id", "t1", "--title", "nochmal", "--user", "anna"]);
    fehler(&["tasks", "create", "--db", &p, "--id", "a b", "--title", "x", "--user", "anna"]);
    fehler(&["tasks", "create", "--db", &p, "--id", "t4", "--title", "x"]);
    fehler(&["tasks", "create", "--db", &p, "--id", "t4", "--title", "x", "--user", ""]);
    fehler(&["tasks", "create", "--db", &p, "--id", "t4", "--title", "x", "--user", "anna", "--parent", "fehlt"]);
    fehler(&["tasks", "create", "--db", &p, "--id", "t4", "--user", "anna"]);
    let m = tm(&db);
    assert_eq!(m.list().expect("list").len(), 3);
    assert_eq!(m.get("t3").expect("t3").depends_on, vec!["t1".to_owned(), "t2".to_owned()]);
    assert!(m.projection_matches_events().expect("projektion"));
    m.store().verify_chain().expect("kette");
    let ev = m.store().task_events("t1").expect("events");
    assert_eq!(ev[0].payload_value().expect("payload")["by"], serde_json::json!({"type": "user", "name": "anna"}));
}
