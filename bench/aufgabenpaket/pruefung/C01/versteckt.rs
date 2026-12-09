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

fn ids(out: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(out).expect("json");
    v["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .map(|t| t["id"].as_str().expect("id").to_owned())
        .collect()
}

#[test]
fn filter_nach_zustand() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("v.db");
    {
        let by = Principal::User("u".into());
        let mut tm = TaskManager::new(Store::open(&db).expect("open")).expect("tm");
        tm.create("a", "A", None, &[], &by).expect("create");
        tm.create("b", "B", None, &[], &by).expect("create");
        tm.create("c", "C", None, &[], &by).expect("create");
        tm.transition("b", TaskState::Analyzing, TransitionInput::default(), &by)
            .expect("transition");
    }
    let p = db.to_string_lossy().into_owned();
    let (code, out, _) = call(&["status", "--db", &p, "--state", "ANALYZING"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(ids(&out), vec!["b".to_owned()]);
    let (code, out, _) = call(&["status", "--db", &p, "--state", "CREATED"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(ids(&out), vec!["a".to_owned(), "c".to_owned()]);
    let (code, out, _) = call(&["status", "--db", &p]);
    assert_eq!(code, 0);
    assert_eq!(ids(&out).len(), 3);
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["ok"], true);
    let (code, out, err) = call(&["status", "--db", &p, "--state", "analyzing"]);
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(!err.is_empty());
    assert_eq!(call(&["status", "--db", &p, "--state", "CREATED", "--state", "CREATED"]).0, 1);
}
