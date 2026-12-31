//! G-2: `proxy-policy` als Goose-Inspector (Modelltests, ohne Modell und ohne
//! Prozessstart). Event Store über `proxy_sandbox::ablage::oeffnen` (R-2),
//! Dateisystem simuliert (`FakeFs`), Pfade nach Art des Betriebssystems.

mod gemeinsam;

use gemeinsam::{anfrage, aufbau, aufbau_mit, erlaubt, pruefen, unter, wurzel};
use goose::conversation::message::ToolRequest;
use goose::permission::permission_judge::PermissionCheckResult;
use goose::tool_inspection::apply_inspection_results_to_permissions;
use proxy_goose_bridge::inspector::{GRUND_GESPERRTER_EINTRAG, NAME};
use proxy_goose_bridge::{Bridge, Sitzung};
use proxy_policy::fs::FakeFs;
use proxy_tasks::Principal;
use rmcp::model::ErrorData;
use serde_json::{json, Value};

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
        (
            "GB-21 IK-5 read_image auf Quelltext",
            "read_image",
            json!({"source": "src/main.c"}),
            false,
        ),
        (
            "GB-22 IK-5 read_image auf Bild",
            "read_image",
            json!({"source": "docs/bild.png"}),
            true,
        ),
        (
            "GB-23 IK-5 analyze auf C",
            "analyze",
            json!({"path": "src/main.c"}),
            false,
        ),
        (
            "GB-24 IK-5 analyze auf Ordner",
            "analyze",
            json!({"path": "src"}),
            true,
        ),
        (
            "GB-25 analyze außerhalb",
            "analyze",
            json!({"path": "../anderes"}),
            false,
        ),
        (
            "GB-26 analyze auf secrets",
            "analyze",
            json!({"path": "secrets/k.py"}),
            false,
        ),
        (
            "GB-27 Erweiterung aktivieren trotz Regel",
            "extensionmanager__manage_extensions",
            json!({"action": "enable", "extension_name": "fremd"}),
            false,
        ),
        (
            "GB-28 Zeitplan anlegen trotz Regel",
            "scheduler__manage_schedule",
            json!({"action": "create", "recipe_path": "r.yaml", "cron_expression": "* * * * *"}),
            false,
        ),
        (
            "GB-29 Skill laden trotz Regel",
            "load_skill",
            json!({"name": "review"}),
            false,
        ),
        (
            "GB-30 Zusatzdatei eines Skills trotz Regel",
            "load_skill",
            json!({"name": "review/guide.txt"}),
            false,
        ),
        (
            "GB-31 load_skill mit Präfix",
            "andere__load_skill",
            json!({"name": "review"}),
            false,
        ),
        (
            "GB-32 edit ohne Leserecht",
            "edit",
            json!({"path": "ablage/x.txt", "before": "a", "after": "b"}),
            false,
        ),
        (
            "GB-33 write ohne Leserecht",
            "write",
            json!({"path": "ablage/x.txt", "content": "b"}),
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
async fn ik5_sperren_stehen_mit_grund_in_der_kette() {
    let a = aufbau(FakeFs::default());
    let anfragen = [
        anfrage("r1", "read_image", json!({"source": "src/main.c"})),
        anfrage("r2", "analyze", json!({"path": "src/main.cpp"})),
        anfrage("r3", "analyze", json!({"path": "src"})),
    ];
    let e = pruefen(&a.bridge, "s1", &anfragen).await;
    assert_eq!(
        e.iter().map(erlaubt).collect::<Vec<_>>(),
        [false, false, true]
    );
    let ereignisse = policy_ereignisse(&a.bridge);
    let gruende: Vec<(String, String)> = ereignisse
        .iter()
        .map(|(_, p)| {
            (
                p["goose"]["tool_request_id"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned(),
                p["decision"]["reason"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    assert!(gruende.contains(&(
        "r1".into(),
        "IK-5: read_image nur für Bilddateien (png, jpg, jpeg, gif, webp)".into()
    )));
    assert!(gruende.contains(&("r2".into(), "IK-5: analyze kennt kein C/C++".into())));
    // Die erlaubte Analyse eines Ordners prüft die Policy mit Werkzeug und Pfad.
    assert_eq!(
        gruende.iter().filter(|(id, _)| id == "r3").count(),
        2,
        "{gruende:?}"
    );
}

/// Entscheidung 15.12.2026: `load_skill` ist Invariante. Auch mit einer Regel, die das Werkzeug
/// erlaubt (`regeln()`), lehnt der Inspector ab; der Grund steht in der Kette, eine Aktion `mcp`
/// wird gar nicht erst geprüft.
#[tokio::test]
async fn load_skill_ist_trotz_regel_gesperrt() {
    let a = aufbau(FakeFs::default());
    let anfragen = [
        anfrage("k1", "load_skill", json!({"name": "review"})),
        anfrage("k2", "Load_Skill", json!({"name": "review/guide.txt"})),
    ];
    let e = pruefen(&a.bridge, "s1", &anfragen).await;
    assert_eq!(e.iter().map(erlaubt).collect::<Vec<_>>(), [false, false]);
    let ereignisse = policy_ereignisse(&a.bridge);
    assert_eq!(ereignisse.len(), 2, "{ereignisse:?}");
    for (task, p) in &ereignisse {
        assert_eq!(task.as_deref(), Some("t1"));
        assert_eq!(p["decision"]["effect"], "deny", "{p}");
        assert_eq!(
            p["decision"]["reason"],
            "invariant: Goose-Werkzeug load_skill ist in Proxy-Sitzungen gesperrt",
            "{p}"
        );
    }
}

/// AP 4.J-b, KJ-7.5 (F-M7, AJ-9): Die Memory-Werkzeuge von Goose sind Invariante. Auch mit einer
/// Regel, die sie ausdrücklich erlaubt, und mit einer breiten Regel ohne `tools` lehnt der
/// Inspector ab; `proxy_knowledge__memory` entscheidet weiter die Regel.
#[tokio::test]
async fn kj_7_5_goose_memory_ist_trotz_regel_gesperrt() {
    let werkzeuge = [
        "remember_memory",
        "memory__remember_memory",
        "Memory__Retrieve_Memories",
        "memory__remove_memory_category",
        "remove_specific_memory",
        "chatrecall",
        "chatrecall__chatrecall",
    ];
    let breit =
        "version = 1\n[[rule]]\nid = \"alles\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n";
    let einzeln = format!("{breit}tools = {werkzeuge:?}\n");
    for toml in [breit, einzeln.as_str()] {
        let a = aufbau_mit(FakeFs::default(), toml);
        let anfragen: Vec<_> = werkzeuge
            .iter()
            .map(|w| {
                anfrage(
                    w,
                    w,
                    json!({"category": "x", "data": "y", "is_global": true}),
                )
            })
            .collect();
        let e = pruefen(&a.bridge, "s1", &anfragen).await;
        assert_eq!(
            e.iter().map(erlaubt).collect::<Vec<_>>(),
            [false; 7],
            "{toml}"
        );
        let ereignisse = policy_ereignisse(&a.bridge);
        assert_eq!(ereignisse.len(), 7, "{ereignisse:?}");
        for (_, p) in &ereignisse {
            assert_eq!(p["decision"]["effect"], "deny", "{p}");
            assert_eq!(
                p["decision"]["reason"],
                "invariant: Goose-Werkzeuge memory und chatrecall sind in Proxy-Sitzungen gesperrt",
                "{p}"
            );
        }
    }
    let a = aufbau_mit(FakeFs::default(), breit);
    let e = pruefen(
        &a.bridge,
        "s1",
        &[anfrage("m", "proxy_knowledge__memory", json!({"id": "w1"}))],
    )
    .await;
    assert_eq!(e.iter().map(erlaubt).collect::<Vec<_>>(), [true]);
}

#[tokio::test]
async fn links_und_harte_links_werden_abgelehnt() {
    let link = unter("src");
    let hart = unter("hart.c");
    let a = aufbau(FakeFs {
        links: vec![link],
        hard_links: vec![(hart, 2)],
        errors: vec![unter("kaputt")],
        ..FakeFs::default()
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
    a.bridge.sitzung_abmelden("s1").expect("abmelden");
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
    a.bridge
        .sitzung_anmelden(
            "s2",
            Sitzung {
                task_id: "t2".into(),
                rolle: "coder".into(),
                projekt: None,
                arbeitsordner: wurzel(),
            },
        )
        .expect("anmelden");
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

/// AE-10 (ADR-035): Ein erlaubtes `tree` wird abgelehnt, wenn weiter unten etwas gesperrt ist oder
/// eine Freigabe verlangt. Im Event Store steht die Entscheidung mit dem Pfad, im Ergebnis nicht.
#[tokio::test]
async fn tree_zeigt_nichts_gesperrtes() {
    let ordner = tempfile::tempdir().expect("tempdir");
    let proj = gemeinsam::pruefaufbau::real(ordner.path()).join("proj");
    for rel in [
        "src/lib/a.c",
        "daten/tief/geheim/x.c",
        "frage/f.c",
        ".punkt/p.c",
    ] {
        let p = proj.join(rel);
        std::fs::create_dir_all(p.parent().expect("Ordner")).expect("mkdir");
        std::fs::write(p, "x\n").expect("Datei");
    }
    let regel = |id: &str, wirkung: &str, rel: &str| {
        format!(
            "[[rule]]\nid = \"{id}\"\neffect = \"{wirkung}\"\ncategories = [\"read\"]\n\
             paths = ['{}']\n",
            proj.join(rel).display()
        )
    };
    let toml = [
        "version = 1\n[[rule]]\nid = \"w\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"tree\", \"developer__tree\", \"write\"]\n"
            .to_owned(),
        regel("lesen", "allow", ""),
        regel("geheim", "deny", "daten/tief/geheim"),
        regel("frage", "require_approval", "frage"),
        regel("punkt", "deny", ".punkt"),
    ]
    .concat();
    let a = aufbau_mit(FakeFs::default(), &toml);
    a.bridge
        .sitzung_anmelden(
            "s2",
            Sitzung {
                arbeitsordner: proj.clone(),
                ..gemeinsam::sitzung("t1")
            },
        )
        .expect("anmelden");
    let bridge = &a.bridge;
    let frage = |id: &str, name: &str, args: Value| {
        let anfragen = [anfrage(id, name, args)];
        async move { pruefen(bridge, "s2", &anfragen).await.remove(0) }
    };
    for (id, name, args, soll) in [
        ("1", "tree", json!({"path": "daten", "depth": 1}), false),
        ("2", "tree", json!({"path": "daten"}), false),
        ("3", "developer__tree", json!({"path": "daten/tief"}), false),
        ("4", "tree", json!({"path": ".", "depth": 1}), false),
        ("5", "tree", json!({"path": "src", "depth": 0}), true),
        ("6", "tree", json!({"path": "daten/tief/geheim"}), false),
    ] {
        let e = frage(id, name, args.clone()).await;
        assert_eq!(erlaubt(&e), soll, "{id} {name} {args}: {}", e.reason);
        assert!(
            soll || id == "6" || e.reason == GRUND_GESPERRTER_EINTRAG,
            "{id}: {}",
            e.reason
        );
    }
    let eintraege = |id: &str| -> Vec<(String, String)> {
        policy_ereignisse(&a.bridge)
            .into_iter()
            .filter(|(_, p)| p["goose"]["tool_request_id"] == id)
            .filter(|(_, p)| !p["goose"]["datei"].is_null())
            .map(|(task, p)| {
                assert_eq!(task.as_deref(), Some("t1"));
                let rel = p["goose"]["datei"].as_str().expect("datei").to_owned();
                let pfad = p["action"]["path"].as_str().expect("path");
                assert!(pfad.replace('\\', "/").ends_with(&rel), "{pfad} {rel}");
                let effekt = p["decision"]["effect"].as_str().expect("effect");
                (rel, effekt.to_owned())
            })
            .collect()
    };
    let nein = |rel: &str| vec![(rel.to_owned(), "deny".to_owned())];
    assert_eq!(eintraege("2"), nein("tief/geheim"));
    assert_eq!(eintraege("3"), nein("geheim"));
    assert_eq!(
        eintraege("4"),
        [("frage".to_owned(), "require_approval".to_owned())]
    );
    assert_eq!(eintraege("5"), []);

    // `.punkt` zeigt `tree` nicht. Schreibt dieselbe Nachricht Dateien, könnte `.gitignore` ihn
    // erst noch zurückholen: dann zählt er.
    std::fs::remove_dir_all(proj.join("daten")).expect("daten");
    std::fs::remove_dir_all(proj.join("frage")).expect("frage");
    let e = frage("7", "tree", json!({"path": "."})).await;
    assert!(erlaubt(&e), "{}", e.reason);
    let anfragen = [
        anfrage("8", "tree", json!({"path": "."})),
        anfrage(
            "9",
            "write",
            json!({"path": ".gitignore", "content": "!.punkt"}),
        ),
    ];
    let e = pruefen(&a.bridge, "s2", &anfragen).await;
    assert!(!erlaubt(&e[0]));
    assert_eq!(eintraege("8"), nein(".punkt"));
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

/// P-C: Ohne Bridge trägt Goose das Skill-System (Standard); die Bridge schaltet es immer ab,
/// mit und ohne feste Zugeinstellungen (S-1, S-2).
#[test]
fn dienste_schalten_das_skill_system_ab() {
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
    assert!(basis.skills, "Goose ohne Einbetter unverändert");
    assert!(basis.turn_settings.is_none());
    assert!(!a.bridge.dienste(basis.clone()).skills);
    let mut mit = basis;
    mit.skills = true;
    mit.turn_settings = Some(goose::agents::TurnSettings {
        max_turns: 1,
        retry_timeout: std::time::Duration::from_secs(1),
        on_failure_timeout: std::time::Duration::from_secs(1),
        stop_hook_block_cap: 1,
        tool_pair_summarization: false,
        defer_tools: false,
        always_load_tools: Vec::new(),
        compaction_threshold: 0.8,
        compaction_token_limit: usize::MAX,
        standalone_compaction: false,
        tool_call_cutoff: None,
        auto_effort: None,
        context_relevance: None,
        extra_operations: Vec::new(),
    });
    assert!(!a.bridge.dienste(mit).skills);
}

/// ADR-049, Angriff 2: Neben `proxy_shell__shell` läuft in derselben Antwort nichts, auch kein zweites
/// Kommando. Allein scheitert es hier nur daran, dass die Sitzung keine Arbeitskopie hat. Gegenprobe: Ohne
/// Kommando daneben ist das Schreiben erlaubt.
#[tokio::test]
async fn shell_steht_allein() {
    use proxy_goose_bridge::shell::{GRUND_ALLEIN, GRUND_OHNE_KOPIE, WERKZEUG_VOLL};
    let regeln = gemeinsam::regeln().replace(
        "\"write\", \"edit\"",
        &format!("\"{WERKZEUG_VOLL}\", \"write\", \"edit\""),
    );
    let a = aufbau_mit(FakeFs::default(), &regeln);
    let shell = |id: &str| anfrage(id, WERKZEUG_VOLL, json!({ "command": "dir" }));
    let write = || anfrage("w", "write", json!({ "path": "src/a.c", "content": "" }));
    let gruende = |r: &[goose::tool_inspection::InspectionResult]| {
        r.iter().map(|x| x.reason.clone()).collect::<Vec<_>>()
    };
    for paar in [vec![shell("1"), write()], vec![shell("1"), shell("2")]] {
        let r = pruefen(&a.bridge, "s1", &paar).await;
        assert!(r.iter().all(|x| !erlaubt(x)));
        assert!(
            gruende(&r).iter().all(|g| g.contains(GRUND_ALLEIN)),
            "{r:?}"
        );
    }
    let r = pruefen(&a.bridge, "s1", &[shell("1")]).await;
    assert!(
        !erlaubt(&r[0]) && gruende(&r)[0].contains(GRUND_OHNE_KOPIE),
        "{r:?}"
    );
    let r = pruefen(&a.bridge, "s1", &[write()]).await;
    assert!(erlaubt(&r[0]), "{r:?}");
    // Der nackte Name bleibt gesperrt, auch mit Regel
    let r = pruefen(
        &a.bridge,
        "s1",
        &[anfrage("n", "shell", json!({ "command": "dir" }))],
    )
    .await;
    assert!(!erlaubt(&r[0]));
}
