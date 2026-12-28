//! AP 4.J-b, J-V8 (Spezifikation `ap4/AP4_4J_B_SPEZIFIKATION_MEMORY.md`, Abschnitt 6; ADR-027):
//! Abruf der Memory-Einträge durch das Modell, in ganzen Zügen (`proxy-goose zug`, `planen`,
//! `schritt`) mit dem Skript-Server (**kein Modell**; keine Aussage darüber, was ein Modell mit den
//! Einträgen anfängt).
//!
//! - KJ-8.1: Die Schicht zeigt nur gültige Einträge, als Daten.
//! - KJ-8.3: Das Werkzeug liefert nur gültige Einträge; sonst ein Hinweis ohne Inhalt.
//! - KJ-8.4: Ohne Einträge sind Kontext, Werkzeugliste und Systemprompt unverändert.
//! - KJ-8.5: Das Werkzeug braucht keine clib-Registry.
//! - KJ-8.6: Ohne erlaubende Regel weder Index noch Werkzeug.
//! - KJ-8.7: Reihenfolge und Grenzen (8 Einträge, 64 Dateien je Schicht).
//! - KJ-8.8: auch im PLAN-Zug, nach einer Verdichtung und in Strängen (K = 2).
//!
//! KJ-8.2 (Budget, Kürzung) und die bitgleiche Nachricht ohne Einträge: `proxy-context`.

mod gemeinsam;

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, Ablauf};
use gemeinsam::skriptserver::{props_json, Props, Skriptserver};
use gemeinsam::strangdateien::relativ;
use gemeinsam::wissenhilfe::{
    antworten, direkt_eintragen, eintraege, memory_aufruf, memory_erlauben, regel_eintragen,
    werkzeugaufruf, wissen_ok, wissenszeilen, zeigen,
};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, ohne_uhrzeit, pfad, profiltext, rufen, schichten,
    schreibaufruf, skript, text, werkzeugnamen, ALIAS, KONTEXT, MODELL, UEBER, ZUSAMMENFASSUNG,
};
use proxy_goose_bridge::kontext::{EREIGNIS_KONTEXT, NAME};
use proxy_goose_bridge::lesewerkzeuge::MEMORY_VOLL;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

/// Ein Zug `zug` an `t1` ohne Prüfplan und Broker; Exit-Code 0.
fn zug(a: &Zugaufbau) -> Value {
    let ordner = pfad(&a.proj);
    let (code, out, err) = rufen(&a.zug_args("t1", &a.session, &ordner));
    assert_eq!(code, 0, "{err}\n{out}");
    json_von(&out)
}

/// Titel der Schicht `wissen` in der letzten Schicht einer Anfrage.
fn index(anfrage: &Value) -> Vec<String> {
    schichten(anfrage)
        .last()
        .map(|s| wissenszeilen(s))
        .unwrap_or_default()
}

/// Datum eines Eintrags.
fn datum(a: &Zugaufbau, id: &str) -> String {
    zeigen(a, id)["datum"].as_str().expect("datum").to_owned()
}

/// Entscheidungen der Richtlinie zu `werkzeug` in der Kategorie `kategorie`.
fn entscheidungen(a: &Zugaufbau, werkzeug: &str, kategorie: &str) -> Vec<Value> {
    a.ereignisse("policy.decision")
        .into_iter()
        .filter(|p| p["goose"]["werkzeug"] == werkzeug && p["action"]["category"] == kategorie)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// KJ-8.1, KJ-8.3, KJ-8.5

/// KJ-8.1: Zu Zugbeginn steht der Index in der Schicht (nur gültige Einträge, neueste zuerst, als
/// Daten), das Werkzeug ist angeboten. KJ-8.3: `memory` liefert den Text eines gültigen Eintrags
/// als Daten und zu allen anderen nur einen Hinweis; eine unbekannte Id und ein Eintrag eines
/// anderen Arbeitsordners sind nicht zu unterscheiden. KJ-8.5: alles ohne clib-Registry.
#[test]
fn kj_8_1_und_8_3_nur_gueltige_eintraege_als_daten() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    memory_erlauben(&a);
    assert_eq!(
        regel_eintragen(
            &a,
            "a() returns 1",
            "GEHEIM-EINS: a() returns 1.",
            "src/a.c"
        ),
        "w1"
    );
    regel_eintragen(&a, "Naming", "Prefix every name.\nSecond line.", "");
    regel_eintragen(&a, "Withdrawn", "GEHEIM-DREI", "src/a.c");
    wissen_ok(&a, "zurueckziehen", &["--id", "w3", "--von", "bob"]);
    regel_eintragen(&a, "Stale", "GEHEIM-VIER", "src/b.c");
    std::fs::write(a.proj.join("src").join("b.c"), "int b(void){return 5;}\n").expect("b.c");
    // w5: für einen anderen Arbeitsordner
    let anderer = a.wurzel.join("anderes");
    std::fs::create_dir_all(&anderer).expect("ordner");
    let notiz = a.wurzel.join("fremd.txt");
    std::fs::write(&notiz, "GEHEIM-FUENF").expect("notiz");
    wissen_ok(
        &a,
        "anlegen",
        &[
            "--arbeitsordner",
            &pfad(&anderer),
            "--titel",
            "Foreign",
            "--datei",
            &pfad(&notiz),
            "--von",
            "alice",
            "--ohne-dateien",
        ],
    );
    server.aendern(|sk| {
        sk.folge = ["w1", "w2", "w3", "w4", "w5", "w99"]
            .iter()
            .map(|id| memory_aufruf(id))
            .chain([
                werkzeugaufruf(MEMORY_VOLL, json!({ "id": "w1; w2" })),
                werkzeugaufruf(MEMORY_VOLL, json!({ "id": "w1", "all": true })),
                werkzeugaufruf("proxy_knowledge__find_function", json!({ "task": "sort" })),
                text("Done."),
            ])
            .collect::<Vec<_>>()
            .into()
    });
    zug(&a);
    let anfragen = chat_anfragen(&server);
    assert_eq!(anfragen.len(), 10, "{anfragen:#?}");
    let (d1, d2) = (datum(&a, "w1"), datum(&a, "w2"));
    assert_eq!(
        index(&anfragen[0]),
        [
            format!("w2 human {d2} Naming (not bound to files)"),
            format!("w1 human {d1} a() returns 1"),
        ]
    );
    assert!(werkzeugnamen(&anfragen[0]).iter().any(|w| w == MEMORY_VOLL));

    let r = antworten(&anfragen[9]);
    assert_eq!(r.len(), 9, "{r:#?}");
    let zeilen: Vec<&str> = r[0].lines().collect();
    assert!(
        zeilen[0].starts_with("knowledge entry w1, verified by Proxy just now"),
        "{}",
        r[0]
    );
    assert!(zeilen[1..].iter().all(|z| z.starts_with("| ")), "{}", r[0]);
    for z in [
        "| title: a() returns 1".to_owned(),
        format!("| source: human, {d1}"),
        "| files: src/a.c".to_owned(),
        "|   GEHEIM-EINS: a() returns 1.".to_owned(),
    ] {
        assert!(zeilen.contains(&z.as_str()), "{z:?}: {}", r[0]);
    }
    assert!(r[0].contains("| evidence: approved by alice (approval "));
    assert!(
        r[1].contains(
            "| files: none (not bound to files)\n| text:\n|   Prefix every name.\n|   Second line."
        ),
        "{}",
        r[1]
    );
    assert!(
        r[2].contains("entry w3 was withdrawn by a human"),
        "{}",
        r[2]
    );
    assert!(
        r[3].contains("entry w4 is outdated: src/b.c is not the version"),
        "{}",
        r[3]
    );
    assert!(r[4].contains("there is no knowledge entry w5"), "{}", r[4]);
    assert_eq!(r[4].replace("w5", "w99"), r[5], "nicht zu unterscheiden");
    assert!(
        r[6].contains("id must be an entry id such as w7"),
        "{}",
        r[6]
    );
    assert!(r[7].contains("unexpected argument"), "{}", r[7]);
    // Ohne Registry steht das Werkzeug seit MA-01 nicht in der Liste; Goose antwortet selbst
    assert!(
        r[8].contains("Tool 'proxy_knowledge__find_function' was not available in this request"),
        "ohne Registry: {}",
        r[8]
    );
    let alle = anfragen[9].to_string();
    for geheim in [
        "GEHEIM-DREI",
        "GEHEIM-VIER",
        "GEHEIM-FUENF",
        "Withdrawn",
        "Stale",
        "Foreign",
    ] {
        assert!(!alle.contains(geheim), "{geheim}");
    }

    // Ereignisse: Ids statt Titel; jede Datei der Schicht einmal geprüft; das Werkzeug prüft `mcp`
    // selbst und liest nur mit Entscheidung
    let k = a.ereignisse(EREIGNIS_KONTEXT);
    assert_eq!(k.len(), 1, "{k:?}");
    assert_eq!(k[0]["wissen"], json!(["w2", "w1"]));
    assert!(!k[0].to_string().contains("Naming"), "{k:?}");
    let pfade: Vec<String> = entscheidungen(&a, NAME, "read")
        .iter()
        .map(|p| p["goose"]["datei"].to_string())
        .collect();
    assert_eq!(pfade, ["\"src/b.c\"", "\"src/a.c\""], "je Datei einmal");
    // acht Aufrufe beim Inspector, sieben davon (gültige Argumente) noch einmal im Werkzeug
    assert_eq!(entscheidungen(&a, MEMORY_VOLL, "mcp").len(), 8 + 7);
    assert_eq!(entscheidungen(&a, MEMORY_VOLL, "read").len(), 2);
}

// ---------------------------------------------------------------------------------------------
// KJ-8.4, KJ-8.6

/// KJ-8.4: Ohne Einträge ändert die Regel nichts: dieselbe Anfrage wie ohne Regel. KJ-8.6: Mit
/// Einträgen, aber ohne Regel, ist sie ebenfalls dieselbe; ruft das Modell das Werkzeug trotzdem,
/// gibt es das Werkzeug nicht. Nichts wird dafür geprüft oder gelesen.
#[test]
fn kj_8_4_und_8_6_ohne_eintraege_oder_regel_unveraendert() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let mut erste = Vec::new();
    for (regel, eintrag) in [(false, false), (true, false), (false, true), (true, true)] {
        let a = Zugaufbau::neu(server.port, true);
        if regel {
            memory_erlauben(&a);
        }
        if eintrag {
            regel_eintragen(&a, "Naming", "GEHEIM", "src/a.c");
        }
        server.aendern(|sk| sk.folge = vec![memory_aufruf("w1"), text("Done.")].into());
        let ab = chat_anfragen(&server).len();
        zug(&a);
        let anfragen = chat_anfragen(&server)[ab..].to_vec();
        assert_eq!(anfragen.len(), 2);
        // Ordner und Uhrzeit sind je Zug andere: Zwischen zwei Zügen kann die Minute wechseln.
        let ohne_ort_und_zeit = |v: &Value| {
            ohne_uhrzeit(&v.to_string().replace(
                &json!(pfad(&a.wurzel)).to_string().replace('"', ""),
                "WURZEL",
            ))
        };
        let anfrage = ohne_ort_und_zeit(&anfragen[0]);
        if regel && eintrag {
            assert!(anfrage.contains(MEMORY_VOLL));
            assert_eq!(index(&anfragen[0]).len(), 1);
            continue;
        }
        assert!(!anfrage.contains(MEMORY_VOLL), "{regel} {eintrag}");
        assert_eq!(schichten(&anfragen[0]), Vec::<String>::new());
        let r = antworten(&anfragen[1]);
        assert!(
            r[0].contains("was not available in this request"),
            "{regel} {eintrag}: {r:?}"
        );
        assert!(!anfragen[1].to_string().contains("GEHEIM"));
        assert_eq!(entscheidungen(&a, NAME, "read"), Vec::<Value>::new());
        assert_eq!(entscheidungen(&a, MEMORY_VOLL, "mcp"), Vec::<Value>::new());
        erste.push(anfrage);
    }
    assert_eq!(erste.len(), 3);
    assert_eq!(erste[0], erste[1], "Regel ohne Einträge");
    assert_eq!(erste[0], erste[2], "Einträge ohne Regel");
}

// ---------------------------------------------------------------------------------------------
// KJ-8.7

/// KJ-8.7: Menschen vor dem System, je neueste zuerst, höchstens 8 Einträge; ein ungültiger zählt
/// nicht mit.
#[test]
fn kj_8_7_reihenfolge_und_hoechstzahl() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(
        server.port,
        plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]),
        Some((8, 3_600_000)),
    );
    memory_erlauben(&x.a);
    server.aendern(|sk| {
        sk.folge = vec![relativ("include/c.h", "int c(void);\n"), text("Done.")].into()
    });
    assert_eq!(x.schritt()["wissen"]["id"], "w1");
    let muster = eintraege(&x.a)[0]["eintrag"].clone();
    for nr in 2..=6 {
        direkt_eintragen(
            &x.a,
            nr,
            &muster,
            &format!("System {nr}"),
            &format!("Text {nr}"),
            &Value::Null,
        );
    }
    for nr in 7..=11 {
        assert_eq!(
            regel_eintragen(&x.a, &format!("Rule {nr}"), "Text", ""),
            format!("w{nr}")
        );
    }
    wissen_ok(&x.a, "zurueckziehen", &["--id", "w10", "--von", "bob"]);

    let ab = chat_anfragen(&server).len();
    server.aendern(|sk| sk.folge = vec![text("Done.")].into());
    zug(&x.a);
    let titel: Vec<String> = index(&chat_anfragen(&server)[ab])
        .iter()
        .map(|z| {
            let mut t = z.splitn(4, ' ');
            let (id, quelle) = (t.next().expect("id"), t.next().expect("quelle"));
            format!("{id} {quelle} {}", t.nth(1).expect("titel"))
        })
        .collect();
    assert_eq!(
        titel,
        [
            "w11 human Rule 11 (not bound to files)",
            "w9 human Rule 9 (not bound to files)",
            "w8 human Rule 8 (not bound to files)",
            "w7 human Rule 7 (not bound to files)",
            "w6 proxy System 6",
            "w5 proxy System 5",
            "w4 proxy System 4",
            "w3 proxy System 3",
        ]
    );
    // eine Datei für alle vier Einträge: eine Entscheidung
    let t1: Vec<Value> = entscheidungen(&x.a, NAME, "read")
        .into_iter()
        .filter(|p| p["action"]["task_id"] == "t1")
        .collect();
    assert_eq!(t1.len(), 1, "{t1:?}");
}

/// KJ-8.7: Je Schicht prüft die Bridge höchstens 64 weitere Dateien; Einträge darüber erscheinen
/// nicht, spätere ohne neue Dateien schon.
#[test]
fn kj_8_7_hoechstens_64_dateien() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, vec![text("Done.")])));
    let a = Zugaufbau::neu(server.port, true);
    memory_erlauben(&a);
    let doku = a.proj.join("doku");
    std::fs::create_dir_all(&doku).expect("doku");
    let namen: Vec<String> = (0..96).map(|i| format!("doku/n{i:02}.txt")).collect();
    for (i, n) in namen.iter().enumerate() {
        std::fs::write(a.proj.join(n), format!("{i}\n")).expect("datei");
    }
    // w1 ohne Dateien, w2 mit bekannter Datei, dann dreimal 32 Dateien
    regel_eintragen(&a, "Unbound", "Text", "");
    regel_eintragen(&a, "Same file", "Text", &namen[95]);
    for k in 0..3 {
        regel_eintragen(
            &a,
            &format!("Block {k}"),
            "Text",
            &namen[k * 32..(k + 1) * 32].join(","),
        );
    }
    zug(&a);
    let ids: Vec<String> = index(&chat_anfragen(&server)[0])
        .iter()
        .map(|z| z.split(' ').next().expect("id").to_owned())
        .collect();
    // w5 und w4 brauchen 64 Dateien; w3 passt nicht mehr; w2 nennt eine schon geprüfte
    assert_eq!(ids, ["w5", "w4", "w2", "w1"]);
    assert_eq!(entscheidungen(&a, NAME, "read").len(), 64);
}

// ---------------------------------------------------------------------------------------------
// KJ-8.8

/// KJ-8.8: Der PLAN-Zug sieht Index und Werkzeug und kann einen Eintrag lesen.
#[test]
fn kj_8_8_im_plan_zug() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![memory_aufruf("w1"), text("Done.")],
    )));
    let a = Zugaufbau::neu(server.port, true);
    memory_erlauben(&a);
    regel_eintragen(&a, "Rule for plans", "Plan small steps.", "src/a.c");
    a.tm(|tm| {
        tm.create(
            "wf",
            "Workflow",
            None,
            &[],
            &proxy_tasks::Principal::User("alice".into()),
        )
        .expect("wf")
    });
    let sitzung = a.starten("wf", &a.proj);
    let (code, out, err) = rufen(&[
        "planen",
        "--db",
        &a.db,
        "--task",
        "wf",
        "--session",
        &sitzung,
        "--arbeitsordner",
        &pfad(&a.proj),
        "--regeln",
        &a.regeln,
        "--profile",
        &a.profile,
        "--auftrag",
        "Add c.",
        "--max-schritte",
        "4",
    ]);
    assert_eq!(a.zustand("wf"), TaskState::Planning, "{code} {err}\n{out}");
    let anfragen = chat_anfragen(&server);
    assert!(werkzeugnamen(&anfragen[0]).iter().any(|w| w == MEMORY_VOLL));
    let zeilen = index(&anfragen[0]);
    assert!(
        zeilen.len() == 1 && zeilen[0].ends_with(" Rule for plans"),
        "{zeilen:?}"
    );
    let r = antworten(&anfragen[1]);
    assert!(r[0].contains("|   Plan small steps."), "{r:?}");
}

/// KJ-8.8: Nach einer Verdichtung steht der Index wieder in der Schicht, mit der Lage von jetzt:
/// Der Eintrag zu der Datei, die das Modell gerade geändert hat, fehlt, der andere bleibt.
#[test]
fn kj_8_8_nach_einer_verdichtung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    memory_erlauben(&a);
    regel_eintragen(&a, "About a", "Text a", "src/a.c");
    regel_eintragen(&a, "About b", "Text b", "src/b.c");
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(
                &a.proj.join("src").join("a.c"),
                "int a(void){return 2;}\n",
                UEBER,
            ),
            text(ZUSAMMENFASSUNG),
            memory_aufruf("w1"),
            text("Done."),
        ]
        .into()
    });
    zug(&a);
    let anfragen = chat_anfragen(&server);
    assert_eq!(anfragen.len(), 4, "{anfragen:#?}");
    let ids = |v: &Value| -> Vec<String> {
        index(v)
            .iter()
            .map(|z| z.split(' ').next().expect("id").to_owned())
            .collect()
    };
    assert_eq!(ids(&anfragen[0]), ["w2", "w1"]);
    assert_eq!(schichten(&anfragen[2]).len(), 1, "genau eine Schicht");
    assert_eq!(ids(&anfragen[2]), ["w2"]);
    let r = antworten(&anfragen[3]);
    assert!(
        r.last()
            .is_some_and(|t| t.contains("entry w1 is outdated: src/a.c")),
        "{r:?}"
    );
    let k = a.ereignisse(EREIGNIS_KONTEXT);
    let wissen: Vec<&Value> = k.iter().map(|p| &p["wissen"]).collect();
    assert_eq!(wissen, [&json!(["w2", "w1"]), &json!(["w2"])]);
}

/// KJ-8.8 bei K = 2: In einem Strang gilt der Eintrag des Hauptordners; geprüft wird die Datei der
/// Kopie, entschieden über ihren Pfad im Hauptordner.
#[test]
fn kj_8_8_in_straengen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2)));
    let mut plan = plan_mit(vec![
        schritt_json("s1", "Declare c", "include/c.h", &[]),
        schritt_json("s2", "Change b", "src/b.c", &[]),
    ]);
    plan["parallel"] = json!(2);
    let x = Ablauf::neu_mit_profil(
        server.port,
        plan,
        Some((8, 3_600_000)),
        Some(profiltext(server.port, 2, true)),
    );
    memory_erlauben(&x.a);
    regel_eintragen(&x.a, "About b", "Text b", "src/b.c");
    let marke = |s: &str| format!("(step task wf.schritt-{s})");
    server.aendern(|sk| {
        sk.je = vec![
            (
                marke("s1"),
                vec![
                    memory_aufruf("w1"),
                    relativ("include/c.h", "int c(void);\n"),
                    text("Done."),
                ]
                .into(),
            ),
            (
                marke("s2"),
                vec![
                    relativ("src/b.c", "int b(void){return 3;}\n"),
                    memory_aufruf("w1"),
                    text("Done."),
                ]
                .into(),
            ),
        ]
    });
    x.schritt();
    let anfragen = chat_anfragen(&server);
    let von = |s: &str| -> Vec<Value> {
        anfragen
            .iter()
            .filter(|a| a.to_string().contains(&marke(s)))
            .cloned()
            .collect()
    };
    for s in ["s1", "s2"] {
        let erste = &von(s)[0];
        assert_eq!(index(erste).len(), 1, "{s}: {erste}");
        assert!(werkzeugnamen(erste).iter().any(|w| w == MEMORY_VOLL), "{s}");
    }
    // s1 hat b.c nicht geändert, s2 in seiner Kopie schon
    let r = antworten(&von("s1")[1]);
    assert!(r[0].contains("|   Text b"), "{r:?}");
    let r = antworten(&von("s2")[2]);
    assert!(r[1].contains("entry w1 is outdated: src/b.c"), "{r:?}");
    let haupt = pfad(&x.a.proj.join("src").join("b.c"));
    for p in entscheidungen(&x.a, MEMORY_VOLL, "read") {
        assert_eq!(p["action"]["path"], haupt.as_str(), "{p}");
        assert!(p["goose"]["strang_pfad"].is_string(), "{p}");
    }
}
