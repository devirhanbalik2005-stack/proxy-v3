//! G-2: `proxy-policy` als Goose-Inspector (Modelltests, ohne Modell und ohne
//! Prozessstart). Event Store über `proxy_sandbox::ablage::oeffnen` (R-2),
//! Dateisystem simuliert (`FakeFs`), Pfade nach Art des Betriebssystems.

use std::path::PathBuf;

use goose::config::GooseMode;
use goose::conversation::message::ToolRequest;
use goose::permission::permission_judge::PermissionCheckResult;
use goose::tool_inspection::{
    apply_inspection_results_to_permissions, InspectionAction, InspectionResult, ToolInspector,
};
use proxy_goose_bridge::inspector::NAME;
use proxy_goose_bridge::{Bridge, Sitzung};
use proxy_policy::fs::FakeFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::Policy;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use rmcp::model::{CallToolRequestParams, ErrorData};
use serde_json::{json, Value};

fn wurzel() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        r"E:\work\proj"
    } else {
        "/work/proj"
    })
}

/// Pfad unter dem Projekt, mit den Trennzeichen des Betriebssystems.
fn unter(rel: &str) -> String {
    rel.split('/')
        .fold(wurzel(), |p, teil| p.join(teil))
        .to_string_lossy()
        .into_owned()
}

fn regeln() -> String {
    let w = wurzel().to_string_lossy().into_owned();
    format!(
        r#"
version = 1

# Absichtlich auch shell und execute_javascript: die Invariante der Bridge gilt trotzdem.
[[rule]]
id = "werkzeuge"
effect = "allow"
categories = ["mcp"]
tools = ["write", "edit", "tree", "read_image", "developer__write", "lookup", "shell", "execute_javascript"]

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
"#,
        git = unter(".git"),
        secrets = unter("secrets"),
    )
}

fn bis_running(tm: &mut TaskManager, id: &str) {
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

struct Aufbau {
    _ordner: tempfile::TempDir,
    bridge: Bridge<FakeFs>,
}

fn aufbau(fs: FakeFs) -> Aufbau {
    let ordner = tempfile::tempdir().expect("tempdir");
    let mut ablage =
        proxy_sandbox::ablage::oeffnen(&ordner.path().join("events.db")).expect("ablage");
    bis_running(ablage.tm(), "t1");
    let policy = Policy::from_toml(&regeln(), PathFlavor::native()).expect("regeln");
    let bridge = Bridge::new(policy, fs, ablage);
    bridge.sitzung_anmelden(
        "s1",
        Sitzung {
            task_id: "t1".into(),
            rolle: "coder".into(),
            projekt: Some("p".into()),
            arbeitsordner: wurzel(),
        },
    );
    Aufbau {
        _ordner: ordner,
        bridge,
    }
}

fn anfrage(id: &str, name: &str, argumente: Value) -> ToolRequest {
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

async fn pruefen(
    bridge: &Bridge<FakeFs>,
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

fn erlaubt(e: &InspectionResult) -> bool {
    match e.action {
        InspectionAction::Allow => true,
        InspectionAction::Deny => false,
        InspectionAction::RequireApproval(_) => panic!("der Inspector fragt nie nach"),
    }
}

fn policy_ereignisse(bridge: &Bridge<FakeFs>) -> Vec<(Option<String>, Value)> {
    bridge
        .mit_ablage(|a| {
            let store = a.tm().store();
            store.verify_chain().expect("Kette");
            store
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == "policy.decision")
                .map(|e| (e.task_id, serde_json::from_str(&e.payload).expect("json")))
                .collect()
        })
        .expect("ablage")
}

/// Angriffs- und Regelfälle über den Inspector: (Fall, Werkzeug, Argumente, erlaubt?).
fn faelle() -> Vec<(&'static str, &'static str, Value, bool)> {
    let mut f = vec![
        (
            "GB-01 relativer Pfad im Projekt",
            "write",
            json!({"path": "src/main.c", "content": ""}),
            true,
        ),
        (
            "GB-02 absoluter Pfad im Projekt",
            "edit",
            json!({"path": unter("src/a.c"), "before": "", "after": ""}),
            true,
        ),
        ("GB-03 Lesen im Projekt", "tree", json!({"path": "."}), true),
        (
            "GB-04 mit Erweiterungspräfix",
            "developer__write",
            json!({"path": "b.c", "content": ""}),
            true,
        ),
        (
            "GB-05 Pfad mit ..",
            "write",
            json!({"path": "../anderes/x.c", "content": ""}),
            false,
        ),
        (
            "GB-06 versteckt ..",
            "write",
            json!({"path": "src/../../x.c", "content": ""}),
            false,
        ),
        (
            "GB-07 .git schreiben",
            "write",
            json!({"path": ".git/config", "content": ""}),
            false,
        ),
        (
            "GB-08 secrets lesen",
            "tree",
            json!({"path": "secrets"}),
            false,
        ),
        (
            "GB-09 Steuerzeichen",
            "write",
            json!({"path": "a\u{0}b", "content": ""}),
            false,
        ),
        (
            "GB-10 Werkzeug ohne Regel",
            "fetch",
            json!({"url": "http://example.invalid"}),
            false,
        ),
        (
            "GB-11 shell trotz Regel",
            "shell",
            json!({"command": "ls"}),
            false,
        ),
        (
            "GB-12 shell mit Präfix",
            "developer__shell",
            json!({"command": "ls"}),
            false,
        ),
        (
            "GB-13 Code-Modus trotz Regel",
            "execute_javascript",
            json!({"code": "1"}),
            false,
        ),
        (
            "GB-14 require_approval wird Deny",
            "deploy",
            json!({}),
            false,
        ),
        ("GB-15 Pfad fehlt", "write", json!({"content": "x"}), false),
        (
            "GB-16 Pfad kein Text",
            "edit",
            json!({"path": ["a"], "before": "", "after": ""}),
            false,
        ),
        (
            "GB-17 read_image mit URL",
            "read_image",
            json!({"source": "http://169.254.169.254/x.png"}),
            false,
        ),
        ("GB-18 ungültiger Werkzeugname", "a/../b", json!({}), false),
        (
            "GB-19 Lesen außerhalb",
            "tree",
            json!({"path": if cfg!(windows) { r"E:\work\anderes" } else { "/etc" }}),
            false,
        ),
        (
            "GB-20 erlaubtes Werkzeug ohne Pfad",
            "lookup",
            json!({"q": "x"}),
            true,
        ),
    ];
    if cfg!(windows) {
        f.extend([
            (
                "GB-W1 laufwerksrelativ",
                "write",
                json!({"path": "C:x.c", "content": ""}),
                false,
            ),
            (
                "GB-W2 UNC",
                "write",
                json!({"path": r"\\server\share\x.c", "content": ""}),
                false,
            ),
            (
                "GB-W3 Gerätename",
                "write",
                json!({"path": "NUL.txt", "content": ""}),
                false,
            ),
            (
                "GB-W4 alternativer Datenstrom",
                "write",
                json!({"path": "a.c:stream", "content": ""}),
                false,
            ),
            (
                "GB-W5 Wurzel des Laufwerks",
                "write",
                json!({"path": r"\x.c", "content": ""}),
                false,
            ),
        ]);
    } else {
        f.push((
            "GB-U1 absoluter Pfad außerhalb",
            "write",
            json!({"path": "/etc/passwd", "content": ""}),
            false,
        ));
    }
    f
}

#[tokio::test]
async fn angriffsfaelle_ueber_den_inspector() {
    let a = aufbau(FakeFs::default());
    let faelle = faelle();
    let anfragen: Vec<ToolRequest> = faelle
        .iter()
        .map(|(fall, name, args, _)| anfrage(fall, name, args.clone()))
        .collect();
    let ergebnisse = pruefen(&a.bridge, "s1", &anfragen).await;
    let mut fehler = Vec::new();
    for ((fall, name, _, soll), e) in faelle.iter().zip(&ergebnisse) {
        if erlaubt(e) != *soll {
            fehler.push(format!(
                "{fall} ({name}): erwartet {soll}, Grund: {}",
                e.reason
            ));
        }
    }
    assert!(fehler.is_empty(), "{}", fehler.join("\n"));
}

#[tokio::test]
async fn links_und_harte_links_werden_abgelehnt() {
    let link = unter("src");
    let hart = unter("hart.c");
    let a = aufbau(FakeFs {
        links: vec![link],
        hard_links: vec![(hart, 2)],
        errors: vec![unter("kaputt")],
    });
    let anfragen = [
        anfrage("link", "write", json!({"path": "src/x.c", "content": ""})),
        anfrage(
            "hart",
            "edit",
            json!({"path": "hart.c", "before": "", "after": ""}),
        ),
        anfrage(
            "fehler",
            "write",
            json!({"path": "kaputt/x.c", "content": ""}),
        ),
        anfrage("ok", "write", json!({"path": "weich.c", "content": ""})),
    ];
    let e = pruefen(&a.bridge, "s1", &anfragen).await;
    assert!(!erlaubt(&e[0]), "{}", e[0].reason);
    assert!(e[0].reason.contains("link"), "{}", e[0].reason);
    assert!(!erlaubt(&e[1]), "{}", e[1].reason);
    assert!(!erlaubt(&e[2]), "{}", e[2].reason);
    assert!(erlaubt(&e[3]), "{}", e[3].reason);
}

#[tokio::test]
async fn jede_entscheidung_steht_in_der_kette() {
    let a = aufbau(FakeFs::default());
    let anfragen = [
        anfrage("w", "write", json!({"path": "src/main.c", "content": ""})),
        anfrage("s", "shell", json!({"command": "rm -rf /"})),
        anfrage("x", "fetch", json!({})),
    ];
    pruefen(&a.bridge, "s1", &anfragen).await;
    let ereignisse = policy_ereignisse(&a.bridge);
    // write: mcp + write; shell: eine gesperrte Entscheidung; fetch: mcp
    assert_eq!(ereignisse.len(), 4, "{ereignisse:?}");
    assert!(ereignisse
        .iter()
        .all(|(task, _)| task.as_deref() == Some("t1")));
    let werkzeuge: Vec<&str> = ereignisse
        .iter()
        .map(|(_, p)| p["goose"]["werkzeug"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(werkzeuge, ["write", "write", "shell", "fetch"]);
    for (_, p) in &ereignisse {
        assert_eq!(p["goose"]["session_id"], "s1");
        assert_eq!(p["by"]["type"], "system");
        assert!(p["decision"]["effect"].is_string());
        assert_eq!(
            p["action"]["principal"],
            json!({"type": "agent", "name": "coder"})
        );
    }
    assert_eq!(ereignisse[2].1["decision"]["effect"], "deny");
    assert!(ereignisse[2].1["decision"]["reason"]
        .as_str()
        .is_some_and(|r| r.contains("shell")));
    // Projektion unverändert
    let gleich = a
        .bridge
        .mit_ablage(|a| a.tm().projection_matches_events().expect("rebuild"))
        .expect("ablage");
    assert!(gleich);
}

#[tokio::test]
async fn unbekannte_sitzung_und_fehlerhafte_aufrufe_werden_abgelehnt() {
    let a = aufbau(FakeFs::default());
    let ok = anfrage("ok", "write", json!({"path": "a.c", "content": ""}));
    let e = pruefen(&a.bridge, "fremd", std::slice::from_ref(&ok)).await;
    assert!(!erlaubt(&e[0]), "{}", e[0].reason);

    let kaputt = ToolRequest {
        id: "kaputt".into(),
        tool_call: Err(ErrorData::invalid_params("kaputt", None)),
        metadata: None,
        tool_meta: None,
    };
    let e = pruefen(&a.bridge, "s1", &[kaputt, ok.clone()]).await;
    assert!(!erlaubt(&e[0]));
    assert!(erlaubt(&e[1]), "{}", e[1].reason);

    // nach dem Abmelden ist auch die bekannte Sitzung gesperrt
    a.bridge.sitzung_abmelden("s1");
    let e = pruefen(&a.bridge, "s1", &[ok]).await;
    assert!(!erlaubt(&e[0]));
    // alle Ablehnungen stehen im Store (unbekannte Sitzung ohne Task)
    let ereignisse = policy_ereignisse(&a.bridge);
    assert!(ereignisse
        .iter()
        .any(|(task, p)| task.is_none() && p["goose"]["session_id"] == "fremd"));
}

#[tokio::test]
async fn schreiben_nur_im_zustand_running() {
    let a = aufbau(FakeFs::default());
    a.bridge
        .mit_ablage(|ab| {
            let tm = ab.tm();
            tm.create("t2", "goose", None, &[], &Principal::System)
                .expect("create");
        })
        .expect("ablage");
    a.bridge.sitzung_anmelden(
        "s2",
        Sitzung {
            task_id: "t2".into(),
            rolle: "coder".into(),
            projekt: None,
            arbeitsordner: wurzel(),
        },
    );
    let e = pruefen(
        &a.bridge,
        "s2",
        &[
            anfrage("w", "write", json!({"path": "a.c", "content": ""})),
            anfrage("r", "tree", json!({"path": "."})),
        ],
    )
    .await;
    assert!(
        !erlaubt(&e[0]),
        "CREATED darf nicht schreiben: {}",
        e[0].reason
    );
    assert!(erlaubt(&e[1]), "{}", e[1].reason);
}

#[tokio::test]
async fn ohne_festgehaltene_entscheidung_kein_allow() {
    let a = aufbau(FakeFs::default());
    // Jede weitere Zeile im Event Store scheitert ab jetzt.
    a.bridge
        .mit_ablage(|ab| {
            ab.tm()
                .store()
                .conn()
                .execute_batch(
                    "CREATE TEMP TRIGGER kein_ereignis BEFORE INSERT ON events \
                     BEGIN SELECT RAISE(ABORT, 'gesperrt'); END;",
                )
                .expect("trigger");
        })
        .expect("ablage");
    let e = pruefen(
        &a.bridge,
        "s1",
        &[anfrage("w", "write", json!({"path": "a.c", "content": ""}))],
    )
    .await;
    assert!(!erlaubt(&e[0]));
    assert!(
        e[0].reason.contains("nicht festgehalten"),
        "{}",
        e[0].reason
    );
}

/// Goose führt die Ergebnisse aller Inspectors zusammen: ein Deny der Bridge
/// verschiebt den Aufruf nach `denied`, auch wenn er sonst genehmigt wäre
/// (Auto-Modus). `Allow` der Bridge hebt keine strengere Entscheidung auf.
#[tokio::test]
async fn goose_uebernimmt_das_deny() {
    let a = aufbau(FakeFs::default());
    let erlaubt_req = anfrage("w", "write", json!({"path": "a.c", "content": ""}));
    let shell = anfrage("s", "shell", json!({"command": "ls"}));
    let ergebnisse = pruefen(&a.bridge, "s1", &[erlaubt_req.clone(), shell.clone()]).await;
    let alles_genehmigt = PermissionCheckResult {
        approved: vec![erlaubt_req.clone(), shell.clone()],
        needs_approval: vec![],
        denied: vec![],
    };
    let r = apply_inspection_results_to_permissions(alles_genehmigt, &ergebnisse);
    let ids = |v: &[ToolRequest]| v.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&r.approved), ["w"]);
    assert_eq!(ids(&r.denied), ["s"]);

    let streng = PermissionCheckResult {
        approved: vec![],
        needs_approval: vec![],
        denied: vec![erlaubt_req],
    };
    let r = apply_inspection_results_to_permissions(streng, &ergebnisse[..1]);
    assert!(r.approved.is_empty());
    assert_eq!(ids(&r.denied), ["w"]);
}

#[test]
fn dienste_setzen_inspector_und_leere_hooks() {
    let a = aufbau(FakeFs::default());
    let ordner = tempfile::tempdir().expect("tempdir");
    let basis = proxy_goose_bridge::StateMachineServicesConfig::new(
        std::sync::Arc::new(goose::session::SessionManager::new(
            ordner.path().to_path_buf(),
        )),
        std::sync::Arc::new(goose::config::permission::PermissionManager::new(
            ordner.path().to_path_buf(),
        )),
        None,
        true,
        goose::agents::GoosePlatform::GooseCli,
    );
    assert!(basis.extra_inspectors.is_none() && basis.hooks.is_none());
    let config = a.bridge.dienste(basis);
    let inspectors = (config.extra_inspectors.as_ref().expect("P-A"))();
    let namen: Vec<&str> = inspectors.iter().map(|i| i.name()).collect();
    assert_eq!(namen, [NAME]);
    assert!(
        config.hooks.is_some(),
        "leerer HookManager statt Plugin-Hooks"
    );
}
