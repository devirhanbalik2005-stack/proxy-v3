//! AP 4.E-a, V-4: Werkzeug `build` der Erweiterung `proxy_verify` (Modelltests ohne Modell und ohne
//! Prozessstart). Der MCP-Server läuft wie in Goose an Duplex-Strömen (Start über die Registry der
//! eingebauten Erweiterungen); Broker ist das Modell aus `proxy-sandbox` (Feature `testbroker`) mit
//! einem nachgebauten GCC. Dateien liegen echt in einem temporären Arbeitsordner.

mod gemeinsam;

use std::path::{Path, PathBuf};

use gemeinsam::{anfrage, bis_running, erlaubt, pruefen};
use proxy_goose_bridge::pruefung::{
    self, Antwort, BrokerZugang, KeinBroker, Pruefung, Verbindung, ERWEITERUNG, META_AUFRUF,
    META_SITZUNG, WERKZEUG, WERKZEUG_VOLL,
};
use proxy_goose_bridge::{Bridge, Sitzung};
use proxy_policy::fs::FakeFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::Policy;
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::prueflauf::Fristen;
use proxy_sandbox::pruefplan::{
    dateistand, BrokerBindung, PlanSprache, PlanZiel, Pruefplan, Rezept,
};
use proxy_sandbox::testbroker::{self, TestBroker, KONFIG};
use proxy_tasks::{
    CheckStatus, Evidence, Principal, TaskManager, TaskState, TransitionInput, CHECK_PLAN_EVIDENCE,
};
use rmcp::model::{CallToolRequestParams, MetaObject, RequestMetaObject};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{json, Map, Value};

fn mensch() -> Principal {
    Principal::User("mensch".into())
}

fn info() -> BrokerInfo {
    BrokerInfo {
        version: testbroker::BROKER.into(),
        konfig_sha256: KONFIG.into(),
    }
}

/// Broker für die Prüfläufe: das Modell aus `proxy-sandbox`.
struct TestZugang {
    broker: TestBroker,
    verbindungen: usize,
}

impl BrokerZugang for TestZugang {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        self.verbindungen += 1;
        Ok(Verbindung {
            programme: self.broker.programmnamen(),
            dienst: &mut self.broker,
            info: info(),
        })
    }
}

fn s(x: &str) -> String {
    x.to_owned()
}

fn regeln(proj: &Path) -> String {
    let p = proj.to_string_lossy();
    let geheim = proj.join("geheim").to_string_lossy().into_owned();
    format!(
        r#"
version = 1

[[rule]]
id = "pruefen"
effect = "allow"
categories = ["mcp"]
tools = ["{WERKZEUG_VOLL}"]

[[rule]]
id = "proj-read"
effect = "allow"
categories = ["read"]
paths = ['{p}']

[[rule]]
id = "geheim-deny"
effect = "deny"
categories = ["read"]
paths = ['{geheim}']
"#
    )
}

fn schreiben(proj: &Path, rel: &str, inhalt: &str) {
    let pfad = rel.split('/').fold(proj.to_path_buf(), |p, t| p.join(t));
    std::fs::create_dir_all(pfad.parent().expect("Ordner")).expect("mkdir");
    std::fs::write(pfad, inhalt).expect("schreiben");
}

fn rezept(dateien: &[&str]) -> Rezept {
    Rezept {
        name: s("lib"),
        sprache: PlanSprache::C,
        dateien: dateien.iter().map(|d| s(d)).collect(),
        quellen: vec![s("src/*.c")],
        optionen: vec![s("-std=c11"), s("-Wall"), s("-Iinclude")],
        link_optionen: Vec::new(),
        ziel: PlanZiel::Objekte(true),
    }
}

struct Aufbau {
    _ordner: tempfile::TempDir,
    proj: PathBuf,
    bridge: Bridge<FakeFs>,
    sitzung: String,
}

/// Event Store, Task `t1` RUNNING, Projekt mit zwei Quellen und einem Header, Sitzung (Name je
/// Test eindeutig: der Server ist prozessweit).
/// Kanonische Langform des temporären Ordners (wie `proxy-policy/tests/real_fs.rs`): löst
/// `RUNNER~1` (8.3, lehnt die Richtlinie ab) und `/var` -> `/private/var` auf, ohne `\\?\`.
fn real(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).expect("canonicalize");
    let t = c.to_string_lossy();
    PathBuf::from(t.strip_prefix(r"\\?\").unwrap_or(&t).to_owned())
}

fn aufbau(name: &str, fs: impl FnOnce(&Path) -> FakeFs) -> Aufbau {
    let ordner = tempfile::tempdir().expect("tempdir");
    let proj = real(ordner.path()).join("proj");
    let fs = fs(&proj);
    schreiben(
        &proj,
        "src/a.c",
        "#include \"a.h\"\nint a(void){return 1;}\n",
    );
    schreiben(&proj, "src/b.c", "int b(void){return 2;}\n");
    schreiben(&proj, "include/a.h", "int a(void);\n");
    schreiben(&proj, "README.md", "nicht im Rezept\n");
    let ablage = proxy_sandbox::ablage::oeffnen(&ordner.path().join("events.db")).expect("ablage");
    let policy = Policy::from_toml(&regeln(&proj), PathFlavor::native()).expect("regeln");
    let bridge = Bridge::new(policy, fs, ablage).expect("bridge");
    bridge
        .mit_ablage(|a| bis_running(a.tm(), "t1"))
        .expect("ablage");
    let sitzung = format!("pruefung-{name}");
    bridge
        .sitzung_anmelden(
            &sitzung,
            Sitzung {
                task_id: s("t1"),
                rolle: s("coder"),
                projekt: Some(s("clib")),
                arbeitsordner: proj.clone(),
            },
        )
        .expect("anmelden");
    Aufbau {
        _ordner: ordner,
        proj,
        bridge,
        sitzung,
    }
}

impl Aufbau {
    /// Abgeglichener Testbroker mit GCC-Modell über demselben Event Store.
    fn broker(&self) -> TestBroker {
        self.bridge
            .mit_ablage(|a| {
                let mut b = testbroker::bereit(a.tm(), &mensch());
                b.mit_gcc();
                b
            })
            .expect("ablage")
    }

    /// Plan für den Arbeitsordner `ordner` vorlegen; `frei`: ein Mensch erteilt die Freigabe.
    fn plan(&self, b: &TestBroker, ordner: &Path, r: Rezept, max: u32, frei: bool) -> Pruefplan {
        self.bridge
            .mit_ablage(|a| {
                let tm = a.tm();
                let jetzt = tm.store().now_ms();
                let p = Pruefplan {
                    version: 1,
                    projekt: s("clib"),
                    arbeitsordner: ordner.to_str().expect("utf8").to_owned(),
                    rezepte: vec![r],
                    max_laeufe: max,
                    gueltig_bis_ms: jetzt + 3_600_000,
                    broker: BrokerBindung::from(&info()),
                    tabelle_version: b.garantien().tabelle_version,
                };
                p.pruefen(jetzt).expect("Plan gueltig");
                let wert = serde_json::to_value(&p).expect("json");
                let ap = tm
                    .present_check_plan("t1", p.sha256().as_str(), &wert, &Principal::System)
                    .expect("vorlegen");
                if frei {
                    tm.decide(ap.id, true, &mensch()).expect("freigeben");
                }
                p
            })
            .expect("ablage")
    }

    fn pruefung(&self, b: TestBroker) -> Pruefung {
        self.bridge.pruefung(
            Box::new(TestZugang {
                broker: b,
                verbindungen: 0,
            }),
            Fristen::default(),
        )
    }

    fn tm<T>(&self, f: impl FnOnce(&mut TaskManager) -> T) -> T {
        self.bridge.mit_ablage(|a| f(a.tm())).expect("ablage")
    }
}

/// Verbindet einen MCP-Client mit `proxy_verify`, so wie Goose eine eingebaute Erweiterung startet
/// (`agents/extension_manager/builtin.rs`: zwei Duplex-Ströme, Server aus der Registry).
async fn client() -> RunningService<RoleClient, ()> {
    let starten = goose::builtin_extension::get_builtin_extension(ERWEITERUNG)
        .expect("proxy_verify ist angemeldet");
    let (server_lesen, client_schreiben) = tokio::io::duplex(65536);
    let (client_lesen, server_schreiben) = tokio::io::duplex(65536);
    starten(server_lesen, server_schreiben);
    ().serve((client_lesen, client_schreiben))
        .await
        .expect("MCP-Verbindung")
}

/// Ruft `build` wie Goose: Sitzung und Aufrufkennung im `_meta`.
async fn bauen(
    c: &RunningService<RoleClient, ()>,
    sitzung: Option<&str>,
    argumente: Value,
) -> Antwort {
    let Value::Object(argumente) = argumente else {
        panic!("Objekt erwartet");
    };
    let mut meta = Map::new();
    if let Some(sitzung) = sitzung {
        meta.insert(META_SITZUNG.into(), json!(sitzung));
    }
    meta.insert(META_AUFRUF.into(), json!("aufruf-1"));
    let mut p = CallToolRequestParams::new(WERKZEUG).with_arguments(argumente);
    p.meta = Some(RequestMetaObject(MetaObject(meta)));
    let r = c.call_tool(p).await.expect("Antwort");
    let text = r
        .content
        .iter()
        .filter_map(|b| b.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    Antwort {
        text,
        fehler: r.is_error == Some(true),
    }
}

/// Lesende Entscheidungen des Werkzeugs (Dateiname aus `goose.datei`).
fn gelesen(a: &Aufbau) -> Vec<(String, String)> {
    a.tm(|tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "policy.decision")
            .filter_map(|e| serde_json::from_str::<Value>(&e.payload).ok())
            .filter(|p| p["goose"]["werkzeug"] == WERKZEUG_VOLL && p["goose"]["datei"].is_string())
            .map(|p| {
                (
                    p["goose"]["datei"].as_str().unwrap_or_default().to_owned(),
                    p["decision"]["effect"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                )
            })
            .collect()
    })
}

fn kinder(a: &Aufbau) -> Vec<(String, TaskState)> {
    a.tm(|tm| {
        tm.list()
            .expect("list")
            .into_iter()
            .filter(|t| t.parent_id.as_deref() == Some("t1"))
            .map(|t| (t.id, t.state))
            .collect()
    })
}

fn dateien_von(proj: &Path, namen: &[&str]) -> Vec<(String, Vec<u8>)> {
    namen
        .iter()
        .map(|n| {
            let p = n.split('/').fold(proj.to_path_buf(), |p, t| p.join(t));
            (s(n), std::fs::read(p).expect("lesen"))
        })
        .collect()
}

fn abschliessen(a: &Aufbau, nachweis: &str) -> Result<(), proxy_tasks::TaskError> {
    a.tm(|tm| {
        let sys = Principal::System;
        if tm.get("t1").expect("t1").state == TaskState::Running {
            tm.transition(
                "t1",
                TaskState::Validating,
                TransitionInput {
                    reason: s("pruefen"),
                    ..Default::default()
                },
                &sys,
            )
            .expect("validating");
        }
        tm.transition(
            "t1",
            TaskState::Completed,
            TransitionInput {
                reason: s("fertig"),
                evidence: vec![Evidence {
                    check: s(CHECK_PLAN_EVIDENCE),
                    status: CheckStatus::Passed,
                    reference: s(nachweis),
                }],
                ..Default::default()
            },
            &sys,
        )
        .map(|_| ())
    })
}

#[tokio::test]
async fn pass_mit_nachweis_und_abschluss() {
    let a = aufbau("pass", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;

    // Werkzeugliste wie für Goose
    let werkzeuge = c.list_all_tools().await.expect("tools");
    assert_eq!(werkzeuge.len(), 1);
    assert_eq!(werkzeuge[0].name, WERKZEUG);
    assert_eq!(
        werkzeuge[0].input_schema["properties"]["recipe"]["type"],
        "string"
    );

    // Inspector: build braucht die Aktion mcp und read auf den Arbeitsordner
    let e = pruefen(
        &a.bridge,
        &a.sitzung,
        &[anfrage("i1", WERKZEUG_VOLL, json!({}))],
    )
    .await;
    assert!(erlaubt(&e[0]), "{}", e[0].reason);

    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(!r.fehler, "{}", r.text);
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 1 of 8; 3 files, 2 sources"),
        "{}",
        r.text
    );
    assert_eq!(kinder(&a), vec![(s("t1.pruef-1"), TaskState::Completed)]);
    // jede gelesene Datei als Entscheidung im Event Store (README passt auf kein Muster)
    assert_eq!(
        gelesen(&a),
        vec![
            (s("include/a.h"), s("allow")),
            (s("src/a.c"), s("allow")),
            (s("src/b.c"), s("allow")),
        ]
    );
    // F-E4: der Haupt-Task schliesst mit dem Nachweis dieses Laufs zum aktuellen Dateistand ab
    let stand = dateistand(&dateien_von(
        &a.proj,
        &["include/a.h", "src/a.c", "src/b.c"],
    ));
    let alt = format!("t1.pruef-1:{}", "0".repeat(64));
    assert!(abschliessen(&a, &alt).is_err());
    abschliessen(&a, &format!("t1.pruef-1:{}", stand.as_str())).expect("abschluss");
    a.tm(|tm| {
        assert!(tm.store().verify_chain().is_ok());
        assert!(tm.projection_matches_events().expect("proj"));
    });
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn fail_mit_diagnosen_dann_pass() {
    let a = aufbau("fail", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    schreiben(&a.proj, "src/b.c", "int b(void){ FEHLER }\n");
    let r = bauen(&c, Some(&a.sitzung), json!({"recipe": "lib"})).await;
    assert!(!r.fehler, "FAIL ist kein Werkzeugfehler: {}", r.text);
    assert!(
        r.text
            .starts_with("FAIL: recipe 'lib' did not build (check run 1 of 8)."),
        "{}",
        r.text
    );
    assert!(r.text.contains("src/b.c:1:1"), "{}", r.text);
    assert!(r.text.contains("FEHLER"), "{}", r.text);
    assert!(r.text.contains("7 check runs left"), "{}", r.text);
    assert_eq!(kinder(&a), vec![(s("t1.pruef-1"), TaskState::Failed)]);
    // ohne PASS kein Abschluss
    let stand = dateistand(&dateien_von(
        &a.proj,
        &["include/a.h", "src/a.c", "src/b.c"],
    ));
    assert!(abschliessen(&a, &format!("t1.pruef-1:{}", stand.as_str())).is_err());
    // korrigiert: zweite Ziehung, PASS
    schreiben(&a.proj, "src/b.c", "int b(void){return 2;}\n");
    let r = bauen(&c, Some(&a.sitzung), json!({"recipe": null})).await;
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 2 of 8"),
        "{}",
        r.text
    );
    let stand = dateistand(&dateien_von(
        &a.proj,
        &["include/a.h", "src/a.c", "src/b.c"],
    ));
    abschliessen(&a, &format!("t1.pruef-2:{}", stand.as_str())).expect("abschluss");
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn kein_lauf_ohne_freigabe_sitzung_oder_broker() {
    let a = aufbau("ohne", |_| FakeFs::default());
    let b = a.broker();
    let _p = a
        .bridge
        .pruefung(Box::new(KeinBroker::plattform()), Fristen::default());
    let c = client().await;
    // kein Plan
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler);
    assert!(r.text.contains("kein Pruefplan"), "{}", r.text);
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    // Plan vorgelegt, nicht freigegeben
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, false);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.text.contains("wartet auf einen Menschen"), "{}", r.text);
    // freigegeben, aber ohne Broker (Linux, macOS oder nicht eingerichtet: D-E4)
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler);
    assert!(r.text.contains("broker"), "{}", r.text);
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    // ohne Sitzung im _meta, unbekannte Sitzung, unbekanntes Argument
    let r = bauen(&c, None, json!({})).await;
    assert!(
        r.fehler && r.text.contains("carries no session"),
        "{}",
        r.text
    );
    let r = bauen(&c, Some("fremde-sitzung"), json!({})).await;
    assert!(r.fehler && r.text.contains("not linked"), "{}", r.text);
    let r = bauen(&c, Some(&a.sitzung), json!({"command": "gcc"})).await;
    assert!(
        r.fehler && r.text.contains("unexpected argument"),
        "{}",
        r.text
    );
    // abgemeldete Sitzung
    a.bridge.sitzung_abmelden(&a.sitzung).expect("abmelden");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler && r.text.contains("not linked"), "{}", r.text);
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn plan_fuer_anderen_arbeitsordner() {
    let a = aufbau("ordner", |_| FakeFs::default());
    let b = a.broker();
    let anderer = a.proj.parent().expect("eltern").join("anders");
    a.plan(&b, &anderer, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("another working directory"),
        "{}",
        r.text
    );
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn richtlinie_und_links_beim_einlesen() {
    // Rezept liest auch den gesperrten Ordner geheim/
    let a = aufbau("richtlinie", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    schreiben(&a.proj, "geheim/schluessel.h", "#define K 1\n");
    a.plan(
        &b,
        &proj,
        rezept(&["src/*.c", "include/*.h", "geheim/*.h"]),
        8,
        true,
    );
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text
            .contains("reading geheim/schluessel.h is not allowed"),
        "{}",
        r.text
    );
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    assert!(gelesen(&a).contains(&(s("geheim/schluessel.h"), s("deny"))));
    assert!(kinder(&a).is_empty());

    // Link laut Dateisystemprüfung der Richtlinie (unter Windows auch Reparse Points)
    let a = aufbau("fs-link", |proj| FakeFs {
        links: vec![proj.join("src").join("a.c").to_string_lossy().into_owned()],
        ..FakeFs::default()
    });
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p2 = a.pruefung(b);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text.contains("reading src/a.c is not allowed"),
        "{}",
        r.text
    );
    assert!(r.text.contains("link or reparse point"), "{}", r.text);
    assert!(kinder(&a).is_empty());
    c.cancel().await.expect("schliessen");
}

#[cfg(unix)]
#[tokio::test]
async fn echter_link_im_arbeitsordner() {
    let a = aufbau("symlink", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    let draussen = a.proj.parent().expect("eltern").join("draussen.c");
    std::fs::write(&draussen, "int x(void){return 0;}\n").expect("schreiben");
    std::os::unix::fs::symlink(&draussen, a.proj.join("src").join("x.c")).expect("symlink");
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("src/x.c is a link"),
        "{}",
        r.text
    );
    assert!(kinder(&a).is_empty());
    // auch ein verlinkter Ordner
    std::fs::remove_file(a.proj.join("src").join("x.c")).expect("rm");
    std::fs::rename(
        a.proj.join("include"),
        a.proj.parent().expect("e").join("inc"),
    )
    .expect("mv");
    std::os::unix::fs::symlink(
        a.proj.parent().expect("e").join("inc"),
        a.proj.join("include"),
    )
    .expect("symlink");
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.fehler && r.text.contains("directory include goes through a link"),
        "{}",
        r.text
    );
    c.cancel().await.expect("schliessen");
}

#[test]
fn erweiterung_fuer_goose() {
    match pruefung::erweiterung() {
        goose::agents::ExtensionConfig::Builtin {
            name,
            available_tools,
            ..
        } => {
            assert_eq!(name, ERWEITERUNG);
            assert_eq!(available_tools, vec![s(WERKZEUG)]);
        }
        andere => panic!("Builtin erwartet: {andere:?}"),
    }
    assert_eq!(WERKZEUG_VOLL, format!("{ERWEITERUNG}__{WERKZEUG}"));
}
