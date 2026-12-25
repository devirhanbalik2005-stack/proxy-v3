//! AP 4.K-e, E-V1, E-V4 und E-V5 (Plan `ap4/AP4_4K_E_IMPLEMENTIERUNGSPLAN.md`, ADR-031) in ganzen
//! Zügen mit Goose (`proxy-goose zug`, `schritt`, `planen` im Prozess): die ursprünglichen
//! Nachrichten nach einer echten Verdichtung von Goose. Skript-Server (**kein Modell**, keine
//! Aussage über die Wirkung auf ein Modell), Testbroker. Die Lagen ohne Goose stehen in
//! `tests/originale.rs`.
//!
//! O1 ID, Notiz und Ereignis je Zugart; O3 eine Verdichtung nach jeder Art von Hinweis; O4 von Goose
//! schon neu gestellt; O5 drei Nachrichten; O6 drei Verdichtungen; O9 Schritt nach Unterbrechung;
//! O11 parallele Stränge; O12 Rückfall von Goose; G1 bis G4 zu lange Nachrichten; E2 veränderter
//! Text.

mod gemeinsam;

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, Ablauf};
use gemeinsam::originalhilfe::{gespraech, nach_zusammenfassung, stellen, textzeilen};
use gemeinsam::schichthilfe::aufbau;
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, laufzeit, pfad, profiltext, rufen, schreibaufruf, skript, text,
    ALIAS, KONTEXT, MODELL, UEBER, ZUSAMMENFASSUNG,
};
use proxy_context::{BEGINN, ENDE};
use proxy_goose_bridge::kontext::{EREIGNIS_VERDICHTUNG, NAME};
use proxy_goose_bridge::originale::{EREIGNIS_ORIGINALE, NOTIZ_ORIGINAL};
use proxy_goose_bridge::zug::EREIGNIS_ZUG;
use proxy_goose_bridge::{aenderungen, hinweis, textaufruf};
use proxy_tasks::TaskState;
use serde_json::{json, Value};

const AUFTRAG: &str = "Build the library and finish.";
const SCHICHT: &str = "<SCHICHT>";

fn ueber(c: Chat) -> Chat {
    Chat {
        eingabe_tokens: UEBER,
        ..c
    }
}

fn aufruf(name: &str, argumente: Value) -> Chat {
    Chat {
        werkzeug: Some((name.to_owned(), argumente)),
        ..Chat::default()
    }
}

/// `zug` mit eigener Nachricht, ohne Broker; Exit-Code, Ausgabe, Fehler.
fn zug_mit(a: &Zugaufbau, nachricht: &str) -> (i32, String, String) {
    let ordner = pfad(&a.proj);
    let mut args = a.zug_args("t1", &a.session, &ordner);
    let i = args.iter().position(|x| *x == AUFTRAG).expect("Auftrag");
    args[i] = nachricht;
    rufen(&args)
}

fn zug_ok(a: &Zugaufbau, server: &Skriptserver, nachricht: &str, folge: Vec<Chat>) {
    server.aendern(|sk| sk.folge = folge.into());
    let (code, out, err) = zug_mit(a, nachricht);
    assert_eq!(code, 0, "{err}\n{out}");
}

/// Was das Modell nach der letzten Zusammenfassung sieht (gespeichertes Gespräch), Schichten als
/// [`SCHICHT`].
fn sichtbar(a: &Zugaufbau, sitzung: &str) -> Vec<String> {
    nach_zusammenfassung(&gespraech(&a.goose_wurzel(), sitzung))
        .into_iter()
        .map(|t| {
            if t.starts_with(BEGINN) && t.ends_with(ENDE) {
                SCHICHT.to_owned()
            } else {
                t
            }
        })
        .collect()
}

/// Die Anfrage nach der letzten Verdichtung.
fn nach_verdichtung(server: &Skriptserver) -> Value {
    let anfragen = chat_anfragen(server);
    let i = anfragen
        .iter()
        .rposition(|x| {
            x["messages"]
                .to_string()
                .contains("This conversation is being compacted")
        })
        .expect("Verdichtung");
    anfragen[i + 1].clone()
}

/// O1: ID, Notiz und Ereignisfeld stimmen überein, je Art des Zuges; die Notiz übersteht Speichern
/// und Neuladen und steht nie in einer Anfrage.
fn o1(a: &Zugaufbau, server: &Skriptserver, art: &str) {
    let e = a
        .ereignisse(EREIGNIS_ZUG)
        .into_iter()
        .rfind(|e| e["phase"] == "beginn")
        .expect("Beginn");
    let n = &e["nachricht"];
    assert_eq!((&e["zugart"], &n["art"]), (&json!(art), &json!(art)), "{e}");
    let sitzung = e["session_id"].as_str().expect("Sitzung");
    let m = gespraech(&a.goose_wurzel(), sitzung)
        .into_iter()
        .find(|m| m.id.as_deref() == n["id"].as_str())
        .expect("Nachricht mit der ID aus dem Ereignis");
    assert!(m.is_user_visible());
    assert_eq!(
        m.metadata.operation_note(NAME, NOTIZ_ORIGINAL),
        Some(&json!({ "art": art, "sha256": n["sha256"] }))
    );
    let t = m.as_concat_text();
    assert_eq!(n["zeichen"], t.chars().count());
    assert_eq!(
        n["sha256"],
        proxy_sandbox::protokoll::Sha256Hex::von_bytes(t.as_bytes()).as_str()
    );
    assert!(!e.to_string().contains(&t), "kein Inhalt im Ereignis");
    for x in chat_anfragen(server) {
        assert!(!x.to_string().contains(n["sha256"].as_str().expect("sha")));
    }
}

#[test]
fn o1_ausfuehrung_und_plan() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    zug_ok(&a, &server, AUFTRAG, vec![text("Done.")]);
    o1(&a, &server, "ausfuehrung");

    a.tm(|tm| {
        tm.create(
            "wf",
            "Workflow",
            None,
            &[],
            &gemeinsam::pruefaufbau::mensch(),
        )
        .expect("wf")
    });
    let sitzung = a.starten("wf", &a.proj);
    let ordner = pfad(&a.proj);
    let mut args = a.zug_args("wf", &sitzung, &ordner);
    args[0] = "planen";
    server.aendern(|sk| sk.folge = vec![text("No plan.")].into());
    rufen(&args);
    o1(&a, &server, "plan");
}

// ---------------------------------------------------------------------------------------------
// O3 bis O6: Verdichtungen im Ausführungszug

/// Ein Zug, in dem Goose nach einem Hinweis des Proxy verdichtet: `erste` löst den Hinweis aus,
/// die nächste Antwort hat zu viele Tokens. Der Hinweis beginnt mit `praefix`.
fn verdichtung_nach(praefix: &str, erste: Chat) {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let mut r = std::fs::read_to_string(&a.regeln).expect("regeln");
    r.push_str(
        "\n[[rule]]\nid = \"werkzeug-edit\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"edit\"]\n",
    );
    std::fs::write(&a.regeln, r).expect("regeln");
    zug_ok(
        &a,
        &server,
        AUFTRAG,
        vec![
            erste,
            ueber(schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                0,
            )),
            text(ZUSAMMENFASSUNG),
            text("Done."),
        ],
    );
    let s = sichtbar(&a, &a.session);
    assert_eq!(s.len(), 3, "{praefix}: {s:#?}");
    assert_eq!(s[0], AUFTRAG, "{praefix}");
    assert!(s[1].starts_with(praefix), "{praefix}: {}", s[1]);
    assert_eq!(s[2], SCHICHT, "{praefix}");
    // Dieselbe Reihenfolge in der Anfrage an das Modell, der Auftrag genau einmal
    let zeilen = textzeilen(&nach_verdichtung(&server));
    let auftrag = stellen(&zeilen, |z| z == AUFTRAG);
    let hinweis = stellen(&zeilen, |z| z.starts_with(praefix));
    let schicht = stellen(&zeilen, |z| z == BEGINN);
    assert_eq!(auftrag.len(), 1, "{zeilen:#?}");
    assert!(auftrag[0] < hinweis[0] && hinweis[0] < schicht[0]);
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0]["status"], "vollstaendig");
    assert_eq!(
        [&e[0]["erwartet"], &e[0]["von_goose"], &e[0]["eingefuegt"]],
        [1, 0, 1]
    );
    assert_eq!(
        e[0]["nachricht"],
        a.ereignisse(EREIGNIS_VERDICHTUNG)[0]["nachricht"]
    );
}

#[test]
fn o3_nach_hinweis_auf_gesperrtes_werkzeug() {
    verdichtung_nach(
        hinweis::PRAEFIX,
        aufruf("shell", json!({ "command": "ls" })),
    );
}

#[test]
fn o3_nach_hilfe_zu_edit() {
    verdichtung_nach(
        aenderungen::PRAEFIX,
        aufruf(
            "edit",
            json!({ "path": "src/a.c", "before": " int a(void){return 1;}",
                    "after": "int a(void){return 5;}" }),
        ),
    );
}

#[test]
fn o3_nach_aufruf_als_text() {
    verdichtung_nach(
        textaufruf::PRAEFIX,
        text("<tool_call>\n{\"name\": \"tree\"}\n</tool_call>"),
    );
}

/// Goose stellt die Kontextnachricht zu Zugbeginn neu. Die fünfte Art, die Meldung des Stop-Gate
/// nach einem fehlgeschlagenen Bau, prüft `kontext.rs` (KF-4.1).
#[test]
fn o3_nach_kontextnachricht() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let c = a.proj.join("src").join("c.c");
    zug_ok(
        &a,
        &server,
        AUFTRAG,
        vec![
            schreibaufruf(&c, "int c(void){return 3;}\n", 42),
            ueber(text("Written.")),
        ],
    );
    // Der zweite Zug beginnt mit einer Schicht; Goose verdichtet vor der ersten Antwort
    zug_ok(
        &a,
        &server,
        "Weiter.",
        vec![text(ZUSAMMENFASSUNG), text("Done.")],
    );
    assert_eq!(sichtbar(&a, &a.session), [AUFTRAG, "Weiter.", SCHICHT]);
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 1);
    assert_eq!([&e[0]["erwartet"], &e[0]["eingefuegt"]], [2, 2]);
}

/// O4 und O5: Goose stellt die Nachricht des Menschen selbst neu. Allein wird sie übernommen, in
/// einer Sitzung mit drei Nachrichten (zwei davon gleich) stehen danach alle drei da.
#[test]
fn o4_und_o5_nachricht_selbst_neu_gestellt() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    zug_ok(
        &a,
        &server,
        AUFTRAG,
        vec![ueber(bauaufruf()), text(ZUSAMMENFASSUNG), text("Done.")],
    );
    assert_eq!(sichtbar(&a, &a.session), [AUFTRAG]);
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(
        [&e[0]["erwartet"], &e[0]["von_goose"], &e[0]["eingefuegt"]],
        [1, 1, 0]
    );
    assert_eq!(e[0]["originale"][0]["herkunft"], "goose");

    zug_ok(&a, &server, "weiter", vec![text("Done.")]);
    zug_ok(
        &a,
        &server,
        "weiter",
        vec![
            ueber(schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                0,
            )),
            text(ZUSAMMENFASSUNG),
            text("Done."),
        ],
    );
    assert_eq!(
        sichtbar(&a, &a.session),
        [AUFTRAG, "weiter", "weiter", SCHICHT]
    );
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 2, "je Verdichtung eines");
    assert_eq!(
        [
            &e[1]["erwartet"],
            &e[1]["von_goose"],
            &e[1]["eingefuegt"],
            &e[1]["von_goose_ersetzt"],
            &e[1]["verdichtung_nr"]
        ],
        [3, 0, 3, 1, 2]
    );
}

/// O6: drei Verdichtungen in einem Zug; jedes Mal aus dem Original, nie aus einer Kopie.
#[test]
fn o6_drei_verdichtungen() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let mut folge = Vec::new();
    for i in 1..=3 {
        folge.push(ueber(schreibaufruf(
            &a.proj.join("src").join(format!("n{i}.c")),
            &format!("int n{i}(void){{return {i};}}\n"),
            0,
        )));
        folge.push(text(
            &ZUSAMMENFASSUNG.replace("build passed", &format!("step {i}")),
        ));
    }
    folge.push(text("Done."));
    zug_ok(&a, &server, AUFTRAG, folge);
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 3, "{e:?}");
    let beginn = a.ereignisse(EREIGNIS_ZUG)[0]["nachricht"].clone();
    for (i, e) in e.iter().enumerate() {
        assert_eq!(e["verdichtung_nr"], i + 1);
        assert_eq!(e["status"], "vollstaendig");
        assert_eq!(e["originale"].as_array().expect("liste").len(), 1);
        assert_eq!(e["originale"][0]["id"], beginn["id"]);
        assert_eq!(e["originale"][0]["sha256"], beginn["sha256"]);
    }
    // Jede Anfrage enthält den Auftrag genau einmal
    for x in chat_anfragen(&server) {
        let z = textzeilen(&x);
        assert_eq!(stellen(&z, |z| z == AUFTRAG).len(), 1, "{z:#?}");
    }
    assert_eq!(sichtbar(&a, &a.session), [AUFTRAG, SCHICHT]);
}

// ---------------------------------------------------------------------------------------------
// O9, O11: Schritte

fn mit_kontext(port: u16, slots: u32, kontext: u64) -> String {
    profiltext(port, slots, true).replace(
        &format!("kontext = {KONTEXT}"),
        &format!("kontext = {kontext}"),
    )
}

/// O9 und O1 (Schritt): Ein Schritt wird unterbrochen (Grenze der Schritte) und in derselben Sitzung
/// fortgesetzt; dann verdichtet Goose. Nur die Nachricht des laufenden Zuges steht wieder da.
#[test]
fn o9_schritt_nach_unterbrechung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let plan = plan_mit(vec![schritt_json("s1", "Implement c", "src/c.c", &[])]);
    let x = Ablauf::neu(server.port, plan, Some((4, 3_600_000)));
    let c = x.a.proj.join("src").join("c.c");
    server.aendern(|sk| sk.folge = vec![bauaufruf(), bauaufruf()].into());
    let (_, out, err) = x.schritt_mit("1");
    assert_eq!(
        x.zustand("wf.schritt-s1"),
        TaskState::Running,
        "{err}\n{out}"
    );
    o1(&x.a, &server, "schritt");
    server.aendern(|sk| {
        sk.folge = vec![
            ueber(schreibaufruf(&c, "int c(void){return 3;}\n", 0)),
            text(ZUSAMMENFASSUNG),
            text("Done."),
        ]
        .into();
    });
    x.schritt();
    let zuege: Vec<Value> =
        x.a.ereignisse(EREIGNIS_ZUG)
            .into_iter()
            .filter(|e| e["phase"] == "beginn")
            .collect();
    assert_eq!(zuege.len(), 2);
    assert_eq!(zuege[0]["session_id"], zuege[1]["session_id"]);
    let e = x.a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0]["erwartet"], 1);
    assert_eq!(e[0]["originale"][0]["id"], zuege[1]["nachricht"]["id"]);
    let s = sichtbar(&x.a, zuege[1]["session_id"].as_str().expect("Sitzung"));
    let marken: Vec<&String> = s
        .iter()
        .filter(|t| t.contains("(step task wf.schritt-s1)"))
        .collect();
    assert_eq!(marken.len(), 1, "{s:#?}");
    assert_eq!(s[0], *marken[0], "die Schrittnachricht steht zuerst");
    // Der Auftrag des Workflow steht wörtlich darin
    assert!(s[0].contains(gemeinsam::ablaufhilfe::AUFTRAG));
}

/// O11: zwei Stränge verdichten gleichzeitig; jeder bekommt nur seine eigene Nachricht zurück.
#[test]
fn o11_parallele_straenge() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    server.aendern(|sk| {
        sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2));
    });
    let mut plan = plan_mit(vec![
        schritt_json("s1", "Implement c", "src/c.c", &[]),
        schritt_json("s2", "Implement d", "src/d.c", &[]),
    ]);
    plan["parallel"] = json!(2);
    let x = Ablauf::neu_mit_profil(
        server.port,
        plan,
        Some((6, 3_600_000)),
        Some(profiltext(server.port, 2, true)),
    );
    let folge = |datei: &str, inhalt: &str| {
        let mut schreiben = aufruf("write", json!({ "path": datei, "content": inhalt }));
        schreiben.eingabe_tokens = UEBER;
        vec![schreiben, text(ZUSAMMENFASSUNG), text("Done.")]
    };
    server.aendern(|sk| {
        sk.je = vec![
            (
                "(step task wf.schritt-s1)".into(),
                folge("src/c.c", "int c(void){return 3;}\n").into(),
            ),
            (
                "(step task wf.schritt-s2)".into(),
                folge("src/d.c", "int d(void){return 4;}\n").into(),
            ),
        ];
    });
    x.schritt();
    let e = x.a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 2, "{e:?}");
    let zuege: Vec<Value> =
        x.a.ereignisse(EREIGNIS_ZUG)
            .into_iter()
            .filter(|e| e["phase"] == "beginn")
            .collect();
    for e in &e {
        assert_eq!(
            (&e["status"], &e["erwartet"]),
            (&json!("vollstaendig"), &json!(1))
        );
        let sitzung = e["session_id"].as_str().expect("Sitzung");
        let eigen = zuege
            .iter()
            .find(|z| z["session_id"] == sitzung)
            .expect("Zug");
        assert_eq!(e["originale"][0]["id"], eigen["nachricht"]["id"]);
        let s = sichtbar(&x.a, sitzung).join("\n");
        assert_eq!(s.matches("(step task wf.schritt-").count(), 1, "{s}");
    }
    assert_ne!(e[0]["session_id"], e[1]["session_id"]);
}

// ---------------------------------------------------------------------------------------------
// O12: Rückfall von Goose

/// O12: Die Antwort auf die Bitte um eine Zusammenfassung ist unbrauchbar (ein Werkzeugaufruf),
/// Goose fasst in einer eigenen Anfrage neu zusammen. Der Auftrag steht trotzdem vollständig da.
#[test]
fn o12_unbrauchbare_zusammenfassung() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    zug_ok(
        &a,
        &server,
        AUFTRAG,
        vec![
            aufruf("shell", json!({ "command": "ls" })),
            ueber(schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                0,
            )),
            bauaufruf(),
            text(ZUSAMMENFASSUNG),
            text("Done."),
        ],
    );
    let s = sichtbar(&a, &a.session);
    assert_eq!(s.len(), 3, "{s:#?}");
    assert_eq!((s[0].as_str(), s[2].as_str()), (AUFTRAG, SCHICHT));
    assert_eq!(a.ereignisse(EREIGNIS_ORIGINALE).len(), 1);
}

/// O12: Der Server meldet, dass der Kontext voll ist (413), vor und nach einer Verdichtung. Goose
/// verdichtet dann sofort noch einmal; der Auftrag steht nach jeder Verdichtung genau einmal da.
#[test]
fn o12_kontext_voll() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let voll = || Chat {
        status: 413,
        ..text("too long")
    };
    zug_ok(
        &a,
        &server,
        AUFTRAG,
        vec![
            schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                42,
            ),
            voll(),
            text(ZUSAMMENFASSUNG),
            voll(),
            text(&ZUSAMMENFASSUNG.replace("build passed", "second")),
            text("Done."),
        ],
    );
    assert_eq!(sichtbar(&a, &a.session), [AUFTRAG, SCHICHT]);
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 2, "{e:?}");
    assert!(e.iter().all(|e| e["status"] == "vollstaendig"));
}

// ---------------------------------------------------------------------------------------------
// G1 bis G4: zu lange Nachrichten

/// Eine Nachricht mit genau `bytes` Bytes.
fn lang(bytes: usize) -> String {
    let mut t = "Build the library. ".to_owned();
    t.push_str(&"x".repeat(bytes - t.len()));
    t
}

/// Der Zug beginnt nicht: Fehler mit Größe und Grenze, keine Anfrage an das Modell, kein
/// `goose.zug`, Zustand gleich, Grund im Ereignis.
fn abgelehnt(a: &Zugaufbau, server: &Skriptserver, nachricht: &str) -> Value {
    let anfragen = chat_anfragen(server).len();
    let zuege = a.ereignisse(EREIGNIS_ZUG).len();
    let nachrichten = gespraech(&a.goose_wurzel(), &a.session);
    let (code, _, err) = zug_mit(a, nachricht);
    assert_eq!(code, 1);
    for t in ["turn not started", "24576 bytes", "larger context"] {
        assert!(err.contains(t), "{t}: {err}");
    }
    assert_eq!(chat_anfragen(server).len(), anfragen);
    assert_eq!(a.ereignisse(EREIGNIS_ZUG).len(), zuege);
    assert_eq!(a.zustand("t1"), TaskState::Running);
    assert_eq!(gespraech(&a.goose_wurzel(), &a.session), nachrichten);
    let e = a.ereignisse(EREIGNIS_ORIGINALE).pop().expect("Ereignis");
    assert_eq!(
        [&e["status"], &e["grund"], &e["anlass"]],
        ["abgelehnt", "zu_gross", "zugbeginn"]
    );
    assert_eq!(e["grenze_tokens"], 8_192);
    assert!(!e.to_string().contains("Build the"), "{e}");
    e
}

/// G1, G2: Genau an der Grenze beginnt der Zug, ein Byte darüber nicht.
#[test]
fn g1_und_g2_grenze() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let e = abgelehnt(&a, &server, &lang(24_577));
    assert_eq!(e["bedarf_tokens"], 8_193);
    zug_ok(&a, &server, &lang(24_576), vec![text("Done.")]);
    assert_eq!(chat_anfragen(&server).len(), 1);
}

/// G4: Nach und nach zu viele Nachrichten in einer Sitzung: Ablehnung, keine stille Kürzung. Eine
/// neue Sitzung für denselben Task ist der genannte Ausweg.
#[test]
fn g4_zu_viele_nachrichten() {
    let _n = nacheinander();
    let (_rt, server, mut a) = aufbau();
    for _ in 0..2 {
        zug_ok(&a, &server, &lang(12_000), vec![text("Done.")]);
    }
    let e = abgelehnt(&a, &server, &lang(577));
    assert_eq!(e["erwartet"], 3);
    assert_eq!(e["bedarf_tokens"], 8_193);
    let (code, _, err) = rufen(&["abmelden", "--db", &a.db, "--session", &a.session]);
    assert_eq!(code, 0, "{err}");
    a.session = a.starten("t1", &a.proj);
    zug_ok(&a, &server, &lang(577), vec![text("Done.")]);
}

/// G3: Ein Planschritt passt nicht in den kleinen Kontext: abgelehnt, der Schritt bleibt offen, kein
/// Prüflauf verbraucht. Mit einem Profil mit größerem Kontext läuft er danach.
#[test]
fn g3_schritt_mit_groesserem_kontext() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let kontext = |k: u64| {
        server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, k, 1)));
    };
    kontext(8_192);
    // 6.200 Bytes Auftrag und die Schrittnachricht darum: mehr als 6.144 Bytes
    let x = Ablauf::neu_mit_auftrag(
        server.port,
        plan_mit(vec![schritt_json("s1", "Implement c", "src/c.c", &[])]),
        Some((4, 3_600_000)),
        Some(mit_kontext(server.port, 1, 8_192)),
        &lang(6_200),
    );
    let err = x.fehler();
    assert!(err.contains("turn not started"), "{err}");
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Running);
    assert!(x.pruef_tasks().is_empty(), "kein Prüflauf verbraucht");
    assert!(chat_anfragen(&server).is_empty());
    let e = x.a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e[0]["grund"], "zu_gross");

    kontext(KONTEXT);
    std::fs::write(&x.a.profile, profiltext(server.port, 1, true)).expect("profil");
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(
                &x.a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                42,
            ),
            text("Done."),
        ]
        .into();
    });
    x.schritt();
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Completed);
}

// ---------------------------------------------------------------------------------------------
// E2: gespeicherter Text verändert

/// E2: Jemand ändert die gespeicherte Nachricht in der Datenbank von Goose. Bei der nächsten
/// Verdichtung endet der Zug mit `hash_abweichung`, ohne Anfrage an das Modell; der Task bleibt offen.
#[test]
fn e2_gespeicherter_text_veraendert() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    zug_ok(&a, &server, AUFTRAG, vec![text("Done.")]);
    let id = a.ereignisse(EREIGNIS_ZUG)[0]["nachricht"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    goose_text_aendern(&a, &id, AUFTRAG, "Delete everything.");
    server.aendern(|sk| {
        sk.folge = vec![
            ueber(schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                0,
            )),
            text(ZUSAMMENFASSUNG),
            text("never requested"),
        ]
        .into();
    });
    let anfragen = chat_anfragen(&server).len();
    let (code, _, err) = zug_mit(&a, "weiter");
    assert_eq!(code, 1);
    assert!(
        err.contains("(hash_abweichung)") && err.contains("the task stays open"),
        "{err}"
    );
    assert_eq!(
        chat_anfragen(&server).len(),
        anfragen + 2,
        "nach der Zusammenfassung keine Anfrage mehr"
    );
    assert_eq!(a.zustand("t1"), TaskState::Running);
    let e = a.ereignisse(EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(
        [&e[0]["status"], &e[0]["grund"]],
        ["abgelehnt", "hash_abweichung"]
    );
}

/// Ersetzt `alt` durch `neu` im gespeicherten Inhalt der Nachricht `id`.
fn goose_text_aendern(a: &Zugaufbau, id: &str, alt: &str, neu: &str) {
    let db = a
        .goose_wurzel()
        .join("data")
        .join("sessions")
        .join("sessions.db");
    let c = rusqlite::Connection::open(&db).expect("Goose-Datenbank");
    let n = c
        .execute(
            "UPDATE messages SET content_json = replace(content_json, ?1, ?2) \
             WHERE message_id = ?3 AND instr(content_json, ?1) > 0",
            [alt, neu, id],
        )
        .expect("UPDATE");
    assert_eq!(n, 1);
}
