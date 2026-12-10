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

fn ids(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .expect("Liste")
        .iter()
        .map(|t| t["id"].as_str().expect("id").to_owned())
        .collect()
}

#[test]
fn t4_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("l.db");
    {
        let mut m = tm(&db);
        m.create("c", "C", None, &[], &u()).expect("c");
        m.create("a", "A", None, &[], &u()).expect("a");
        m.create("b", "B", Some("a"), &["a"], &u()).expect("b");
        m.transition("b", TaskState::Analyzing, TransitionInput::default(), &u()).expect("t");
    }
    let vorher = std::fs::read(&db).expect("read");
    let p = db.to_string_lossy().into_owned();
    let (code, out, err) = call(&["tasks", "list", "--db", &p]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let v = json(&out);
    assert_eq!(ids(&v), vec!["a", "b", "c"]);
    assert_eq!(v[1]["state"], "ANALYZING");
    assert_eq!(v[1]["title"], "B");
    assert_eq!(v[1]["parent_id"], "a");
    assert_eq!(v[1]["depends_on"], serde_json::json!(["a"]));
    let (code, out, _) = call(&["tasks", "list", "--db", &p, "--state", "CREATED"]);
    assert_eq!(code, 0);
    assert_eq!(ids(&json(&out)), vec!["a", "c"]);
    let (code, out, _) = call(&["tasks", "list", "--db", &p, "--state", "RUNNING"]);
    assert_eq!(code, 0);
    assert!(json(&out).as_array().expect("Liste").is_empty());
    fehler(&["tasks", "list", "--db", &p, "--state", "created"]);
    fehler(&["tasks", "list"]);
    let neu = dir.path().join("neu.db");
    fehler(&["tasks", "list", "--db", &neu.to_string_lossy()]);
    assert!(!neu.exists());
    assert_eq!(std::fs::read(&db).expect("read"), vorher, "Datenbank verändert");
}
