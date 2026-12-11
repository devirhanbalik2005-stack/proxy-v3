//! Befund kanonisches JSON (ADR-019, Entscheidung Option A am 11.12.2026): Im Bridge-Build
//! schalten Goose-Abhängigkeiten `serde_json/preserve_order` ein. Event Store, Freigaben und
//! Prüfplan müssen trotzdem dieselbe kanonische Form wie der Kern-Build schreiben.

use proxy_sandbox::pruefplan::Pruefplan;
use proxy_store::{canonical_json, Store};
use proxy_tasks::{Principal, TaskManager};
use serde_json::{json, Value};

/// Derselbe Wert wie `pruefplan::tests::BEISPIEL_SHA256` im Kern-Build.
const BEISPIEL_SHA256: &str = "5efd085f86a4b251cccaf9cc1cdba61656b1b836463054de9548d88ce034ca4e";

/// Alle Objekte im Text haben sortierte Schlüssel. Im Bridge-Build behält das Parsen die
/// Reihenfolge des Textes, daher prüft das die gespeicherte Zeile selbst.
fn sortiert(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            let k: Vec<&String> = m.keys().collect();
            k.windows(2).all(|w| w[0] < w[1]) && m.values().all(sortiert)
        }
        Value::Array(a) => a.iter().all(sortiert),
        _ => true,
    }
}

#[test]
fn bedingung_des_befunds_serde_json_behaelt_die_reihenfolge() {
    // Goose 9cb35ed schaltet preserve_order ein (agent-client-protocol, oi-kit-context-management)
    assert_eq!(json!({ "b": 1, "a": 2 }).to_string(), r#"{"b":1,"a":2}"#);
    let gelesen: Value = serde_json::from_str(r#"{"b":1,"a":2}"#).expect("json");
    assert!(!sortiert(&gelesen));
}

#[test]
fn canonical_json_sortiert_auch_im_bridge_build() {
    let v = json!({ "b": { "d": [{ "z": 1, "y": 2 }], "c": 2 }, "a": "x", "B": 0 });
    assert_eq!(
        canonical_json(&v),
        r#"{"B":0,"a":"x","b":{"c":2,"d":[{"y":2,"z":1}]}}"#
    );
}

#[test]
fn ereignisse_des_bridge_builds_sind_kanonisch() {
    let d = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&d.path().join("t.db")).expect("store");
    let mut tm = TaskManager::new(store).expect("tm");
    tm.create("t1", "Befund", None, &[], &Principal::System)
        .expect("create");
    tm.record_goose(
        "t1",
        "goose.test",
        json!({ "z": 1, "a": { "y": 2, "b": [{ "q": 1, "p": 2 }] } }),
        &Principal::System,
    )
    .expect("record");
    let ev = tm.store().events().expect("events");
    assert_eq!(
        ev[0].payload,
        r#"{"by":{"type":"system"},"depends_on":[],"parent_id":null,"title":"Befund"}"#
    );
    for e in &ev {
        let v: Value = serde_json::from_str(&e.payload).expect("json");
        assert!(sortiert(&v), "{}", e.payload);
        assert_eq!(canonical_json(&v), e.payload);
    }
    assert_eq!(tm.store().verify_chain().expect("kette"), ev.len() as i64);
}

#[test]
fn pruefplan_hash_wie_im_kern_build() {
    // Felder in der Reihenfolge der Spezifikation, nicht sortiert
    let text = r#"{
      "version": 1,
      "projekt": "clib",
      "arbeitsordner": "E:\\work\\clib",
      "rezepte": [{
        "name": "lib", "sprache": "c",
        "dateien": ["src/*.c", "src/*.h", "include/*.h"],
        "quellen": ["src/*.c"],
        "optionen": ["-std=c11", "-Wall", "-Iinclude"],
        "link_optionen": [],
        "ziel": { "objekte": true }
      }],
      "max_laeufe": 8,
      "gueltig_bis_ms": 1765414400000,
      "broker": { "version": "0.5.0",
                  "konfig_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef" },
      "tabelle_version": 1
    }"#;
    let plan = Pruefplan::aus_json(text).expect("plan");
    assert!(sortiert(
        &serde_json::from_str::<Value>(&plan.kanonisch()).expect("json")
    ));
    assert_eq!(plan.sha256().as_str(), BEISPIEL_SHA256);
}
