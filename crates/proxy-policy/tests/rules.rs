//! Loading and validation of rules files, and audit events.

use proxy_policy::fs::FakeFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::{Action, Category, Effect, Engine, Policy, PolicyError};
use proxy_store::Store;
use proxy_tasks::Principal;

fn load(text: &str) -> Result<Policy, PolicyError> {
    Policy::from_toml(text, PathFlavor::Windows)
}

fn rule(body: &str) -> String {
    format!("version = 1\n[[rule]]\nid = \"r\"\n{body}\n")
}

#[test]
fn valid_file_loads() {
    let p = load(&rule(
        "effect = \"allow\"\ncategories = [\"read\"]\npaths = ['E:\\work']",
    ))
    .expect("load");
    assert_eq!(p.rules().len(), 1);
}

#[test]
fn invalid_files_are_rejected() {
    let bad = [
        (
            "missing version",
            "[[rule]]\nid = \"r\"\neffect = \"allow\"\ncategories = [\"read\"]".to_owned(),
        ),
        ("future version", "version = 2".to_owned()),
        (
            "unknown top-level field",
            "version = 1\nmode = \"permissive\"".to_owned(),
        ),
        (
            "unknown rule field",
            rule("effect = \"allow\"\ncategories = [\"read\"]\npath = ['E:\\work']"),
        ),
        (
            "unknown effect",
            rule("effect = \"permit\"\ncategories = [\"read\"]"),
        ),
        (
            "unknown category",
            rule("effect = \"allow\"\ncategories = [\"everything\"]"),
        ),
        (
            "empty categories",
            rule("effect = \"allow\"\ncategories = []"),
        ),
        (
            "empty paths list",
            rule("effect = \"allow\"\ncategories = [\"read\"]\npaths = []"),
        ),
        (
            "UNC root",
            rule("effect = \"allow\"\ncategories = [\"read\"]\npaths = ['\\\\srv\\share']"),
        ),
        (
            "relative root",
            rule("effect = \"allow\"\ncategories = [\"read\"]\npaths = ['work']"),
        ),
        (
            "paths on execute",
            rule("effect = \"allow\"\ncategories = [\"execute\"]\npaths = ['E:\\work']"),
        ),
        (
            "hosts on read",
            rule("effect = \"allow\"\ncategories = [\"read\"]\nhosts = [\"localhost:1\"]"),
        ),
        (
            "ambiguous host",
            rule("effect = \"allow\"\ncategories = [\"network\"]\nhosts = [\"127.1:80\"]"),
        ),
        (
            "unknown task state",
            rule("effect = \"allow\"\ncategories = [\"write\"]\ntask_states = [\"DONE\"]"),
        ),
        (
            "invalid principal",
            rule("effect = \"allow\"\ncategories = [\"read\"]\nprincipals = [\"root\"]"),
        ),
        (
            "invalid tool",
            rule("effect = \"allow\"\ncategories = [\"execute\"]\ntools = [\"/bin/sh\"]"),
        ),
        (
            "empty id",
            "version = 1\n[[rule]]\nid = \"\"\neffect = \"allow\"\ncategories = [\"read\"]"
                .to_owned(),
        ),
    ];
    for (name, text) in bad {
        assert!(load(&text).is_err(), "{name} should be rejected");
    }
    let dup = "version = 1\n[[rule]]\nid = \"a\"\neffect = \"allow\"\ncategories = [\"read\"]\n[[rule]]\nid = \"a\"\neffect = \"deny\"\ncategories = [\"read\"]";
    assert!(matches!(load(dup), Err(PolicyError::Rule { .. })));
}

#[test]
fn rule_without_conditions_matches_every_action_of_its_category_only() {
    let p = load(&rule("effect = \"allow\"\ncategories = [\"process\"]")).expect("load");
    let e = Engine::new(p, FakeFs::default());
    let agent = Principal::Agent("coder".into());
    assert_eq!(
        e.evaluate(&Action::new(agent.clone(), Category::Process))
            .effect,
        Effect::Allow
    );
    assert_eq!(
        e.evaluate(&Action::new(agent, Category::Admin)).effect,
        Effect::Deny
    );
}

#[test]
fn decisions_are_recorded_in_the_event_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("audit.db")).expect("store");
    let p = load(&rule(
        "effect = \"allow\"\ncategories = [\"read\"]\npaths = ['E:\\work']",
    ))
    .expect("load");
    let e = Engine::new(p, FakeFs::default());
    let mut allowed = Action::new(Principal::Agent("coder".into()), Category::Read);
    allowed.path = Some("E:\\work\\a".into());
    allowed.task_id = Some("t1".into());
    let mut denied = allowed.clone();
    denied.path = Some("E:\\other\\a".into());
    assert_eq!(
        e.evaluate_and_record(&mut store, &allowed)
            .expect("record")
            .effect,
        Effect::Allow
    );
    assert_eq!(
        e.evaluate_and_record(&mut store, &denied)
            .expect("record")
            .effect,
        Effect::Deny
    );
    let events = store.task_events("t1").expect("events");
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|ev| ev.kind == "policy.decision"));
    let v: serde_json::Value = serde_json::from_str(&events[1].payload).expect("json");
    assert_eq!(v["decision"]["effect"], "deny");
    assert_eq!(v["action"]["path"], "E:\\other\\a");
    assert!(store.verify_chain().is_ok());
}
