//! AP 4.K-a, K-V4 (F-K8, ADR-028): Bestandteile des Messpakets K2 aus `bench/k2/`, wie sie der
//! Messablauf einsetzt. Alle Arbeitspläne lassen sich vorlegen, die Prüfplan-Vorlagen lesen, und
//! die Regeln erlauben genau das Nötige. Kein Modell, kein Broker.

mod gemeinsam;

use std::path::{Path, PathBuf};

use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{json_von, pfad, rufen};
use gemeinsam::{anfrage, aufbau_mit, erlaubt, pruefen};
use proxy_goose_bridge::pruefung::WERKZEUG_VOLL;
use proxy_policy::fs::FakeFs;
use proxy_sandbox::pruefplan::PlanVorlage;
use serde_json::{json, Value};

fn k2() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bench/k2")
}

fn lesen(datei: &str) -> String {
    std::fs::read_to_string(k2().join(datei)).unwrap_or_else(|e| panic!("{datei}: {e}"))
}

/// F-K8: ein Schritt mit dem ganzen Auftrag, E01 und E02 vier, E03 drei (2 und 3 zusammen), F01 und F02 fünf,
/// immer in Reihe und in der Rolle `coder`; `arbeitsplan vorlegen` nimmt jeden an.
#[test]
fn arbeitsplaene_lassen_sich_vorlegen() {
    let _n = nacheinander();
    let a = Zugaufbau::neu(9, true);
    let mut dateien: Vec<String> = std::fs::read_dir(k2().join("arbeitsplaene"))
        .expect("ordner")
        .map(|e| e.expect("eintrag").file_name().into_string().expect("name"))
        .collect();
    dateien.sort();
    assert_eq!(
        dateien,
        [
            "E01.json",
            "E02.json",
            "E03.json",
            "F01.json",
            "F02.json",
            "ein-schritt.json"
        ]
    );
    for (name, schritte) in [
        ("ein-schritt", 1),
        ("E01", 4),
        ("E02", 4),
        ("E03", 3),
        ("F01", 5),
        ("F02", 5),
    ] {
        let task = format!("b1-{name}-1");
        let auftrag = a.wurzel.join("auftrag.txt");
        std::fs::write(&auftrag, "Auftrag").expect("auftrag");
        let ok = |args: &[&str]| -> Value {
            let (code, out, err) = rufen(args);
            assert_eq!(code, 0, "{name}: {err}\n{out}");
            json_von(&out)
        };
        ok(&[
            "aufgabe",
            "anlegen",
            "--db",
            &a.db,
            "--task",
            &task,
            "--titel",
            "Aufgabe",
            "--auftrag-datei",
            &pfad(&auftrag),
            "--von",
            "alice",
        ]);
        let text = lesen(&format!("arbeitsplaene/{name}.json"));
        assert_eq!(text.matches("@TASK@").count(), 1, "{name}");
        let plan: Value = serde_json::from_str(&text).expect("json");
        let s = plan["schritte"].as_array().expect("schritte");
        assert_eq!(s.len(), schritte, "{name}");
        for (i, x) in s.iter().enumerate() {
            assert_eq!(x["id"], format!("s{}", i + 1), "{name}");
            assert_eq!(x["rolle"], "coder", "{name}");
            let vor: Vec<String> = (i > 0).then(|| format!("s{i}")).into_iter().collect();
            assert_eq!(x["abhaengig_von"], json!(vor), "{name}: in Reihe");
        }
        let datei = a.wurzel.join("plan.json");
        std::fs::write(&datei, text.replace("@TASK@", &task)).expect("plan");
        let e = ok(&[
            "arbeitsplan",
            "vorlegen",
            "--db",
            &a.db,
            "--task",
            &task,
            "--datei",
            &pfad(&datei),
            "--profile",
            &a.profile,
            "--von",
            "alice",
        ]);
        assert_eq!(e["sha256"].as_str().map(str::len), Some(64), "{e}");
    }
}

/// Der Messablauf setzt den Arbeitsordner als JSON-Text ein (unter Windows mit `\\`).
#[test]
fn pruefplan_vorlagen_mit_eingesetztem_ordner() {
    for name in [
        "vorlage-core.json",
        "vorlage-meta.json",
        "vorlage-rust.json",
    ] {
        let text = lesen(name);
        assert_eq!(text.matches("@ARBEITSORDNER@").count(), 1, "{name}");
        let ordner = gemeinsam::wurzel();
        let ordner = ordner.to_str().expect("pfad").replace('\\', "\\\\");
        PlanVorlage::aus_json(&text.replace("@ARBEITSORDNER@", &ordner))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// Regeln der Messung: Lesen und Schreiben nur im Arbeitsordner, die Werkzeuge des Proxy, sonst
/// nichts. Kein Gedächtnis, keine Planänderung, keine Befehle.
#[tokio::test]
async fn regeln_erlauben_nur_das_noetige() {
    let proj = gemeinsam::wurzel();
    let text = lesen("regeln.toml");
    let regeln = text.replace("@ARBEITSORDNER@", proj.to_str().expect("pfad"));
    assert!(!regeln.contains("paths = ['@"), "{regeln}");
    let a = aufbau_mit(FakeFs::default(), &regeln);
    let datei = |rel: &str| proj.join(rel).to_string_lossy().into_owned();
    let nachbar = proj.with_file_name("proj2").join("a.c");
    let mut faelle = vec![
        (
            "write",
            json!({ "path": datei("a.c"), "content": "x" }),
            true,
        ),
        (
            "edit",
            json!({ "path": datei("a.c"), "before": "x", "after": "y" }),
            true,
        ),
        ("tree", json!({ "path": proj.to_string_lossy() }), true),
        (WERKZEUG_VOLL, json!({}), true),
        (
            "write",
            json!({ "path": nachbar.to_string_lossy(), "content": "x" }),
            false,
        ),
        ("shell", json!({ "command": "echo x" }), false),
        ("proxy_knowledge__memory", json!({ "id": "w1" }), false),
        (
            "proxy_plan__request_replan",
            json!({ "reason": "x" }),
            false,
        ),
        ("fremd__werkzeug", json!({}), false),
    ];
    for w in [
        "proxy_index__read",
        "proxy_index__search",
        "proxy_index__symbols",
        "proxy_index__includes",
        "proxy_index__callers",
        "proxy_index__artifact",
        "proxy_knowledge__find_function",
        "proxy_knowledge__describe",
        "proxy_knowledge__contract",
        "proxy_knowledge__check_usage",
    ] {
        faelle.push((w, json!({ "path": "a.c" }), true));
    }
    for (i, (werkzeug, args, soll)) in faelle.into_iter().enumerate() {
        let e = pruefen(
            &a.bridge,
            "s1",
            &[anfrage(&format!("a{i}"), werkzeug, args)],
        )
        .await;
        assert_eq!(erlaubt(&e[0]), soll, "{werkzeug}: {e:?}");
    }
}
