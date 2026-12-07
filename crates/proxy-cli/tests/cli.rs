//! End-to-end tests of the command line (in-process).

use proxy_cli::run;
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager};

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

#[test]
fn version_help_and_usage_errors() {
    assert_eq!(call(&["--version"]).0, 0);
    assert!(call(&["--help"]).1.contains("policy check"));
    assert_eq!(call(&[]).0, 1);
    assert_eq!(call(&["status"]).0, 1);
    assert_eq!(call(&["status", "--db"]).0, 1);
    assert_eq!(call(&["status", "--bogus", "x"]).0, 1);
}

#[test]
fn status_does_not_create_a_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("missing.db");
    let (code, _, err) = call(&["status", "--db", &db.to_string_lossy()]);
    assert_eq!(code, 1);
    assert!(err.contains("does not exist"));
    assert!(!db.exists());
}

#[test]
fn status_reports_tasks_and_detects_tampering() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("p.db");
    {
        let mut tm = TaskManager::new(Store::open(&db).expect("open")).expect("tm");
        tm.create("t1", "first", None, &[], &Principal::User("owner".into()))
            .expect("create");
    }
    let path = db.to_string_lossy().into_owned();
    let (code, out, _) = call(&["status", "--db", &path]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(v["ok"], true);
    assert_eq!(v["tasks"][0]["state"], "CREATED");
    {
        let store = Store::open(&db).expect("open");
        store
            .conn()
            .execute("UPDATE tasks SET state = 'COMPLETED'", [])
            .expect("tamper");
    }
    let (code, out, _) = call(&["status", "--db", &path]);
    assert_eq!(code, 4, "{out}");
}

#[test]
fn policy_check_exit_codes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let rules = dir.path().join("rules.toml");
    std::fs::write(
        &rules,
        "version = 1\n[[rule]]\nid = \"llm\"\neffect = \"allow\"\ncategories = [\"network\"]\nhosts = [\"localhost:11434\"]\n\
         [[rule]]\nid = \"rm\"\neffect = \"require_approval\"\ncategories = [\"execute\"]\ntools = [\"rm\"]\n",
    )
    .expect("write rules");
    let action = |name: &str, json: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, json).expect("write action");
        p.to_string_lossy().into_owned()
    };
    let r = rules.to_string_lossy().into_owned();
    let allow = action(
        "a.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"localhost:11434"}"#,
    );
    let appr = action(
        "b.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"execute","tool":"rm"}"#,
    );
    let deny = action(
        "c.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"example.com:443"}"#,
    );
    let unknown = action(
        "d.json",
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"x:1","allow":true}"#,
    );
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &allow]).0,
        0
    );
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &appr]).0,
        2
    );
    let (code, out, _) = call(&["policy", "check", "--rules", &r, "--action", &deny]);
    assert_eq!(code, 3);
    assert!(out.contains("deny by default"));
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &unknown]).0,
        1
    );
    assert_eq!(
        call(&["policy", "check", "--rules", &r, "--action", &allow, "--flavor", "dos"]).0,
        1
    );
}
