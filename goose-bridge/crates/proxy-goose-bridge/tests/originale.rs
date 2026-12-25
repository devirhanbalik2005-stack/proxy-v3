//! AP 4.K-e, E-V1 und E-V5 (Plan `ap4/AP4_4K_E_IMPLEMENTIERUNGSPLAN.md`, ADR-031): die
//! ursprünglichen Nachrichten nach einer Verdichtung, Operation `proxy_kontext` direkt an
//! nachgebauten Gesprächen. **Kein Modell, kein Goose-Zug**; ganze Züge stehen in
//! `tests/originale_zug.rs`. Jede Nachricht geht vor der Operation einmal durch das
//! Speicherformat von Goose (JSON).
//!
//! O2 Unicode, O5 mehrere Nachrichten mit gleichem Text, O6 mehrere Verdichtungen, O7 Abbruch nach
//! jeder Teilwirkung, O8 und O9 frühere Schrittnachrichten, O10 Sitzung ohne Notiz, G1 Grenze,
//! E1 bis E3 Ereignis und Ablehnung, Z4 Auftragstext in der Zusammenfassung.

mod gemeinsam;

use gemeinsam::originalhilfe::{begonnen, nach_zusammenfassung};
use gemeinsam::zughilfe::laufzeit;
use gemeinsam::{aufbau, Aufbau};
use goose::agents::state_machine::{
    ConversationEffect, Emitter, GooseEffect, Operation, OperationResult,
};
use goose::conversation::message::{InferenceMetadata, Message, MessageMetadata};
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_context::{ANFANG, BEGINN, ENDE};
use proxy_goose_bridge::kontext::{KontextOperation, KontextZug, NAME, NOTIZ_SCHICHT};
use proxy_goose_bridge::originale::{
    self, Grund, Kennzeichen, Zugnachricht, EREIGNIS_ORIGINALE, NOTIZ_KOPIE, NOTIZ_ORIGINAL,
};
use proxy_goose_bridge::pruefung::EREIGNIS_TOR;
use proxy_goose_bridge::zug::Zugart;
use proxy_policy::fs::FakeFs;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::Principal;
use serde_json::{json, Value};

const AUFTRAG: &str = "Baue die Bibliothek.\nÄndere nur `src/a.c`.";
const HINWEIS: &str = "[proxy check] The task cannot end yet: the build failed.";
/// Platzhalter für die Kontextnachricht der Bridge.
const SCHICHT: &str = "<SCHICHT>";

// ---------------------------------------------------------------------------------------------
// Aufbau

/// Wie gespeichert und neu geladen.
fn gespeichert(m: &Message) -> Message {
    serde_json::from_value(serde_json::to_value(m).expect("json")).expect("Nachricht")
}

/// Nach einer Verdichtung sieht das Modell keine ältere Nachricht mehr.
fn archiviert(m: Message) -> Message {
    let metadata = m.metadata.clone().with_agent_invisible();
    m.with_metadata(metadata)
}

fn zusammenfassung(id: &str) -> Message {
    Message::user()
        .with_id(id)
        .with_text("# Conversation Summary\n\n## Task\n- direkt")
        .with_metadata(MessageMetadata::agent_only().with_compaction_summary())
}

/// So stellt Goose die letzte Nachricht neu: nur für das Modell, ohne ID des Originals und ohne
/// Notiz.
fn von_goose(id: &str, text: &str) -> Message {
    Message::user().with_id(id).with_text(text).agent_only()
}

fn zugkontext(id: &str) -> Message {
    Message::user()
        .with_id(id)
        .with_text("<turn-context>x</turn-context>")
        .with_metadata(MessageMetadata::agent_only().with_turn_context())
}

fn fruehere_schicht() -> String {
    format!("{BEGINN}\n--- layer dateien sha256=0 ---\n| src/a.c\n{ENDE}")
}

/// Task `t1` mit Sitzung `s1`; die letzte Prüfung schlug fehl, es gibt also etwas für die Schicht.
fn neu() -> Aufbau {
    let auf = aufbau(FakeFs::default());
    auf.bridge
        .mit_ablage(|a| {
            a.tm()
                .record_goose(
                    "t1",
                    EREIGNIS_TOR,
                    json!({ "ergebnis": "FAIL", "diagnosen": ["FAIL: x"] }),
                    &Principal::System,
                )
                .expect("record");
        })
        .expect("ablage");
    auf
}

fn ereignisse(auf: &Aufbau) -> Vec<Value> {
    auf.bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == EREIGNIS_ORIGINALE)
                .map(|e| e.payload_value().expect("payload"))
                .collect()
        })
        .expect("ablage")
}

/// Ein Durchlauf der Operation am gespeicherten Gespräch.
fn einmal(
    op: &KontextOperation<FakeFs>,
    nachrichten: &[Message],
) -> Result<Vec<GooseEffect>, String> {
    laufzeit().block_on(async {
        let conv = Conversation::new_unvalidated(nachrichten.iter().map(gespeichert));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
        let session = Session {
            id: "s1".to_owned(),
            ..Session::default()
        };
        match op.run(&session, &conv, &emit).await {
            Ok(OperationResult::Applied(e)) => Ok(e.effects),
            Ok(_) => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        }
    })
}

/// Speichert eine Wirkung wie Goose (`apply_effects`).
fn anwenden(nachrichten: &mut Vec<Message>, e: GooseEffect) {
    match e {
        GooseEffect::Conversation(ConversationEffect::AppendMessage(m)) => {
            nachrichten.push(m.with_generated_id_if_missing());
        }
        GooseEffect::Conversation(ConversationEffect::SetMessageVisibility {
            message_id,
            user_visible,
            agent_visible,
        }) => {
            let m = nachrichten
                .iter_mut()
                .find(|m| m.id.as_deref() == Some(&message_id))
                .expect("Nachricht");
            m.metadata.user_visible = user_visible;
            m.metadata.agent_visible = agent_visible;
        }
        _ => panic!("unerwartete Wirkung"),
    }
}

/// Wie Goose bis zur nächsten Anfrage an das Modell: nach jeder Wirkung alles von vorn. `abbruch`:
/// der Prozess endet, nachdem so viele einzelne Wirkungen gespeichert sind. Gibt die Zahl der
/// Wirkungen zurück. Jeder Aufruf ist ein neuer Prozess (neue Operation ohne Gedächtnis).
fn durchlaufen(
    auf: &Aufbau,
    nachrichten: &mut Vec<Message>,
    abbruch: Option<usize>,
) -> Result<usize, String> {
    let op = KontextOperation::new(auf.bridge.clone());
    let mut n = 0;
    for _ in 0..5 {
        let effekte = einmal(&op, nachrichten)?;
        if effekte.is_empty() {
            return Ok(n);
        }
        for e in effekte {
            if abbruch == Some(n) {
                return Ok(n);
            }
            anwenden(nachrichten, e);
            n += 1;
        }
    }
    panic!("kein Ende: {:#?}", sichtbar(nachrichten));
}

/// Meldet den Zug mit der Nachricht `z` an (endet mit dem Rückgabewert).
fn zug(auf: &Aufbau, z: &Zugnachricht) -> KontextZug<FakeFs> {
    auf.bridge.kontext_zug("s1", z, 32_768).expect("zug")
}

/// Was das Modell nach der letzten Zusammenfassung sieht, die Schicht als [`SCHICHT`].
fn sichtbar(nachrichten: &[Message]) -> Vec<String> {
    nach_zusammenfassung(nachrichten)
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

/// Ein Gespräch unmittelbar nach einer Verdichtung und was danach für das Modell dastehen muss.
struct Fall {
    name: &'static str,
    zug: Zugnachricht,
    nachrichten: Vec<Message>,
    erwartet: Vec<String>,
}

fn texte(t: &[&str]) -> Vec<String> {
    t.iter().map(|t| (*t).to_owned()).collect()
}

/// Alle Lagen, in denen Goose das Gespräch zurücklassen kann.
fn faelle(auf: &Aufbau) -> Vec<Fall> {
    let b = &auf.bridge;
    let art = Zugart::Ausfuehrung;
    let mut aus = Vec::new();
    let mut fall = |name, zug: &Zugnachricht, nachrichten, erwartet: &[&str]| {
        aus.push(Fall {
            name,
            zug: zug.clone(),
            nachrichten,
            erwartet: texte(erwartet),
        });
    };

    let (z, a) = begonnen(b, art, AUFTRAG);
    let a = archiviert(a);
    fall(
        "Hinweis neu gestellt",
        &z,
        vec![
            a.clone(),
            zusammenfassung("z1"),
            von_goose("g1", HINWEIS),
            zugkontext("tc"),
        ],
        &[AUFTRAG, HINWEIS, SCHICHT],
    );
    fall(
        "Kontextnachricht neu gestellt",
        &z,
        vec![
            a.clone(),
            zusammenfassung("z1"),
            von_goose("g1", &fruehere_schicht()),
        ],
        &[AUFTRAG, SCHICHT],
    );
    fall(
        "Auftrag selbst neu gestellt",
        &z,
        vec![a.clone(), zusammenfassung("z1"), von_goose("g1", AUFTRAG)],
        &[AUFTRAG, SCHICHT],
    );

    // O5: drei Nachrichten eines Menschen, zwei mit gleichem Text
    let (_, w1) = begonnen(b, art, "weiter");
    let (z3, w2) = begonnen(b, art, "weiter");
    let drei = [a.clone(), archiviert(w1), archiviert(w2)];
    fall(
        "drei Nachrichten, die letzte neu gestellt",
        &z3,
        [
            drei.to_vec(),
            vec![zusammenfassung("z1"), von_goose("g1", "weiter")],
        ]
        .concat(),
        &[AUFTRAG, "weiter", "weiter", SCHICHT],
    );
    fall(
        "drei Nachrichten, Hinweis neu gestellt",
        &z3,
        [
            drei.to_vec(),
            vec![zusammenfassung("z1"), von_goose("g1", HINWEIS)],
        ]
        .concat(),
        &[AUFTRAG, "weiter", "weiter", HINWEIS, SCHICHT],
    );

    // O6: zweite Verdichtung; davor stehen schon Kopien des Proxy
    let kopie = |id: &str, quelle: &str, text: &str| {
        let mut m = von_goose(id, text);
        m.metadata.set_operation_note(
            NAME,
            NOTIZ_KOPIE,
            json!({ "id": quelle, "zusammenfassung": "z1" }),
        );
        archiviert(m)
    };
    fall(
        "zweite Verdichtung",
        &z,
        vec![
            a.clone(),
            archiviert(zusammenfassung("z1")),
            kopie("c1", &z.id, AUFTRAG),
            kopie("c2", "g0", HINWEIS),
            zusammenfassung("z2"),
            von_goose("g2", HINWEIS),
        ],
        &[AUFTRAG, HINWEIS, SCHICHT],
    );

    // O8, O9: im Schritt-Zug nur die Nachricht des laufenden Zuges
    let (_, s1) = begonnen(b, Zugart::Schritt, "Schritt 1");
    let (zs, s2) = begonnen(b, Zugart::Schritt, "Schritt 2");
    fall(
        "nächster Schritt in derselben Sitzung",
        &zs,
        vec![
            archiviert(s1.clone()),
            archiviert(s2.clone()),
            zusammenfassung("z1"),
            von_goose("g1", HINWEIS),
        ],
        &["Schritt 2", HINWEIS, SCHICHT],
    );
    fall(
        "Schritt nach einer Verdichtung ohne Antwort neu begonnen",
        &zs,
        vec![
            archiviert(s1),
            zusammenfassung("z1"),
            von_goose("g1", "Schritt 1"),
            s2,
        ],
        &["Schritt 2", SCHICHT],
    );

    // O10: Sitzung von vor AP 4.K-e, die erste Nachricht ohne Notiz
    let alt = archiviert(Message::user().with_id("u1").with_text("Alter Auftrag."));
    let (zn, n) = begonnen(b, art, "weiter");
    fall(
        "Sitzung von vor der Änderung",
        &zn,
        vec![
            alt,
            archiviert(von_goose("h1", HINWEIS)),
            archiviert(n),
            zusammenfassung("z1"),
            von_goose("g1", HINWEIS),
        ],
        &["Alter Auftrag.", "weiter", HINWEIS, SCHICHT],
    );

    // Ein Auftrag, der wie eine Kontextnachricht beginnt, wird nie ausgeblendet
    let wie_schicht = format!("{ANFANG}bitte die Bibliothek bauen");
    let (zw, w) = begonnen(b, art, &wie_schicht);
    fall(
        "Auftrag beginnt wie eine Kontextnachricht",
        &zw,
        vec![
            archiviert(w),
            zusammenfassung("z1"),
            von_goose("g1", &wie_schicht),
        ],
        &[&wie_schicht, SCHICHT],
    );
    aus
}

// ---------------------------------------------------------------------------------------------
// Tests

/// O3 bis O6, O8 bis O10 an nachgebauten Gesprächen: jede ursprüngliche Nachricht genau einmal,
/// wörtlich, in der richtigen Reihenfolge, dann der Hinweis, zuletzt die Kontextnachricht. Ein
/// Ereignis je Verdichtung; die Zahlen stimmen mit dem Gespräch überein (E1, E3).
#[test]
fn jede_lage_vollstaendig_und_einmal() {
    for i in 0..faelle(&neu()).len() {
        let auf = neu();
        let f = faelle(&auf).remove(i);
        let mut n = f.nachrichten.clone();
        let _zug = zug(&auf, &f.zug);
        durchlaufen(&auf, &mut n, None).unwrap_or_else(|e| panic!("{}: {e}", f.name));
        assert_eq!(sichtbar(&n), f.erwartet, "{}", f.name);
        // Für den Menschen ist nichts verschwunden und nichts dazugekommen
        let mensch = |n: &[Message]| -> Vec<Option<String>> {
            n.iter()
                .filter(|m| m.is_user_visible())
                .map(|m| m.id.clone())
                .collect()
        };
        assert_eq!(mensch(&n), mensch(&f.nachrichten), "{}", f.name);

        let e = ereignisse(&auf);
        assert_eq!(e.len(), 1, "{}: {e:?}", f.name);
        let e = &e[0];
        assert_eq!(e["status"], "vollstaendig", "{}: {e}", f.name);
        assert_eq!(e["grund"], Value::Null);
        assert_eq!(e["anlass"], "verdichtung");
        assert_eq!(e["session_id"], "s1");
        assert_eq!(e["verdichtung_nr"], 1);
        let liste = e["originale"].as_array().expect("originale");
        assert_eq!(e["erwartet"], liste.len());
        assert_eq!(
            e["von_goose"].as_u64().expect("n")
                + e["eingefuegt"].as_u64().expect("n")
                + e["selbst"].as_u64().expect("n"),
            liste.len() as u64,
            "{e}"
        );
        for (o, text) in liste.iter().zip(&f.erwartet) {
            assert_eq!(o["zeichen"], text.chars().count(), "{}: {e}", f.name);
            assert_eq!(o["sha256"], Sha256Hex::von_bytes(text.as_bytes()).as_str());
            // Die genannte Kopie ist die, die das Modell sieht; ihr Text ist der des Originals
            let id = o["id_kopie"].as_str().or(o["id"].as_str()).expect("id");
            let m = n
                .iter()
                .find(|m| m.id.as_deref() == Some(id))
                .expect("Nachricht");
            assert!(m.is_agent_visible());
            assert_eq!(m.as_concat_text(), *text);
        }
        // Nie Inhalte im Ereignis
        let roh = e.to_string();
        for t in [&f.erwartet[0][..5], "weiter", "proxy check"] {
            assert!(!roh.contains(t), "{t} in {roh}");
        }
        // Ein weiterer Durchlauf und ein Neustart ändern nichts mehr
        let vorher = sichtbar(&n);
        assert_eq!(durchlaufen(&auf, &mut n, None), Ok(0));
        assert_eq!(sichtbar(&n), vorher);
        assert_eq!(ereignisse(&auf).len(), 1, "genau ein Ereignis (E3)");
    }
}

/// O4: Goose hat den Auftrag schon neu gestellt: er wird übernommen, nichts eingefügt.
/// O5: eine Kopie an falscher Stelle zählt als erkannt und ersetzt, nie als zweites Original.
#[test]
fn kopien_von_goose_erkannt() {
    let zahlen = |name: &str| {
        let auf = neu();
        let f = faelle(&auf)
            .into_iter()
            .find(|f| f.name == name)
            .expect("Fall");
        let mut n = f.nachrichten.clone();
        let _zug = zug(&auf, &f.zug);
        durchlaufen(&auf, &mut n, None).expect("lauf");
        let e = ereignisse(&auf).remove(0);
        ["erwartet", "von_goose", "eingefuegt", "von_goose_ersetzt"]
            .map(|k| e[k].as_u64().expect("Zahl"))
    };
    assert_eq!(zahlen("Auftrag selbst neu gestellt"), [1, 1, 0, 0]);
    assert_eq!(zahlen("Hinweis neu gestellt"), [1, 0, 1, 0]);
    assert_eq!(
        zahlen("drei Nachrichten, die letzte neu gestellt"),
        [3, 0, 3, 1]
    );
    assert_eq!(
        zahlen("drei Nachrichten, Hinweis neu gestellt"),
        [3, 0, 3, 0]
    );
}

/// O7: Der Prozess endet nach jeder einzelnen gespeicherten Wirkung. Der nächste Start ergibt
/// denselben Stand wie ohne Abbruch, mit genau einem Ereignis.
#[test]
fn abbruch_nach_jeder_teilwirkung() {
    let anzahl = faelle(&neu()).len();
    let mut geprueft = 0;
    for i in 0..anzahl {
        for abbruch in 0.. {
            let auf = neu();
            let f = faelle(&auf).remove(i);
            let mut n = f.nachrichten.clone();
            let _zug = zug(&auf, &f.zug);
            let wirkungen = durchlaufen(&auf, &mut n, Some(abbruch)).expect("bis Abbruch");
            if wirkungen < abbruch {
                break;
            }
            durchlaufen(&auf, &mut n, None)
                .unwrap_or_else(|e| panic!("{} nach {abbruch}: {e}", f.name));
            assert_eq!(sichtbar(&n), f.erwartet, "{} nach {abbruch}", f.name);
            let e = ereignisse(&auf);
            assert_eq!(e.len(), 1, "{} nach {abbruch}: {e:?}", f.name);
            assert_eq!(e[0]["status"], "vollstaendig");
            geprueft += 1;
        }
    }
    assert!(geprueft >= 3 * anzahl, "{geprueft}");
}

/// O7, wie es im Betrieb geschieht: nach dem Abbruch beginnt ein **neuer Zug** mit einer neuen
/// Nachricht. Alle Nachrichten stehen einmal da, die neue zuletzt.
#[test]
fn abbruch_dann_neuer_zug() {
    for name in [
        "Hinweis neu gestellt",
        "Auftrag selbst neu gestellt",
        "drei Nachrichten, Hinweis neu gestellt",
        "drei Nachrichten, die letzte neu gestellt",
    ] {
        for abbruch in 0..8 {
            let auf = neu();
            let f = faelle(&auf)
                .into_iter()
                .find(|f| f.name == name)
                .expect("Fall");
            let mut n = f.nachrichten.clone();
            let erster = zug(&auf, &f.zug);
            durchlaufen(&auf, &mut n, Some(abbruch)).expect("bis Abbruch");
            drop(erster);
            let (z, m) = begonnen(&auf.bridge, Zugart::Ausfuehrung, "Mach bitte fertig.");
            n.push(m);
            let _zug = zug(&auf, &z);
            durchlaufen(&auf, &mut n, None)
                .unwrap_or_else(|e| panic!("{name} nach {abbruch}: {e}"));
            let ohne_schicht: Vec<String> =
                sichtbar(&n).into_iter().filter(|t| t != SCHICHT).collect();
            let mut erwartet: Vec<String> = f
                .erwartet
                .iter()
                .filter(|t| *t != SCHICHT)
                .cloned()
                .collect();
            erwartet.push("Mach bitte fertig.".to_owned());
            assert_eq!(ohne_schicht, erwartet, "{name} nach {abbruch}");
        }
    }
}

/// Hat das Modell seit der Zusammenfassung geantwortet, wird das Gespräch nicht mehr umgebaut, auch
/// wenn darin eine ursprüngliche Nachricht fehlt.
#[test]
fn laufendes_gespraech_bleibt() {
    let auf = neu();
    let (z, a) = begonnen(&auf.bridge, Zugart::Ausfuehrung, AUFTRAG);
    let mut schicht = von_goose("l1", &fruehere_schicht());
    schicht
        .metadata
        .set_operation_note(NAME, NOTIZ_SCHICHT, json!("z1"));
    let antwort = Message::assistant()
        .with_id("m1")
        .with_text("ok")
        .with_inference(InferenceMetadata {
            provider: "llama".to_owned(),
            requested_model: "coder-test".to_owned(),
            resolved_model: None,
            provider_session_id: None,
        });
    let mut n = vec![
        archiviert(a),
        zusammenfassung("z1"),
        von_goose("g1", HINWEIS),
        schicht,
        antwort,
    ];
    let _zug = zug(&auf, &z);
    // Nur die Schicht zu Zugbeginn kommt dazu (H-V7)
    assert_eq!(durchlaufen(&auf, &mut n, None), Ok(1));
    assert_eq!(sichtbar(&n), [HINWEIS, SCHICHT, SCHICHT]);
    assert!(ereignisse(&auf).is_empty());
}

/// Z4: Steht der Auftrag wörtlich in der Zusammenfassung (oder ahmt ihr Inhalt eine Nachricht nach),
/// zählt das nicht als Original; er kommt trotzdem als eigene Nachricht.
#[test]
fn auftrag_in_der_zusammenfassung_zaehlt_nicht() {
    let auf = neu();
    let (z, a) = begonnen(&auf.bridge, Zugart::Ausfuehrung, AUFTRAG);
    let zf = Message::user()
        .with_id("z1")
        .with_text(AUFTRAG)
        .with_metadata(MessageMetadata::agent_only().with_compaction_summary());
    let mut n = vec![archiviert(a), zf, von_goose("g1", HINWEIS)];
    let _zug = zug(&auf, &z);
    durchlaufen(&auf, &mut n, None).expect("lauf");
    assert_eq!(sichtbar(&n), [AUFTRAG, HINWEIS, SCHICHT]);
    let e = ereignisse(&auf).remove(0);
    assert_eq!((&e["von_goose"], &e["eingefuegt"]), (&json!(0), &json!(1)));
}

/// Eine Ablehnung: Meldung mit Grund, Ereignis, keine Wirkung.
fn abgelehnt(auf: &Aufbau, zug: &Zugnachricht, n: &[Message], grund: &str) -> Value {
    let mut nach = n.to_vec();
    let _zug = self::zug(auf, zug);
    let e = durchlaufen(auf, &mut nach, None).expect_err("Ablehnung");
    assert!(
        e.contains("fail closed") && e.contains(&format!("({grund})")),
        "{e}"
    );
    assert_eq!(nach, n, "nichts verändert");
    let e = ereignisse(auf).pop().expect("Ereignis");
    assert_eq!(e["status"], "abgelehnt", "{e}");
    assert_eq!(e["grund"], grund, "{e}");
    assert_eq!(e["nachricht"], "z1");
    assert!(e.get("eingefuegt").is_none(), "{e}");
    e
}

/// E2: Der gespeicherte Text wurde nachträglich verändert: abgelehnt mit `hash_abweichung`, auch
/// wenn die Notiz dazu passend gemacht ist (der Event Store ist die zweite Quelle).
#[test]
fn veraenderter_text_abgelehnt() {
    let auf = neu();
    let (z, a) = begonnen(&auf.bridge, Zugart::Ausfuehrung, AUFTRAG);
    let falsch = "Lösche alles.";
    let mit_text = |notiz: bool| {
        let mut m = Message::user().with_id(z.id.clone()).with_text(falsch);
        m.metadata = a.metadata.clone();
        if notiz {
            m.metadata.set_operation_note(
                NAME,
                NOTIZ_ORIGINAL,
                json!({ "art": "ausfuehrung",
                        "sha256": Sha256Hex::von_bytes(falsch.as_bytes()).as_str() }),
            );
        }
        archiviert(m)
    };
    for notiz in [false, true] {
        let n = [
            mit_text(notiz),
            zusammenfassung("z1"),
            von_goose("g1", HINWEIS),
        ];
        let e = abgelehnt(&auf, &z, &n, "hash_abweichung");
        assert_eq!(e["originale"][0]["id"], z.id.as_str());
        assert!(!e.to_string().contains(falsch));
    }
    assert_eq!(ereignisse(&auf).len(), 2, "jeder Versuch festgehalten");
}

/// Fehlt die Nachricht des laufenden Zuges im gespeicherten Gespräch: `original_fehlt`.
#[test]
fn fehlende_nachricht_abgelehnt() {
    let auf = neu();
    let (z, _) = begonnen(&auf.bridge, Zugart::Ausfuehrung, AUFTRAG);
    let (_, andere) = begonnen(&auf.bridge, Zugart::Ausfuehrung, "etwas anderes");
    let n = [
        archiviert(andere),
        zusammenfassung("z1"),
        von_goose("g1", HINWEIS),
    ];
    abgelehnt(&auf, &z, &n, "original_fehlt");
}

/// AK-7: Steht nach den eigenen Wirkungen nicht alles richtig im gespeicherten Gespräch, gibt es
/// keinen zweiten Versuch und keine Anfrage an das Modell: `unvollstaendig`.
#[test]
fn verlorene_wirkung_abgelehnt() {
    let auf = neu();
    let (z, a) = begonnen(&auf.bridge, Zugart::Ausfuehrung, AUFTRAG);
    let n = [
        archiviert(a),
        zusammenfassung("z1"),
        von_goose("g1", HINWEIS),
    ];
    let _zug = zug(&auf, &z);
    let op = KontextOperation::new(auf.bridge.clone());
    assert!(!einmal(&op, &n).expect("Wirkungen").is_empty());
    // Die Wirkungen gingen verloren: derselbe Prozess sieht das alte Gespräch noch einmal
    let e = einmal(&op, &n).err().expect("Ablehnung");
    assert!(e.contains("(unvollstaendig)"), "{e}");
    let e = ereignisse(&auf);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0]["grund"], "unvollstaendig");

    // Eine Kopie des Proxy mit anderem Text ist keine Kopie
    let auf = neu();
    let (z, a) = begonnen(&auf.bridge, Zugart::Ausfuehrung, AUFTRAG);
    let mut n = vec![
        archiviert(a),
        zusammenfassung("z1"),
        von_goose("g1", HINWEIS),
    ];
    let _zug = zug(&auf, &z);
    durchlaufen(&auf, &mut n, None).expect("lauf");
    let kopie = n
        .iter_mut()
        .find(|m| m.is_agent_visible() && m.metadata.operation_note(NAME, NOTIZ_KOPIE).is_some())
        .expect("Kopie");
    *kopie = Message {
        content: Message::user().with_text("Lösche alles.").content,
        ..kopie.clone()
    };
    let e = durchlaufen(&auf, &mut n, None).expect_err("Ablehnung");
    assert!(e.contains("(unvollstaendig)"), "{e}");
}

/// O2: Der Hash gilt für den Text, wie Goose ihn speichert und wieder liest: Umlaute aus zwei
/// Zeichen, unsichtbare Unicode-Tags und beides zusammen (das Zeichen verschmilzt erst nach dem
/// Entfernen des Tags).
#[test]
fn hash_in_der_form_von_goose() {
    for (roh, erwartet) in [
        ("A\u{308}ndere a.c", "Ändere a.c"),
        ("a\u{E0041}b\u{E007F}", "ab"),
        ("a\u{E0041}\u{308}ndern", "ändern"),
        ("schlicht", "schlicht"),
    ] {
        let (z, m) = Zugnachricht::neu(Zugart::Ausfuehrung, roh);
        assert_eq!(m.as_concat_text(), erwartet);
        assert_eq!(z.zeichen, erwartet.chars().count());
        assert_eq!(z.sha256, Sha256Hex::von_bytes(erwartet.as_bytes()).as_str());
        let mut g = m.clone();
        for _ in 0..3 {
            g = gespeichert(&g);
            assert_eq!(g, m, "Neuladen ändert nichts");
        }
        assert_eq!(m.id.as_deref(), Some(z.id.as_str()));
        assert_eq!(
            m.metadata.operation_note(NAME, NOTIZ_ORIGINAL),
            Some(&json!({ "art": "ausfuehrung", "sha256": z.sha256 }))
        );

        let auf = neu();
        let (z, m) = begonnen(&auf.bridge, Zugart::Ausfuehrung, roh);
        let mut n = vec![
            archiviert(m),
            zusammenfassung("z1"),
            von_goose("g1", erwartet),
        ];
        let _zug = zug(&auf, &z);
        durchlaufen(&auf, &mut n, None).expect("lauf");
        assert_eq!(sichtbar(&n), [erwartet, SCHICHT]);
        assert_eq!(ereignisse(&auf)[0]["von_goose"], 1);
    }
    // Eigene IDs: zwei gleiche Texte sind zwei Nachrichten
    let id = || Zugnachricht::neu(Zugart::Plan, "weiter").0.id;
    assert_ne!(id(), id());
}

/// O10: Woran eine Nachricht erkannt wurde, steht im Ereignis; ohne Notiz vergleicht die Prüfung
/// nur mit dem gespeicherten Original.
#[test]
fn kennzeichen_im_ereignis() {
    let auf = neu();
    let f = faelle(&auf)
        .into_iter()
        .find(|f| f.name == "Sitzung von vor der Änderung")
        .expect("Fall");
    let mut n = f.nachrichten.clone();
    let _zug = zug(&auf, &f.zug);
    durchlaufen(&auf, &mut n, None).expect("lauf");
    let e = ereignisse(&auf).remove(0);
    assert_eq!(e["originale"][0]["kennzeichen"], "sichtbarkeit");
    assert_eq!(e["originale"][0]["id"], "u1");
    assert_eq!(e["originale"][1]["kennzeichen"], "notiz");
}

/// Soll je Art des Zuges und G1: Bedarf genau an der Grenze, in Bytes gerechnet.
#[test]
fn soll_und_grenze() {
    let (zp, p) = Zugnachricht::neu(Zugart::Plan, "Plane.");
    let (_, a) = Zugnachricht::neu(Zugart::Ausfuehrung, "Baue.");
    let (zb, b) = Zugnachricht::neu(Zugart::Ausfuehrung, "weiter");
    let n = [p, a, von_goose("h", HINWEIS), b];
    let ids = |z: &Zugnachricht| -> Vec<String> {
        originale::soll(&n, &z.id, z.art)
            .expect("soll")
            .into_iter()
            .map(|o| o.text)
            .collect()
    };
    assert_eq!(ids(&zb), ["Baue.", "weiter"]);
    assert_eq!(ids(&zp), ["Plane."]);
    assert_eq!(
        originale::soll(&n[..2], &zb.id, zb.art),
        Err(Grund::OriginalFehlt)
    );

    let bedarf = |text: &str| {
        let (z, m) = Zugnachricht::neu(Zugart::Ausfuehrung, text);
        let soll = originale::soll(&[m], &z.id, z.art).expect("soll");
        assert_eq!(soll[0].kennzeichen, Kennzeichen::Notiz);
        originale::bedarf(&soll, 32_768)
    };
    assert_eq!(bedarf(&"x".repeat(24_576)), (8_192, 8_192));
    assert_eq!(bedarf(&"x".repeat(24_577)), (8_193, 8_192));
    // Bytes, nicht Zeichen: ein „ä“ zählt doppelt, ein chinesisches Zeichen dreifach
    assert_eq!(bedarf(&"ä".repeat(12_288)), (8_192, 8_192));
    assert_eq!(bedarf(&"语".repeat(8_193)), (8_193, 8_192));
}
