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
use proxy_tasks::{Principal, TaskManager};

const STATUS_ERWARTET: &str = "{\n  \"chain\": {\n    \"events\": 1,\n    \"ok\": true\n  },\n  \"ok\": true,\n  \"projection_matches_events\": true,\n  \"sqlite_integrity\": true,\n  \"tasks\": [\n    {\n      \"id\": \"t1\",\n      \"state\": \"CREATED\",\n      \"title\": \"eins\"\n    }\n  ]\n}\n";

const POLICY_ERWARTET: &str = "{\n  \"effect\": \"deny\",\n  \"matched_rules\": [],\n  \"reason\": \"no rule allows this action (deny by default)\"\n}\n";

#[test]
fn ausgabe_byte_fuer_byte() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("r.db");
    {
        let mut tm = TaskManager::new(Store::open(&db).expect("open")).expect("tm");
        tm.create("t1", "eins", None, &[], &Principal::User("u".into()))
            .expect("create");
    }
    let (code, out, err) = call(&["status", "--db", &db.to_string_lossy()]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, STATUS_ERWARTET);

    let rules = dir.path().join("rules.toml");
    std::fs::write(&rules, "version = 1\n").expect("rules");
    let action = dir.path().join("a.json");
    std::fs::write(
        &action,
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"example.org:443"}"#,
    )
    .expect("action");
    let (code, out, err) = call(&[
        "policy",
        "check",
        "--rules",
        &rules.to_string_lossy(),
        "--action",
        &action.to_string_lossy(),
        "--flavor",
        "posix",
    ]);
    assert_eq!((code, err.as_str()), (3, ""));
    assert_eq!(out, POLICY_ERWARTET);
    let (code, out, err) = call(&["status", "--db", &dir.path().join("fehlt.db").to_string_lossy()]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("error: database ") && err.ends_with(" does not exist\n"), "{err}");
}
