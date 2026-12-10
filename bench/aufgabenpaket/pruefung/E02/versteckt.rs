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

#[test]
fn task_mit_ereignissen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("v.db");
    {
        let by = Principal::User("u".into());
        let mut tm = TaskManager::new(Store::open(&db).expect("open")).expect("tm");
        tm.create("a", "Alpha", None, &[], &by).expect("create");
        tm.create("b", "Beta", Some("a"), &["a"], &by).expect("create");
        tm.transition("b", TaskState::Analyzing, TransitionInput::default(), &by)
            .expect("transition");
    }
    let vorher = std::fs::read(&db).expect("read");
    let p = db.to_string_lossy().into_owned();
    let (code, out, err) = call(&["tasks", "show", "--db", &p, "--id", "b"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["id"], "b");
    assert_eq!(v["title"], "Beta");
    assert_eq!(v["state"], "ANALYZING");
    assert_eq!(v["parent_id"], "a");
    assert_eq!(v["depends_on"], serde_json::json!(["a"]));
    let ev = v["events"].as_array().expect("events");
    let arten: Vec<&str> = ev.iter().map(|e| e["kind"].as_str().expect("kind")).collect();
    assert_eq!(arten, vec!["task.created", "task.transition"]);
    assert!(ev[0]["seq"].as_i64().expect("seq") < ev[1]["seq"].as_i64().expect("seq"));
    assert!(out.starts_with("{\n  \""));

    let (code, out, _) = call(&["tasks", "show", "--db", &p, "--id", "a"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["parent_id"], serde_json::Value::Null);
    assert_eq!(v["events"].as_array().map(Vec::len), Some(1));
    assert_eq!(std::fs::read(&db).expect("read"), vorher, "Datenbank verändert");

    for args in [
        vec!["tasks", "show", "--db", p.as_str(), "--id", "fehlt"],
        vec!["tasks", "show", "--db", p.as_str()],
        vec!["tasks", "show", "--id", "a"],
        vec!["tasks", "show", "--db", p.as_str(), "--id", "a", "--id", "a"],
        vec!["tasks", "show", "--db", p.as_str(), "--id", "a", "--x", "1"],
    ] {
        let (code, out, err) = call(&args);
        assert_eq!(code, 1, "{args:?}");
        assert!(out.is_empty() && !err.is_empty(), "{args:?}");
    }
    let neu = dir.path().join("neu.db");
    assert_eq!(call(&["tasks", "show", "--db", &neu.to_string_lossy(), "--id", "a"]).0, 1);
    assert!(!neu.exists());
    assert!(call(&["--help"]).1.contains("tasks show"));
}
