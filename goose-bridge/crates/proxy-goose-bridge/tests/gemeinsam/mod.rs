//! Gemeinsame Hilfen der Bridge-Tests.
#![allow(dead_code)]

pub mod abbruchhilfe;
pub mod ablaufhilfe;
pub mod auftraghilfe;
pub mod bestaetigung;
#[cfg(windows)]
pub mod e2ehilfe;
pub mod gruppe_e;
pub mod originalhilfe;
pub mod pruefaufbau;
pub mod schichthilfe;
pub mod schnappschuss;
pub mod shellhilfe;
pub mod skriptserver;
pub mod strangdateien;
pub mod torlauf;
pub mod wissenhilfe;
pub mod zugaufbau;
pub mod zughilfe;

use std::path::{Path, PathBuf};

use goose::config::GooseMode;
use goose::conversation::message::ToolRequest;
use goose::tool_inspection::{InspectionAction, InspectionResult, ToolInspector};
use proxy_goose_bridge::inspector::NAME;
use proxy_goose_bridge::{Bridge, Sitzung};
use proxy_policy::fs::FakeFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::Policy;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use rmcp::model::CallToolRequestParams;
use serde_json::Value;

pub fn wurzel() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        r"E:\work\proj"
    } else {
        "/work/proj"
    })
}

/// Pfad unter dem Projekt, mit den Trennzeichen des Betriebssystems.
pub fn unter(rel: &str) -> String {
    rel.split('/')
        .fold(wurzel(), |p, teil| p.join(teil))
        .to_string_lossy()
        .into_owned()
}

pub fn regeln() -> String {
    let w = wurzel().to_string_lossy().into_owned();
    format!(
        r#"
version = 1

# Absichtlich auch shell, execute_javascript, manage_extensions, manage_schedule und
# load_skill: die Invarianten der Bridge gelten trotzdem.
[[rule]]
id = "werkzeuge"
effect = "allow"
categories = ["mcp"]
tools = ["write", "edit", "tree", "read_image", "analyze", "developer__write", "lookup", "shell", "execute_javascript", "extensionmanager__manage_extensions", "scheduler__manage_schedule", "load_skill"]

[[rule]]
id = "deploy-freigabe"
effect = "require_approval"
categories = ["mcp"]
tools = ["deploy"]

[[rule]]
id = "proj-read"
effect = "allow"
categories = ["read"]
paths = ['{w}']

[[rule]]
id = "proj-write"
effect = "allow"
categories = ["write"]
paths = ['{w}']
task_states = ["RUNNING"]

[[rule]]
id = "git-write-deny"
effect = "deny"
categories = ["write"]
paths = ['{git}']

[[rule]]
id = "secrets-deny"
effect = "deny"
categories = ["read", "write"]
paths = ['{secrets}']

# AP 4.K-d: schreiben erlaubt (proj-write), lesen nicht
[[rule]]
id = "ablage-read-deny"
effect = "deny"
categories = ["read"]
paths = ['{ablage}']
"#,
        git = unter(".git"),
        ablage = unter("ablage"),
        secrets = unter("secrets"),
    )
}

pub fn bis_running(tm: &mut TaskManager, id: &str) {
    let sys = Principal::System;
    let eingabe = || TransitionInput {
        reason: "test".into(),
        ..Default::default()
    };
    tm.create(id, "goose", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        tm.transition(id, s, eingabe(), &sys).expect("transition");
    }
    let a = tm.request_approval(id, "run", &sys).expect("request");
    tm.decide(a.id, true, &Principal::User("tester".into()))
        .expect("grant");
    tm.transition(
        id,
        TaskState::Ready,
        TransitionInput {
            reason: "approved".into(),
            approval_id: Some(a.id),
            ..Default::default()
        },
        &sys,
    )
    .expect("ready");
    tm.transition(id, TaskState::Running, eingabe(), &sys)
        .expect("running");
}

pub struct Aufbau {
    pub ordner: tempfile::TempDir,
    pub bridge: Bridge<FakeFs>,
}

/// Bridge über dem Event Store in `ordner` (Neustart: gleicher Ordner, neue Bridge).
pub fn bridge_oeffnen(ordner: &Path, fs: FakeFs) -> Bridge<FakeFs> {
    bridge_mit(ordner, fs, &regeln())
}

/// Wie [`bridge_oeffnen`], mit eigenen Regeln (TOML).
fn bridge_mit(ordner: &Path, fs: FakeFs, toml: &str) -> Bridge<FakeFs> {
    let ablage = proxy_sandbox::ablage::oeffnen(&ordner.join("events.db")).expect("ablage");
    let policy = Policy::from_toml(toml, PathFlavor::native()).expect("regeln");
    Bridge::new(policy, fs, ablage).expect("bridge")
}

pub fn sitzung(task_id: &str) -> Sitzung {
    Sitzung {
        task_id: task_id.into(),
        rolle: "coder".into(),
        projekt: Some("p".into()),
        arbeitsordner: wurzel(),
    }
}

/// Event Store mit Task `t1` in RUNNING und Sitzung `s1` dazu.
pub fn aufbau(fs: FakeFs) -> Aufbau {
    aufbau_mit(fs, &regeln())
}

/// Wie [`aufbau`], mit eigenen Regeln (TOML).
pub fn aufbau_mit(fs: FakeFs, toml: &str) -> Aufbau {
    let ordner = tempfile::tempdir().expect("tempdir");
    {
        let mut ablage =
            proxy_sandbox::ablage::oeffnen(&ordner.path().join("events.db")).expect("ablage");
        bis_running(ablage.tm(), "t1");
    }
    let bridge = bridge_mit(ordner.path(), fs, toml);
    bridge
        .sitzung_anmelden("s1", sitzung("t1"))
        .expect("anmelden");
    Aufbau { ordner, bridge }
}

pub fn anfrage(id: &str, name: &str, argumente: Value) -> ToolRequest {
    let Value::Object(argumente) = argumente else {
        panic!("Argumente müssen ein Objekt sein");
    };
    ToolRequest {
        id: id.into(),
        tool_call: Ok(CallToolRequestParams::new(name.to_owned()).with_arguments(argumente)),
        metadata: None,
        tool_meta: None,
    }
}

pub async fn pruefen<F: proxy_policy::fs::FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    sitzung: &str,
    anfragen: &[ToolRequest],
) -> Vec<InspectionResult> {
    let ergebnisse = bridge
        .inspector()
        .inspect(sitzung, anfragen, &[], GooseMode::Auto)
        .await
        .expect("der Inspector meldet nie einen Fehler");
    assert_eq!(ergebnisse.len(), anfragen.len(), "ein Ergebnis je Aufruf");
    for (e, a) in ergebnisse.iter().zip(anfragen) {
        assert_eq!(e.tool_request_id, a.id);
        assert_eq!(e.inspector_name, NAME);
    }
    ergebnisse
}

pub fn erlaubt(e: &InspectionResult) -> bool {
    match e.action {
        InspectionAction::Allow => true,
        InspectionAction::Deny => false,
        InspectionAction::RequireApproval(_) => panic!("der Inspector fragt nie nach"),
    }
}
