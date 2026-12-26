//! AP 4, Schritt 6 (MA-07 und MA-08 im Bericht): Nichts Ungeprüftes sieht fertig aus. Über
//! `proxy-goose auftrag` und `bericht` mit Testbroker und Skript-Server (**kein Modell**).
//!
//! - Ein Schreibaufruf, der am Ende nur als Text dasteht, macht aus „fertig und geprüft“ ein „nicht
//!   geprüft“; ein Leseaufruf wird genannt und ändert das Ergebnis nicht.
//! - Hält der Proxy einen Schritt an, weil derselbe Aufruf immer gleich scheitert, sagt es der Ablauf
//!   und der Bericht, bis es weitergeht.
//! - Ohne Prüfplan und nach einem Abbruch steht jede geänderte Datei mit Namen da, auch die, bei der
//!   offen ist, ob sie noch geschrieben wurde.

mod gemeinsam;

use gemeinsam::auftraghilfe::{plan_einreichen, Tippt, Werkstatt};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{laufzeit, pfad, rufen, skript, text, ALIAS};
use proxy_goose_bridge::aenderungen::EREIGNIS_GEAENDERT;
use proxy_goose_bridge::zug::EREIGNIS_ZUG;
use proxy_tasks::{Principal, TaskManager, TaskState};
use serde_json::{json, Value};
use Tippt::{Ja, Zeile};

const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const MAL_H: &str = "int mal(int a, int b);\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";

const ALLES_JA: [(&str, Tippt); 4] = [
    ("Beschreiben Sie den Auftrag", Zeile("Add mal().")),
    ("> ", Zeile("ENDE")),
    ("Arbeitsplan, Version 1", Ja),
    ("Prüfplan für", Ja),
];

fn server(rt: &tokio::runtime::Runtime) -> Skriptserver {
    rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())))
}

fn plan() -> Vec<Chat> {
    vec![
        plan_einreichen("rechner-1", "Add mal()", &[("s1", "Implement mal")]),
        text("Plan submitted."),
    ]
}

fn umsetzung(w: &Werkstatt) -> Vec<Chat> {
    vec![
        w.w("src/mal.h", MAL_H),
        w.w("src/mal.c", MAL_C),
        w.w("tests/test_mal.c", TEST_C),
    ]
}

/// Das Modell schreibt den Aufruf `werkzeug` dreimal nur als Text: zwei Bitten, dann ist Schluss.
fn als_text(werkzeug: &str) -> Vec<Chat> {
    let t = format!(
        "One more file.\n\n<function={werkzeug}>\n<parameter=path>\nsrc/geheim.c\n</parameter>\n\
         </function>\n</tool_call>"
    );
    vec![text(&t); 3]
}

#[test]
fn schreibaufruf_als_text_ist_nicht_geprueft() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    for (werkzeug, code, ergebnis) in [
        ("write", 3, "Ergebnis: nicht geprüft"),
        ("developer__edit", 3, "Ergebnis: nicht geprüft"),
        ("tree", 0, "Ergebnis: fertig und geprüft"),
    ] {
        let w = Werkstatt::neu(s.port);
        let mut chats = plan();
        chats.extend(umsetzung(&w));
        chats.extend(als_text(werkzeug));
        s.aendern(|k| k.folge = chats.into());
        let (c, bericht, gespraech) = w.auftrag(&ALLES_JA);
        assert_eq!(w.zustand("rechner-1"), TaskState::Completed, "{gespraech}");
        assert_eq!(c, code, "{werkzeug}: {bericht}");
        for teil in [
            ergebnis,
            &format!(
                "- Das Modell schrieb zuletzt einen Werkzeugaufruf nur als Text ({werkzeug}). Er \
                 wurde nicht ausgeführt."
            ),
        ] {
            assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
        }
        assert_eq!(
            bericht.contains("ein Schritt endete mit einem Schreibaufruf"),
            code == 3
        );
        assert!(!bericht.contains("geheim"), "{bericht}");
    }
}

#[test]
fn gleicher_fehler_haelt_an_und_steht_da() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let edit = Chat {
        werkzeug: Some((
            "edit".into(),
            json!({ "path": pfad(&w.proj.join("src").join("beispiel.c")),
                    "before": "das steht nicht darin", "after": "x" }),
        )),
        ..Chat::default()
    };
    let mut chats = plan();
    chats.push(w.w("src/mal.h", MAL_H));
    chats.extend(vec![edit; 5]);
    s.aendern(|k| k.folge = chats.into());
    let satz =
        "Das Modell machte denselben Aufruf (edit) 5-mal und bekam jedes Mal denselben Fehler. \
                Deshalb hielt der Proxy den Schritt an.";
    let mut f = ALLES_JA.to_vec();
    f.push((satz, Zeile("pause")));
    let (code, bericht, _) = w.auftrag(&f);
    assert_eq!(code, 3);
    for teil in [
        "Ergebnis: unterbrochen",
        satz,
        "Der jetzige Stand der Dateien src/mal.h: Es gab noch keinen Prüflauf.",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
    // Geht es weiter, ist der Grund erledigt
    let mut chats = umsetzung(&w);
    chats.push(text("Done."));
    s.aendern(|k| k.folge = chats.into());
    let (code, bericht, _) = w.auftrag(&[(satz, Zeile("weiter"))]);
    assert_eq!(code, 0, "{bericht}");
    assert!(!bericht.contains(satz), "{bericht}");
}

fn zug(tm: &mut TaskManager, phase: &str) {
    let p = json!({ "phase": phase, "session_id": "s" });
    tm.record_goose("alt-1", EREIGNIS_ZUG, p, &Principal::System)
        .expect("zug");
}

fn entscheidung(tm: &mut TaskManager, id: &str, kategorie: &str, pfad: Value, wirkung: &str) {
    let p = json!({
        "action": { "category": kategorie, "path": pfad },
        "decision": { "effect": wirkung, "reason": "", "matched_rules": [] },
        "goose": { "session_id": "s", "tool_request_id": id, "werkzeug": "write" },
    });
    tm.record_policy(Some("alt-1"), p, &Principal::System)
        .expect("entscheidung");
}

fn geaendert(tm: &mut TaskManager, id: &str, datei: &str, neu: Value) {
    let p = json!({ "datei": datei, "werkzeug": "write", "neu": neu,
                    "goose": { "session_id": "s", "tool_request_id": id } });
    tm.record_goose("alt-1", EREIGNIS_GEAENDERT, p, &Principal::System)
        .expect("geaendert");
}

/// Ein Task ohne Projekt und ohne Prüfplan, wie ihn einzelne Befehle anlegen. Der letzte Zug bricht
/// ab, nachdem zwei Schreibaufrufe erlaubt waren; bei einem steht der Ausgang im Protokoll.
#[test]
fn ohne_pruefplan_und_nach_abbruch() {
    let w = Werkstatt::leer(1);
    let (code, _, err) = rufen(&["store", "anlegen", "--db", &pfad(&w.db)]);
    assert_eq!(code, 0, "{err}");
    let bericht = || {
        let (code, out, err) = rufen(&["bericht", "--db", &pfad(&w.db), "--task", "alt-1"]);
        assert_eq!(code, 0, "{err}");
        out
    };
    w.tm(|tm| {
        tm.create("alt-1", "Alt", None, &[], &Principal::System)
            .expect("task");
        zug(tm, "beginn");
        // Wer nicht schreiben durfte, hat nicht geschrieben
        entscheidung(tm, "a", "write", json!("/p/verboten.c"), "deny");
        entscheidung(tm, "b", "write", json!("/p/fertig.c"), "allow");
        geaendert(tm, "b", "fertig.c", json!(true));
        geaendert(tm, "b2", "alt.c", json!(false));
        geaendert(tm, "b3", "unbekannt.c", Value::Null);
        entscheidung(tm, "c", "write", json!("/p/offen.c"), "allow");
        // zwei Entscheidungen zu einem Aufruf: Eine Ablehnung genügt, in jeder Reihenfolge
        entscheidung(tm, "d", "mcp", Value::Null, "deny");
        entscheidung(tm, "d", "write", json!("/p/werkzeug_zu.c"), "allow");
        entscheidung(tm, "e", "read", json!("/p/gelesen.c"), "allow");
    });
    let b = bericht();
    for teil in [
        "- fertig.c (neu)\n",
        "- alt.c\n",
        "- unbekannt.c\n",
        "Es gibt keinen Prüfplan. Nicht gebaut und nicht getestet: alt.c, fertig.c, unbekannt.c.",
        "Vielleicht noch geändert, ohne dass es im Protokoll steht: /p/offen.c.",
        "## Einsicht",
        "Zu diesem Auftrag gibt es keine Messdaten.",
        "Ausführlicher Bericht: noch keiner.",
    ] {
        assert!(b.contains(teil), "{teil:?} fehlt in: {b}");
    }
    for d in ["verboten.c", "werkzeug_zu.c", "gelesen.c"] {
        assert!(!b.contains(d), "{d} steht in: {b}");
    }
    // Endet ein späterer Zug ordentlich, ist nichts mehr offen
    w.tm(|tm| {
        zug(tm, "beginn");
        geaendert(tm, "c", "offen.c", json!(true));
        zug(tm, "ende");
    });
    let b = bericht();
    assert!(!b.contains("Vielleicht noch geändert"), "{b}");
    assert!(b.contains("- offen.c (neu)\n"), "{b}");
}
