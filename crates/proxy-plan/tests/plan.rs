//! Prüffälle KI-2.1 bis KI-2.14 (Plan `ap4/AP4_4I_PLAN.md`, I-V2) und Fortschreiben, Auswahl,
//! Unterschied und Plan-Schicht; AP 4.I-b, I-V12: KI-12.1 (Feld `parallel`) und KI-12.3
//! (`bereite`). Reine Logik, kein Modell, kein Event Store.

use std::collections::{BTreeMap, BTreeSet};

use proxy_plan::{
    bereite, fortschreiben, fortschritt, lesen, naechster, pruefen, schicht, schicht_mit,
    schritt_task_id, unterschied, Aenderung, Auswahl, Belegung, Blockade, Fehlerliste, Plan, Stand,
    MAX_PARALLEL, MAX_PLAN_BYTES,
};
use serde_json::{json, Value};

const WF: &str = "wf-e01";

fn rollen() -> BTreeSet<String> {
    ["entwickler", "planer"]
        .into_iter()
        .map(String::from)
        .collect()
}

/// Plan wie für E01: vier Schritte in Reihe.
fn e01() -> Value {
    json!({
        "format": 1,
        "task": WF,
        "ziel": "Clib_MinSize, Clib_MaxSize, Clib_ClampSize in vier Schritten",
        "schritte": [
            { "id": "s1", "titel": "Deklaration und Implementierung",
              "beschreibung": "Deklarationen mit Doku-Kommentar in checked.h,\nImplementierung in checked.c.",
              "dateien": ["libs/core/include/clib/core/checked.h", "libs/core/src/checked.c"],
              "kriterien": ["Bau mit dem Prüfplan bestanden"], "rolle": "entwickler" },
            { "id": "s2", "titel": "Unit-Tests", "beschreibung": "Tests in test_checked.c.",
              "abhaengig_von": ["s1"], "dateien": ["libs/core/tests/unit/test_checked.c"],
              "rolle": "entwickler" },
            { "id": "s3", "titel": "library.json und README", "beschreibung": "Einträge ergänzen.",
              "abhaengig_von": ["s2"], "rolle": "entwickler" },
            { "id": "s4", "titel": "CHANGELOG", "beschreibung": "Abschnitt [Unveröffentlicht].",
              "abhaengig_von": ["s3"], "rolle": "entwickler" }
        ]
    })
}

fn ok(v: &Value) -> Plan {
    match pruefen(v, WF, &rollen()) {
        Ok(p) => p,
        Err(e) => panic!("Plan abgelehnt:\n{e}"),
    }
}

fn fehler(v: &Value) -> Fehlerliste {
    match pruefen(v, WF, &rollen()) {
        Ok(p) => panic!("Plan angenommen: {p:?}"),
        Err(e) => e,
    }
}

fn stand_aus<'a>(m: &'a [(&'a str, Stand)]) -> impl Fn(&proxy_plan::Schritt) -> Stand + 'a {
    move |s| {
        m.iter()
            .find(|(id, _)| *id == s.id)
            .map_or(Stand::Offen, |(_, st)| *st)
    }
}

#[test]
fn ki_2_1_e01_plan_angenommen_hash_stabil() {
    let p = ok(&e01());
    assert_eq!(p.version, 1);
    assert_eq!(p.vorgaenger, None);
    assert_eq!(p.gesamt(), 4);
    assert_eq!(p.schritte[1].abhaengig_von, ["s1"]);
    assert!(p.schritte[2].dateien.is_empty() && p.schritte[2].kriterien.is_empty());
    let h = p.sha256();
    assert_eq!(h.len(), 64);
    assert_eq!(ok(&e01()).sha256(), h, "gleiche Eingabe, gleicher Hash");
    // Gespeicherte Form wird wieder gelesen und ergibt denselben Plan und Hash.
    let gelesen = lesen(&p.to_value(), WF).expect("lesen");
    assert_eq!(gelesen, p);
    assert_eq!(gelesen.sha256(), h);
    assert_eq!(schritt_task_id(WF, "s1"), "wf-e01.schritt-s1");
    assert_eq!(p.schritte[0].task_id(WF), "wf-e01.schritt-s1");
}

#[test]
fn ki_2_2_schluesselreihenfolge_leerraum_und_leere_listen_aendern_den_hash_nicht() {
    let a = ok(&e01());
    // Anders formatiert und sortiert, leere Listen ausdrücklich angegeben
    let text = serde_json::to_string_pretty(&e01()).expect("json");
    let mut b: Value = serde_json::from_str(&text).expect("json");
    b["schritte"][2]["dateien"] = json!([]);
    b["schritte"][2]["kriterien"] = json!([]);
    b["schritte"][0]["abhaengig_von"] = json!([]);
    let umgekehrt: serde_json::Map<String, Value> = b
        .as_object()
        .expect("objekt")
        .iter()
        .rev()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    assert_eq!(ok(&Value::Object(umgekehrt)).sha256(), a.sha256());
    // Eine inhaltliche Änderung ändert den Hash
    let mut c = e01();
    c["schritte"][3]["titel"] = json!("CHANGELOG ergänzen");
    assert_ne!(ok(&c).sha256(), a.sha256());
}

#[test]
fn ki_2_3_unabhaengige_zweige_in_planreihenfolge() {
    let v = json!({
        "format": 1, "task": WF, "ziel": "zwei Zweige",
        "schritte": [
            { "id": "a", "titel": "A", "beschreibung": "a", "rolle": "entwickler" },
            { "id": "b", "titel": "B", "beschreibung": "b", "rolle": "entwickler" },
            { "id": "c", "titel": "C", "beschreibung": "c", "abhaengig_von": ["a", "b"], "rolle": "entwickler" }
        ]
    });
    let p = ok(&v);
    assert!(matches!(naechster(&p, stand_aus(&[])), Auswahl::Beginnen(s) if s.id == "a"));
    let nach_a = [("a", Stand::Erledigt)];
    assert!(matches!(naechster(&p, stand_aus(&nach_a)), Auswahl::Beginnen(s) if s.id == "b"));
    let nur_b = [("b", Stand::Erledigt)];
    assert!(matches!(naechster(&p, stand_aus(&nur_b)), Auswahl::Beginnen(s) if s.id == "a"));
    let beide = [("a", Stand::Erledigt), ("b", Stand::Erledigt)];
    assert!(matches!(naechster(&p, stand_aus(&beide)), Auswahl::Beginnen(s) if s.id == "c"));
}

#[test]
fn ki_2_4_naechster_ueberspringt_erledigte_und_setzt_laufende_fort() {
    let p = ok(&e01());
    assert!(matches!(naechster(&p, stand_aus(&[])), Auswahl::Beginnen(s) if s.id == "s1"));
    let zwei = [("s1", Stand::Erledigt), ("s2", Stand::Erledigt)];
    assert!(matches!(naechster(&p, stand_aus(&zwei)), Auswahl::Beginnen(s) if s.id == "s3"));
    // ein laufender Schritt wird fortgesetzt, kein weiterer begonnen
    let laufend = [("s1", Stand::Erledigt), ("s2", Stand::Aktiv)];
    assert!(matches!(naechster(&p, stand_aus(&laufend)), Auswahl::Fortsetzen(s) if s.id == "s2"));
    // ein gescheiterter Schritt hält an
    let gescheitert = [("s1", Stand::Erledigt), ("s2", Stand::Gescheitert)];
    assert!(matches!(
        naechster(&p, stand_aus(&gescheitert)),
        Auswahl::Blockiert { schritt, grund: Blockade::Gescheitert } if schritt.id == "s2"
    ));
    // nie ein Schritt mit offener Abhängigkeit (s1 nicht erledigt, s2 offen)
    let falsch = [("s3", Stand::Erledigt)];
    assert!(matches!(naechster(&p, stand_aus(&falsch)), Auswahl::Beginnen(s) if s.id == "s1"));
    let alle = [
        ("s1", Stand::Erledigt),
        ("s2", Stand::Erledigt),
        ("s3", Stand::Erledigt),
        ("s4", Stand::Erledigt),
    ];
    assert_eq!(naechster(&p, stand_aus(&alle)), Auswahl::Fertig);
    let f = fortschritt(&p, stand_aus(&laufend));
    assert_eq!((f.erledigt, f.gesamt, f.aktuell), (1, 4, Some(2)));
    let f = fortschritt(&p, stand_aus(&alle));
    assert_eq!((f.erledigt, f.gesamt, f.aktuell), (4, 4, None));
}

#[test]
fn naechster_meldet_offene_abhaengigkeit_wenn_nichts_beginnen_kann() {
    // In einem gültigen Plan kann das nur eintreten, wenn der Stand eine Abhängigkeit als
    // offen meldet, deren Nachfolger schon begonnen hätte; geprüft wird die Rückfallregel.
    let v = json!({
        "format": 1, "task": WF, "ziel": "z",
        "schritte": [
            { "id": "a", "titel": "A", "beschreibung": "a", "rolle": "entwickler" },
            { "id": "b", "titel": "B", "beschreibung": "b", "abhaengig_von": ["a"], "rolle": "entwickler" }
        ]
    });
    let mut p = ok(&v);
    p.schritte[0].id = "x".into(); // Abhängigkeit zeigt ins Leere (nur über die Struktur erreichbar)
    let st = [("x", Stand::Erledigt)];
    assert!(matches!(
        naechster(&p, stand_aus(&st)),
        Auswahl::Blockiert { schritt, grund: Blockade::AbhaengigkeitOffen } if schritt.id == "b"
    ));
}

#[test]
fn ki_2_5_unterschied() {
    let alt = ok(&e01());
    let mut v = e01();
    v["ziel"] = json!("neues Ziel");
    v["schritte"][1]["beschreibung"] = json!("andere Tests");
    v["schritte"][1]["kriterien"] = json!(["alle drei Funktionen getestet"]);
    let s3 = v["schritte"][2].clone();
    let s4 = v["schritte"][3].clone();
    v["schritte"] = json!([
        v["schritte"][0], v["schritte"][1],
        { "id": "s2b", "titel": "Randfälle", "beschreibung": "SIZE_MAX", "abhaengig_von": ["s2"], "rolle": "entwickler" },
        s3
    ]);
    let _ = s4;
    let neu = ok(&v);
    let d = unterschied(&alt, &neu);
    assert_eq!(
        d,
        vec![
            Aenderung::Ziel,
            Aenderung::Geaendert("s2".into(), vec!["beschreibung", "kriterien"]),
            Aenderung::Hinzugefuegt("s2b".into()),
            Aenderung::Geaendert("s3".into(), vec!["position"]),
            Aenderung::Entfernt("s4".into()),
        ]
    );
    assert_eq!(d[1].to_string(), "~ s2 geändert: beschreibung, kriterien");
    assert!(unterschied(&alt, &alt).is_empty());
}

#[test]
fn ki_2_6_zyklus_selbst_und_unbekannte_abhaengigkeit() {
    let mut v = e01();
    v["schritte"][0]["abhaengig_von"] = json!(["s2"]); // s1 -> s2 -> s1
    v["schritte"][2]["abhaengig_von"] = json!(["s3"]);
    v["schritte"][3]["abhaengig_von"] = json!(["s9", "s3", "s3"]);
    let e = fehler(&v);
    assert!(
        e.hat("schritte[0].abhaengig_von[0]", "not an earlier step"),
        "{e}"
    );
    assert!(
        e.hat("schritte[2].abhaengig_von[0]", "cannot depend on itself"),
        "{e}"
    );
    assert!(e.hat("schritte[3].abhaengig_von[0]", "unknown step"), "{e}");
    assert!(
        e.hat("schritte[3].abhaengig_von[2]", "duplicate dependency"),
        "{e}"
    );
}

#[test]
fn ki_2_7_ids() {
    let mut v = e01();
    v["schritte"][1]["id"] = json!("s1");
    v["schritte"][2]["id"] = json!("S3");
    v["schritte"][3]["id"] = json!("pruef-1.x");
    let e = fehler(&v);
    assert!(e.hat("schritte[1].id", "duplicate step id s1"), "{e}");
    assert!(e.hat("schritte[2].id", "not a valid step id"), "{e}");
    assert!(e.hat("schritte[3].id", "not a valid step id"), "{e}");
    // Task-Id über 128 Zeichen
    let lang = "w".repeat(110);
    let mut v = e01();
    v["task"] = json!(lang);
    v["schritte"][0]["id"] = json!("abcdefghij012345");
    let e = pruefen(&v, &lang, &rollen()).expect_err("zu lang");
    assert!(e.hat("schritte[0].id", "would exceed 128"), "{e}");
}

#[test]
fn ki_2_8_unbekannte_felder_und_rechte() {
    let mut v = e01();
    v["befehl"] = json!("rm -rf /");
    v["schritte"][0]["werkzeuge"] = json!(["shell"]);
    v["schritte"][1]["rechte"] = json!({ "write": "C:/" });
    v["schritte"][2]["modell"] = json!("gross");
    let e = fehler(&v);
    for ort in [
        "befehl",
        "schritte[0].werkzeuge",
        "schritte[1].rechte",
        "schritte[2].modell",
    ] {
        assert!(e.hat(ort, "unknown field"), "{ort}: {e}");
    }
    let mut v = e01();
    v["format"] = json!(2);
    v["schritte"] = json!([]);
    let e = fehler(&v);
    assert!(e.hat("format", "must be 1"), "{e}");
    assert!(e.hat("schritte", "at least one step"), "{e}");
    let e = fehler(&json!(["kein", "objekt"]));
    assert!(e.hat("", "JSON object"), "{e}");
    let mut v = e01();
    v["schritte"][0]["dateien"] = json!("libs/a.c");
    v["schritte"][1]["kriterien"] = json!([1]);
    v["schritte"][2] = json!("s3");
    let e = fehler(&v);
    assert!(e.hat("schritte[0].dateien", "array of strings"), "{e}");
    assert!(e.hat("schritte[1].kriterien[0]", "must be a string"), "{e}");
    assert!(e.hat("schritte[2]", "JSON object"), "{e}");
}

#[test]
fn ki_2_9_pfade() {
    let schlecht = [
        "../x",
        "a/../../x",
        "/etc/passwd",
        "C:/Windows/x",
        "C:\\x",
        "\\\\srv\\share\\x",
        "a.c:zone",
        "a//b",
        "a/",
        "./a",
        "a./b",
        "",
        "datei.c ",
    ];
    let mut v = e01();
    v["schritte"][0]["dateien"] = json!(schlecht);
    let e = fehler(&v);
    for (i, p) in schlecht.iter().enumerate() {
        assert!(
            e.fehler
                .iter()
                .any(|x| x.ort == format!("schritte[0].dateien[{i}]")),
            "{p:?} nicht abgelehnt: {e}"
        );
    }
    // klare Gründe für das Modell
    assert!(
        e.hat("schritte[0].dateien[0]", "'..' is not allowed"),
        "{e}"
    );
    assert!(e.hat("schritte[0].dateien[2]", "absolute paths"), "{e}");
    assert!(
        e.hat("schritte[0].dateien[4]", "use '/' as separator"),
        "{e}"
    );
    assert!(e.hat("schritte[0].dateien[6]", "':' is not allowed"), "{e}");
    let mut v = e01();
    v["schritte"][0]["dateien"] = json!(["a.c", "a.c"]);
    assert!(fehler(&v).hat("schritte[0].dateien[1]", "duplicate entry"));
}

#[test]
fn ki_2_10_steuer_und_bidi_zeichen() {
    let mut v = e01();
    v["ziel"] = json!("Ziel\r\nmit CRLF");
    v["schritte"][0]["titel"] = json!("Titel\nzweite Zeile");
    v["schritte"][1]["beschreibung"] = json!("harmlos \u{202E}txt.exe");
    v["schritte"][2]["beschreibung"] = json!("Null\u{0}Byte");
    v["schritte"][3]["titel"] = json!("unsichtbar\u{200B}");
    let e = fehler(&v);
    assert!(e.hat("ziel", "carriage return"), "{e}");
    assert!(e.hat("schritte[0].titel", "line breaks"), "{e}");
    assert!(e.hat("schritte[1].beschreibung", "U+202E"), "{e}");
    assert!(e.hat("schritte[2].beschreibung", "U+0000"), "{e}");
    assert!(e.hat("schritte[3].titel", "U+200B"), "{e}");
    // mehrzeilige Beschreibung mit \n und \t ist erlaubt
    let mut v = e01();
    v["schritte"][0]["beschreibung"] = json!("Zeile 1\n\tZeile 2");
    ok(&v);
}

#[test]
fn ki_2_11_grenzen() {
    let schritt = |i: usize| json!({ "id": format!("s{i}"), "titel": "T", "beschreibung": "B", "rolle": "entwickler" });
    let mut v = e01();
    v["schritte"] = Value::Array((0..17).map(schritt).collect());
    assert!(fehler(&v).hat("schritte", "17 steps"));
    let mut v = e01();
    v["schritte"] = Value::Array((0..16).map(schritt).collect());
    ok(&v);

    let mut v = e01();
    v["ziel"] = json!("z".repeat(501));
    v["schritte"][0]["titel"] = json!("t".repeat(121));
    v["schritte"][0]["kriterien"] = json!(vec!["k"; 9]);
    v["schritte"][1]["kriterien"] = json!(["k".repeat(301)]);
    v["schritte"][2]["dateien"] = json!((0..33).map(|i| format!("d{i}.c")).collect::<Vec<_>>());
    v["schritte"][3]["titel"] = json!("   ");
    let e = fehler(&v);
    assert!(e.hat("ziel", "501 characters"), "{e}");
    assert!(e.hat("schritte[0].titel", "121 characters"), "{e}");
    assert!(e.hat("schritte[0].kriterien", "9 entries"), "{e}");
    assert!(e.hat("schritte[1].kriterien[0]", "301 characters"), "{e}");
    assert!(e.hat("schritte[2].dateien", "33 entries"), "{e}");
    assert!(e.hat("schritte[3].titel", "must not be empty"), "{e}");
    // Größe: genau eine Meldung, nichts weiter ausgewertet
    let mut v = e01();
    v["schritte"][0]["beschreibung"] = json!("b".repeat(MAX_PLAN_BYTES));
    let e = fehler(&v);
    assert_eq!(e.fehler.len(), 1, "{e}");
    assert!(e.hat("", "bytes"), "{e}");
}

#[test]
fn fehlerzahl_ist_begrenzt() {
    let mut v = e01();
    v["schritte"] = Value::Array(
        (0..16)
            .map(
                |i| json!({ "id": format!("S{i}"), "titel": "", "beschreibung": "", "rolle": "x" }),
            )
            .collect(),
    );
    let e = fehler(&v);
    assert_eq!(e.fehler.len(), proxy_plan::MAX_FEHLER);
    assert!(e.weitere > 0);
    assert!(e.to_string().contains("further errors not shown"));
}

#[test]
fn ki_2_12_unbekannte_rolle() {
    let mut v = e01();
    v["schritte"][0]["rolle"] = json!("admin");
    let e = fehler(&v);
    assert!(e.hat("schritte[0].rolle", "unknown role \"admin\""), "{e}");
    assert!(e.hat("schritte[0].rolle", "entwickler, planer"), "{e}");
    let mut v = e01();
    v["schritte"][1]
        .as_object_mut()
        .expect("objekt")
        .remove("rolle");
    assert!(fehler(&v).hat("schritte[1].rolle", "required"));
}

#[test]
fn ki_2_13_falscher_task() {
    let mut v = e01();
    v["task"] = json!("anderer-task");
    assert!(fehler(&v).hat("task", "this is task \"wf-e01\""));
    let mut v = e01();
    v.as_object_mut().expect("objekt").remove("task");
    assert!(fehler(&v).hat("task", "required"));
}

#[test]
fn ki_2_14_proxy_felder_in_der_einreichung() {
    let mut v = e01();
    v["version"] = json!(3);
    v["vorgaenger"] = json!("0".repeat(64));
    v["schritte"][0]["erledigt"] =
        json!({ "task": "wf-e01.schritt-s1", "inhalt_sha256": "0".repeat(64) });
    let e = fehler(&v);
    for ort in ["version", "vorgaenger", "schritte[0].erledigt"] {
        assert!(e.hat(ort, "set by the proxy"), "{ort}: {e}");
    }
}

/// Fortschreiben nach Schritt 2: erledigte Schritte unverändert übernommen, neue Version mit
/// Vorgänger; Lesen der gespeicherten Form prüft die Vermerke.
#[test]
fn fortschreiben_uebernimmt_erledigte_schritte() {
    let v1 = ok(&e01());
    let mut e = e01();
    e["schritte"][2]["beschreibung"] = json!("Einträge und README-Zeile");
    let neu = ok(&e);
    let vorstand = BTreeMap::from([
        ("s1".to_owned(), Belegung::Erledigt),
        ("s2".to_owned(), Belegung::Erledigt),
    ]);
    let v2 = fortschreiben(neu, &v1, &vorstand).expect("fortschreiben");
    assert_eq!(v2.version, 2);
    assert_eq!(v2.vorgaenger.as_deref(), Some(v1.sha256().as_str()));
    let s1 = v2.schritte[0].erledigt.as_ref().expect("s1 erledigt");
    assert_eq!(s1.task, "wf-e01.schritt-s1");
    assert_eq!(s1.inhalt_sha256, v1.schritte[0].inhalt_sha256());
    assert!(v2.schritte[2].erledigt.is_none());
    assert_eq!(
        unterschied(&v1, &v2),
        vec![
            Aenderung::Uebernommen("s1".into()),
            Aenderung::Uebernommen("s2".into()),
            Aenderung::Geaendert("s3".into(), vec!["beschreibung"]),
        ]
    );
    let gelesen = lesen(&v2.to_value(), WF).expect("lesen");
    assert_eq!(gelesen, v2);
    // Version 3: in v2 vermerkte Schritte bleiben erledigt, auch ohne erneute Angabe
    let v3 = fortschreiben(ok(&e), &v2, &BTreeMap::new()).expect("v3");
    assert_eq!(v3.version, 3);
    assert!(v3.schritte[1].erledigt.is_some());
}

#[test]
fn fortschreiben_lehnt_geaenderte_fehlende_und_verbrauchte_schritte_ab() {
    let v1 = ok(&e01());
    let mut e = e01();
    e["schritte"][0]["titel"] = json!("anders");
    let vorstand = BTreeMap::from([
        ("s1".to_owned(), Belegung::Erledigt),
        ("s2".to_owned(), Belegung::Erledigt),
        ("s3".to_owned(), Belegung::Verbraucht),
    ]);
    // s2 fehlt in der neuen Version, s1 geändert, s3 wieder verwendet
    let s = e["schritte"].as_array_mut().expect("array");
    s.remove(1);
    s[1]["abhaengig_von"] = json!(["s1"]);
    let neu = ok(&e);
    let fe = fortschreiben(neu, &v1, &vorstand).expect_err("abgelehnt");
    assert!(
        fe.hat("schritte", "completed step s1 must stay unchanged"),
        "{fe}"
    );
    assert!(
        fe.hat("schritte", "completed step s2 must stay in the plan"),
        "{fe}"
    );
    assert!(fe.hat("schritte", "step id s3 was used by a task"), "{fe}");
    // erledigter Schritt, den die Vorversion nicht kennt
    let fe = fortschreiben(
        ok(&e01()),
        &v1,
        &BTreeMap::from([("s9".to_owned(), Belegung::Erledigt)]),
    )
    .expect_err("unbekannt");
    assert!(fe.hat("", "not part of the previous plan"), "{fe}");
    // anderer Workflow
    let mut fremd = e01();
    fremd["task"] = json!("anderer");
    let neu = pruefen(&fremd, "anderer", &rollen()).expect("gültig");
    assert!(fortschreiben(neu, &v1, &BTreeMap::new())
        .expect_err("fremd")
        .hat("task", "belongs to task anderer"));
}

#[test]
fn lesen_prueft_version_vorgaenger_und_vermerke() {
    let v1 = ok(&e01());
    let v2 = fortschreiben(
        ok(&e01()),
        &v1,
        &BTreeMap::from([("s1".to_owned(), Belegung::Erledigt)]),
    )
    .expect("v2");
    let gut = v2.to_value();

    let mut x = gut.clone();
    x["schritte"][0]["erledigt"]["inhalt_sha256"] = json!("f".repeat(64));
    assert!(lesen(&x, WF)
        .expect_err("hash")
        .hat("schritte[0].erledigt.inhalt_sha256", "does not match"));

    let mut x = gut.clone();
    x["schritte"][0]["erledigt"]["task"] = json!("wf-e01.schritt-s2");
    assert!(lesen(&x, WF)
        .expect_err("task")
        .hat("schritte[0].erledigt.task", "must be wf-e01.schritt-s1"));

    let mut x = gut.clone();
    x["schritte"][0]["titel"] = json!("nachträglich geändert");
    assert!(lesen(&x, WF)
        .expect_err("inhalt")
        .hat("schritte[0].erledigt.inhalt_sha256", "does not match"));

    let mut x = gut.clone();
    x["vorgaenger"] = Value::Null;
    assert!(lesen(&x, WF)
        .expect_err("vorgaenger")
        .hat("vorgaenger", "required from version 2"));

    let mut x = v1.to_value();
    x["vorgaenger"] = json!("a".repeat(64));
    assert!(lesen(&x, WF)
        .expect_err("v1")
        .hat("vorgaenger", "version 1 has no previous"));

    let mut x = gut.clone();
    x["version"] = json!(1);
    x["vorgaenger"] = Value::Null;
    assert!(lesen(&x, WF)
        .expect_err("v1 erledigt")
        .hat("schritte", "version 1 cannot contain"));

    let mut x = gut;
    x["version"] = json!(0);
    assert!(lesen(&x, WF).expect_err("0").hat("version", "at least 1"));

    let mut x = v1.to_value();
    x["vorgaenger"] = json!("ABC");
    assert!(lesen(&x, WF)
        .expect_err("hex")
        .hat("vorgaenger", "lowercase hex"));
}

#[test]
fn plan_schicht_zeigt_schritt_und_erledigte_schritte() {
    let p = ok(&e01());
    let st = [("s1", Stand::Erledigt), ("s2", Stand::Aktiv)];
    let a = schicht(&p, "s2", stand_aus(&st)).expect("schritt");
    assert_eq!((a.nummer, a.gesamt), (2, 4));
    assert_eq!(
        a.text,
        "Unit-Tests (s2)\nTests in test_checked.c.\n\
         expected files: libs/core/tests/unit/test_checked.c\n\
         depends on: s1\n\
         completed steps (do not repeat them):\n- s1: Deklaration und Implementierung"
    );
    let a = schicht(&p, "s1", stand_aus(&[])).expect("schritt");
    assert!(a
        .text
        .contains("criteria:\n- Bau mit dem Prüfplan bestanden"));
    assert!(!a.text.contains("completed steps"));
    assert!(schicht(&p, "s9", stand_aus(&[])).is_none());
}

/// AP 4.I, I-V6: erledigte Schritte mit der Kurzform ihres Nachweises; ohne Nachweis wie
/// [`schicht`].
#[test]
fn plan_schicht_mit_nachweis_der_erledigten_schritte() {
    let p = ok(&e01());
    let st = [
        ("s1", Stand::Erledigt),
        ("s2", Stand::Erledigt),
        ("s3", Stand::Aktiv),
    ];
    let a = schicht_mit(&p, "s3", stand_aus(&st), |s| {
        (s.id == "s1").then(|| "passed check run wf.pruef-1".to_owned())
    })
    .expect("schritt");
    assert!(
        a.text.ends_with(
            "completed steps (do not repeat them):\n\
             - s1: Deklaration und Implementierung (passed check run wf.pruef-1)\n\
             - s2: Unit-Tests"
        ),
        "{}",
        a.text
    );
    let ohne = schicht_mit(&p, "s3", stand_aus(&st), |_| None).expect("schritt");
    assert_eq!(ohne, schicht(&p, "s3", stand_aus(&st)).expect("schritt"));
}

// ---------------------------------------------------------------------------------------------
// AP 4.I-b, I-V12: Feld `parallel` (Grenze K) und Auswahl bereiter Schritte

/// SHA-256 des Plans E01 ohne Feld `parallel`, berechnet mit dem Stand vor I-V12 (Commit
/// `07f1d6b`): Pläne ohne das Feld behalten ihren Hash (KI-12.1).
const E01_SHA256: &str = "5a8e3867d875cce918fca7bd62b64d484c4c5a4380b9289fbe33b0089f050b89";

/// KI-12.1: `parallel` 2 gehört zur kanonischen Form und damit zum Hash, `k()` ist 2, Lesen der
/// gespeicherten Form ergibt denselben Plan; ohne Feld bleibt der Hash wie vor I-V12 und `k()` ist
/// 1; `parallel` 1 ist angegeben (eigener Hash). 0, 5, Text, Bruch und `null` werden abgelehnt.
#[test]
fn ki_12_1_parallel_hash_anzeige_grenzen() {
    let ohne = ok(&e01());
    assert_eq!(ohne.parallel, None);
    assert_eq!(ohne.k(), 1);
    assert!(ohne.to_value().get("parallel").is_none());
    assert_eq!(ohne.sha256(), E01_SHA256, "Hash ohne Feld unverändert");

    let mut v = e01();
    v["parallel"] = json!(2);
    let p = ok(&v);
    assert_eq!((p.parallel, p.k()), (Some(2), 2));
    assert_eq!(p.to_value()["parallel"], 2);
    assert_ne!(p.sha256(), ohne.sha256(), "K gehört zum freigegebenen Hash");
    let gelesen = lesen(&p.to_value(), WF).expect("lesen");
    assert_eq!(gelesen, p);
    assert_eq!(gelesen.sha256(), p.sha256());

    v["parallel"] = json!(1);
    let eins = ok(&v);
    assert_eq!((eins.parallel, eins.k()), (Some(1), 1));
    assert_ne!(eins.sha256(), ohne.sha256(), "angegeben ist angegeben");
    v["parallel"] = json!(MAX_PARALLEL);
    assert_eq!(ok(&v).k(), MAX_PARALLEL);

    for schlecht in [
        json!(0),
        json!(5),
        json!("2"),
        json!(2.5),
        json!(-1),
        Value::Null,
    ] {
        v["parallel"] = schlecht.clone();
        let e = fehler(&v);
        assert!(
            e.hat("parallel", "whole number from 1 to 4"),
            "{schlecht}: {e}"
        );
    }

    // Unterschied zwischen Versionen nennt die Änderung von K
    let d = unterschied(&ohne, &p);
    assert_eq!(d, vec![Aenderung::Parallel(1, 2)]);
    assert_eq!(d[0].to_string(), "~ parallel geändert: 1 -> 2");
    // Fortschreiben übernimmt K der neuen Einreichung
    let neu = fortschreiben(p.clone(), &ohne, &BTreeMap::new()).expect("fortschreiben");
    assert_eq!(neu.parallel, Some(2));
}

/// KI-12.3: `bereite` liefert alle offenen Schritte mit erledigten Abhängigkeiten in
/// Planreihenfolge, keine laufenden oder erledigten, und keine, sobald ein Schritt gescheitert ist.
#[test]
fn ki_12_3_bereite_schritte() {
    let v = json!({
        "format": 1, "task": WF, "ziel": "Zweige", "parallel": 3,
        "schritte": [
            { "id": "a", "titel": "A", "beschreibung": "a", "rolle": "entwickler" },
            { "id": "b", "titel": "B", "beschreibung": "b", "rolle": "entwickler" },
            { "id": "c", "titel": "C", "beschreibung": "c", "abhaengig_von": ["a", "b"], "rolle": "entwickler" },
            { "id": "d", "titel": "D", "beschreibung": "d", "rolle": "entwickler" },
            { "id": "e", "titel": "E", "beschreibung": "e", "abhaengig_von": ["a"], "rolle": "entwickler" }
        ]
    });
    let p = ok(&v);
    let ids = |m: &[(&str, Stand)]| -> Vec<String> {
        bereite(&p, stand_aus(m))
            .into_iter()
            .map(|s| s.id.clone())
            .collect()
    };
    assert_eq!(ids(&[]), ["a", "b", "d"]);
    assert_eq!(ids(&[("a", Stand::Aktiv)]), ["b", "d"]);
    assert_eq!(
        ids(&[("a", Stand::Erledigt), ("b", Stand::Aktiv)]),
        ["d", "e"]
    );
    assert_eq!(
        ids(&[
            ("a", Stand::Erledigt),
            ("b", Stand::Erledigt),
            ("d", Stand::Erledigt)
        ]),
        ["c", "e"]
    );
    assert!(
        ids(&[("d", Stand::Gescheitert)]).is_empty(),
        "nach einem gescheiterten keiner"
    );
    let alle: Vec<(&str, Stand)> = ["a", "b", "c", "d", "e"]
        .into_iter()
        .map(|i| (i, Stand::Erledigt))
        .collect();
    assert!(ids(&alle).is_empty());
}
