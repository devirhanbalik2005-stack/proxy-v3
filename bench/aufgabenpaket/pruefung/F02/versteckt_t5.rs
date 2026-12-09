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
fn t5_show_und_hilfe() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("s.db");
    {
        let mut m = tm(&db);
        m.create("a", "Alpha", None, &[], &u()).expect("a");
        m.create("b", "Beta", Some("a"), &["a"], &u()).expect("b");
        m.transition("b", TaskState::Analyzing, TransitionInput::default(), &u()).expect("t");
    }
    let vorher = std::fs::read(&db).expect("read");
    let p = db.to_string_lossy().into_owned();
    let (code, out, err) = call(&["tasks", "show", "--db", &p, "--id", "b"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let v = json(&out);
    assert_eq!(v["id"], "b");
    assert_eq!(v["state"], "ANALYZING");
    assert_eq!(v["parent_id"], "a");
    let arten: Vec<&str> = v["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|e| e["kind"].as_str().expect("kind"))
        .collect();
    assert_eq!(arten, vec!["task.created", "task.transition"]);
    fehler(&["tasks", "show", "--db", &p, "--id", "fehlt"]);
    fehler(&["tasks", "show", "--db", &p]);
    let neu = dir.path().join("neu.db");
    fehler(&["tasks", "show", "--db", &neu.to_string_lossy(), "--id", "a"]);
    assert!(!neu.exists());
    assert_eq!(std::fs::read(&db).expect("read"), vorher, "Datenbank verändert");
    let hilfe = call(&["--help"]).1;
    for befehl in ["tasks create", "tasks transition", "tasks approve", "tasks list", "tasks show"] {
        assert!(hilfe.contains(befehl), "{befehl} fehlt in --help");
    }
    fehler(&["tasks", "loeschen", "--db", &p]);
}
